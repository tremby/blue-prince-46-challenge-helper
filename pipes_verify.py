import time
import random
from pipes_core import (
    POOL_TOTALS, NAMES_BY_TYPE, allowed_dirs, orientations_for_type,
    name_position_ok, all_cells, neighbor, OPPOSITE, cell_str,
)
from pipes_state import PuzzleState
from pipes_constraints import run_all_checks
from pipes_core import ENTRIES as _ENTRY_POSITIONS


def make_view(grid, named_pos, placed_unnamed):
    v = PuzzleState.__new__(PuzzleState)
    v.grid = grid
    v.named_pos = named_pos
    v.placed_unnamed = placed_unnamed
    v.history = []
    return v


def domain_for(pos, grid, named_pos, placed_unnamed):
    allowed = allowed_dirs(pos)
    out = []
    for ctype in ('X', 'T', 'I', 'L', 'D'):
        orientations = orientations_for_type(ctype, allowed)
        if not orientations:
            continue
        total = POOL_TOTALS[ctype]
        n_named = len(NAMES_BY_TYPE[ctype])
        unnamed_left = total - n_named - placed_unnamed[ctype]
        if unnamed_left > 0:
            for ori in orientations:
                out.append((ori, None))
        for name in NAMES_BY_TYPE[ctype]:
            if name in named_pos:
                continue
            if not name_position_ok(name, pos):
                continue
            for ori in orientations:
                out.append((ori, name))
    return out


def has_dead_isolation(pos, grid):
    """True if `pos` (already placed) can never obtain any matched edge."""
    cell = grid[pos]
    for d in cell['dirs']:
        nb = neighbor(pos, d)
        if nb is None:
            continue
        if nb not in grid:
            return False  # still a chance
        if OPPOSITE[d] in grid[nb]['dirs']:
            return False  # already has a matched edge
    return True  # no matched edge now, and no unfilled neighbor could ever provide one


def value_order_key(cand, pos, grid, entry_reach):
    """Prefer orientations that already form matched edges with filled neighbors,
    weighting edges toward entry-connected cells even higher. Pure search heuristic,
    doesn't affect correctness."""
    dirs, name = cand
    score = 0
    for d in dirs:
        nb = neighbor(pos, d)
        if nb is not None and nb in grid and OPPOSITE[d] in grid[nb]['dirs']:
            score += 3 if nb in entry_reach else 1
    return -score


class VerifyResult:
    def __init__(self, result, assignment=None, nodes=0, elapsed=0.0, note=""):
        self.result = result  # 'SAT', 'UNSAT', 'UNKNOWN'
        self.assignment = assignment
        self.nodes = nodes
        self.elapsed = elapsed
        self.note = note


def verify(state, node_budget=200000, time_budget=20.0, seed=0):
    """Try to complete `state`'s partial grid into a full valid solution.
    Returns a VerifyResult. Does not mutate `state`."""
    rng = random.Random(seed)
    grid = dict(state.grid)
    named_pos = dict(state.named_pos)
    placed_unnamed = dict(state.placed_unnamed)
    unfilled = [p for p in all_cells() if p not in grid]

    start = time.time()
    nodes = [0]
    exhausted = [True]  # remains True only if the *entire* search tree is explored

    def deadline_hit():
        return nodes[0] >= node_budget or (time.time() - start) > time_budget

    def pick_variable(remaining):
        # MRV: fewest domain options; tie-break: adjacent to a filled cell first
        best = None
        best_key = None
        for pos in remaining:
            dom = domain_for(pos, grid, named_pos, placed_unnamed)
            if len(dom) == 0:
                return pos, dom  # immediate failure signal
            n_filled_neighbors = sum(
                1 for d in ('N', 'S', 'E', 'W')
                if (nb := neighbor(pos, d)) is not None and nb in grid
            )
            key = (len(dom), -n_filled_neighbors)
            if best_key is None or key < best_key:
                best_key = key
                best = pos
                best_dom = dom
        return best, domain_for(best, grid, named_pos, placed_unnamed)

    def recurse(remaining):
        if deadline_hit():
            exhausted[0] = False
            return None
        if not remaining:
            view = make_view(grid, named_pos, placed_unnamed)
            checks = run_all_checks(view, full=True)
            if all(status == 'SAT' for _, status, _ in checks):
                return dict(grid)
            return None

        pos, dom = pick_variable(remaining)
        nodes[0] += 1
        if not dom:
            return None  # dead end: no legal piece fits here

        view = make_view(grid, named_pos, placed_unnamed)
        entry_reach = set(view.bfs_from(_ENTRY_POSITIONS).keys())
        dom = sorted(dom, key=lambda c: value_order_key(c, pos, grid, entry_reach))

        rest = [p for p in remaining if p != pos]
        for dirs, name in dom:
            grid[pos] = {'dirs': dirs, 'type': _type_of(dirs), 'name': name, 'fixed': False}
            if name is not None:
                named_pos[name] = pos
            else:
                placed_unnamed[_type_of(dirs)] += 1

            ok_local = not has_dead_isolation(pos, grid)
            if ok_local:
                # also re-check filled neighbors that might now be dead-isolated
                for d in ('N', 'S', 'E', 'W'):
                    nb = neighbor(pos, d)
                    if nb is not None and nb in grid and nb != pos:
                        if has_dead_isolation(nb, grid):
                            ok_local = False
                            break
            if ok_local:
                res = recurse(rest)
                if res is not None:
                    return res

            # undo
            if name is not None:
                del named_pos[name]
            else:
                placed_unnamed[_type_of(dirs)] -= 1
            del grid[pos]

            if deadline_hit():
                exhausted[0] = False
                return None
        return None

    def _type_of(dirs):
        from pipes_core import cell_type
        return cell_type(dirs)

    result_grid = recurse(unfilled)
    elapsed = time.time() - start
    if result_grid is not None:
        return VerifyResult('SAT', assignment=result_grid, nodes=nodes[0], elapsed=elapsed)
    if exhausted[0]:
        return VerifyResult('UNSAT', nodes=nodes[0], elapsed=elapsed,
                             note="Search space fully explored within budget: provably no completion exists.")
    return VerifyResult('UNKNOWN', nodes=nodes[0], elapsed=elapsed,
                         note="Node/time budget exhausted before the search space was fully explored. "
                              "Increase --nodes/--time and retry, or place more cells manually to narrow it down.")
