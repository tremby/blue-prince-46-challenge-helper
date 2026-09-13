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

# --- static, board-shape-only precomputation ---------------------------------
# Which CONSTRAINED pieces are even legal at each position, by type, doesn't
# depend on search state at all (name_position_ok is a pure function of piece
# + position). Precomputing it once turns the hot inner loop of domain_for()
# from "scan all 13 constrained pieces, re-checking type and position every
# time" into "look up an already-filtered short list, check piece_pos once."
_STATIC_CANDIDATES = {
    pos: {
        ctype: tuple(short for short, pdef in CONSTRAINED_PIECES.items()
                     if pdef.type == ctype and name_position_ok(short, pos))
        for ctype in ('X', 'T', 'I', 'L', 'D')
    }
    for pos in all_cells()
}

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
    candidates_by_type = _STATIC_CANDIDATES[pos]
    out = []
    for ctype in ('X', 'T', 'I', 'L', 'D'):
        orientations = orientations_for_type(ctype, allowed)
        if not orientations:
            continue
        if free_remaining[ctype] > 0:
            placeholder = FREE_PLACEHOLDER_PREFIX + ctype
            for ori in orientations:
                out.append((ori, placeholder))
        for short in candidates_by_type[ctype]:
            if short in piece_pos:
                continue
            for ori in orientations:
                out.append((ori, short))
    return out


_ENTRY_SET = frozenset(_ENTRY_POSITIONS)


def has_open_direction(pos, grid):
    """True if this cell has a declared direction pointing at a currently-unfilled
    neighbor -- i.e. it could still gain a NEW matched edge later."""
    for d in grid[pos]['dirs']:
        nb = neighbor(pos, d)
        if nb is not None and nb not in grid:
            return True
    return False


def has_dead_isolation(pos, grid):
    """True if `pos` (already placed) can never obtain any matched edge at all
    (kept as a cheap, narrow special case; see `component_is_dead` below for
    the general version used during search)."""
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


def local_component(pos, grid):
    """The set of cells reachable from `pos` via CURRENT complete connections
    (a flood-fill, not a full-board BFS -- cheap since components are small)."""
    seen = {pos}
    stack = [pos]
    while stack:
        cur = stack.pop()
        for d in grid[cur]['dirs']:
            nb = neighbor(cur, d)
            if nb is not None and nb in grid and nb not in seen and OPPOSITE[d] in grid[nb]['dirs']:
                seen.add(nb)
                stack.append(nb)
    return seen


def component_is_dead(comp, grid):
    """True if every member of `comp` can never gain another matched edge (the
    component is permanently 'sealed') AND it contains no entry. This is the
    generalization of has_dead_isolation from a single cell to a whole
    component: a sealed, entry-less component can never become reachable, so
    any branch containing one can be pruned immediately -- rather than
    discovering the same failure only once the entire board is filled in and
    the leaf-level connectivity check finally runs."""
    if comp & _ENTRY_SET:
        return False
    return all(not has_open_direction(p, grid) for p in comp)


def any_dead_component_nearby(pos, grid):
    """Check pos's own (possibly just-merged) component, plus each of its
    filled neighbors' components (which may be different components, if this
    placement didn't connect to them) for the sealed-and-entryless condition.
    This is the check actually used during search after each placement."""
    checked = set()
    candidates = [pos]
    for d in ('N', 'S', 'E', 'W'):
        nb = neighbor(pos, d)
        if nb is not None:
            candidates.append(nb)
    for c in candidates:
        if c is None or c not in grid or c in checked:
            continue
        comp = local_component(c, grid)
        checked |= comp
        if component_is_dead(comp, grid):
            return True
    return False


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


