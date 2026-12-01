import time
import random
from collections import defaultdict
from pipes_core import (
    allowed_dirs, orientations_for_type, cell_type, all_cells, neighbor, OPPOSITE,
    cell_str, PIECES, PieceRole, CONSTRAINED_PIECES, FREE_PIECES, ENTRIES as _ENTRY_POSITIONS,
    name_position_ok, legal_types_at, type_slack as _type_slack_full,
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


def compute_frontier(grid, remaining_set):
    """The actual dangling ends of the network(s) rooted at the entries: cells
    not yet filled that some already-filled, entry-connected cell has already
    declared (but not yet matched) a direction toward. Since every one of the
    45 cells must end up connected to an entry, and a placed cell's
    directions never change once set, restricting search to grow from here --
    rather than filling arbitrary far-flung cells first -- means every single
    placement's effect on the real global constraint is immediately
    testable. Returns (entry_reach, frontier)."""
    view = make_view(grid, {})  # piece_pos isn't used by bfs_from/adjacency
    entry_reach = set(view.bfs_from(_ENTRY_POSITIONS).keys())
    frontier = set()
    for p in entry_reach:
        for d in grid[p]['dirs']:
            nb = neighbor(p, d)
            if nb is not None and nb in remaining_set:
                frontier.add(nb)
    return entry_reach, frontier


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


# --- global stub/loop budget --------------------------------------------------
# The pool's total declared connections across all 45 cells (including the 3
# fixed ones) is fixed at 89 (1*4 [X] + 11*3 [T, 8 pool + 3 fixed] + 7*2 [I]
# + 12*2 [L] + 14*1 [D]). Each complete connection consumes 2 of these
# declared "ends", so at most floor(89/2) = 44 complete connections can ever
# exist -- at least 1 declared direction is always left unmatched (a "stub").
# A connected spanning structure over 45 nodes needs >= 44 edges as one graph
# or >= 43 as two (V - k, for k = 1 or 2 entry-rooted components -- k can't
# exceed 2, since a 3rd component would have no entry). Combined with the 44
# edge cap: one graph -> exactly 44 edges, 0 loops, exactly 1 stub; two
# graphs -> either 43 edges (0 loops, 3 stubs) or 44 edges (1 loop in one of
# the two, 1 stub). So across the WHOLE board, total loops <= 1 and total
# stubs is always exactly 1 or 3 -- never 0, 2, or >= 4.
#
# Both counts are monotonic during search: a stub or loop, once confirmed
# (both cells of a physical pair are placed, or an edge closes a cycle), can
# never become "unconfirmed" by later placements (orientations never change
# once set). So the moment either running count exceeds its cap, the branch
# is provably dead, without waiting for the final leaf-level connectivity
# check to discover the same thing much later.
MAX_STUBS = 3
MAX_LOOPS = 1


def count_stubs_and_loops(grid):
    """One-time O(|grid|) computation of the exact current edge/stub/loop
    counts for an arbitrary grid (used to initialize the incremental counters
    at the start of a search, since the starting grid may already contain
    user placements or -- in the parallel path -- one pre-applied root move)."""
    edges = 0
    stubs = 0
    for pos, cell in grid.items():
        # Only check N/E from each cell so every unordered adjacent pair is
        # examined exactly once (its S/W-side view from the other cell is
        # the same pair, not a separate one).
        for d in ('N', 'E'):
            nb = neighbor(pos, d)
            if nb is None or nb not in grid:
                continue
            pos_faces = d in cell['dirs']
            nb_faces = OPPOSITE[d] in grid[nb]['dirs']
            if pos_faces and nb_faces:
                edges += 1
            elif pos_faces != nb_faces:
                stubs += 1
    seen = set()
    components = 0
    for pos in grid:
        if pos in seen:
            continue
        components += 1
        seen |= local_component(pos, grid)
    loops = edges - len(grid) + components
    return edges, stubs, loops


def stub_and_loop_deltas(pos, dirs, grid):
    """How many NEW stubs and NEW loops would placing `pos` with `dirs` add,
    given the CURRENT grid (which must NOT yet contain pos). Doesn't mutate
    anything -- just computes the deltas for the caller to apply/reverse."""
    matched_neighbors = []
    stub_delta = 0
    for d in ('N', 'S', 'E', 'W'):
        nb = neighbor(pos, d)
        if nb is None or nb not in grid:
            continue
        pos_faces = d in dirs
        nb_faces = OPPOSITE[d] in grid[nb]['dirs']
        if pos_faces and nb_faces:
            matched_neighbors.append(nb)
        elif pos_faces != nb_faces:
            stub_delta += 1

    # loop_delta = (edges added) - (distinct pre-existing components those
    # edges touch): merging m separate trees plus a new node needs exactly m
    # edges to stay loop-free; any of the k >= m actual edges beyond that
    # each close exactly one new cycle. This holds regardless of whether the
    # merged components already contained loops of their own (already
    # reflected in the running total from earlier placements) -- see the
    # cyclomatic-number argument (loops = edges - nodes + components) in the
    # module docstring above.
    seen_components = []
    for nb in matched_neighbors:
        if any(nb in comp for comp in seen_components):
            continue
        seen_components.append(local_component(nb, grid))
    loop_delta = len(matched_neighbors) - len(seen_components)
    return stub_delta, loop_delta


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


def _derive_frontier(entry_reach, grid, remaining_set):
    """Cheap, LOCAL derivation of the frontier from an already-known entry_reach
    set -- no graph traversal needed, just look at entry_reach cells' own
    declared directions. This is what makes frontier-first search affordable:
    entry_reach itself is maintained incrementally (see recurse() below)
    rather than recomputed via a full-board BFS on every node."""
    frontier = set()
    for p in entry_reach:
        for d in grid[p]['dirs']:
            nb = neighbor(p, d)
            if nb is not None and nb in remaining_set:
                frontier.add(nb)
    return frontier


def _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget):
    """The core backtracking engine, as a standalone top-level function (rather
    than a closure) so it's picklable and usable by both the single-process
    `verify()` and the multi-process `verify_parallel()` below."""
    start = time.time()
    nodes = [0]
    exhausted = [True]  # remains True only if the *entire* search tree is explored

    # entry_reach is computed via a full BFS ONCE here, then maintained
    # incrementally as the search adds/removes cells (see recurse()) --
    # never recomputed from scratch again. This turns what used to be an
    # O(cells filled so far) graph rebuild on every single node into an
    # O(size of the newly connected chunk) update on every placement, which
    # is what makes frontier-first search (see _derive_frontier) affordable
    # rather than trading one bottleneck for a worse one.
    entry_reach = set(make_view(grid, {}).bfs_from(_ENTRY_POSITIONS).keys())

    # Initialize the global stub/loop counters from whatever's already in
    # `grid` (could be just the 3 fixed cells, a partially-filled board from
    # the REPL, or -- in the parallel path -- one pre-applied root move).
    # This is a one-time O(|grid|) scan, not repeated per node.
    _, stubs0, loops0 = count_stubs_and_loops(grid)
    if stubs0 > MAX_STUBS or loops0 > MAX_LOOPS:
        return VerifyResult('UNSAT', nodes=0, elapsed=0.0,
                             note=f"The grid as given already has {stubs0} stub(s) (max {MAX_STUBS}) "
                                  f"and {loops0} loop(s) (max {MAX_LOOPS}) -- provably unsolvable "
                                  f"from the global connection-count budget, no search needed.")
    stub_count = [stubs0]
    loop_count = [loops0]

    # Type-count budget: every remaining pool piece must end up SOMEWHERE,
    # and each one's structural type can only go where that type is
    # geometrically legal. legal_cells[t] tracks how many currently-empty
    # cells still accept type t; unplaced_by_type[t] tracks how many pool
    # pieces of type t are still waiting for a home. legal_cells[t] falling
    # below unplaced_by_type[t] is a cheap, sound proof of "impossible from
    # here" -- see type_slack()'s docstring in pipes_core.py. Both are
    # maintained incrementally (O(1)-ish per placement, via legal_types_at,
    # which is itself cached) rather than rescanned every node.
    _slack0 = _type_slack_full(grid, piece_pos)
    legal_cells = {t: _slack0[t]['legal_cells'] for t in _slack0}
    unplaced_by_type = {t: _slack0[t]['unplaced'] for t in _slack0}
    _bad_types = [t for t in _slack0 if _slack0[t]['slack'] < 0]
    if _bad_types:
        return VerifyResult(
            'UNSAT', nodes=0, elapsed=0.0,
            note=f"Type-count budget already blown for {_bad_types}: more pool piece(s) of that "
                 f"type remain than there are legal empty cells left to hold them -- provably "
                 f"unsolvable, no search needed.")

    def deadline_hit():
        return nodes[0] >= node_budget or (time.time() - start) > time_budget

    def pick_variable(candidates):
        # MRV over the FRONTIER only (see _derive_frontier): fewest domain
        # options; tie-break: adjacent to more filled cells first.
        best = None
        best_key = None
        best_dom = None
        for pos in candidates:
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

        remaining_set = set(remaining)
        frontier = _derive_frontier(entry_reach, grid, remaining_set)
        if not frontier:
            # Every entry-connected cell's directions are already fully
            # resolved (matched, or pointing at another already-decided
            # cell) yet cells remain unfilled. Orientations never change once
            # placed, so those cells can now NEVER be reached from either
            # entry -- this is a proof, not a heuristic guess.
            return None

        pos, dom = pick_variable(frontier)
        nodes[0] += 1
        if not dom:
            return None  # dead end: no legal piece fits here

        dom = sorted(dom, key=lambda c: value_order_key(c, pos, grid, entry_reach))

        rest = [p for p in remaining if p != pos]
        for dirs, piece_choice in dom:
            ctype = cell_type(dirs)

            # Compute the stub/loop deltas BEFORE inserting pos, since the
            # delta computation needs to see pos's neighbors' PRE-existing
            # component structure (see stub_and_loop_deltas' docstring).
            stub_delta, loop_delta = stub_and_loop_deltas(pos, dirs, grid)
            types_legal_here = legal_types_at(pos)

            grid[pos] = {'dirs': dirs, 'type': ctype, 'piece': piece_choice, 'fixed': False}
            if _is_placeholder(piece_choice):
                free_remaining[ctype] -= 1
            else:
                piece_pos[piece_choice] = pos
            stub_count[0] += stub_delta
            loop_count[0] += loop_delta
            for _t in types_legal_here:
                legal_cells[_t] -= 1
            unplaced_by_type[ctype] -= 1

            # Incrementally extend entry_reach: pos was chosen specifically
            # because some entry-connected cell already had an open
            # direction pointing at it, but this orientation might not
            # actually reciprocate (a legal, if connectivity-wasting, choice)
            # -- or it might also happen to bridge in some other already-
            # filled-but-not-yet-entry-connected chunk via one of its OTHER
            # declared directions. `local_component` is a flood-fill bounded
            # to the connected chunk pos ends up in, so this stays cheap
            # (proportional to that chunk's size) regardless of how large
            # the rest of the board's filled region has grown.
            comp = local_component(pos, grid)
            if comp & entry_reach:
                newly_added = comp - entry_reach
                entry_reach.update(newly_added)
            else:
                newly_added = frozenset()

            # Dead-component check, reusing `comp` (already computed above for
            # entry_reach tracking) instead of recomputing it a second time --
            # this used to call any_dead_component_nearby(), which
            # independently recomputed local_component(pos, ...) as its own
            # first step. Only pos's spatial neighbors NOT already part of
            # `comp` need a fresh component lookup (a neighbor already in
            # `comp` is, by definition, already covered by the check above).
            ok_local = not component_is_dead(comp, grid)
            if ok_local and (stub_count[0] > MAX_STUBS or loop_count[0] > MAX_LOOPS):
                # Global connection-count budget blown: the pool only has
                # enough declared connections for <= MAX_STUBS stubs and
                # <= MAX_LOOPS loop across the WHOLE finished board (see the
                # module-level comment above MAX_STUBS). Both counts are
                # monotonic, so once either is exceeded here, no amount of
                # further placement can bring it back down -- dead branch.
                ok_local = False
            if ok_local and any(legal_cells[_t] < unplaced_by_type[_t] for _t in legal_cells):
                # Type-count budget blown: some structural type now has more
                # not-yet-placed pool pieces than legal empty cells left to
                # hold them. Both quantities are monotonic in the direction
                # that matters (legal_cells only shrinks, unplaced_by_type
                # only shrinks too, but legal_cells can shrink faster) so
                # this is checked fresh each time rather than assumed sticky.
                ok_local = False
            if ok_local:
                for d in ('N', 'S', 'E', 'W'):
                    nb = neighbor(pos, d)
                    if nb is not None and nb in grid and nb not in comp:
                        if component_is_dead(local_component(nb, grid), grid):
                            ok_local = False
                            break

            if ok_local:
                # Restricting variable choice to the frontier means we no
                # longer scan every OTHER remaining cell's domain on every
                # node (that used to be a side effect of full-board MRV) --
                # so a cell far from the frontier whose domain just became
                # empty wouldn't get caught until it eventually joins the
                # frontier, much later. Domain-emptiness for some OTHER cell
                # requires BOTH no free pieces of a compatible type left AND
                # no compatible constrained piece left either -- so the only
                # moment this can newly become true is when this type's free
                # pool JUST hit zero (whether by consuming the last free
                # piece of it, or by placing a constrained piece of a type
                # whose free pool was already exhausted). That's rare and
                # precisely identifiable, so re-scan only then, not on every
                # node, to keep the strong forward-checking without paying
                # for it constantly.
                if free_remaining[ctype] == 0:
                    if any(len(domain_for(p, grid, piece_pos, free_remaining)) == 0 for p in rest):
                        ok_local = False

            if ok_local:
                res = recurse(rest)
                if res is not None:
                    return res

            # undo
            entry_reach.difference_update(newly_added)
            stub_count[0] -= stub_delta
            loop_count[0] -= loop_delta
            for _t in types_legal_here:
                legal_cells[_t] += 1
            unplaced_by_type[ctype] += 1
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
    """Same frontier-restricted MRV as the inner search's pick_variable (see
    compute_frontier), used to choose a sensible, relevant split point for
    verify_parallel's root-level parallelism. Returns (pos, dom, frontier_was_empty)."""
    remaining_set = set(remaining)
    entry_reach, frontier = compute_frontier(grid, remaining_set)
    if not frontier:
        return None, [], True
    best, best_key, best_dom = None, None, None
    for pos in frontier:
        dom = domain_for(pos, grid, piece_pos, free_remaining)
        if len(dom) == 0:
            return pos, dom, False
        n_filled_neighbors = sum(
            1 for d in ('N', 'S', 'E', 'W')
            if (nb := neighbor(pos, d)) is not None and nb in grid
        )
        key = (len(dom), -n_filled_neighbors)
        if best_key is None or key < best_key:
            best_key, best, best_dom = key, pos, dom
    return best, best_dom, False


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

    _, stubs0, loops0 = count_stubs_and_loops(grid)
    if stubs0 > MAX_STUBS or loops0 > MAX_LOOPS:
        return VerifyResult('UNSAT', nodes=0, elapsed=0.0,
                             note=f"The grid as given already has {stubs0} stub(s) (max {MAX_STUBS}) "
                                  f"and {loops0} loop(s) (max {MAX_LOOPS}) -- provably unsolvable "
                                  f"from the global connection-count budget, no search needed.")

    if workers <= 1 or not unfilled:
        return _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget)

    pos, dom = None, None
    root_pos, root_dom, frontier_empty = _pick_root_variable(grid, piece_pos, free_remaining, unfilled)
    if frontier_empty:
        return VerifyResult('UNSAT', nodes=0, elapsed=0.0,
                             note="The entry-connected network(s) are already fully sealed (every "
                                  "declared direction from every entry-reachable cell is matched or "
                                  "points at another already-decided cell), yet cells remain unfilled. "
                                  "Placed orientations never change, so this is provably unsolvable "
                                  "-- no search needed.")
    pos, dom = root_pos, root_dom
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
