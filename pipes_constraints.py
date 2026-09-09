"""
Hard-constraint checkers.

Each checker returns one of:
  'SAT'      - satisfied given current info (and, for full grids, definitively true)
  'VIOLATED' - definitely broken no matter what
  'PENDING'  - can't be determined yet (named cell not placed, or graph not complete enough)
plus a human-readable message.
"""
from collections import deque
from pipes_core import OPPOSITE, CW, ENTRIES, cell_str, neighbor, NROWS, DIRS


def _entry_positions():
    return list(ENTRIES)


def _can_still_gain_edge(pos, grid):
    """True if this filled cell has a declared direction pointing at a still-unfilled
    neighbor (i.e. it could still pick up a matched edge later)."""
    cell = grid[pos]
    for d in cell['dirs']:
        nb = neighbor(pos, d)
        if nb is not None and nb not in grid:
            return True
    return False


def check_connectivity(state, full=False):
    """All filled cells must lie in a component containing an entry.
    On a full grid this must hold for ALL 45 cells."""
    comps = state.components()
    entries = set(_entry_positions())
    bad = []
    stuck = []
    n_with_entry = 0
    for comp in comps:
        if comp & entries:
            n_with_entry += 1
        else:
            bad.extend(comp)
            if not full:
                for p in comp:
                    if not _can_still_gain_edge(p, state.grid):
                        stuck.append(p)
    msgs = []
    status = 'SAT'
    if bad and full:
        status = 'VIOLATED'
        msgs.append(f"{len(bad)} filled cell(s) are in a component with no entry: "
                     + ", ".join(cell_str(p) for p in sorted(bad)[:12])
                     + (" ..." if len(bad) > 12 else ""))
    elif bad and not full:
        if stuck:
            status = 'VIOLATED'
            msgs.append(f"{len(stuck)} cell(s) are orphaned AND can never gain another "
                        f"matched edge (all neighbors decided): "
                        + ", ".join(cell_str(p) for p in sorted(stuck)[:12]))
        else:
            status = 'PENDING'
            msgs.append(f"{len(bad)} currently-filled cell(s) not yet connected to an entry, "
                        f"but each still has an open (unfilled) neighbor so this may resolve later: "
                        + ", ".join(cell_str(p) for p in sorted(bad)[:12])
                        + (" ..." if len(bad) > 12 else ""))
    if full:
        unfilled = state.remaining_cells()
        if unfilled:
            status = 'PENDING'
            msgs.append(f"{len(unfilled)} cells still unfilled.")
        elif n_with_entry > 2:
            status = 'VIOLATED'
            msgs.append("More than 2 components contain entries (shouldn't be possible).")
        else:
            msgs.append(f"Full grid: {n_with_entry} component(s) containing an entry; "
                         f"{'single connected graph' if n_with_entry == 1 else 'two graphs'}.")
    else:
        if not bad:
            msgs.append("No currently-filled cell is orphaned (from what's placed so far).")
    return status, "; ".join(msgs)


def check_r8t(state):
    if 'r8t' not in state.named_pos:
        return 'PENDING', "r8t not placed yet."
    pos = state.named_pos['r8t']
    dirs = state.grid[pos]['dirs']
    d1, d2 = sorted(dirs)
    # figure out required entry-direction for this orientation: the direction x
    # such that CW[x] == other direction.
    required_entry_dir = None
    for a, b in ((d1, d2), (d2, d1)):
        if CW[a] == b:
            required_entry_dir = a
            other_dir = b
    if required_entry_dir is None:
        return 'VIOLATED', f"r8t orientation {sorted(dirs)} is internally inconsistent (not adjacent pair?)."

    # distance from nearest entry, excluding r8t itself as an intermediate node for others,
    # but we need r8t's own distance & its neighbors' distances.
    dist = state.bfs_from(_entry_positions())
    if pos not in dist:
        return 'PENDING', "r8t not yet connected to any entry by complete connections."
    rdist = dist[pos]
    matched_dirs = []
    for d in dirs:
        nb = neighbor(pos, d)
        if nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']:
            matched_dirs.append(d)
    # which matched neighbor(s) are "on a shortest path" into r8t (dist[nb] == rdist-1)?
    shortest_in = [d for d in matched_dirs if neighbor(pos, d) in dist and dist[neighbor(pos, d)] == rdist - 1]
    if len(shortest_in) == 0:
        return 'PENDING', "r8t connected but no shortest-path parent identified yet (graph incomplete)."
    if len(shortest_in) > 1:
        return 'VIOLATED', (f"r8t at {cell_str(pos)} is reachable via BOTH its connections at the same "
                             f"minimal distance ({sorted(shortest_in)}) -- the 'first entry direction' is "
                             f"ambiguous, which violates the rotate-CW rule.")
    entered_via = shortest_in[0]
    if entered_via == required_entry_dir:
        return 'SAT', (f"r8t at {cell_str(pos)}: orientation {sorted(dirs)}, first entered via "
                        f"{entered_via} (correct; CW({entered_via})={CW[entered_via]}={other_dir}).")
    else:
        return 'VIOLATED', (f"r8t at {cell_str(pos)}: orientation {sorted(dirs)} requires first entry "
                             f"via {required_entry_dir}, but shortest-path entry is via {entered_via}.")