def _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget):
    """The core backtracking engine, as a standalone top-level function (rather
    than a closure) so it's picklable and usable by both the single-process
    `verify()` and the multi-process `verify_parallel()` below."""
    start = time.time()
    nodes = [0]
    exhausted = [True]  # remains True only if the *entire* search tree is explored

    def deadline_hit():
        return nodes[0] >= node_budget or (time.time() - start) > time_budget

    def pick_variable(remaining):
        # MRV: fewest domain options; tie-break: adjacent to a filled cell first
        best = None
        best_key = None
        best_dom = None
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
                best_dom = dom
        return best, best_dom

    def recurse(remaining):
        if deadline_hit():
            exhausted[0] = False
            return None
        if not remaining:
            view = make_view(grid, piece_pos)
            checks = run_all_checks(view, full=True, short_circuit=True)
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

            ok_local = not any_dead_component_nearby(pos, grid)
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


def _initial_search_inputs(state):
    grid = dict(state.grid)
    piece_pos = dict(state.piece_pos)
    unfilled = [p for p in all_cells() if p not in grid]
    free_remaining = {t: 0 for t in ('X', 'T', 'I', 'L', 'D')}
    for short, pdef in FREE_PIECES.items():
        if short not in piece_pos:
            free_remaining[pdef.type] += 1
    return grid, piece_pos, free_remaining, unfilled


def verify(state, node_budget=200000, time_budget=20.0, seed=0):
    """Try to complete `state`'s partial grid into a full valid solution, on a
    single process. Returns a VerifyResult. Does not mutate `state`."""
    grid, piece_pos, free_remaining, unfilled = _initial_search_inputs(state)
    return _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget)


# --- optional multi-process parallelism --------------------------------------
# Backtracking search splits naturally at the root: each option for the first
# (most-constrained) empty cell defines a fully independent subtree. Python's
# GIL makes threads useless for this CPU-bound work, so this uses real worker
# processes instead, one per root-level candidate.

def _apply_candidate(grid, piece_pos, free_remaining, remaining, pos, dirs, piece_choice):
    grid2 = dict(grid)
    piece_pos2 = dict(piece_pos)
    free_remaining2 = dict(free_remaining)
    ctype = cell_type(dirs)
    grid2[pos] = {'dirs': dirs, 'type': ctype, 'piece': piece_choice, 'fixed': False}
    if _is_placeholder(piece_choice):
        free_remaining2[ctype] -= 1
    else:
        piece_pos2[piece_choice] = pos
    remaining2 = [p for p in remaining if p != pos]
    return grid2, piece_pos2, free_remaining2, remaining2


def _pick_root_variable(grid, piece_pos, free_remaining, remaining):
    best, best_key, best_dom = None, None, None
    for pos in remaining:
        dom = domain_for(pos, grid, piece_pos, free_remaining)
        if len(dom) == 0:
            return pos, dom
        n_filled_neighbors = sum(
            1 for d in ('N', 'S', 'E', 'W')
            if (nb := neighbor(pos, d)) is not None and nb in grid
        )
        key = (len(dom), -n_filled_neighbors)
        if best_key is None or key < best_key:
            best_key, best, best_dom = key, pos, dom
    return best, best_dom


def _worker_search(args):
    grid, piece_pos, free_remaining, remaining, node_budget, time_budget = args
    return _search_from(grid, piece_pos, free_remaining, remaining, node_budget, time_budget)


def _aggregate_branch_results(results, n_branches, n_workers, elapsed):
    """Pure aggregation logic, factored out so it's unit-testable without
    actually spawning processes: given the VerifyResults collected from (some
    prefix of) the root branches, decide the overall SAT/UNSAT/UNKNOWN verdict.
      - Any SAT branch -> overall SAT (first one found; caller should have
        stopped submitting/collecting further branches once this happens).
      - Only a verdict of UNSAT if EVERY one of the n_branches root branches
        was collected and every single one reported UNSAT -- a missing or
        UNKNOWN branch means we haven't actually ruled out that branch, so we
        can't claim the whole thing is impossible.
      - Otherwise UNKNOWN.
    """
    total_nodes = sum(r.nodes for r in results)
    sat_results = [r for r in results if r.result == 'SAT']
    if sat_results:
        r = sat_results[0]
        return VerifyResult('SAT', assignment=r.assignment, nodes=total_nodes, elapsed=elapsed,
                             note=f"Found by 1 of {n_branches} parallel root branches "
                                  f"({n_workers} worker process(es)).")
    if len(results) == n_branches and all(r.result == 'UNSAT' for r in results):
        return VerifyResult('UNSAT', nodes=total_nodes, elapsed=elapsed,
                             note=f"All {n_branches} root branches exhaustively explored across "
                                  f"{n_workers} worker process(es): provably no completion exists.")
    return VerifyResult('UNKNOWN', nodes=total_nodes, elapsed=elapsed,
                         note=f"{len(results)}/{n_branches} root branch(es) finished within their "
                              f"share of the budget; none found SAT and not all were proved UNSAT. "
                              f"Increase the budget, or reduce parallelism so each branch gets a "
                              f"bigger share, and try again.")


