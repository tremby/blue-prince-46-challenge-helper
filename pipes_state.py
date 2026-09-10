from collections import deque
import copy
from pipes_core import (
    COLS, NROWS, NCOLS, DIRS, DELTA, OPPOSITE, CW,
    parse_cell, cell_str, all_cells, neighbor, allowed_dirs, parse_dirs,
    cell_type, orientations_for_type, POOL_TOTALS, NAMED_CELLS, NAMES_BY_TYPE,
    FIXED_CELLS, ENTRIES, name_position_ok,
)


class PuzzleState:
    def __init__(self):
        # grid[pos] = {'dirs': frozenset, 'type': str, 'name': str or None, 'fixed': bool}
        self.grid = {}
        self.named_pos = {}          # name -> pos
        self.placed_unnamed = {t: 0 for t in POOL_TOTALS}
        # history is a stack of actions: {'pos': pos, 'prev': entry_or_None, 'new': entry_or_None}
        # 'prev' is the cell entry that occupied pos before this action (None if it was empty).
        # 'new' is the cell entry that occupies pos after this action (None if this action cleared it).
        self.history = []
        for pos, data in FIXED_CELLS.items():
            self.grid[pos] = {'dirs': data['dirs'], 'type': cell_type(data['dirs']), 'name': data['name'], 'fixed': True}

    # ---------------- pool accounting ----------------

    def unnamed_remaining(self, ctype):
        total = POOL_TOTALS[ctype]
        n_named = len(NAMES_BY_TYPE[ctype])
        return total - n_named - self.placed_unnamed[ctype]

    def named_available(self, name):
        return name in NAMED_CELLS and name not in self.named_pos

    def pool_report(self):
        lines = []
        for t in ['X', 'T', 'I', 'L', 'D']:
            names = NAMES_BY_TYPE[t]
            placed_names = [n for n in names if n in self.named_pos]
            pending_names = [n for n in names if n not in self.named_pos]
            lines.append(
                f"{t}: unnamed remaining {self.unnamed_remaining(t)} "
                f"(of {POOL_TOTALS[t] - len(names)}); "
                f"named placed: {placed_names or '-'}; named pending: {pending_names or '-'}"
            )
        return "\n".join(lines)

    # ---------------- placement ----------------

    def is_filled(self, pos):
        return pos in self.grid

    def _consume_pool(self, pos, entry):
        if entry['name'] is not None:
            self.named_pos[entry['name']] = pos
        else:
            self.placed_unnamed[entry['type']] += 1

    def _release_pool(self, entry):
        if entry['name'] is not None:
            del self.named_pos[entry['name']]
        else:
            self.placed_unnamed[entry['type']] -= 1

    def place(self, pos, dirs, name=None):
        """Attempt a placement. If `pos` already holds a (non-fixed) cell, it is
        replaced -- the old occupant is returned to the pool first. Raises
        ValueError on any violation, leaving state unchanged on failure.
        Returns the displaced entry (dict) if this was a replacement, else None."""
        if pos in self.grid and self.grid[pos]['fixed']:
            raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be replaced.")

        prev_copy = None
        if pos in self.grid:
            prev_copy = dict(self.grid[pos])
            self._release_pool(prev_copy)
            del self.grid[pos]

        try:
            allowed = allowed_dirs(pos)
            if not dirs <= allowed:
                bad = dirs - allowed
                raise ValueError(f"{cell_str(pos)}: direction(s) {sorted(bad)} would point off the "
                                  f"grid (allowed here: {sorted(allowed)}).")
            ctype = cell_type(dirs)  # raises if invalid size
            if name is not None:
                if name not in NAMED_CELLS:
                    raise ValueError(f"Unknown named cell {name!r}.")
                if NAMED_CELLS[name] != ctype:
                    raise ValueError(f"{name!r} must be a {NAMED_CELLS[name]} cell, not {ctype}.")
                if name in self.named_pos:
                    raise ValueError(f"{name!r} has already been placed at {cell_str(self.named_pos[name])}.")
                if not name_position_ok(name, pos):
                    raise ValueError(f"{name!r} is not allowed at position {cell_str(pos)} "
                                      f"(positional constraint).")
            else:
                if self.unnamed_remaining(ctype) <= 0:
                    raise ValueError(f"No unnamed {ctype} cells remaining in the pool.")
        except ValueError:
            # roll back the release of the previous occupant so failure is a no-op
            if prev_copy is not None:
                self.grid[pos] = prev_copy
                self._consume_pool(pos, prev_copy)
            raise

        new_entry = {'dirs': dirs, 'type': ctype, 'name': name, 'fixed': False}
        self.grid[pos] = new_entry
        self._consume_pool(pos, new_entry)
        self.history.append({'pos': pos, 'prev': prev_copy, 'new': dict(new_entry)})
        return prev_copy

    def clear(self, pos):
        """Remove whatever is placed at `pos`, returning it to the pool. Raises
        ValueError if the cell is empty or fixed. Returns the removed entry."""
        if pos not in self.grid:
            raise ValueError(f"{cell_str(pos)} is already empty.")
        if self.grid[pos]['fixed']:
            raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be cleared.")
        prev_copy = dict(self.grid[pos])
        self._release_pool(prev_copy)
        del self.grid[pos]
        self.history.append({'pos': pos, 'prev': prev_copy, 'new': None})
        return prev_copy

    def undo(self):
        if not self.history:
            raise ValueError("Nothing to undo.")
        action = self.history.pop()
        pos = action['pos']
        if action['new'] is not None:
            self._release_pool(action['new'])
            del self.grid[pos]
        if action['prev'] is not None:
            self.grid[pos] = dict(action['prev'])
            self._consume_pool(pos, action['prev'])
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
        obs_present = any(cell.get('name') == 'obs' for cell in self.grid.values())
        uti_present = any(cell.get('name') == 'uti' for cell in self.grid.values())

        lines = []

        lines.append("      " + "     ".join(COLS))
        lines.append("                ┏━━━┓")
        lines.append("10              ┃r46┃")
        lines.append("                ┗━┳━┛")

        for row in range(NROWS, 0, -1):
            # Tops of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    is_ant = cell['name'] == 'ant'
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
                line += ' '
            lines.append(f"    " + line)

            # Middles of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    pretend_isolated = cell['name'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    pretend_isolated = False
                if not pretend_isolated and cell is not None and 'W' in cell['dirs']:
                    line += '┫'
                elif not pretend_isolated and cell is not None and cell['name'] == 'gar' and uti_present:
                    line += ' ' # Potentially-open garage
                else:
                    line += '┃' if cell is not None else '│'
                if cell is not None and cell['name'] is not None:
                    line += self.grid[pos]['name']
                else:
                    line += '   '
                if not pretend_isolated and cell is not None and 'E' in cell['dirs']:
                    line += '┣'
                else:
                    line += '┃' if cell is not None else '│'
                try:
                    nextcell = self.grid[(col + 1, row)]
                    next_pretend_isolated = nextcell['name'] == 'ant' and not obs_present
                except KeyError:
                    nextcell = None
                    next_pretend_isolated = False
                if cell is not None and nextcell is not None and not pretend_isolated and not next_pretend_isolated and 'E' in cell['dirs'] and 'W' in nextcell['dirs']:
                    line += '━'
                elif cell is not None and not pretend_isolated and 'E' in cell['dirs']:
                    line += '╸'
                elif nextcell is not None and not next_pretend_isolated and 'W' in nextcell['dirs']:
                    line += '╺'
                else:
                    line += ' '
            lines.append(f"{row:2d}  " + line)

            # Bottoms of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    pretend_isolated = cell['name'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    pretend_isolated = False
                if cell is not None and cell['name'] == 'ent':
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
                    line += ' '
            lines.append(f"    " + line)

        lines.append("                ┗━ ━┛")
        lines.append("      " + "     ".join(COLS))
        return "\n".join(lines)

    def cell_info(self, pos):
        if pos not in self.grid:
            return f"{cell_str(pos)}: empty"
        c = self.grid[pos]
        tag = " [FIXED]" if c['fixed'] else ""
        nm = f" name={c['name']}" if c['name'] else ""
        return f"{cell_str(pos)}: {c['type']} dirs={sorted(c['dirs'])}{nm}{tag}"

    def snapshot(self):
        return copy.deepcopy((self.grid, self.named_pos, self.placed_unnamed, self.history))

    def restore(self, snap):
        self.grid, self.named_pos, self.placed_unnamed, self.history = copy.deepcopy(snap)
