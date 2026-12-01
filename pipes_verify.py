import time
from functools import lru_cache
import random
from collections import defaultdict
from pipes_core import (
    allowed_dirs, orientations_for_type, cell_type, all_cells, neighbor, OPPOSITE, DIRS,
    cell_str, PIECES, POOL_PIECES, ENTRIES as _ENTRY_POSITIONS,
    name_position_ok, legal_types_at, type_slack as _type_slack_full,
)
import pipes_rules as rules
from pipes_rules import HARD_RULE_PIECES, is_placeholder as _is_placeholder
import pipes_plan

# --- static, board-shape-only precomputation ---------------------------------
# Only pieces with a hard rule of their own (see rules.HARD_RULE_PIECES) are
# tracked by identity during search. Every other pool piece is
# interchangeable with the others of its type as far as hard rules go, so a
# cell holding one is given a placeholder ('?D' etc.) instead, and real
# identities are chosen once a solution is found (see pipes_plan), to suit
# the soft preferences. Branching on *which* interchangeable piece goes
# where would multiply the search space for nothing.
#
# Which identity pieces are legal at each position, in which orientations,
# doesn't depend on search state, so it's precomputed:
# _STATIC_CANDIDATES[pos][ctype] = ((short, orientations), ...)
_STATIC_CANDIDATES = {
    pos: {
        ctype: tuple(
            (short, tuple(o for o in orientations_for_type(ctype, allowed_dirs(pos))
                          if rules.orientation_ok(short, o)))
            for short in sorted(HARD_RULE_PIECES)
            if short != 'mir' and PIECES[short].type == ctype and name_position_ok(short, pos)
        )
        for ctype in ('X', 'T', 'I', 'L', 'D')
    }
    for pos in all_cells()
}
_MIR_ORIENTATIONS = {
    pos: (orientations_for_type('D', allowed_dirs(pos)) if name_position_ok('mir', pos) else ())
    for pos in all_cells()
}

FREE_PLACEHOLDER_PREFIX = '?'  # e.g. '?D' -- can't collide with a real 3-letter short code


def domain_for(pos, grid, piece_pos, free_remaining):
    """Candidate (dirs, piece_choice) pairs for `pos`. piece_choice is either a
    real short id (for a not-yet-placed hard-rule piece whose position and
    orientation rules are satisfied here) or a '?<type>' placeholder
    (standing in for "some interchangeable piece of this type", if any
    remain). mir is only offered as a plain D here: see _mir_x_searches for
    mir activated as an X."""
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
        for short, oris in candidates_by_type[ctype]:
            if short in piece_pos:
                continue
            for ori in oris:
                out.append((ori, short))
    if 'mir' not in piece_pos:
        for ori in _MIR_ORIENTATIONS[pos]:
            out.append((ori, 'mir'))
    return out


_ENTRY_SET = frozenset(_ENTRY_POSITIONS)


def _bfs(grid, sources):
    """Cells reachable from `sources` over complete connections, using the
    search grid's own 'dirs' (so a mir searched as an X counts as one)."""
    seen = set(s for s in sources if s in grid)
    stack = list(seen)
    while stack:
        cur = stack.pop()
        for d in grid[cur]['dirs']:
            nb = neighbor(cur, d)
            if nb is not None and nb in grid and nb not in seen and OPPOSITE[d] in grid[nb]['dirs']:
                seen.add(nb)
                stack.append(nb)
    return seen


def _reachable_avoiding(grid, target, avoid):
    """True if `target` can be walked to from an entry without entering
    any position in `avoid`."""
    seen = set(e for e in _ENTRY_POSITIONS if e in grid and e not in avoid)
    stack = list(seen)
    while stack:
        cur = stack.pop()
        if cur == target:
            return True
        for d in grid[cur]['dirs']:
            nb = neighbor(cur, d)
            if (nb is not None and nb in grid and nb not in seen and nb not in avoid
                    and OPPOSITE[d] in grid[nb]['dirs']):
                seen.add(nb)
                stack.append(nb)
    return False


def _live_avoiding(grid, start, avoid):
    """True if the filled cell `start` could still end up reachable from an
    entry without entering `avoid`: its region (over complete connections,
    not entering `avoid`) already holds an entry, or still has a connection
    pointing at an empty cell, through which it could connect later."""
    seen = {start}
    stack = [start]
    while stack:
        cur = stack.pop()
        if cur in _ENTRY_SET:
            return True
        for d in grid[cur]['dirs']:
            nb = neighbor(cur, d)
            if nb is None or nb == avoid:
                continue
            if nb not in grid:
                return True
            if nb not in seen and OPPOSITE[d] in grid[nb]['dirs']:
                seen.add(nb)
                stack.append(nb)
    return False


