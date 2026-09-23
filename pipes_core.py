"""
Core data model for the 5x9 "pipes" connection-grid puzzle.

Coordinates: (col, row) with col 0..4 = A..E, row 1..9 bottom..top.
Directions: 'N','S','E','W' (up/down/right/left in grid terms).
"""

from collections import deque, defaultdict
from functools import lru_cache
import itertools
import copy
from color import Color

COLS = "ABCDE"
NROWS = 9
NCOLS = 5

DIRS = ('N', 'S', 'E', 'W')
DELTA = {'N': (0, 1), 'S': (0, -1), 'E': (1, 0), 'W': (-1, 0)}
OPPOSITE = {'N': 'S', 'S': 'N', 'E': 'W', 'W': 'E'}
CW = {'N': 'E', 'E': 'S', 'S': 'W', 'W': 'N'}      # clockwise rotation
CCW = {v: k for k, v in CW.items()}

DIR_ALIASES = {
    'N': 'N',
    'S': 'S',
    'E': 'E',
    'W': 'W',
}


def parse_cell(s):
    """'C1' -> (2, 1)"""
    s = s.strip().upper()
    if len(s) < 2 or s[0] not in COLS:
        raise ValueError(f"Bad cell reference: {s!r}")
    col = COLS.index(s[0])
    try:
        row = int(s[1:])
    except ValueError:
        raise ValueError(f"Bad cell reference: {s!r}")
    if not (1 <= row <= NROWS):
        raise ValueError(f"Row out of range in {s!r}")
    return (col, row)


def cell_str(pos):
    col, row = pos
    return f"{COLS[col]}{row}"


def all_cells():
    for row in range(1, NROWS + 1):
        for col in range(NCOLS):
            yield (col, row)


def neighbor(pos, d):
    col, row = pos
    dc, dr = DELTA[d]
    n = (col + dc, row + dr)
    if 0 <= n[0] < NCOLS and 1 <= n[1] <= NROWS:
        return n
    return None


@lru_cache(maxsize=None)
def allowed_dirs(pos):
    """Directions that do not point off the grid from this position. Cached:
    there are only 45 possible positions and this is called extremely often
    during backtracking search."""
    col, row = pos
    dirs = set(DIRS)
    if col == 0:
        dirs.discard('W')
    if col == NCOLS - 1:
        dirs.discard('E')
    if row == 1:
        dirs.discard('S')
    if row == NROWS:
        dirs.discard('N')
    return frozenset(dirs)


def parse_dirs(s):
    """Parse a direction spec like 'N,E' or 'up right' or 'NE' into a frozenset."""
    s = s.strip().upper()
    if not s:
        raise ValueError("Empty direction spec")
    # allow comma/space separated tokens, OR compact letters like 'NE', 'WNE'
    tokens = [t for t in s.replace(',', ' ').split() if t]
    if len(tokens) == 1 and len(tokens[0]) > 1 and all(c in 'NSEW' for c in tokens[0]):
        tokens = list(tokens[0])
    dirs = set()
    for t in tokens:
        if t not in DIR_ALIASES:
            raise ValueError(f"Unknown direction token: {t!r}")
        dirs.add(DIR_ALIASES[t])
    if not dirs:
        raise ValueError("No directions parsed")
    return frozenset(dirs)


def cell_type(dirs):
    n = len(dirs)
    if n == 4:
        return 'X'
    if n == 3:
        return 'T'
    if n == 1:
        return 'D'
    if n == 2:
        if dirs == frozenset('NS') or dirs == frozenset('EW'):
            return 'I'
        return 'L'
    raise ValueError(f"Invalid direction set (size {n}): {dirs}")


@lru_cache(maxsize=None)
def orientations_for_type(ctype, allowed):
    """All direction-subsets of `allowed` that realize cell type `ctype`.
    `allowed` must be a frozenset (hashable) -- cached, since across the whole
    board there are only ~9 distinct `allowed` shapes (corners/edges/interior)
    and this was previously being recomputed (including an itertools.combinations
    call) on every single domain query during backtracking search."""
    allowed = frozenset(allowed)
    out = []
    if ctype == 'X':
        if allowed == frozenset(DIRS):
            out.append(frozenset(DIRS))
    elif ctype == 'D':
        for d in allowed:
            out.append(frozenset([d]))
    elif ctype == 'I':
        for pair in (frozenset('NS'), frozenset('EW')):
            if pair <= allowed:
                out.append(pair)
    elif ctype == 'L':
        for a, b in itertools.combinations(allowed, 2):
            s = frozenset((a, b))
            if s not in (frozenset('NS'), frozenset('EW')):
                out.append(s)
    elif ctype == 'T':
        for combo in itertools.combinations(allowed, 3):
            out.append(frozenset(combo))
    else:
        raise ValueError(ctype)
    return tuple(out)  # tuple, not list -- safe to share the cached result