def _reachable_avoiding(state, target, avoid_names):
    avoid_pos = {state.named_pos[n] for n in avoid_names if n in state.named_pos}
    dist = state.bfs_from(_entry_positions(), blocked=avoid_pos)
    return target in dist


def check_gal(state):
    if 'gal' not in state.named_pos:
        return 'PENDING', "gal not placed yet."
    pos = state.named_pos['gal']
    if 'r8t' not in state.named_pos:
        # can't yet prove avoidance is even meaningful, but if gal is already
        # reachable with nothing blocked, and r8t isn't placed, it's provisionally fine.
        dist = state.bfs_from(_entry_positions())
        if pos in dist:
            return 'PENDING', "gal currently reachable from an entry; r8t not placed yet to fully confirm avoidance."
        return 'PENDING', "gal not yet connected to an entry."
    ok = _reachable_avoiding(state, pos, ['r8t'])
    if ok:
        return 'SAT', f"gal at {cell_str(pos)} is reachable from an entry without passing through r8t."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"gal at {cell_str(pos)} is NOT currently reachable from an entry avoiding r8t."


def check_stu(state):
    if 'stu' not in state.named_pos:
        return 'PENDING', "stu not placed yet."
    pos = state.named_pos['stu']
    from pipes_core import parse_cell
    c1 = parse_cell('C1')
    dist = state.bfs_from([c1])
    if pos not in dist:
        return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
            f"stu at {cell_str(pos)} is not currently connected to C1's network."
    if dist[pos] <= 3:
        return 'SAT', f"stu at {cell_str(pos)} is distance {dist[pos]} from C1 (<=3)."
    return 'VIOLATED', f"stu at {cell_str(pos)} is distance {dist[pos]} from C1 (>3)."


def check_gar(state):
    if 'gar' not in state.named_pos:
        return 'PENDING', "gar not placed yet."
    pos = state.named_pos['gar']
    d = next(iter(state.grid[pos]['dirs']))
    if d in ('E', 'S'):
        return 'SAT', f"gar at {cell_str(pos)} points {d} (ok)."
    return 'VIOLATED', f"gar at {cell_str(pos)} points {d} (must be E/right or S/down)."


def check_pol(state):
    if 'pol' not in state.named_pos:
        return 'PENDING', "pol not placed yet."
    pos = state.named_pos['pol']
    avoid = [n for n in ('lok', 'pmp', 'sau') if n in state.named_pos]
    ok = _reachable_avoiding(state, pos, avoid)
    if ok:
        extra = "" if len(avoid) == 3 else f" (only checked against {avoid}; others not placed yet)"
        status = 'SAT' if len(avoid) == 3 else 'PENDING'
        return status, f"pol at {cell_str(pos)} reachable avoiding {avoid}{extra}."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"pol at {cell_str(pos)} NOT reachable from an entry avoiding {avoid}."


def check_bal(state):
    if 'bal' not in state.named_pos:
        return 'PENDING', "bal not placed yet."
    pos = state.named_pos['bal']
    adj = state.adjacency()
    ds = [state.grid[n]['type'] for n, d in adj.get(pos, []) if n in state.grid]
    if any(t == 'D' for t in ds):
        return 'SAT', f"bal at {cell_str(pos)} has a complete connection to a D cell."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"bal at {cell_str(pos)} has no complete connection to any D cell yet."


def check_mir(state):
    if 'mir' not in state.named_pos:
        return 'PENDING', "mir not placed yet."
    pos = state.named_pos['mir']
    # positional constraint already enforced at placement time; just confirm.
    return 'SAT', f"mir at {cell_str(pos)} (position constraint enforced at placement)."


def check_boi(state):
    if 'boi' not in state.named_pos:
        return 'PENDING', "boi not placed yet."
    pos = state.named_pos['boi']
    dirs = frozenset(state.grid[pos]['dirs'])
    forbidden_map = {
        frozenset('WES'): 'W',
        frozenset('WNS'): 'N',
        frozenset('WNE'): 'E',
        frozenset('NES'): 'S',
    }
    forbidden = forbidden_map.get(dirs)
    if forbidden is None:
        return 'VIOLATED', f"boi has non-T direction set {sorted(dirs)}."
    allowed_two = dirs - {forbidden}
    # is boi reachable from an entry via a path whose LAST edge is one of allowed_two?
    dist_all = state.bfs_from(_entry_positions())
    if pos not in dist_all:
        return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
            f"boi at {cell_str(pos)} not yet connected to an entry."
    ok = False
    for d in allowed_two:
        nb = neighbor(pos, d)
        if nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']:
            if nb in dist_all:
                ok = True
    if ok:
        return 'SAT', f"boi at {cell_str(pos)}: reachable via an allowed direction ({sorted(allowed_two)})."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"boi at {cell_str(pos)}: only reachable (if at all) via forbidden direction {forbidden}."


ALL_CHECKS = [
    ('connectivity', check_connectivity),
    ('r8t', check_r8t),
    ('gal', check_gal),
    ('stu', check_stu),
    ('gar', check_gar),
    ('pol', check_pol),
    ('bal', check_bal),
    ('mir', check_mir),
    ('boi', check_boi),
]


def run_all_checks(state, full=False):
    out = []
    for name, fn in ALL_CHECKS:
        if name == 'connectivity':
            status, msg = fn(state, full=full)
        else:
            status, msg = fn(state)
        out.append((name, status, msg))
    return out