def verify_parallel(state, node_budget=200000, time_budget=20.0, workers=4):
    """Like verify(), but splits the search at the root across up to `workers`
    processes, one per candidate for the single most-constrained empty cell.
    node_budget/time_budget are TOTAL targets (matching verify()'s semantics):
    if there are more root candidates than workers, the per-branch share of
    the budget is divided by the number of sequential rounds needed, so the
    overall wall-clock time stays close to time_budget regardless of how many
    candidates the root cell happens to have -- rather than silently becoming
    ceil(candidates / workers) times longer.

    Caveat: if one worker reports SAT, this returns immediately without
    waiting for the others -- but already-running worker *processes* aren't
    forcibly killed (Python's multiprocessing can only cancel futures that
    haven't started yet), so they may keep running in the background for up
    to their own per-branch time share before exiting on their own. This is a
    real limitation of process-based cancellation, not a correctness issue.

    Caveat on UNSAT: this only returns UNSAT if EVERY root branch reports
    UNSAT within its own share of the budget. If some branches are dividing
    an already-small budget across many rounds (many root candidates, few
    workers), each branch gets less time than a single-process run would --
    so UNKNOWN becomes more likely than with verify() at the same total
    time_budget. Parallelism buys wall-clock speed at the cost of a smaller
    budget per branch when candidates outnumber workers; it's most valuable
    when the root cell has roughly `workers` candidates or fewer.
    """
    grid, piece_pos, free_remaining, unfilled = _initial_search_inputs(state)

    if workers <= 1 or not unfilled:
        return _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget)

    pos, dom = _pick_root_variable(grid, piece_pos, free_remaining, unfilled)
    if not dom:
        return VerifyResult('UNSAT', nodes=0, elapsed=0.0,
                             note="No legal piece fits the most-constrained empty cell -- "
                                  "provably unsolvable, no search needed.")

    n_workers = min(workers, len(dom))
    # If there are more root branches than worker slots, the executor has to run
    # them in successive rounds (whichever worker frees up first grabs the next
    # queued branch). Divide the per-branch budget by the number of rounds so
    # the TOTAL wall-clock time stays close to the time_budget/node_budget the
    # caller asked for, rather than silently multiplying it by ceil(branches /
    # workers) -- "verify 200000 20" should mean "about 20 seconds", not
    # "maybe 20, maybe 100, depending on how many pieces fit the root cell".
    n_rounds = -(-len(dom) // n_workers)  # ceil division
    per_branch_time = time_budget / n_rounds
    per_branch_nodes = max(1, node_budget // n_rounds)

    branches = [
        _apply_candidate(grid, piece_pos, free_remaining, unfilled, pos, dirs, piece_choice)
        + (per_branch_nodes, per_branch_time)
        for dirs, piece_choice in dom
    ]

    import concurrent.futures as cf
    start = time.time()
    results = []
    ex = cf.ProcessPoolExecutor(max_workers=n_workers)
    try:
        futures = {ex.submit(_worker_search, b): i for i, b in enumerate(branches)}
        for fut in cf.as_completed(futures):
            res = fut.result()
            results.append(res)
            if res.result == 'SAT':
                break
    finally:
        try:
            ex.shutdown(wait=False, cancel_futures=True)
        except TypeError:
            ex.shutdown(wait=False)  # Python <3.9 doesn't have cancel_futures

    elapsed = time.time() - start
    return _aggregate_branch_results(results, len(branches), n_workers, elapsed)
