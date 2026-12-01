"""
Placement-order rules, shared by the interactive state, the checks, and the
verifier.

The grid grows outwards from the entries. A piece Q is placed from a
reachable cell P which has a dangling connection pointing at Q's position,
and Q must connect back to P. Some pieces have extra rules judged at
placement time (relative to P), or require other pieces to be placed first.

Everything here works on plain grid dicts ({pos: cell_entry}) so it can be
used on the live state, on hypothetical grids, and inside the search.
A cell entry has at least 'dirs' and 'piece'.
Piece ids beginning with '?' are solver placeholders ("some interchangeable
piece of this type"), which have no rules of their own.
"""
from collections import deque
import heapq

from pipes_core import (
    DIRS, OPPOSITE, CW, CCW, neighbor, allowed_dirs, cell_type, cell_str,
    PIECES, ENTRIES, FIXED_PIECES, name_position_ok,
)

ENTRY_SET = frozenset(ENTRIES)
ENT = FIXED_PIECES['ent'].pos
FOU = FIXED_PIECES['fou'].pos

# Pieces which must already be in the grid before the key piece can be placed.
PREREQUISITES = {
    'rm8': ('gal',),
    'lok': ('pol',),
    'pmp': ('pol',),
    'sau': ('pol',),
}

# Pieces whose identity matters to a hard rule. The solver keeps track of
# exactly where these are; every other pool piece is interchangeable with the
# others of its type as far as hard rules go, and is assigned afterwards
# according to the soft preferences.
HARD_RULE_PIECES = frozenset({'rm8', 'gal', 'gar', 'pol', 'lok', 'pmp', 'sau', 'mir', 'boi'})


def is_placeholder(short):
    return short.startswith('?')


def orientation_ok(short, dirs):
    """Orientation rules which don't depend on placement order."""
    if short == 'gar':
        return dirs in (frozenset('E'), frozenset('S'))
    return True


def source_side_ok(short, dirs, back):
    """Placement-time orientation rules, judged relative to the side `back`
    of the new piece which connects back to the cell it is placed from."""
    if short == 'rm8':
        # Walking in from P and turning right, the other connection is ahead.
        heading = OPPOSITE[back]
        return dirs == frozenset((back, CW[heading]))
    if short == 'boi':
        # The connection immediately counter-clockwise of the gap may not be
        # the one connecting back to P.
        gap = next(iter(frozenset(DIRS) - dirs))
        return back != CCW[gap]
    return True


def static_ok(short, pos, dirs):
    """Rules on a piece at a position and orientation, ignoring order."""
    if is_placeholder(short):
        return True
    return name_position_ok(short, pos) and orientation_ok(short, dirs)


# ---- mir ---------------------------------------------------------------------

def mir_sides(base_dir):
    """For mir with its one connection on side `base_dir`: (opposite side,
    the two other sides)."""
    return OPPOSITE[base_dir], (CW[base_dir], CCW[base_dir])


def _points_at(grid, nb, pos):
    """True if the filled cell `nb` has a connection pointing at `pos`."""
    cell = grid.get(nb)
    if cell is None:
        return False
    for d in cell['dirs']:
        if neighbor(nb, d) == pos:
            return True
    return False


def mir_activation_sides(grid, pos, reachable):
    """If mir at `pos` is activated, given the set of reachable cells, the
    sides it was accessed through (opposite, side); else None.
    Activation needs reachable cells with dangling connections pointing at
    its opposite side and at one of its two other sides."""
    base = next(iter(grid[pos]['dirs']))
    opp, others = mir_sides(base)
    nb_opp = neighbor(pos, opp)
    if nb_opp is None or nb_opp not in reachable or not _points_at(grid, nb_opp, pos):
        return None
    for side in others:
        nb = neighbor(pos, side)
        if nb is not None and nb in reachable and _points_at(grid, nb, pos):
            return opp, side
    return None


def effective_dirs(grid, pos, active_mirs=frozenset()):
    """The directions a cell can be walked or placed through: its own
    connections, or all four for an activated mir."""
    if pos in active_mirs:
        return frozenset(DIRS)
    return grid[pos]['dirs']


# ---- reachability --------------------------------------------------------------

def connected(grid, a, b, active_mirs=frozenset()):
    """True if adjacent filled cells a and b have a complete connection."""
    if b not in grid:
        return False
    for d in effective_dirs(grid, a, active_mirs):
        if neighbor(a, d) == b:
            return OPPOSITE[d] in effective_dirs(grid, b, active_mirs)
    return False


