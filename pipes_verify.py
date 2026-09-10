import time
import random
from collections import defaultdict
from pipes_core import (
    allowed_dirs, orientations_for_type, cell_type, all_cells, neighbor, OPPOSITE,
    cell_str, PIECES, PieceRole, CONSTRAINED_PIECES, FREE_PIECES, ENTRIES as _ENTRY_POSITIONS,
    name_position_ok,
)
from pipes_state import PuzzleState
from pipes_constraints import run_all_checks

# During search, a cell not yet given a real identity for a FREE-role piece is
# assigned this kind of placeholder instead of a real short id. Free pieces
# are interchangeable (nothing checks their identity), so branching search on
# *which* specific free piece goes where would multiply the search space for
# no reason -- we only track "a free piece of this type is here" until a full
# solution is found, then backfill real ids in one cheap pass at the end.
FREE_PLACEHOLDER_PREFIX = '?'  # e.g. '?D' -- can't collide with a real 3-letter short code


def _is_placeholder(piece):
    return piece.startswith(FREE_PLACEHOLDER_PREFIX)


def make_view(grid, piece_pos):
    v = PuzzleState.__new__(PuzzleState)
    v.grid = grid
    v.piece_pos = piece_pos
    v.history = []
    return v


def domain_for(pos, grid, piece_pos, free_remaining):
    """Candidate (dirs, piece_choice) pairs for `pos`. piece_choice is either a
    real short id (for a not-yet-placed CONSTRAINED piece whose position rule
    is satisfied here) or a '?<type>' placeholder (standing in for "some free
    piece of this type", if any remain)."""
    allowed = allowed_dirs(pos)
    out = []
    for ctype in ('X', 'T', 'I', 'L', 'D'):
        orientations = orientations_for_type(ctype, allowed)
        if not orientations:
            continue
        if free_remaining[ctype] > 0:
            placeholder = FREE_PLACEHOLDER_PREFIX + ctype
            for ori in orientations:
                out.append((ori, placeholder))
        for short, pdef in CONSTRAINED_PIECES.items():
            if pdef.type != ctype or short in piece_pos:
                continue
            if not name_position_ok(short, pos):
                continue
            for ori in orientations:
                out.append((ori, short))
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
    dirs, piece_choice = cand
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


def _backfill_free_pieces(grid, piece_pos):
    """Replace '?<type>' placeholders in a completed grid with real, distinct
    FREE-role piece ids of the matching type. Any assignment is valid -- free
    pieces carry no constraint -- so this is just bookkeeping, not a search."""
    available = defaultdict(list)
    for short, pdef in FREE_PIECES.items():
        if short not in piece_pos:
            available[pdef.type].append(short)
    final_grid = dict(grid)
    final_piece_pos = dict(piece_pos)
    for pos, entry in list(final_grid.items()):
        if _is_placeholder(entry['piece']):
            ctype = entry['type']
            real_id = available[ctype].pop()
            new_entry = dict(entry)
            new_entry['piece'] = real_id
            final_grid[pos] = new_entry
            final_piece_pos[real_id] = pos
    return final_grid, final_piece_pos


def verify(state, node_budget=200000, time_budget=20.0, seed=0):
    """Try to complete `state`'s partial grid into a full valid solution.
    Returns a VerifyResult. Does not mutate `state`."""
    rng = random.Random(seed)
    grid = dict(state.grid)
    piece_pos = dict(state.piece_pos)
    unfilled = [p for p in all_cells() if p not in grid]

    free_remaining = {t: 0 for t in ('X', 'T', 'I', 'L', 'D')}
    for short, pdef in FREE_PIECES.items():
        if short not in piece_pos:
            free_remaining[pdef.type] += 1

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
            dom = domain_for(pos, grid, piece_pos, free_remaining)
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
        return best, domain_for(best, grid, piece_pos, free_remaining)

    def recurse(remaining):
        if deadline_hit():
            exhausted[0] = False
            return None
        if not remaining:
            view = make_view(grid, piece_pos)
            checks = run_all_checks(view, full=True)
            if all(status == 'SAT' for _, status, _ in checks):
                return dict(grid), dict(piece_pos)
            return None

        pos, dom = pick_variable(remaining)
        nodes[0] += 1
        if not dom:
            return None  # dead end: no legal piece fits here

        view = make_view(grid, piece_pos)
        entry_reach = set(view.bfs_from(_ENTRY_POSITIONS).keys())
        dom = sorted(dom, key=lambda c: value_order_key(c, pos, grid, entry_reach))

        rest = [p for p in remaining if p != pos]
        for dirs, piece_choice in dom:
            ctype = cell_type(dirs)
            grid[pos] = {'dirs': dirs, 'type': ctype, 'piece': piece_choice, 'fixed': False}
            if _is_placeholder(piece_choice):
                free_remaining[ctype] -= 1
            else:
                piece_pos[piece_choice] = pos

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
            if _is_placeholder(piece_choice):
                free_remaining[ctype] += 1
            else:
                del piece_pos[piece_choice]
            del grid[pos]

            if deadline_hit():
                exhausted[0] = False
                return None
        return None

    result = recurse(unfilled)
    elapsed = time.time() - start
    if result is not None:
        final_grid, final_piece_pos = _backfill_free_pieces(*result)
        return VerifyResult('SAT', assignment=final_grid, nodes=nodes[0], elapsed=elapsed)
    if exhausted[0]:
        return VerifyResult('UNSAT', nodes=nodes[0], elapsed=elapsed,
                             note="Search space fully explored within budget: provably no completion exists.")
    return VerifyResult('UNKNOWN', nodes=nodes[0], elapsed=elapsed,
                         note="Node/time budget exhausted before the search space was fully explored. "
                              "Increase --nodes/--time and retry, or place more cells manually to narrow it down.")
