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


def check_rm8(state):
    if 'rm8' not in state.piece_pos:
        return 'PENDING', "rm8 not placed yet."
    pos = state.piece_pos['rm8']
    dirs = state.grid[pos]['dirs']
    if len(dirs) != 2 or dirs in (frozenset('NS'), frozenset('EW')):
        return 'VIOLATED', f"rm8 orientation {sorted(dirs)} is not a valid adjacent (L) pair."

    # For each of rm8's two connections independently: does it lead, via a complete
    # connection and then some path NOT passing back through rm8, to *some* entry?
    # (Not necessarily the shortest path -- any path counts.)
    dist_excluding_rm8 = state.bfs_from(_entry_positions(), blocked={pos})
    reachable_via = {}
    for d in dirs:
        nb = neighbor(pos, d)
        matched = (nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs'])
        reachable_via[d] = bool(matched and nb in dist_excluding_rm8)

    sides = [d for d, ok in reachable_via.items() if ok]

    if len(sides) == 0:
        if state.remaining_cells():
            return 'PENDING', "Neither of rm8's connections leads to an entry yet (graph incomplete)."
        return 'VIOLATED', f"rm8 at {cell_str(pos)} has no path to any entry through either connection."

    if len(sides) == 2:
        return 'SAT', (f"rm8 at {cell_str(pos)}: BOTH connections ({sorted(dirs)}) independently lead "
                        f"to an entry, so there is more than one way to reach it -- the rotate-CW rule "
                        f"is not binding in this case.")

    entry_dir = sides[0]                  # the LOCAL DOOR (compass side) used on the one available path
    other_dir = next(iter(dirs - {entry_dir}))
    travel_dir = OPPOSITE[entry_dir]      # the direction of travel/heading when walking in through that door
    required_other = CW[travel_dir]       # rotate the heading 90 deg clockwise
    if other_dir == required_other:
        return 'SAT', (f"rm8 at {cell_str(pos)}: only path in is via door {entry_dir} (heading {travel_dir}); "
                        f"CW({travel_dir})={required_other} matches its other connection.")
    else:
        return 'VIOLATED', (f"rm8 at {cell_str(pos)}: only path in is via door {entry_dir} (heading "
                             f"{travel_dir}); CW({travel_dir})={required_other}, but its other connection "
                             f"is {other_dir}.")


def _reachable_avoiding(state, target, avoid_names):
    avoid_pos = {state.piece_pos[n] for n in avoid_names if n in state.piece_pos}
    dist = state.bfs_from(_entry_positions(), blocked=avoid_pos)
    return target in dist


def check_gal(state):
    if 'gal' not in state.piece_pos:
        return 'PENDING', "gal not placed yet."
    pos = state.piece_pos['gal']
    if 'rm8' not in state.piece_pos:
        # can't yet prove avoidance is even meaningful, but if gal is already
        # reachable with nothing blocked, and rm8 isn't placed, it's provisionally fine.
        dist = state.bfs_from(_entry_positions())
        if pos in dist:
            return 'PENDING', "gal currently reachable from an entry; rm8 not placed yet to fully confirm avoidance."
        return 'PENDING', "gal not yet connected to an entry."
    ok = _reachable_avoiding(state, pos, ['rm8'])
    if ok:
        return 'SAT', f"gal at {cell_str(pos)} is reachable from an entry without passing through rm8."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"gal at {cell_str(pos)} is NOT currently reachable from an entry avoiding rm8."


def check_stu(state):
    if 'stu' not in state.piece_pos:
        return 'PENDING', "stu not placed yet."
    pos = state.piece_pos['stu']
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
    if 'gar' not in state.piece_pos:
        return 'PENDING', "gar not placed yet."
    pos = state.piece_pos['gar']
    d = next(iter(state.grid[pos]['dirs']))
    if d in ('E', 'S'):
        return 'SAT', f"gar at {cell_str(pos)} points {d} (ok)."
    return 'VIOLATED', f"gar at {cell_str(pos)} points {d} (must be E/right or S/down)."


def check_pol(state):
    if 'pol' not in state.piece_pos:
        return 'PENDING', "pol not placed yet."
    pos = state.piece_pos['pol']
    avoid = [n for n in ('lok', 'pmp', 'sau') if n in state.piece_pos]
    ok = _reachable_avoiding(state, pos, avoid)
    if ok:
        extra = "" if len(avoid) == 3 else f" (only checked against {avoid}; others not placed yet)"
        status = 'SAT' if len(avoid) == 3 else 'PENDING'
        return status, f"pol at {cell_str(pos)} reachable avoiding {avoid}{extra}."
    return 'PENDING' if state.remaining_cells() else 'VIOLATED', \
        f"pol at {cell_str(pos)} NOT reachable from an entry avoiding {avoid}."


def check_bal(state):
    if 'bal' not in state.piece_pos:
        return 'PENDING', "bal not placed yet."
    pos = state.piece_pos['bal']
    dirs = state.grid[pos]['dirs']

    # Branch 1 (original rule): a complete connection directly to a D cell.
    for d in dirs:
        nb = neighbor(pos, d)
        if nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']:
            if state.grid[nb]['type'] == 'D':
                return 'SAT', f"bal at {cell_str(pos)} has a complete connection to a D cell at {cell_str(nb)}."

    # Branch 2: BOTH of bal's connections independently reach some entry, via a
    # path that doesn't double back through bal itself. (They're allowed to
    # reach the same entry, or different ones, or share cells further out --
    # the only thing disqualified is a "path" that has to pass back through
    # bal to get anywhere, since blocking bal's own position cuts that off.)
    dist_excl_bal = state.bfs_from(_entry_positions(), blocked={pos})
    ok_dirs = []
    for d in dirs:
        nb = neighbor(pos, d)
        matched = nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']
        if matched and nb in dist_excl_bal:
            ok_dirs.append(d)

    if len(ok_dirs) == len(dirs):
        return 'SAT', (f"bal at {cell_str(pos)}: both connections {sorted(dirs)} independently reach "
                        f"an entry without passing back through bal.")

    if state.remaining_cells():
        return 'PENDING', (f"bal at {cell_str(pos)} has no complete connection to a D cell yet, and "
                            f"only {len(ok_dirs)}/{len(dirs)} of its connections independently reach "
                            f"an entry so far.")
    return 'VIOLATED', (f"bal at {cell_str(pos)} has no complete connection to a D cell, and only "
                         f"{len(ok_dirs)}/{len(dirs)} of its connections independently reach an entry "
                         f"(both branches of the requirement fail).")


def check_mir(state):
    if 'mir' not in state.piece_pos:
        return 'PENDING', "mir not placed yet."
    pos = state.piece_pos['mir']
    # positional constraint already enforced at placement time; just confirm.
    return 'SAT', f"mir at {cell_str(pos)} (position constraint enforced at placement)."


def check_boi(state):
    if 'boi' not in state.piece_pos:
        return 'PENDING', "boi not placed yet."
    pos = state.piece_pos['boi']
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
    ('rm8', check_rm8),
    ('gal', check_gal),
    ('stu', check_stu),
    ('gar', check_gar),
    ('pol', check_pol),
    ('bal', check_bal),
    ('mir', check_mir),
    ('boi', check_boi),
]


def run_all_checks(state, full=False, short_circuit=False):
    out = []
    for name, fn in ALL_CHECKS:
        if name == 'connectivity':
            status, msg = fn(state, full=full)
        else:
            status, msg = fn(state)
        out.append((name, status, msg))
        if short_circuit and status != 'SAT':
            return out
    return out