# ---------------------------------------------------------------------------
# Piece registry
# ---------------------------------------------------------------------------
#
# Every one of the 45 cells in the finished grid is a distinct, named PIECE:
#   - FIXED:       the 3 pre-placed cells (C1, C9, B8). Not drawn from the
#                   pool; position and orientation are baked in.
#   - CONSTRAINED: pool pieces with a dedicated hard-constraint rule
#                   (rm8, gal, stu, gar, pol, lok, pmp, sau, bal, frz, mir,
#                   obs, boi).
#   - FREE:        the remaining pool pieces. They carry no rule of their
#                   own -- any position/orientation is fine as long as the
#                   general grid rules hold.
#
# The list below is a placeholder roster matching the puzzle's required
# type distribution (1 X / 8 T / 7 I / 12 L / 14 D pool pieces, plus the 3
# fixed T cells) with invented short/long names for the FREE pieces (and
# invented long aliases + fixed-piece names, since the spec only gave short
# codes for the CONSTRAINED ones and none for the fixed cells). Swap in your
# real roster here -- everything downstream only depends on the PIECES dict
# having entries with the fields below, so replacing this block is enough.

from enum import Enum
from dataclasses import dataclass, field
from typing import Optional, Tuple, Literal


class PieceRole(Enum):
    FIXED = 'fixed'              # pre-placed, not drawn from the pool
    CONSTRAINED = 'constrained'  # pool piece with a dedicated hard-constraint check
    FREE = 'free'                # pool piece with no constraint of its own


@dataclass(frozen=True)
class PieceDef:
    short: str                      # unique 3-letter code, e.g. 'gar'
    long: str                       # unique longer alias for autocomplete, e.g. 'garden'
    type: str                       # structural type: 'X' | 'T' | 'I' | 'L' | 'D'
    role: PieceRole
    color: Optional[int | Literal["rainbow"]] = Color.BRIGHT_BLUE
    pos: Optional[Tuple[int, int]] = None       # FIXED only: permanent position
    dirs: Optional[frozenset] = None            # FIXED only: permanent orientation
    entry: bool = False                         # FIXED only: is this a walk-graph entry?


def _P(short, long, type_, role, **kw):
    return (short, PieceDef(short=short, long=long, type=type_, role=role, **kw))


_FIXED = [
    _P('ent', 'entrance-hall', 'T', PieceRole.FIXED, pos=(2, 1), dirs=frozenset('WNE'), entry=True),
    _P('ant', 'antechamber', 'T', PieceRole.FIXED, pos=(2, 9), dirs=frozenset('WES'), entry=False),
    _P('fou', 'foundation', 'T', PieceRole.FIXED, pos=(1, 8), dirs=frozenset('WNE'), entry=True),
]

_CONSTRAINED = [
    _P('rm8', 'room-8', 'L', PieceRole.CONSTRAINED),
    _P('pmp', 'pump-room', 'L', PieceRole.CONSTRAINED),
    _P('obs', 'observatory', 'L', PieceRole.CONSTRAINED),
    _P('gal', 'gallery', 'I', PieceRole.CONSTRAINED),
    _P('lok', 'locker-room', 'I', PieceRole.CONSTRAINED),
    _P('bal', 'ballroom', 'I', PieceRole.CONSTRAINED),
    _P('stu', 'study', 'D', PieceRole.CONSTRAINED),
    _P('gar', 'garage', 'D', PieceRole.CONSTRAINED),
    _P('sau', 'sauna', 'D', PieceRole.CONSTRAINED),
    _P('frz', 'freezer', 'D', PieceRole.CONSTRAINED),
    _P('mir', 'chamber-of-mirrors', 'D', PieceRole.CONSTRAINED),
    _P('pol', 'pool', 'T', PieceRole.CONSTRAINED),
    _P('boi', 'boiler-room', 'T', PieceRole.CONSTRAINED),
]

