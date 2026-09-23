"""
A fast, LOCAL advisor -- deliberately not a search. Everything here runs in
time roughly proportional to the number of placed/unplaced cells, not
exponential in the remaining board, so it's cheap enough to run after every
placement (unlike pipes_verify.verify).

The tradeoff for that speed: this is a set of NECESSARY-condition checks
(geometry + remaining pool counts + simple position counting), not a proof.
It can correctly say "nothing available here fully matches" or "this piece
has nowhere left to go" with certainty (those are hard facts), but it can
NOT certify that a cell that looks fine right now won't turn into a problem
several moves later -- that deeper, sufficient-condition reasoning is
exactly what the exponential search in pipes_verify.py is for. Consider this
a cheap early-warning system, not a substitute for verify().
"""
from collections import defaultdict
from pipes_core import (
    allowed_dirs, orientations_for_type, neighbor, OPPOSITE, cell_str, all_cells,
    CONSTRAINED_PIECES, FREE_PIECES, name_position_ok,
)
from pipes_verify import count_stubs_and_loops, MAX_STUBS, MAX_LOOPS

STRUCTURAL_TYPES = ('X', 'T', 'I', 'L', 'D')


def frontier_requests(state):
    """{pos: set_of_directions} for every still-EMPTY cell that has at least
    one already-placed neighbor with a dangling (unmatched) connection
    pointing at it. The direction(s) recorded are what a piece placed at
    `pos` would need to declare, on ITS side, to complete that connection."""
    requests = defaultdict(set)
    for pos, cell in state.grid.items():
        for d in cell['dirs']:
            nb = neighbor(pos, d)
            if nb is not None and nb not in state.grid:
                requests[nb].add(OPPOSITE[d])
    return dict(requests)


def remaining_pool_counts(state):
    """{structural_type: how many not-yet-placed POOL pieces of that type
    remain}, counting constrained and free pieces together (fixed pieces
    are never available to place, so excluded)."""
    counts = {t: 0 for t in STRUCTURAL_TYPES}
    for short, pdef in CONSTRAINED_PIECES.items():
        if short not in state.piece_pos:
            counts[pdef.type] += 1
    for short, pdef in FREE_PIECES.items():
        if short not in state.piece_pos:
            counts[pdef.type] += 1
    return counts


def cell_feasibility(state, pos, requested, pool_counts):
    """For a still-empty `pos` with the given set of requested directions
    (from frontier_requests), which structural types (with remaining pool
    availability) could fully honor every request in some orientation, and
    which could only be placed here by leaving at least one request
    unmatched (i.e. spending part of the global stub budget)?"""
    allowed = allowed_dirs(pos)
    can_fully_match = []
    can_only_partially = []
    for t in STRUCTURAL_TYPES:
        if pool_counts.get(t, 0) <= 0:
            continue
        orientations = orientations_for_type(t, allowed)
        if not orientations:
            continue
        if any(requested <= o for o in orientations):
            can_fully_match.append(t)
        else:
            can_only_partially.append(t)
    return can_fully_match, can_only_partially


def frontier_report(state):
    """Full per-cell breakdown for every cell with at least one existing
    request pointing at it. Returns a list of dicts, position-sorted."""
    pool_counts = remaining_pool_counts(state)
    requests = frontier_requests(state)
    out = []
    for pos in sorted(requests, key=lambda p: (p[1], p[0])):
        requested = requests[pos]
        full, partial = cell_feasibility(state, pos, requested, pool_counts)
        out.append({
            'pos': pos,
            'requested': requested,
            'can_fully_match': full,
            'can_only_partially': partial,
        })
    return out


def last_chance_report(state):
    """For each not-yet-placed CONSTRAINED piece that has a positional rule
    (name_position_ok), count how many still-empty cells satisfy BOTH that
    rule and basic type/geometry feasibility. A hard 0 means the puzzle is
    already unsatisfiable from this alone; a small nonzero count is a
    'running out of room' warning."""
    out = []
    for short, pdef in CONSTRAINED_PIECES.items():
        if short in state.piece_pos:
            continue
        candidates = []
        for pos in all_cells():
            if pos in state.grid:
                continue
            if not name_position_ok(short, pos):
                continue
            if not orientations_for_type(pdef.type, allowed_dirs(pos)):
                continue
            candidates.append(pos)
        out.append((short, pdef, candidates))
    return out


def budget_status(state):
    """(stubs_so_far, loops_so_far) against the global caps, for display."""
    _, stubs, loops = count_stubs_and_loops(state.grid)
    return stubs, loops