def _side_can_be_source(grid, pos, side):
    """Could the neighbour of `pos` on `side` still end up being the cell
    `pos` is placed from?"""
    nb = neighbor(pos, side)
    if nb is None:
        return False
    if nb not in grid:
        return True
    return OPPOSITE[side] in grid[nb]['dirs'] and _live_avoiding(grid, nb, pos)


def order_hopeless(grid, piece_pos):
    """Order rules which are already certain to fail, whatever is placed
    later: rm8 or boi with no side left that it could be placed from, or gal
    (pol) with no way left to be reached except through rm8 (lok, pmp, sau)."""
    pos = piece_pos.get('rm8')
    if pos is not None:
        dirs = grid[pos]['dirs']
        if not any(_side_can_be_source(grid, pos, d) for d in dirs
                   if rules.source_side_ok('rm8', dirs, d)):
            return True
        gal = piece_pos.get('gal')
        if gal is not None and not _live_avoiding(grid, gal, pos):
            return True
    pos = piece_pos.get('boi')
    if pos is not None:
        dirs = grid[pos]['dirs']
        if not any(_side_can_be_source(grid, pos, d) for d in dirs
                   if rules.source_side_ok('boi', dirs, d)):
            return True
    pol = piece_pos.get('pol')
    if pol is not None:
        for other in ('lok', 'pmp', 'sau'):
            if other in piece_pos and not _live_avoiding(grid, pol, piece_pos[other]):
                return True
    return False


def tree_order_ok(pos, dirs, piece, grid, piece_pos, tree):
    """Order rules which can be judged as soon as `piece` is placed at `pos`
    (already in `grid`), when the entries are already joined into one graph
    `tree` (as it was before this placement) and no loop can ever form
    (mir not searched as an X). Then the finished grid is a tree, every
    cell's parent is its neighbour towards the entries, and paths never
    change. So:
      - rm8 and boi must suit being placed from the one side they join the
        tree through;
      - gal must not be reachable only through rm8, nor pol only through
        lok, pmp, or sau."""
    if piece in ('rm8', 'boi'):
        sides = [d for d in dirs
                 if (nb := neighbor(pos, d)) in tree and OPPOSITE[d] in grid[nb]['dirs']]
        if len(sides) == 1 and not rules.source_side_ok(piece, dirs, sides[0]):
            return False
    if piece == 'gal' and 'rm8' in piece_pos:
        if not _reachable_avoiding(grid, pos, {piece_pos['rm8']}):
            return False
    if piece == 'pol':
        for other in ('lok', 'pmp', 'sau'):
            if other in piece_pos and not _reachable_avoiding(grid, pos, {piece_pos[other]}):
                return False
    return True


def compute_frontier(grid, remaining_set):
    """The actual dangling ends of the network(s) rooted at the entries: cells
    not yet filled that some already-filled, entry-connected cell has already
    declared (but not yet matched) a direction toward. Since every one of the
    45 cells must end up connected to an entry, and a placed cell's
    directions never change once set, restricting search to grow from here --
    rather than filling arbitrary far-flung cells first -- means every single
    placement's effect on the real global constraint is immediately
    testable. Returns (entry_reach, frontier)."""
    entry_reach = _bfs(grid, _ENTRY_POSITIONS)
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


# --- global connection budget ---------------------------------------------------
# See the derivation above rules.connection_cap: in the finished grid,
# stubs + 2 * loops is exactly 2k - 1 (k = 1 or 2 graphs), or 2k + 2 with mir
# activated as an X. Both stubs and loops only ever grow as cells are added
# (orientations never change once set, and a mir searched as an X counts as
# one from the moment it's placed), so as soon as the running value exceeds
# the cap the branch is dead. Once the two entries are joined, k = 1 and the
# cap drops to 1 (without mir as an X): the finished grid must be a tree with
# exactly one stub.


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