_FREE = [
    # X x1
    _P('rot', 'rotunda', 'X', PieceRole.FREE),
    # T x6
    _P('den', 'den', 'T', PieceRole.FREE),
    _P('drw', 'drawing-room', 'T', PieceRole.FREE),
    _P('sec', 'security', 'T', PieceRole.FREE),
    _P('din', 'dining-room', 'T', PieceRole.FREE),
    _P('aqm', 'aquarium', 'T', PieceRole.FREE, color="rainbow"),
    _P('cnf', 'conference-room', 'T', PieceRole.FREE),
    # I x4
    _P('spr', 'spare-room', 'I', PieceRole.CONSTRAINED, color=Color.BRIGHT_MAGENTA),
    _P('rum', 'rumpus-room', 'I', PieceRole.FREE),
    _P('drf', 'drafting-room', 'I', PieceRole.FREE),
    _P('wor', 'workshop', 'I', PieceRole.FREE),
    # L x9
    _P('par', 'parlour', 'L', PieceRole.CONSTRAINED, color=Color.BRIGHT_RED),
    _P('bil', 'billiard-room', 'L', PieceRole.FREE),
    _P('noo', 'nook', 'L', PieceRole.FREE),
    _P('mus', 'music-room', 'L', PieceRole.FREE),
    _P('tro', 'trophy-room', 'L', PieceRole.FREE),
    _P('pan', 'pantry', 'L', PieceRole.FREE),
    _P('off', 'office', 'L', PieceRole.FREE),
    _P('lib', 'library', 'L', PieceRole.FREE),
    _P('lab', 'laboratory', 'L', PieceRole.FREE),
    # D x9
    _P('clo', 'closet', 'D', PieceRole.CONSTRAINED, color=Color.BRIGHT_RED),
    _P('wlk', 'walk-in-closet', 'D', PieceRole.FREE),
    _P('att', 'attic', 'D', PieceRole.FREE),
    _P('sto', 'storeroom', 'D', PieceRole.FREE),
    _P('wcl', 'wine-cellar', 'D', PieceRole.FREE),
    _P('vau', 'vault', 'D', PieceRole.FREE),
    _P('uti', 'utility-closet', 'D', PieceRole.FREE),
    _P('cck', 'coat-check', 'D', PieceRole.FREE),
    _P('mrm', 'mail-room', 'D', PieceRole.FREE),
]

PIECES: dict = dict(_FIXED + _CONSTRAINED + _FREE)

# ---- sanity checks on the roster (fail loudly at import time if inconsistent) ----
_shorts = [s for s, _ in _FIXED + _CONSTRAINED + _FREE]
assert len(_shorts) == len(set(_shorts)), "duplicate short piece code in roster"

# Build alias -> owning-short-code(s), so we can detect genuine ambiguity (two
# DIFFERENT pieces mapping to the same typed token) while still allowing a
# piece's own long alias to be identical to its own short code (no ambiguity
# there -- both forms already mean the same piece).
_alias_owners = defaultdict(set)
for _s, _p in PIECES.items():
    _alias_owners[_s.lower()].add(_s)
    _alias_owners[_p.long.lower()].add(_s)

_conflicts = {k: v for k, v in _alias_owners.items() if len(v) > 1}
assert not _conflicts, f"ambiguous piece alias(es), shared by more than one piece: {_conflicts}"

# A piece name (short or long) must never collide with a direction word,
# since the REPL classifies a bare token as a cell/direction/piece purely by
# what it looks like (not by position) to support order-independent `place`
# arguments -- see pipes_repl.py's _classify_place_token.
_direction_words = set(DIR_ALIASES.keys())
_piece_direction_collisions = sorted(_alias_owners.keys() & {w.lower() for w in _direction_words})
assert not _piece_direction_collisions, \
    f"piece name(s) collide with a direction word, breaking order-independent parsing: {_piece_direction_collisions}"

FIXED_PIECES = {s: p for s, p in PIECES.items() if p.role == PieceRole.FIXED}
CONSTRAINED_PIECES = {s: p for s, p in PIECES.items() if p.role == PieceRole.CONSTRAINED}
FREE_PIECES = {s: p for s, p in PIECES.items() if p.role == PieceRole.FREE}
POOL_PIECES = {s: p for s, p in PIECES.items() if p.role != PieceRole.FIXED}