def walk_neighbors(grid, pos, active_mirs=frozenset()):
    for d in effective_dirs(grid, pos, active_mirs):
        nb = neighbor(pos, d)
        if nb is not None and nb in grid and OPPOSITE[d] in effective_dirs(grid, nb, active_mirs):
            yield nb


def reach(grid):
    """(reachable cells, activated mir positions) for a grid. mir activation
    only ever adds connections, so iterate to a fixed point."""
    mirs = [p for p, c in grid.items() if c['piece'] == 'mir']
    active = frozenset()
    while True:
        seen = set()
        q = deque()
        for e in ENTRIES:
            if e in grid:
                seen.add(e)
                q.append(e)
        while q:
            cur = q.popleft()
            for nb in walk_neighbors(grid, cur, active):
                if nb not in seen:
                    seen.add(nb)
                    q.append(nb)
        now_active = frozenset(
            p for p in mirs if p in seen and mir_activation_sides(grid, p, seen) is not None)
        if now_active == active:
            return seen, active
        active = now_active


# ---- single placements ----------------------------------------------------------

def placement_problems(grid, reachable, active_mirs, pos, dirs, short, source):
    """Why placing `short` at `pos` with `dirs`, from the cell `source`,
    would be illegal right now. An empty list means it's legal."""
    problems = []
    if pos in grid:
        problems.append(f"{cell_str(pos)} is already filled")
    if not dirs <= allowed_dirs(pos):
        problems.append(f"direction(s) {sorted(dirs - allowed_dirs(pos))} would point off the grid")
        return problems
    if not is_placeholder(short):
        pdef = PIECES[short]
        if cell_type(dirs) != pdef.type:
            problems.append(f"{short} is a {pdef.type} cell, not {cell_type(dirs)}")
            return problems
        if not name_position_ok(short, pos):
            problems.append(f"{short} is not allowed at {cell_str(pos)}")
        if not orientation_ok(short, dirs):
            problems.append(f"{short} may not be oriented {sorted(dirs)}")
        missing = [p for p in PREREQUISITES.get(short, ()) if not _placed(grid, p)]
        if missing:
            problems.append(f"{short} can only be placed once {', '.join(missing)} is in the grid")
    if source is None:
        problems.append("no source cell to place from")
        return problems
    back = _direction_between(pos, source)
    if back is None:
        problems.append(f"{cell_str(source)} is not adjacent to {cell_str(pos)}")
        return problems
    if source not in grid or source not in reachable:
        problems.append(f"{cell_str(source)} is not reachable yet, so it can't be placed from")
        return problems
    if OPPOSITE[back] not in effective_dirs(grid, source, active_mirs):
        if grid[source]['piece'] == 'mir':
            problems.append(f"mir at {cell_str(source)} isn't activated, so it can't be placed from "
                            f"(except through its own connection)")
        else:
            problems.append(f"{cell_str(source)} has no connection pointing at {cell_str(pos)}")
    if back not in dirs:
        problems.append(f"the piece must connect back to {cell_str(source)} (needs {back})")
    elif not is_placeholder(short) and not source_side_ok(short, dirs, back):
        if short == 'rm8':
            problems.append(f"rm8 placed from {cell_str(source)} must have its other connection "
                            f"to the right ({CW[OPPOSITE[back]]})")
        else:
            problems.append(f"boi may not be placed from {cell_str(source)} in this orientation "
                            f"(its {back} connection can't be the one used)")
    return problems


def legal_sources(grid, reachable, active_mirs, pos, dirs, short):
    """Every cell `short` could legally be placed from at `pos` with `dirs`."""
    out = []
    for d in DIRS:
        src = neighbor(pos, d)
        if src is not None and not placement_problems(
                grid, reachable, active_mirs, pos, dirs, short, src):
            out.append(src)
    return out


def _placed(grid, short):
    return any(c['piece'] == short for c in grid.values())


def _direction_between(a, b):
    for d in DIRS:
        if neighbor(a, d) == b:
            return d
    return None


# ---- whole-layout ordering --------------------------------------------------------

class OrderResult:
    def __init__(self, order, stuck):
        self.order = order    # list of (pos, source) in a legal placement order
        self.stuck = stuck    # cells which could never be placed (empty if fully ordered)

    @property
    def ok(self):
        return not self.stuck