def cell_profile(c, grid, ent_comp, fou_comp):
    """How the filled neighbours of the empty cell `c` constrain it, as
    (from_ent, from_fou, from_other, refuse): directions of neighbours in
    ent's graph, in fou's graph, or elsewhere which have a connection pointing
    at `c`, and of neighbours which don't. Once the entries are joined, every
    entry-graph neighbour counts as from_ent."""
    from_ent, from_fou, from_other, refuse = [], [], [], []
    for d in DIRS:
        nb = neighbor(c, d)
        if nb is None or nb not in grid:
            continue
        if OPPOSITE[d] in grid[nb]['dirs']:
            if nb in ent_comp:
                from_ent.append(d)
            elif nb in fou_comp:
                from_fou.append(d)
            else:
                from_other.append(d)
        else:
            refuse.append(d)
    return frozenset(from_ent), frozenset(from_fou), frozenset(from_other), frozenset(refuse)


def candidate_cost(o, profile):
    """A lower bound on what giving the empty cell connections `o` adds to
    stubs + 2 * loops: a stub per mismatch with a filled neighbour, and a
    loop per extra connection accepted from the same entry's graph."""
    from_ent, from_fou, from_other, refuse = profile
    cost = (len(from_ent - o) + len(from_fou - o) + len(from_other - o) + len(o & refuse))
    cost += 2 * (max(0, len(o & from_ent) - 1) + max(0, len(o & from_fou) - 1))
    return cost


@lru_cache(maxsize=None)
def min_cell_cost(pos, profile, types):
    """The least candidate_cost of any orientation of any of `types` at
    `pos`; a large number if none fits here at all."""
    best = 99
    allowed = allowed_dirs(pos)
    for t in types:
        for o in orientations_for_type(t, allowed):
            cost = candidate_cost(o, profile)
            if cost < best:
                best = cost
    return best


def future_cost_bound(grid, remaining, ent_comp, fou_comp, types):
    """A lower bound on how much filling the remaining cells must add to
    stubs + 2 * loops. Each empty cell's cost is counted only against its
    filled neighbours, so no pair is counted twice and the costs add up."""
    total = 0
    for c in remaining:
        profile = cell_profile(c, grid, ent_comp, fou_comp)
        if any(profile):
            total += min_cell_cost(c, profile, types)
    return total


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
    def __init__(self, result, assignment=None, nodes=0, elapsed=0.0, note="", plan=None):
        self.result = result  # 'SAT', 'UNSAT', 'UNKNOWN'
        self.assignment = assignment  # the solved layout; may still hold placeholders
        self.nodes = nodes
        self.elapsed = elapsed
        self.note = note
        self.plan = plan  # a pipes_plan.Plan, filled in by verify()/verify_parallel()


def leaf_layout(grid):
    """The real layout for a complete search grid: a mir searched as an X
    goes back to its own single connection."""
    layout = {}
    for pos, c in grid.items():
        if 'base' in c:
            c = dict(c, dirs=c['base'])
            del c['base']
        layout[pos] = c
    return layout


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