PIECES_BY_TYPE = defaultdict(list)
for _s, _p in POOL_PIECES.items():
    PIECES_BY_TYPE[_p.type].append(_s)

POOL_TOTALS = {t: len(PIECES_BY_TYPE[t]) for t in ('X', 'T', 'I', 'L', 'D')}
assert POOL_TOTALS == {'X': 1, 'T': 8, 'I': 7, 'L': 12, 'D': 14}, \
    f"roster type distribution doesn't match the puzzle spec: {POOL_TOTALS}"

FIXED_CELLS = {p.pos: p.dirs for p in FIXED_PIECES.values()}
ENTRIES = [p.pos for p in FIXED_PIECES.values() if p.entry]

# alias (short code OR long name, lowercased) -> canonical short id
_ALIASES = {k: next(iter(v)) for k, v in _alias_owners.items()}


@lru_cache(maxsize=None)
def legal_types_at(pos):
    """Which structural types (X/T/I/L/D) have at least one valid orientation
    at this position, purely from grid-edge geometry (ignoring pool
    availability). Returns a frozenset of type letters. Cached: only 45
    positions ever exist, so this is computed once per position, ever."""
    allowed = allowed_dirs(pos)
    return frozenset(t for t in ('X', 'T', 'I', 'L', 'D') if orientations_for_type(t, allowed))


def type_slack(grid, piece_pos):
    """For each structural type, how much room is left: currently-empty
    cells where that type is still geometrically legal, minus pool pieces of
    that type not yet placed. Every remaining pool piece must end up
    SOMEWHERE, and each one's type can only go where that type is
    geometrically legal -- so negative slack is a cheap, sound NECESSARY
    condition for "already impossible", checkable by counting alone, no
    search required. (This only accounts for plain geometric legality, not
    any further per-piece positional restriction -- see named_piece_slack
    for the pieces that have one.) Returns {type: {'legal_cells', 'unplaced',
    'slack'}}."""
    legal_cells = {t: 0 for t in ('X', 'T', 'I', 'L', 'D')}
    for pos in all_cells():
        if pos in grid:
            continue
        for t in legal_types_at(pos):
            legal_cells[t] += 1
    unplaced = {t: 0 for t in legal_cells}
    for short, pdef in POOL_PIECES.items():
        if short not in piece_pos:
            unplaced[pdef.type] += 1
    return {t: {'legal_cells': legal_cells[t], 'unplaced': unplaced[t],
                'slack': legal_cells[t] - unplaced[t]} for t in legal_cells}


def named_piece_slack(grid, piece_pos):
    """For each CONSTRAINED piece that has a real positional restriction and
    isn't placed yet, how many currently-empty cells satisfy both its type's
    geometric legality and its own position rule. Hitting 1 is a genuine
    "last chance" -- hitting 0 means it's already impossible to place. Only
    includes pieces where name_position_ok actually filters something (the
    others would just duplicate their type's overall count from type_slack,
    which isn't a useful "last chance" signal on its own)."""
    out = {}
    for short, pdef in CONSTRAINED_PIECES.items():
        if short in piece_pos:
            continue
        count = 0
        restrictive = False
        for pos in all_cells():
            ok = name_position_ok(short, pos)
            if not ok:
                restrictive = True
            if pos in grid:
                continue
            if ok and pdef.type in legal_types_at(pos):
                count += 1
        if restrictive:
            out[short] = count
    return out


def resolve_piece(token):
    """Resolve a short code or long alias (case-insensitive) to its canonical short id."""
    key = token.strip().lower()
    if key not in _ALIASES:
        raise ValueError(f"Unknown piece {token!r}.")
    return _ALIASES[key]


ALL_PIECE_TOKENS = sorted(_ALIASES.keys())  # every short code + long alias, for completers etc.


def name_position_ok(short, pos):
    """Positional hard-constraints for the CONSTRAINED pieces that have one."""
    col, row = pos
    if short == 'rm8':
        return row == 8
    if short == 'gar':
        return col == 0 and 4 <= row <= 8
    if short == 'mir':
        return (1 <= col <= 3) and (2 <= row <= 8)
    if short == 'boi':
        return row not in (1, NROWS)
    return True
