"""
Status checks on the live, possibly partial, grid.

Hard rules are enforced at placement time (see pipes_rules), so a grid built
through PuzzleState.place can't break them. These checks report what's
still pending, what's running out of room, and how the soft preferences are
going.

Each checker returns (status, message), where status is one of:
  'SAT'      - satisfied
  'VIOLATED' - definitely can't be satisfied any more
  'PENDING'  - not decided yet
  'NOTE'     - a soft preference; informational only
"""
from pipes_core import (
    cell_str, neighbor, all_cells, allowed_dirs, orientations_for_type,
    PIECES, name_position_ok,
)
import pipes_rules as rules


def frontier(state, reachable, active):
    """Empty cells which some reachable cell has a connection pointing at."""
    out = set()
    for p in reachable:
        for d in rules.effective_dirs(state.grid, p, active):
            nb = neighbor(p, d)
            if nb is not None and nb not in state.grid:
                out.add(nb)
    return out


def check_progress(state):
    reachable, active = state.reach()
    remaining = state.remaining_cells()
    if not remaining:
        unreached = [p for p in state.grid if p not in reachable]
        if unreached:
            return 'VIOLATED', ("Grid full, but not walkable from an entry: "
                                + ", ".join(cell_str(p) for p in unreached) + ".")
        return 'SAT', "Grid full, and every cell is walkable from an entry."
    if not frontier(state, reachable, active):
        return 'VIOLATED', (f"{len(remaining)} cell(s) left, but no reachable cell has a connection "
                            f"pointing at an empty one, so nothing more can be placed.")
    return 'PENDING', f"{len(state.grid)}/45 cells filled."


def check_budget(state):
    b = rules.budget(state.grid)
    msg = (f"stubs + 2 * loops = {b['stubs']} + 2 * {b['loops']} = {b['used']}; "
           f"the finished grid can have at most {b['cap']}"
           f" ({'entries joined' if b['joined'] else 'entries not joined yet'}"
           f"{', mir activated' if b['mir_active'] else ''}).")
    if b['used'] > b['cap']:
        return 'VIOLATED', msg
    return ('SAT' if not state.remaining_cells() else 'PENDING'), msg


def room_for(state, short):
    """Empty cells where `short` could still go, judging by position and
    type alone."""
    pdef = PIECES[short]
    return [p for p in all_cells() if p not in state.grid and name_position_ok(short, p)
            and orientations_for_type(pdef.type, allowed_dirs(p))]


def _piece_check(short):
    def check(state):
        if short in state.piece_pos:
            return 'SAT', f"{short} placed at {cell_str(state.piece_pos[short])}."
        room = room_for(state, short)
        missing = [p for p in rules.PREREQUISITES.get(short, ()) if p not in state.piece_pos]
        bits = []
        if missing:
            bits.append(f"waiting for {', '.join(missing)}")
        if not room:
            return 'VIOLATED', f"{short}: no empty cell left where it's allowed."
        if len(room) <= 3:
            bits.append(f"only {len(room)} cell(s) left: {', '.join(cell_str(p) for p in room)}")
        return 'PENDING', f"{short} not placed yet" + (f" ({'; '.join(bits)})" if bits else "") + "."
    return check


def check_mir(state):
    if 'mir' not in state.piece_pos:
        return _piece_check('mir')(state)
    pos = state.piece_pos['mir']
    reachable, active = state.reach()
    if pos in active:
        opp, side = rules.mir_activation_sides(state.grid, pos, reachable)
        return 'SAT', f"mir at {cell_str(pos)} is activated (accessed via {opp} and {side})."
    if rules.mir_activation_possible(state.grid):
        return 'SAT', f"mir at {cell_str(pos)} is not activated (it still could be)."
    return 'SAT', f"mir at {cell_str(pos)} is not activated (and now can't be)."


# ---- soft preferences ----------------------------------------------------------

def _placement_number(state, short):
    pos = state.piece_pos.get(short)
    if pos is None or pos not in state.order:
        return None
    return state.order.index(pos) + 1


def _early_note(short):
    def check(state):
        n = _placement_number(state, short)
        if n is None:
            return 'NOTE', f"{short} not placed yet (best placed as early as possible)."
        return 'NOTE', f"{short} was placement #{n} (earlier is better)."
    return check


def note_mir_late(state):
    n = _placement_number(state, 'mir')
    if n is None:
        return 'NOTE', "mir not placed yet (best placed as late as possible)."
    return 'NOTE', f"mir was placement #{n} (later is better)."


def note_bal(state):
    pos = state.piece_pos.get('bal')
    if pos is None:
        return 'NOTE', "bal not placed yet."
    return 'NOTE', (f"bal at {cell_str(pos)} has been entered {state.player['bal_entries']} "
                    f"time(s) so far (fewer and later is better).")


def note_frz(state):
    if 'frz' not in state.piece_pos:
        return 'NOTE', "frz not placed yet (best near sau, or else placed late)."
    if 'sau' not in state.piece_pos:
        return 'NOTE', f"frz at {cell_str(state.piece_pos['frz'])}; sau not placed yet."
    d = state.bfs_from([state.piece_pos['sau']]).get(state.piece_pos['frz'])
    return 'NOTE', (f"frz is {d if d is not None else 'not connected,'} step(s) from sau "
                    f"(shorter is better).")


ALL_CHECKS = [
    ('progress', check_progress),
    ('budget', check_budget),
    ('rm8', _piece_check('rm8')),
    ('gal', _piece_check('gal')),
    ('gar', _piece_check('gar')),
    ('pol', _piece_check('pol')),
    ('lok', _piece_check('lok')),
    ('pmp', _piece_check('pmp')),
    ('sau', _piece_check('sau')),
    ('boi', _piece_check('boi')),
    ('mir', check_mir),
    ('obs early', _early_note('obs')),
    ('lab early', _early_note('lab')),
    ('mir late', note_mir_late),
    ('bal', note_bal),
    ('frz', note_frz),
]


def run_all_checks(state, short_circuit=False):
    out = []
    for name, fn in ALL_CHECKS:
        status, msg = fn(state)
        out.append((name, status, msg))
        if short_circuit and status == 'VIOLATED':
            return out
    return out