def _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget, mir_x=False):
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
    entry_reach = _bfs(grid, _ENTRY_POSITIONS)
    # The same, split by entry. Once the entries are joined, both hold the
    # whole joined graph.
    ent_comp = _bfs(grid, [rules.ENT])
    fou_comp = _bfs(grid, [rules.FOU])
    if rules.FOU in ent_comp:
        fou_comp = ent_comp = ent_comp | fou_comp

    # Initialize the global stub/loop counters from whatever's already in
    # `grid` (could be just the 3 fixed cells, a partially-filled board from
    # the REPL, or -- in the parallel path -- one pre-applied root move).
    # This is a one-time O(|grid|) scan, not repeated per node.
    _, stubs0, loops0 = count_stubs_and_loops(grid)
    joined = [rules.FOU in ent_comp]
    if stubs0 + 2 * loops0 > rules.connection_cap(joined[0], mir_x):
        return VerifyResult('UNSAT', nodes=0, elapsed=0.0,
                             note=f"The grid as given already has {stubs0} stub(s) and {loops0} "
                                  f"loop(s), more than the global connection budget allows -- "
                                  f"provably unsolvable, no search needed.")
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

    def types_left():
        return frozenset(t for t, n in unplaced_by_type.items() if n > 0)

    def pick_variable(candidates, remaining):
        """MRV over the frontier (see _derive_frontier), counting only the
        candidates which fit the connection budget: a candidate costing
        more than its cell's minimum by more than the budget's slack can't
        lead to a solution. Tie-break: adjacent to more filled cells.
        Returns (pos, domain), or (None, None) if the budget is already
        blown."""
        types = types_left()
        slack = (rules.connection_cap(joined[0], mir_x) - stub_count[0] - 2 * loop_count[0]
                 - future_cost_bound(grid, remaining, ent_comp, fou_comp, types))
        if slack < 0:
            return None, None
        best = None
        best_key = None
        best_dom = None
        for pos in candidates:
            profile = cell_profile(pos, grid, ent_comp, fou_comp)
            limit = min_cell_cost(pos, profile, types) + slack
            dom = [c for c in domain_for(pos, grid, piece_pos, free_remaining)
                   if candidate_cost(c[0], profile) <= limit]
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
        nonlocal ent_comp, fou_comp
        if deadline_hit():
            exhausted[0] = False
            return None
        if not remaining:
            layout = leaf_layout(grid)
            if rules.find_order(layout).ok:
                return layout, dict(piece_pos)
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

        pos, dom = pick_variable(frontier, remaining)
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
            was_joined = joined[0]
            saved_comps = (ent_comp, fou_comp)
            if comp & ent_comp or comp & fou_comp:
                if rules.ENT in comp and rules.FOU in comp:
                    joined[0] = True
                    ent_comp = fou_comp = ent_comp | fou_comp | comp
                elif comp & ent_comp:
                    ent_comp = ent_comp | comp
                    if joined[0]:
                        fou_comp = ent_comp
                else:
                    fou_comp = fou_comp | comp

            # Dead-component check, reusing `comp` (already computed above for
            # entry_reach tracking) instead of recomputing it a second time --
            # this used to call any_dead_component_nearby(), which
            # independently recomputed local_component(pos, ...) as its own
            # first step. Only pos's spatial neighbors NOT already part of
            # `comp` need a fresh component lookup (a neighbor already in
            # `comp` is, by definition, already covered by the check above).
            ok_local = not component_is_dead(comp, grid)
            if ok_local and was_joined and not mir_x and not _is_placeholder(piece_choice):
                ok_local = tree_order_ok(pos, dirs, piece_choice, grid, piece_pos, saved_comps[0])
            if ok_local and order_hopeless(grid, piece_pos):
                ok_local = False
            if ok_local:
                # Global connection budget (see the comment above
                # count_stubs_and_loops): what's already confirmed, plus the
                # least the cells bordering the filled ones must still add.
                cap = rules.connection_cap(joined[0], mir_x)
                used = stub_count[0] + 2 * loop_count[0]
                if used > cap or used + future_cost_bound(
                        grid, rest, ent_comp, fou_comp, types_left()) > cap:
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
            joined[0] = was_joined
            ent_comp, fou_comp = saved_comps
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
        return VerifyResult('SAT', assignment=result[0], nodes=nodes[0], elapsed=elapsed)
    if exhausted[0]:
        return VerifyResult('UNSAT', nodes=nodes[0], elapsed=elapsed,
                             note="Search space fully explored within budget: provably no completion exists.")
    return VerifyResult('UNKNOWN', nodes=nodes[0], elapsed=elapsed,
                         note="Node/time budget exhausted before the search space was fully explored. "
                              "Increase --nodes/--time and retry, or place more cells manually to narrow it down.")


def _initial_search_inputs(state):
    grid = {p: dict(c) for p, c in state.grid.items()}
    piece_pos = dict(state.piece_pos)
    unfilled = [p for p in all_cells() if p not in grid]
    free_remaining = {t: 0 for t in ('X', 'T', 'I', 'L', 'D')}
    for short, pdef in POOL_PIECES.items():
        if short not in piece_pos and short not in HARD_RULE_PIECES:
            free_remaining[pdef.type] += 1
    return grid, piece_pos, free_remaining, unfilled


def _as_mir_x(grid, pos, base):
    """A copy of `grid` with mir at `pos` (one connection, `base`) searched
    as an activated X."""
    grid = dict(grid)
    grid[pos] = {'dirs': frozenset(DIRS), 'base': base, 'type': 'D', 'piece': 'mir',
                 'fixed': False}
    return grid


def _mir_x_searches(grid, piece_pos, free_remaining, unfilled):
    """Search inputs for every way mir could end up activated as an X:
    with mir already placed, just that one (if activation is still
    possible); otherwise one per position and orientation it could take."""
    out = []
    if 'mir' in piece_pos:
        pos = piece_pos['mir']
        if rules.mir_activation_possible(grid):
            out.append((_as_mir_x(grid, pos, grid[pos]['dirs']), piece_pos, free_remaining, unfilled))
        return out
    for pos in unfilled:
        for base in _MIR_ORIENTATIONS[pos]:
            g = dict(grid)
            g[pos] = {'dirs': base, 'type': 'D', 'piece': 'mir', 'fixed': False}
            if not rules.mir_activation_possible(g):
                continue
            pp = dict(piece_pos, mir=pos)
            out.append((_as_mir_x(grid, pos, base), pp, free_remaining,
                        [p for p in unfilled if p != pos]))
    return out


