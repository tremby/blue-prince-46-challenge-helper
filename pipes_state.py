from collections import deque
import copy
from pipes_core import (
    COLS, NROWS, NCOLS, DIRS, DELTA, OPPOSITE, CW,
    parse_cell, cell_str, all_cells, neighbor, allowed_dirs, parse_dirs,
    cell_type, orientations_for_type,
    PIECES, PieceRole, FIXED_PIECES, POOL_PIECES, CONSTRAINED_PIECES,
    FREE_PIECES, PIECES_BY_TYPE, POOL_TOTALS, resolve_piece, name_position_ok,
)


class PuzzleState:
    def __init__(self):
        # grid[pos] = {'dirs': frozenset, 'type': str, 'piece': short_id, 'fixed': bool}
        self.grid = {}
        self.piece_pos = {}          # short piece id -> pos, for EVERY placed piece (fixed + pool)
        # history is a stack of actions: {'pos': pos, 'prev': entry_or_None, 'new': entry_or_None}
        # 'prev' is the cell entry that occupied pos before this action (None if it was empty).
        # 'new' is the cell entry that occupies pos after this action (None if this action cleared it).
        self.history = []
        # set by cmd_verify when it finds a SAT witness; a list of steps the
        # REPL's 'apply' command can commit. Invalidated on any further
        # mutation (place/clear/undo) so a stale plan can't silently be
        # applied to a grid it no longer matches.
        self.pending_plan = None
        for short, pdef in FIXED_PIECES.items():
            self.grid[pdef.pos] = {'dirs': pdef.dirs, 'type': pdef.type, 'piece': short, 'fixed': True}
            self.piece_pos[short] = pdef.pos

    # ---------------- pool accounting ----------------

    def is_piece_placed(self, short):
        return short in self.piece_pos

    def remaining_pool_pieces(self, ctype=None):
        """Short ids of pool pieces (constrained + free) not yet placed."""
        out = [s for s in POOL_PIECES if s not in self.piece_pos]
        if ctype is not None:
            out = [s for s in out if POOL_PIECES[s].type == ctype]
        return out

    def pool_report(self):
        lines = []
        for t in ['X', 'T', 'I', 'L', 'D']:
            free_ids = [s for s in FREE_PIECES if FREE_PIECES[s].type == t]
            free_remaining = [s for s in free_ids if s not in self.piece_pos]
            con_ids = [s for s in CONSTRAINED_PIECES if CONSTRAINED_PIECES[s].type == t]
            con_placed = sorted(s for s in con_ids if s in self.piece_pos)
            con_pending = sorted(s for s in con_ids if s not in self.piece_pos)
            lines.append(
                f"{t}: free remaining {len(free_remaining)}/{len(free_ids)}; "
                f"constrained placed: {con_placed or '-'}; constrained pending: {con_pending or '-'}"
            )
        return "\n".join(lines)

    # ---------------- placement ----------------

    def is_filled(self, pos):
        return pos in self.grid

    def place(self, pos, dirs, piece_token):
        """Attempt a placement of the named piece. If `pos` already holds a
        (non-fixed) piece, it's replaced -- the old occupant is returned to
        the pool first. Raises ValueError on any violation, leaving state
        unchanged on failure. Returns the displaced entry (dict) if this was
        a replacement, else None."""
        short = resolve_piece(piece_token)
        pdef = PIECES[short]

        if pdef.role == PieceRole.FIXED:
            raise ValueError(f"{short} ({pdef.long}) is a fixed piece, placed automatically; "
                              f"it can't be placed manually.")
        if short in self.piece_pos:
            raise ValueError(f"{short} ({pdef.long}) has already been placed at "
                              f"{cell_str(self.piece_pos[short])}.")
        if pos in self.grid and self.grid[pos]['fixed']:
            raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be replaced.")

        prev_copy = None
        if pos in self.grid:
            prev_copy = dict(self.grid[pos])
            del self.piece_pos[prev_copy['piece']]
            del self.grid[pos]

        try:
            allowed = allowed_dirs(pos)
            if not dirs <= allowed:
                bad = dirs - allowed
                raise ValueError(f"{cell_str(pos)}: direction(s) {sorted(bad)} would point off the "
                                  f"grid (allowed here: {sorted(allowed)}).")
            ctype = cell_type(dirs)  # raises if invalid size
            if ctype != pdef.type:
                raise ValueError(f"{short} ({pdef.long}) is a {pdef.type} cell, not {ctype}.")
            if pdef.role == PieceRole.CONSTRAINED and not name_position_ok(short, pos):
                raise ValueError(f"{short} ({pdef.long}) is not allowed at position {cell_str(pos)} "
                                  f"(positional constraint).")
        except ValueError:
            # roll back the release of the previous occupant so failure is a no-op
            if prev_copy is not None:
                self.grid[pos] = prev_copy
                self.piece_pos[prev_copy['piece']] = pos
            raise

        new_entry = {'dirs': dirs, 'type': ctype, 'piece': short, 'fixed': False}
        self.grid[pos] = new_entry
        self.piece_pos[short] = pos
        self.history.append({'pos': pos, 'prev': prev_copy, 'new': dict(new_entry)})
        self.pending_plan = None
        return prev_copy

    def clear(self, pos):
        """Remove whatever piece is placed at `pos`, returning it to the pool.
        Raises ValueError if the cell is empty or fixed. Returns the removed entry."""
        if pos not in self.grid:
            raise ValueError(f"{cell_str(pos)} is already empty.")
        if self.grid[pos]['fixed']:
            raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be cleared.")
        prev_copy = dict(self.grid[pos])
        del self.piece_pos[prev_copy['piece']]
        del self.grid[pos]
        self.history.append({'pos': pos, 'prev': prev_copy, 'new': None})
        self.pending_plan = None
        return prev_copy

    def undo(self):
        if not self.history:
            raise ValueError("Nothing to undo.")
        action = self.history.pop()
        pos = action['pos']
        if action['new'] is not None:
            del self.piece_pos[action['new']['piece']]
            del self.grid[pos]
        if action['prev'] is not None:
            self.grid[pos] = dict(action['prev'])
            self.piece_pos[action['prev']['piece']] = pos
        self.pending_plan = None
        return pos

    def remaining_cells(self):
        return [p for p in all_cells() if p not in self.grid]

    # ---------------- graph queries (on CURRENT, possibly partial, grid) ----------------

    def matched_edges(self, extra_grid=None):
        """List of (posA, posB, dirFromA) complete connections among filled cells.
        `extra_grid` (optional) can override/extend self.grid for hypothetical checks."""
        g = self.grid if extra_grid is None else extra_grid
        edges = []
        seen = set()
        for pos, cell in g.items():
            for d in cell['dirs']:
                nb = neighbor(pos, d)
                if nb is None or nb not in g:
                    continue
                if OPPOSITE[d] in g[nb]['dirs']:
                    key = frozenset((pos, nb))
                    if key not in seen:
                        seen.add(key)
                        edges.append((pos, nb, d))
        return edges

    def adjacency(self, extra_grid=None):
        g = self.grid if extra_grid is None else extra_grid
        adj = {p: [] for p in g}
        for a, b, d in self.matched_edges(extra_grid):
            adj[a].append((b, d))
            adj[b].append((a, OPPOSITE[d]))
        return adj

    def bfs_from(self, sources, extra_grid=None, blocked=frozenset()):
        """BFS over matched-connection graph starting at `sources` (iterable of pos),
        never entering any position in `blocked`. Returns dist dict pos->distance."""
        g = self.grid if extra_grid is None else extra_grid
        adj = self.adjacency(extra_grid)
        dist = {}
        q = deque()
        for s in sources:
            if s in g and s not in blocked:
                dist[s] = 0
                q.append(s)
        while q:
            cur = q.popleft()
            for nb, d in adj.get(cur, []):
                if nb in blocked or nb in dist:
                    continue
                dist[nb] = dist[cur] + 1
                q.append(nb)
        return dist

    def components(self, extra_grid=None):
        g = self.grid if extra_grid is None else extra_grid
        adj = self.adjacency(extra_grid)
        seen = set()
        comps = []
        for p in g:
            if p in seen:
                continue
            comp = set()
            q = deque([p])
            seen.add(p)
            while q:
                cur = q.popleft()
                comp.add(cur)
                for nb, d in adj.get(cur, []):
                    if nb not in seen:
                        seen.add(nb)
                        q.append(nb)
            comps.append(comp)
        return comps

    # ---------------- rendering ----------------

    def render(self):
        obs_present = any(cell.get('piece') == 'obs' for cell in self.grid.values())
        uti_present = any(cell.get('piece') == 'uti' for cell in self.grid.values())

        lines = []

        lines.append("               ┏━━━┓")
        lines.append("10             ┃r46┃")
        lines.append("               ┗━┳━┛")

        for row in range(NROWS, 0, -1):
            # Tops of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    is_ant = cell['piece'] == 'ant'
                    pretend_isolated = is_ant and not obs_present
                except KeyError:
                    cell = None
                    is_ant = False
                    pretend_isolated = False
                line += '┏' if cell is not None else '┌'
                line += '━' if cell is not None else '─'
                if is_ant and not pretend_isolated:
                    line += '┻'
                elif not pretend_isolated and cell is not None and 'N' in cell['dirs']:
                    line += '┻'
                else:
                    line += '━' if cell is not None else '─'
                line += '━' if cell is not None else '─'
                line += '┓' if cell is not None else '┐'
                if pos[0] < NCOLS - 1:
                    line += ' '
            lines.append(f"   " + line)

            # Middles of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    pretend_isolated = cell['piece'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    pretend_isolated = False
                if not pretend_isolated and cell is not None and 'W' in cell['dirs']:
                    line += '┫'
                elif not pretend_isolated and cell is not None and cell['piece'] == 'gar' and uti_present:
                    line += ' ' # Potentially-open garage
                else:
                    line += '┃' if cell is not None else '│'
                if cell is not None and cell['piece'] is not None:
                    line += self.grid[pos]['piece']
                else:
                    line += '   '
                if not pretend_isolated and cell is not None and 'E' in cell['dirs']:
                    line += '┣'
                else:
                    line += '┃' if cell is not None else '│'
                try:
                    nextcell = self.grid[(col + 1, row)]
                    next_pretend_isolated = nextcell['piece'] == 'ant' and not obs_present
                except KeyError:
                    nextcell = None
                    next_pretend_isolated = False
                if pos[0] >= NCOLS - 1:
                    pass
                elif cell is not None and nextcell is not None and not pretend_isolated and not next_pretend_isolated and 'E' in cell['dirs'] and 'W' in nextcell['dirs']:
                    line += '━'
                elif cell is not None and not pretend_isolated and 'E' in cell['dirs']:
                    line += '╸'
                elif nextcell is not None and not next_pretend_isolated and 'W' in nextcell['dirs']:
                    line += '╺'
                else:
                    line += ' '
            lines.append(f"{row:2d} " + line)

            # Bottoms of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    pretend_isolated = cell['piece'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    pretend_isolated = False
                if cell is not None and cell['piece'] == 'ent':
                    line += '┃hal┃ ' # Entrance hall atrium
                else:
                    line += '┗' if cell is not None else '└'
                    line += '━' if cell is not None else '─'
                    if not pretend_isolated and cell is not None and 'S' in cell['dirs']:
                        line += '┳' if cell is not None else '┬'
                    else:
                        line += '━' if cell is not None else '─'
                    line += '━' if cell is not None else '─'
                    line += '┛' if cell is not None else '┘'
                    if pos[0] < NCOLS - 1:
                        line += ' '
            lines.append(f"   " + line)

        lines.append("               ┗━ ━┛")
        lines.append("     " + "     ".join(COLS))
        return "\n".join(lines)

    def cell_info(self, pos):
        if pos not in self.grid:
            return f"{cell_str(pos)}: empty"
        c = self.grid[pos]
        pdef = PIECES[c['piece']]
        tag = " [FIXED]" if c['fixed'] else ""
        role_tag = f" <{pdef.role.value}>" if pdef.role != PieceRole.FIXED else ""
        return (f"{cell_str(pos)}: {c['type']} dirs={sorted(c['dirs'])} "
                f"piece={c['piece']} ({pdef.long}){role_tag}{tag}")

    def snapshot(self):
        return copy.deepcopy((self.grid, self.piece_pos, self.history))

    def restore(self, snap):
        self.grid, self.piece_pos, self.history = copy.deepcopy(snap)
