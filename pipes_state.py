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
        self.history = []            # stack of pos (for undo), plus a sentinel marker option
        for pos, dirs in FIXED_CELLS.items():
            self.grid[pos] = {'dirs': dirs, 'type': cell_type(dirs), 'name': None, 'fixed': True}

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

    def place(self, pos, dirs, name=None):
        """Attempt a placement. Raises ValueError on any violation. Returns nothing."""
        if pos in self.grid:
            raise ValueError(f"{cell_str(pos)} is already filled "
                              f"({'fixed' if self.grid[pos]['fixed'] else self.grid[pos]['type']}).")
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

        self.grid[pos] = {'dirs': dirs, 'type': ctype, 'name': name, 'fixed': False}
        if name is not None:
            self.named_pos[name] = pos
        else:
            self.placed_unnamed[ctype] += 1
        self.history.append(pos)

    def undo(self):
        if not self.history:
            raise ValueError("Nothing to undo.")
        pos = self.history.pop()
        entry = self.grid.pop(pos)
        if entry['name'] is not None:
            del self.named_pos[entry['name']]
        else:
            self.placed_unnamed[entry['type']] -= 1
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
        GLYPH = {
            frozenset('WNE'): '\u2534', frozenset('WES'): '\u252c', frozenset('NES'): '\u251c',
            frozenset('WNS'): '\u2524', frozenset('WNES'): '\u253c',
            frozenset('NS'): '\u2502', frozenset('EW'): '\u2500',
            frozenset('NE'): '\u2514', frozenset('NW'): '\u2518',
            frozenset('SE'): '\u250c', frozenset('SW'): '\u2510',
            frozenset('N'): '\u2575', frozenset('S'): '\u2577',
            frozenset('E'): '\u2576', frozenset('W'): '\u2574',
        }
        lines = []
        header = "    " + "  ".join(COLS)
        lines.append(header)
        for row in range(NROWS, 0, -1):
            rowcells = []
            for col in range(NCOLS):
                pos = (col, row)
                if pos in self.grid:
                    ch = GLYPH.get(self.grid[pos]['dirs'], '?')
                else:
                    ch = '.'
                rowcells.append(ch)
            lines.append(f"{row:2d}  " + "  ".join(rowcells))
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