def _run(inputs, node_budget, time_budget, workers, mir_x):
    if workers > 1:
        return _search_parallel(*inputs, node_budget, time_budget, workers, mir_x)
    return _search_from(*inputs, node_budget, time_budget, mir_x)


def _verify(state, node_budget, time_budget, workers):
    inputs = _initial_search_inputs(state)
    grid = inputs[0]
    _, active = rules.reach(state.grid)
    if active:
        # mir is already activated, so only searching it as an X makes sense.
        res = VerifyResult('UNSAT', nodes=0, elapsed=0.0)
    else:
        res = _run(inputs, node_budget, time_budget, workers, False)
    if res.result == 'UNSAT':
        # Nothing works with mir as a plain D: try it activated as an X.
        searches = _mir_x_searches(*inputs)
        nodes, elapsed = res.nodes, res.elapsed
        outcome = 'UNSAT'
        for sub in searches:
            share_time = max(0.5, (time_budget - elapsed) / max(1, len(searches)))
            share_nodes = max(1, node_budget // max(1, len(searches)))
            r = _run(sub, share_nodes, share_time, workers, True)
            nodes += r.nodes
            elapsed += r.elapsed
            if r.result == 'SAT':
                res = r
                outcome = 'SAT'
                break
            if r.result == 'UNKNOWN':
                outcome = 'UNKNOWN'
        if outcome != 'SAT':
            first = ("mir is already activated" if active else "No solution with mir as a plain D")
            note = (f"{first}; no solution with it activated as an X either."
                    if outcome == 'UNSAT' else
                    f"{first}; the budget ran out before every way of using mir as an X "
                    f"could be ruled out.")
            return VerifyResult(outcome, nodes=nodes, elapsed=elapsed, note=note)
        res.nodes, res.elapsed = nodes, elapsed
    if res.result == 'SAT':
        res.plan = pipes_plan.make_plan(state.grid, state.player, res.assignment)
        if res.plan is None:
            # Can't happen if find_order and the planner agree; be loud if they don't.
            raise RuntimeError("Solver found a layout the planner can't order.")
        res.assignment = res.plan.layout
    return res


def verify(state, node_budget=200000, time_budget=20.0, seed=0):
    """Try to complete `state`'s partial grid into a full valid solution, on a
    single process. Returns a VerifyResult, with a plan if SAT. Does not
    mutate `state`."""
    return _verify(state, node_budget, time_budget, 1)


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
    grid, piece_pos, free_remaining, remaining, node_budget, time_budget, mir_x = args
    return _search_from(grid, piece_pos, free_remaining, remaining, node_budget, time_budget, mir_x)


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
    candidates the root cell happens to have.

    Caveat: if one worker reports SAT, this returns immediately without
    waiting for the others -- but already-running worker *processes* aren't
    forcibly killed (Python's multiprocessing can only cancel futures that
    haven't started yet), so they may keep running in the background for up
    to their own per-branch time share before exiting on their own.

    Caveat on UNSAT: this only returns UNSAT if EVERY root branch reports
    UNSAT within its own share of the budget, so UNKNOWN is more likely than
    with verify() at the same total time_budget when root candidates
    outnumber workers.
    """
    return _verify(state, node_budget, time_budget, workers)


def _search_parallel(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget,
                     workers, mir_x):
    if workers <= 1 or not unfilled:
        return _search_from(grid, piece_pos, free_remaining, unfilled, node_budget, time_budget,
                            mir_x)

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
    # If there are more root branches than worker slots, they run in
    # successive rounds; divide the per-branch budget by the number of rounds
    # so the total wall-clock time stays close to what was asked for.
    n_rounds = -(-len(dom) // n_workers)  # ceil division
    per_branch_time = time_budget / n_rounds
    per_branch_nodes = max(1, node_budget // n_rounds)

    branches = [
        _apply_candidate(grid, piece_pos, free_remaining, unfilled, pos, dirs, piece_choice)
        + (per_branch_nodes, per_branch_time, mir_x)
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
