"""
Core data model for the 5x9 "pipes" connection-grid puzzle.

Coordinates: (col, row) with col 0..4 = A..E, row 1..9 bottom..top.
Directions: 'N','S','E','W' (up/down/right/left in grid terms).
"""

from collections import deque, defaultdict
import itertools
import copy

COLS = "ABCDE"
NROWS = 9
NCOLS = 5

DIRS = ('N', 'S', 'E', 'W')
DELTA = {'N': (0, 1), 'S': (0, -1), 'E': (1, 0), 'W': (-1, 0)}
OPPOSITE = {'N': 'S', 'S': 'N', 'E': 'W', 'W': 'E'}
CW = {'N': 'E', 'E': 'S', 'S': 'W', 'W': 'N'}      # clockwise rotation
CCW = {v: k for k, v in CW.items()}

DIR_ALIASES = {
    'N': 'N', 'UP': 'N', 'U': 'N',
    'S': 'S', 'DOWN': 'S', 'D': 'S',
    'E': 'E', 'RIGHT': 'E', 'R': 'E',
    'W': 'W', 'LEFT': 'W', 'L': 'W',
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


def allowed_dirs(pos):
    """Directions that do not point off the grid from this position."""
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
    return dirs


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


def orientations_for_type(ctype, allowed):
    """All direction-subsets of `allowed` that realize cell type `ctype`."""
    allowed = set(allowed)
    out = []
    if ctype == 'X':
        if allowed == set(DIRS):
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
    return out


# ---------------------------------------------------------------------------
# Pool definition
# ---------------------------------------------------------------------------

POOL_TOTALS = {'X': 1, 'T': 8, 'I': 7, 'L': 12, 'D': 14}

NAMED_CELLS = {
    # name -> type

    # With special constraints
    'rm8': 'L', 'pmp': 'L', 'obs': 'L',
    'gal': 'I', 'lok': 'I', 'bal': 'I',
    'stu': 'D', 'gar': 'D', 'sau': 'D', 'frz': 'D', 'mir': 'D',
    'pol': 'T', 'boi': 'T',

    # Without special constraints
    'rot': 'X',
    'den': 'T', 'drw': 'T', 'sec': 'T', 'din': 'T', 'aqu': 'T', 'con': 'T',
    'spa': 'I', 'rum': 'I', 'drf': 'I', 'wor': 'I',
    'par': 'L', 'bil': 'L', 'noo': 'L', 'mus': 'L', 'tro': 'L', 'pan': 'L', 'off': 'L', 'lib': 'L', 'lab': 'L',
    'clo': 'D', 'wal': 'D', 'att': 'D', 'sto': 'D', 'win': 'D', 'vau': 'D', 'uti': 'D', 'coa': 'D', 'mai': 'D',
}

NAMES_BY_TYPE = defaultdict(list)
for _name, _t in NAMED_CELLS.items():
    NAMES_BY_TYPE[_t].append(_name)

FIXED_CELLS = {
    (2, 1): { 'dirs': frozenset('WNE'), 'name': 'ent' },  # C1: left, up, right
    (2, 9): { 'dirs': frozenset('WES'), 'name': 'ant' },  # C9: left, right, down
    (1, 8): { 'dirs': frozenset('WNE'), 'name': 'fou' },  # B8: left, up, right
}
ENTRIES = [(2, 1), (1, 8)]  # C1, B8


def name_position_ok(name, pos):
    """Positional hard-constraints for special named cells."""
    col, row = pos
    if name == 'rm8':
        return row == 8
    if name == 'gar':
        return col == 0 and 4 <= row <= 8
    if name == 'mir':
        return (1 <= col <= 3) and (2 <= row <= 8)
    if name == 'boi':
        return row not in (1, NROWS)
    return True