def find_order(layout, already=(), choose=None):
    """Find a legal placement order for the non-fixed cells of a layout.

    `layout` is a grid dict holding every cell (fixed ones included).
    `already` is a list of positions already placed, in order (their source
    isn't re-checked here). Pieces are placed greedily; this is complete,
    because placing a cell never makes any other cell unplaceable (every
    rule only ever becomes easier to satisfy as the grid fills up). `choose`
    can pick among the currently legal (pos, source) options to steer the
    order; it receives (options, grid_so_far, reachable, active) and returns
    one option. Without it, the first option found is used."""
    grid = {p: c for p, c in layout.items() if c.get('fixed')}
    for p in already:
        grid[p] = layout[p]
    todo = [p for p in layout if p not in grid]
    order = []
    while todo:
        reachable, active = reach(grid)
        options = []
        for pos in todo:
            cell = layout[pos]
            for src in legal_sources(grid, reachable, active, pos, cell['dirs'], cell['piece']):
                options.append((pos, src))
        if not options:
            return OrderResult(order, todo)
        pick = choose(options, grid, reachable, active) if choose else options[0]
        pos, src = pick
        grid[pos] = layout[pos]
        todo.remove(pos)
        order.append(pick)
    return OrderResult(order, [])


def layout_problems(layout):
    """Hard-rule problems with a complete layout (every cell filled):
    static rules, and whether a legal placement order exists at all."""
    problems = []
    for pos, cell in layout.items():
        if cell.get('fixed'):
            continue
        if not static_ok(cell['piece'], pos, cell['dirs']):
            problems.append(f"{cell['piece']} at {cell_str(pos)} breaks its position/orientation rule")
    if problems:
        return problems
    res = find_order(layout)
    if not res.ok:
        problems.append("no legal placement order reaches "
                        + ", ".join(cell_str(p) for p in sorted(res.stuck, key=lambda p: (p[1], p[0]))))
    return problems


# ---- walking and steps -------------------------------------------------------------

# Fast-travel links: (from, to, cost, needs elevator up, elevator afterwards).
# None for "needs" means no requirement; None afterwards means unchanged.
# 'gar' stands for gar's position, and those links only exist once both gar
# and uti are placed.
FAST_TRAVEL = [
    ('fou', 'ent', 4, True, 'down'),
    ('ent', 'fou', 3, None, 'up'),
    ('gar', 'ent', 3, None, None),
    ('ent', 'gar', 3, None, None),
    ('gar', 'fou', 4, None, 'up'),
    ('fou', 'gar', 5, True, 'down'),
]

# Entering bal has a large cost which isn't measured in steps. Routes count
# it as this many steps when choosing a path, so they avoid it unless a
# detour would be very long; the real number of entries is reported
# separately.
BAL_ENTRY_WEIGHT = 30


def _fast_links(grid, reachable):
    where = {c['piece']: p for p, c in grid.items()}
    has_gar_links = 'gar' in where and 'uti' in where
    links = []
    for a, b, cost, needs_up, after in FAST_TRAVEL:
        if 'gar' in (a, b) and not has_gar_links:
            continue
        pa, pb = where.get(a), where.get(b)
        if pa is None or pb is None or pa not in reachable or pb not in reachable:
            continue
        links.append((pa, pb, cost, needs_up, after))
    return links


def routes_from(grid, start, elevator, reachable=None, active=None):
    """Cheapest walks from `start` with the elevator in state `elevator`
    ('up' or 'down') to every reachable cell.

    Returns {(pos, elevator): (weight, steps, bal_entries, path)} where
    `path` is a list of (pos, how) hops, how being 'walk' or 'fast'.
    Weight is steps plus BAL_ENTRY_WEIGHT per entry into bal; routes are
    chosen by weight. Use best_route() to pick a destination."""
    if reachable is None or active is None:
        reachable, active = reach(grid)
    links = _fast_links(grid, reachable)
    bal = next((p for p, c in grid.items() if c['piece'] == 'bal'), None)
    start_key = (start, elevator)
    best = {start_key: (0, 0, 0, [(start, 'start')])}
    heap = [(0, 0, 0, start, elevator)]
    while heap:
        w, steps, bals, pos, elev = heapq.heappop(heap)
        if best[(pos, elev)][0] < w:
            continue
        hops = []
        for nb in walk_neighbors(grid, pos, active):
            if nb in reachable:
                hops.append((nb, 1, elev, 'walk'))
        for a, b, cost, needs_up, after in links:
            if a == pos and (not needs_up or elev == 'up'):
                hops.append((b, cost, after or elev, 'fast'))
        for nb, cost, elev2, how in hops:
            entering_bal = nb == bal
            w2 = w + cost + (BAL_ENTRY_WEIGHT if entering_bal else 0)
            key = (nb, elev2)
            if key not in best or w2 < best[key][0]:
                path = best[(pos, elev)][3] + [(nb, how)]
                best[key] = (w2, steps + cost, bals + entering_bal, path)
                heapq.heappush(heap, (w2, steps + cost, bals + entering_bal, nb, elev2))
    return best


def best_route(routes, dest):
    """The cheapest route in `routes` to `dest`, over either elevator state:
    (weight, steps, bal_entries, path, elevator_after), or None."""
    options = [(v, elev) for (p, elev), v in routes.items() if p == dest]
    if not options:
        return None
    (w, steps, bals, path), elev = min(options, key=lambda o: o[0][0])
    return w, steps, bals, path, elev


# ---- global connection budget ------------------------------------------------------
#
# Counting connection ends: the 45 cells have 89 in total (1 X, 11 T with
# the fixed ones, 7 I, 12 L, 14 D). An activated mir acts as an X, adding 3.
# With E complete connections, S dangling ends (stubs), N = 45 cells, and k
# graphs (1 or 2, one per entry at most): S = ends - 2E, and loops
# L = E - N + k. So S + 2L = ends - 2N + 2k, which is 2k - 1 without mir
# activated, or 2k + 2 with it. On a partial grid, stubs and loops already
# confirmed can't go away again, except when mir activates (which turns
# stubs pointing into it into complete connections).

TOTAL_ENDS = 89


def connection_cap(joined, mir_x):
    """The final value of stubs + 2 * loops: `joined` if the entries end up
    in one graph, `mir_x` if mir ends up activated."""
    k = 1 if joined else 2
    return 2 * k - 1 + (3 if mir_x else 0)


def count_stubs_and_loops(grid, active_mirs=frozenset()):
    """(complete connections, stubs, loops) among the filled cells of a grid."""
    edges = 0
    stubs = 0
    for pos in grid:
        for d in ('N', 'E'):
            nb = neighbor(pos, d)
            if nb is None or nb not in grid:
                continue
            a = d in effective_dirs(grid, pos, active_mirs)
            b = OPPOSITE[d] in effective_dirs(grid, nb, active_mirs)
            if a and b:
                edges += 1
            elif a != b:
                stubs += 1
    seen = set()
    components = 0
    for pos in grid:
        if pos in seen:
            continue
        components += 1
        stack = [pos]
        seen.add(pos)
        while stack:
            cur = stack.pop()
            for nb in walk_neighbors(grid, cur, active_mirs):
                if nb not in seen:
                    seen.add(nb)
                    stack.append(nb)
    loops = edges - len(grid) + components
    return edges, stubs, loops


def mir_activation_possible(grid):
    """Could mir still end up activated? (True if it isn't placed yet.)"""
    pos = next((p for p, c in grid.items() if c['piece'] == 'mir'), None)
    if pos is None:
        return True
    base = next(iter(grid[pos]['dirs']))
    opp, others = mir_sides(base)

    def could_point(side):
        nb = neighbor(pos, side)
        return nb is not None and (nb not in grid or _points_at(grid, nb, pos))
    return could_point(opp) and any(could_point(s) for s in others)


def budget(grid):
    """Connection budget for a (possibly partial) grid: a dict with the
    current stubs and loops, and the most stubs + 2 * loops the finished
    grid can have given what's known so far."""
    reachable, active = reach(grid)
    _, stubs, loops = count_stubs_and_loops(grid, active)
    joined = ENT in reachable and FOU in reachable and _same_graph(grid, active)
    mir_x = bool(active) or mir_activation_possible(grid)
    return {'stubs': stubs, 'loops': loops, 'used': stubs + 2 * loops,
            'cap': connection_cap(joined, mir_x), 'joined': joined, 'mir_active': bool(active)}


def _same_graph(grid, active):
    seen = {ENT}
    stack = [ENT]
    while stack:
        cur = stack.pop()
        if cur == FOU:
            return True
        for nb in walk_neighbors(grid, cur, active):
            if nb not in seen:
                seen.add(nb)
                stack.append(nb)
    return False
