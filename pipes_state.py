import copy
import contextlib
from pipes_core import (
    COLS, NROWS, NCOLS, DIRS, OPPOSITE, CW,
    parse_cell, cell_str, all_cells, neighbor, allowed_dirs, parse_dirs,
    cell_type, orientations_for_type,
    PIECES, PieceRole, FIXED_PIECES, POOL_PIECES, CONSTRAINED_PIECES,
    FREE_PIECES, PIECES_BY_TYPE, POOL_TOTALS, resolve_piece, name_position_ok,
)
from color import Color, ansi
from style import get_style_by_role, colorname
import pipes_rules as rules

STARTING_STEPS = 60


class PuzzleState:
    """The live puzzle: placements in the order they were made, and the
    player's position, step count, and elevator state.

    grid[pos] = {'dirs': frozenset, 'type': str, 'piece': short_id,
                 'fixed': bool, 'from': source pos (None for fixed cells)}
    """

    def __init__(self):
        self.grid = {}
        self.piece_pos = {}          # short piece id -> pos, for EVERY placed piece (fixed + pool)
        self.order = []              # positions of placed pool pieces, in placement order
        self.player = {'pos': rules.ENT, 'steps': STARTING_STEPS, 'elevator': 'up', 'bal_entries': 0}
        # history is a stack of snapshots, one per undoable command. Commands
        # which touch several cells at once (apply, a multi-target clear,
        # clear-everything) are recorded as one snapshot via batch(), so a
        # single undo() reverts the whole operation.
        self.history = []
        self._batch_depth = 0
        self._batch_before = None
        # set by cmd_verify when it finds a SAT witness; a list of steps the
        # REPL's 'apply' command can commit. Invalidated on any further
        # mutation so a stale plan can't silently be applied to a grid it no
        # longer matches.
        self.pending_plan = None
        for short, pdef in FIXED_PIECES.items():
            self.grid[pdef.pos] = {'dirs': pdef.dirs, 'type': pdef.type, 'piece': short,
                                   'fixed': True, 'from': None}
            self.piece_pos[short] = pdef.pos

    # ---------------- history ----------------

    def snapshot(self):
        return copy.deepcopy((self.grid, self.piece_pos, self.order, self.player))

    def restore(self, snap):
        self.grid, self.piece_pos, self.order, self.player = copy.deepcopy(snap)

    @contextlib.contextmanager
    def batch(self):
        """Group every change made inside this `with` block into a single
        undo step. Nothing is recorded if nothing changed. If an exception
        propagates out, whatever succeeded before it is still recorded."""
        if self._batch_depth == 0:
            self._batch_before = self.snapshot()
        self._batch_depth += 1
        try:
            yield
        finally:
            self._batch_depth -= 1
            if self._batch_depth == 0:
                if self.snapshot() != self._batch_before:
                    self.history.append(self._batch_before)
                    self.pending_plan = None
                self._batch_before = None

    def undo(self):
        """Revert the most recent undo step. Returns the positions whose
        contents changed."""
        if not self.history:
            raise ValueError("Nothing to undo.")
        before = self.history.pop()
        changed = [p for p in all_cells() if before[0].get(p) != self.grid.get(p)]
        self.restore(before)
        self.pending_plan = None
        return changed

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

    # ---------------- reachability and walking ----------------

    def reach(self):
        """(reachable cells, activated mir positions)."""
        return rules.reach(self.grid)

    def routes(self):
        """Cheapest walks from the player's position; see rules.routes_from."""
        return rules.routes_from(self.grid, self.player['pos'], self.player['elevator'])

    def route_to(self, dest):
        """(weight, steps, bal_entries, path, elevator_after) for the cheapest
        walk from the player's position to `dest`, or None if unreachable."""
        return rules.best_route(self.routes(), dest)

    def move_to(self, dest):
        """Walk the player to `dest` by the cheapest route, spending steps.
        Returns the route used."""
        route = self.route_to(dest)
        if route is None:
            raise ValueError(f"{cell_str(dest)} can't be walked to from {cell_str(self.player['pos'])}.")
        _, steps, bals, _, elev = route
        with self.batch():
            self.player['pos'] = dest
            self.player['steps'] -= steps
            self.player['bal_entries'] += bals
            self.player['elevator'] = elev
        return route

    def set_position(self, pos):
        """Put the player at `pos` without spending anything (a correction)."""
        if pos not in self.reach()[0]:
            raise ValueError(f"{cell_str(pos)} isn't reachable.")
        with self.batch():
            self.player['pos'] = pos

    def set_steps(self, steps):
        with self.batch():
            self.player['steps'] = steps

    def set_elevator(self, elevator):
        if elevator not in ('up', 'down'):
            raise ValueError("The elevator is either 'up' or 'down'.")
        with self.batch():
            self.player['elevator'] = elevator

    # ---------------- placement ----------------

    def is_filled(self, pos):
        return pos in self.grid

    def legal_sources(self, pos, dirs, short):
        reachable, active = self.reach()
        return rules.legal_sources(self.grid, reachable, active, pos, dirs, short)

    def placement_problems(self, pos, dirs, short):
        """Reasons `short` can't be placed at `pos` with `dirs` from any
        neighbour, keyed by neighbour position, plus a None key for problems
        which don't depend on the source."""
        reachable, active = self.reach()
        out = {}
        for d in DIRS:
            src = neighbor(pos, d)
            if src is None:
                continue
            out[src] = rules.placement_problems(self.grid, reachable, active, pos, dirs, short, src)
        common = set.intersection(*(set(v) for v in out.values())) if out else set()
        result = {None: sorted(common)}
        for src, probs in out.items():
            rest = [p for p in probs if p not in common]
            if rest:
                result[src] = rest
        return result

    def choose_source(self, sources):
        """Pick the source to place from among several: the player's
        position if possible, otherwise the cheapest one to walk to."""
        if self.player['pos'] in sources:
            return self.player['pos']
        routes = self.routes()
        costed = [(rules.best_route(routes, s), s) for s in sources]
        costed = [(r[0], cell_str(s), s) for r, s in costed if r is not None]
        if not costed:
            return sources[0]
        return min(costed)[2]

    def place(self, pos, dirs, piece_token, source=None):
        """Place the named piece at the empty cell `pos`, from the cell
        `source` (chosen automatically if not given), walking the player
        there first. Raises ValueError, leaving the state unchanged, if it
        isn't legal. Returns (source, route walked)."""
        short = resolve_piece(piece_token)
        pdef = PIECES[short]
        if pdef.role == PieceRole.FIXED:
            raise ValueError(f"{short} ({pdef.long}) is a fixed piece, placed automatically; "
                              f"it can't be placed manually.")
        if short in self.piece_pos:
            raise ValueError(f"{short} ({pdef.long}) has already been placed at "
                              f"{cell_str(self.piece_pos[short])}.")
        if pos in self.grid:
            what = "a fixed cell" if self.grid[pos]['fixed'] else f"already holds {self.grid[pos]['piece']}"
            raise ValueError(f"{cell_str(pos)} is {what}; clear it first.")

        if source is None:
            sources = self.legal_sources(pos, dirs, short)
            if not sources:
                raise ValueError(self._describe_problems(pos, dirs, short))
            source = self.choose_source(sources)
        else:
            reachable, active = self.reach()
            problems = rules.placement_problems(self.grid, reachable, active, pos, dirs, short, source)
            if problems:
                raise ValueError(f"Can't place {short} at {cell_str(pos)} from {cell_str(source)}: "
                                 + "; ".join(problems) + ".")

        with self.batch():
            route = None
            if self.player['pos'] != source:
                route = self.move_to(source)
            self.grid[pos] = {'dirs': dirs, 'type': pdef.type, 'piece': short,
                              'fixed': False, 'from': source}
            self.piece_pos[short] = pos
            self.order.append(pos)
        return source, route

    def _describe_problems(self, pos, dirs, short):
        reachable, active = self.reach()
        pointing = [nb for d in DIRS if (nb := neighbor(pos, d)) is not None and nb in reachable
                    and OPPOSITE[d] in rules.effective_dirs(self.grid, nb, active)]
        head = f"Can't place {short} at {cell_str(pos)} {sorted(dirs)}: "
        if not pointing:
            return head + "no reachable cell has a connection pointing at it."
        probs = self.placement_problems(pos, dirs, short)
        parts = list(probs.get(None, []))
        for src in sorted(pointing, key=cell_str):
            if src in probs:
                parts.append(f"from {cell_str(src)}: " + ", ".join(probs[src]))
        return head + "; ".join(parts) + "."

    def clear_many(self, positions):
        """Remove several placed pieces at once, returning them to the pool.
        Every later placement must still be legal without them (possibly
        from a different source cell); otherwise nothing is cleared and
        ValueError names the cells which would be stranded. Returns the
        removed entries, keyed by position."""
        positions = list(dict.fromkeys(positions))
        for pos in positions:
            if pos not in self.grid:
                raise ValueError(f"{cell_str(pos)} is already empty.")
            if self.grid[pos]['fixed']:
                raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be cleared.")
        drop = set(positions)
        new_order = [p for p in self.order if p not in drop]
        rebuilt, stranded = self._replay(new_order)
        if stranded:
            raise ValueError("Clearing that would strand later placements, which could no longer "
                             "be placed from anywhere: "
                             + ", ".join(f"{cell_str(p)} [{self.grid[p]['piece']}]" for p in stranded)
                             + ". Clear those too, or undo instead.")
        removed = {p: dict(self.grid[p]) for p in positions}
        with self.batch():
            for p in positions:
                del self.piece_pos[self.grid[p]['piece']]
            self.grid = rebuilt
            self.order = new_order
            if self.player['pos'] not in self.reach()[0]:
                self.player['pos'] = rules.ENT
        return removed

    def clear(self, pos):
        return self.clear_many([pos])[pos]

    def _replay(self, order):
        """Rebuild the grid by replaying `order` from the fixed cells,
        keeping each placement's source where it's still legal and otherwise
        finding another. Returns (grid, stranded positions)."""
        grid = {p: c for p, c in self.grid.items() if c['fixed']}
        stranded = []
        for pos in order:
            cell = dict(self.grid[pos])
            reachable, active = rules.reach(grid)
            if rules.placement_problems(grid, reachable, active, pos, cell['dirs'],
                                        cell['piece'], cell['from']):
                sources = rules.legal_sources(grid, reachable, active, pos, cell['dirs'], cell['piece'])
                if not sources:
                    stranded.append(pos)
                    continue
                cell['from'] = sources[0]
            grid[pos] = cell
        return grid, stranded

    def load_placements(self, placements):
        """Replace the grid with the given placements ((pos, dirs, short,
        source-or-None) tuples, in the order they were made). Placements
        without a recorded source, or out of order, are ordered and sourced
        automatically where possible. Raises ValueError if they can't all be
        placed legally."""
        layout = {p: c for p, c in self.grid.items() if c['fixed']}
        for pos, dirs, short, source in placements:
            if pos in layout:
                raise ValueError(f"{cell_str(pos)} appears more than once.")
            layout[pos] = {'dirs': dirs, 'type': PIECES[short].type, 'piece': short,
                           'fixed': False, 'from': source}
        given = [pos for pos, _, _, _ in placements]
        # First try the order given, as recorded.
        grid = {p: c for p, c in layout.items() if c['fixed']}
        order = []
        ok = True
        for pos in given:
            cell = layout[pos]
            reachable, active = rules.reach(grid)
            if cell['from'] is None or rules.placement_problems(
                    grid, reachable, active, pos, cell['dirs'], cell['piece'], cell['from']):
                ok = False
                break
            grid[pos] = cell
            order.append(pos)
        if not ok:
            res = rules.find_order(layout)
            if not res.ok:
                raise ValueError("These placements can't all be made legally; stuck at "
                                 + ", ".join(cell_str(p) for p in res.stuck) + ".")
            grid = {p: c for p, c in layout.items() if c['fixed']}
            order = []
            for pos, src in res.order:
                grid[pos] = dict(layout[pos], **{'from': src})
                order.append(pos)
        self.grid = grid
        self.order = order
        self.piece_pos = {c['piece']: p for p, c in grid.items()}

    def remaining_cells(self):
        return [p for p in all_cells() if p not in self.grid]

    # ---------------- graph queries (on CURRENT, possibly partial, grid) ----------------

    def adjacency(self):
        """{pos: [(neighbour, direction)]} over complete connections,
        counting an activated mir as having all four connections."""
        _, active = self.reach()
        adj = {p: [] for p in self.grid}
        for p in self.grid:
            for d in rules.effective_dirs(self.grid, p, active):
                nb = neighbor(p, d)
                if nb is not None and nb in self.grid and rules.connected(self.grid, p, nb, active):
                    adj[p].append((nb, d))
        return adj

    def bfs_from(self, sources, blocked=frozenset()):
        """Walking distances (in complete connections) from `sources`, never
        entering any position in `blocked`. Returns dict pos->distance."""
        adj = self.adjacency()
        dist = {}
        frontier = [s for s in sources if s in self.grid and s not in blocked]
        for s in frontier:
            dist[s] = 0
        while frontier:
            nxt = []
            for cur in frontier:
                for nb, _ in adj.get(cur, []):
                    if nb in blocked or nb in dist:
                        continue
                    dist[nb] = dist[cur] + 1
                    nxt.append(nb)
            frontier = nxt
        return dist

    def components(self):
        adj = self.adjacency()
        seen = set()
        comps = []
        for p in self.grid:
            if p in seen:
                continue
            comp = {p}
            stack = [p]
            seen.add(p)
            while stack:
                cur = stack.pop()
                for nb, _ in adj.get(cur, []):
                    if nb not in seen:
                        seen.add(nb)
                        comp.add(nb)
                        stack.append(nb)
            comps.append(comp)
        return comps

    # ---------------- rendering ----------------

    def render(self):
        uti_present = any(cell.get('piece') == 'uti' for cell in self.grid.values())

        GLYPHS = {
            frozenset([frozenset(["ghost", "w"]), frozenset(["ghost", "e"])]): "─",
            frozenset([frozenset(["ghost", "n"]), frozenset(["ghost", "s"])]): "│",
            frozenset([frozenset(["ghost", "s"]), frozenset(["ghost", "e"])]): "╭",
            frozenset([frozenset(["ghost", "w"]), frozenset(["ghost", "s"])]): "╮",
            frozenset([frozenset(["ghost", "n"]), frozenset(["ghost", "e"])]): "╰",
            frozenset([frozenset(["ghost", "w"]), frozenset(["ghost", "n"])]): "╯",

            frozenset([frozenset(["w"]), frozenset(["e"])]): "─",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "e"])]): "━",
            frozenset([frozenset(["n"]), frozenset(["s"])]): "│",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "s"])]): "┃",
            frozenset([frozenset(["dot3", "w"]), frozenset(["dot3", "e"])]): "┄",
            frozenset([frozenset(["heavy", "dot3", "w"]), frozenset(["heavy", "dot3", "e"])]): "┅",
            frozenset([frozenset(["dot3", "n"]), frozenset(["dot3", "s"])]): "┆",
            frozenset([frozenset(["heavy", "dot3", "n"]), frozenset(["heavy", "dot3", "s"])]): "┇",
            frozenset([frozenset(["dot4", "w"]), frozenset(["dot4", "e"])]): "┈",
            frozenset([frozenset(["heavy", "dot4", "w"]), frozenset(["heavy", "dot4", "e"])]): "┉",
            frozenset([frozenset(["dot4", "n"]), frozenset(["dot4", "s"])]): "┊",
            frozenset([frozenset(["heavy", "dot4", "n"]), frozenset(["heavy", "dot4", "s"])]): "┋",
            frozenset([frozenset(["s"]), frozenset(["e"])]): "┌",
            frozenset([frozenset(["s"]), frozenset(["heavy", "e"])]): "┍",
            frozenset([frozenset(["heavy", "s"]), frozenset(["e"])]): "┎",
            frozenset([frozenset(["heavy", "s"]), frozenset(["heavy", "e"])]): "┏",
            frozenset([frozenset(["w"]), frozenset(["s"])]): "┐",
            frozenset([frozenset(["heavy", "w"]), frozenset(["s"])]): "┑",
            frozenset([frozenset(["w"]), frozenset(["heavy", "s"])]): "┒",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "s"])]): "┓",
            frozenset([frozenset(["n"]), frozenset(["e"])]): "└",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"])]): "┕",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"])]): "┖",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"])]): "┗",
            frozenset([frozenset(["w"]), frozenset(["n"])]): "┘",
            frozenset([frozenset(["heavy", "w"]), frozenset(["n"])]): "┙",
            frozenset([frozenset(["w"]), frozenset(["heavy", "n"])]): "┚",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "n"])]): "┛",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset("s")]): "├",
            frozenset([frozenset(["n"]), frozenset([]), frozenset([])]): "┝",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["s"])]): "┞",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset(["heavy", "s"])]): "┟",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["heavy", "s"])]): "┠",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["s"])]): "┡",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"])]): "┢",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"])]): "┣",
            frozenset([frozenset(["n"]), frozenset(["w"]), frozenset(["s"])]): "┤",
            frozenset([frozenset(["n"]), frozenset(["heavy", "w"]), frozenset(["s"])]): "┥",
            frozenset([frozenset(["heavy", "n"]), frozenset(["w"]), frozenset(["s"])]): "┦",
            frozenset([frozenset(["n"]), frozenset(["w"]), frozenset(["heavy", "s"])]): "┧",
            frozenset([frozenset(["heavy", "n"]), frozenset(["w"]), frozenset(["heavy", "s"])]): "┨",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "w"]), frozenset(["s"])]): "┩",
            frozenset([frozenset(["n"]), frozenset(["heavy", "w"]), frozenset(["heavy", "s"])]): "┪",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "w"]), frozenset(["heavy", "s"])]): "┫",
            frozenset([frozenset(["w"]), frozenset(["s"]), frozenset(["e"])]): "┬",
            frozenset([frozenset(["heavy", "w"]), frozenset(["s"]), frozenset(["e"])]): "┭",
            frozenset([frozenset(["w"]), frozenset(["s"]), frozenset(["heavy", "e"])]): "┮",
            frozenset([frozenset(["heavy", "w"]), frozenset(["s"]), frozenset(["heavy", "e"])]): "┯",
            frozenset([frozenset(["w"]), frozenset(["heavy", "s"]), frozenset(["e"])]): "┰",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "s"]), frozenset(["e"])]): "┱",
            frozenset([frozenset(["w"]), frozenset(["heavy", "s"]), frozenset(["heavy", "e"])]): "┲",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "s"]), frozenset(["heavy", "e"])]): "┳",
            frozenset([frozenset(["w"]), frozenset(["n"]), frozenset(["e"])]): "┴",
            frozenset([frozenset(["heavy", "w"]), frozenset(["n"]), frozenset(["e"])]): "┵",
            frozenset([frozenset(["w"]), frozenset(["n"]), frozenset(["heavy", "e"])]): "┶",
            frozenset([frozenset(["heavy", "w"]), frozenset(["n"]), frozenset(["heavy", "e"])]): "┷",
            frozenset([frozenset(["w"]), frozenset(["heavy", "n"]), frozenset(["e"])]): "┸",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "n"]), frozenset(["e"])]): "┹",
            frozenset([frozenset(["w"]), frozenset(["heavy", "n"]), frozenset(["heavy", "e"])]): "┺",
            frozenset([frozenset(["heavy", "w"]), frozenset(["heavy", "n"]), frozenset(["heavy", "e"])]): "┻",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset(["s"]), frozenset(["w"])]): "┼",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset(["s"]), frozenset(["heavy", "w"])]): "┽",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"]), frozenset(["s"]), frozenset(["w"])]): "┾",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"]), frozenset(["s"]), frozenset(["heavy", "w"])]): "┿",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["s"]), frozenset(["w"])]): "╀",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset(["heavy", "s"]), frozenset(["w"])]): "╁",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["heavy", "s"]), frozenset(["w"])]): "╂",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["s"]), frozenset(["heavy", "w"])]): "╃",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["s"]), frozenset(["w"])]): "╄",
            frozenset([frozenset(["n"]), frozenset(["e"]), frozenset(["heavy", "s"]), frozenset(["heavy", "w"])]): "╅",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"]), frozenset(["w"])]): "╆",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["s"]), frozenset(["heavy", "w"])]): "╇",
            frozenset([frozenset(["n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"]), frozenset(["heavy", "w"])]): "╈",
            frozenset([frozenset(["heavy", "n"]), frozenset(["e"]), frozenset(["heavy", "s"]), frozenset(["heavy", "w"])]): "╉",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"]), frozenset(["w"])]): "╊",
            frozenset([frozenset(["heavy", "n"]), frozenset(["heavy", "e"]), frozenset(["heavy", "s"]), frozenset(["heavy", "w"])]): "╋",
            frozenset([frozenset(["dot2", "w"]), frozenset(["dot2", "e"])]): "╌",
            frozenset([frozenset(["heavy", "dot2", "w"]), frozenset(["heavy", "dot2", "e"])]): "╍",
            frozenset([frozenset(["dot2", "n"]), frozenset(["dot2", "s"])]): "╎",
            frozenset([frozenset(["heavy", "dot2", "n"]), frozenset(["heavy", "dot2", "s"])]): "╏",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"])]): "═",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"])]): "║",
            frozenset([frozenset(["s"]), frozenset(["double", "e"])]): "╒",
            frozenset([frozenset(["double", "s"]), frozenset(["e"])]): "╓",
            frozenset([frozenset(["double", "s"]), frozenset(["double", "e"])]): "╔",
            frozenset([frozenset(["double", "w"]), frozenset(["s"])]): "╕",
            frozenset([frozenset(["w"]), frozenset(["double", "s"])]): "╖",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "s"])]): "╗",
            frozenset([frozenset(["n"]), frozenset(["double", "e"])]): "╘",
            frozenset([frozenset(["double", "n"]), frozenset(["e"])]): "╙",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "e"])]): "╚",
            frozenset([frozenset(["n"]), frozenset(["double", "w"])]): "╛",
            frozenset([frozenset(["double", "n"]), frozenset(["w"])]): "╜",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "w"])]): "╝",
            frozenset([frozenset(["n"]), frozenset(["s"]), frozenset(["double", "e"])]): "╞",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"]), frozenset(["e"])]): "╟",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"]), frozenset(["double", "e"])]): "╠",
            frozenset([frozenset(["n"]), frozenset(["s"]), frozenset(["double", "w"])]): "╡",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"]), frozenset(["w"])]): "╢",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"]), frozenset(["double", "w"])]): "╣",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"]), frozenset(["s"])]): "╤",
            frozenset([frozenset(["w"]), frozenset(["e"]), frozenset(["double", "s"])]): "╥",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"]), frozenset(["double", "s"])]): "╦",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"]), frozenset(["n"])]): "╧",
            frozenset([frozenset(["w"]), frozenset(["e"]), frozenset(["double", "n"])]): "╨",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"]), frozenset(["double", "n"])]): "╩",
            frozenset([frozenset(["double", "w"]), frozenset(["double", "e"]), frozenset(["n"]), frozenset(["s"])]): "╪",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "s"]), frozenset(["e"]), frozenset(["w"])]): "╫",
            frozenset([frozenset(["double", "n"]), frozenset(["double", "e"]), frozenset(["double", "s"]), frozenset(["double", "w"])]): "╬",
            frozenset([frozenset(["w"])]): "╴",
            frozenset([frozenset(["n"])]): "╵",
            frozenset([frozenset(["e"])]): "╶",
            frozenset([frozenset(["s"])]): "╷",
            frozenset([frozenset(["heavy", "w"])]): "╸",
            frozenset([frozenset(["heavy", "n"])]): "╹",
            frozenset([frozenset(["heavy", "e"])]): "╺",
            frozenset([frozenset(["heavy", "s"])]): "╻",
            frozenset([frozenset(["w"]), frozenset(["heavy", "e"])]): "╼",
            frozenset([frozenset(["n"]), frozenset(["heavy", "s"])]): "╽",
            frozenset([frozenset(["heavy", "w"]), frozenset(["e"])]): "╾",
            frozenset([frozenset(["heavy", "n"]), frozenset(["s"])]): "╿",
        }

        def get_decoration_by_role(role):
            if role == PieceRole.FIXED:
                return ["double"]
            if role == PieceRole.CONSTRAINED:
                return ["heavy"]
            if role == PieceRole.FREE:
                return []
            return ["ghost"]

        lines = []

        lines.append(" "*15 + "".join([
            get_style_by_role(PieceRole.FIXED),
            GLYPHS[frozenset([frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])]*3,
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)])])],
            ansi(reset=True),
        ]))
        lines.append(ansi(fg=Color.YELLOW) + "10" + ansi(reset=True) + " "*13 + "".join([
            get_style_by_role(PieceRole.FIXED),
            GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)])])],
            ansi(fg=Color.BRIGHT_BLUE) + "r46",
            get_style_by_role(PieceRole.FIXED),
            GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)])])],
            ansi(reset=True),
        ]))
        lines.append(" "*15 + "".join([
            get_style_by_role(PieceRole.FIXED),
            GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s"])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)])])],
            ansi(reset=True),
        ]))

        for row in range(NROWS, 0, -1):
            # Tops of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    piece = PIECES.get(cell['piece'])
                    role = piece.role
                    is_ant = cell['piece'] == 'ant'
                except KeyError:
                    cell = None
                    role = None
                    is_ant = False
                line += get_style_by_role(role)
                line += GLYPHS[frozenset([frozenset(["s", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                if is_ant:
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)]), frozenset(["n"])])]
                elif cell is not None and 'N' in cell['dirs']:
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)]), frozenset(["n"])])]
                else:
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["s", *get_decoration_by_role(role)])])]
                if pos[0] < NCOLS - 1:
                    line += ' '
                line += ansi(reset=True)
            lines.append(f"   " + line)

            # Middles of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    piece = PIECES.get(cell['piece'])
                    role = piece.role
                except KeyError:
                    cell = None
                    piece = None
                    role = None
                line += get_style_by_role(role)
                if cell is not None and cell['piece'] == 'gar' and uti_present:
                    line += ' ' # Potentially-open garage
                else:
                    line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(role)]), frozenset(["s", *get_decoration_by_role(role)]), *([frozenset(["w"])] if cell is not None and 'W' in cell['dirs'] else [])])]
                if cell is not None and cell['piece'] is not None:
                    line += colorname(piece.short, piece.color)
                    if piece.color is not None:
                        line += get_style_by_role(role)
                else:
                    line += '   '
                line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(role)]), frozenset(["s", *get_decoration_by_role(role)]), *([frozenset(["e"])] if cell is not None and 'E' in cell['dirs'] else [])])]
                try:
                    nextcell = self.grid[(col + 1, row)]
                except KeyError:
                    nextcell = None
                if pos[0] >= NCOLS - 1:
                    pass
                elif cell is not None and nextcell is not None and 'E' in cell['dirs'] and 'W' in nextcell['dirs']:
                    line += GLYPHS[frozenset([frozenset(["w"]), frozenset(["e"])])]
                elif cell is not None and 'E' in cell['dirs']:
                    line += GLYPHS[frozenset([frozenset(["w"])])]
                elif nextcell is not None and 'W' in nextcell['dirs']:
                    line += get_style_by_role(PIECES.get(nextcell['piece']).role)
                    line += GLYPHS[frozenset([frozenset(["e"])])]
                    line += get_style_by_role(role)
                else:
                    line += ' '
                line += ansi(reset=True)
            lines.append(ansi(fg=Color.YELLOW) + f"{row:2d} " + ansi(reset=True) + line)

            # Bottoms of boxes
            line = ''
            for col in range(NCOLS):
                pos = (col, row)
                try:
                    cell = self.grid[pos]
                    piece = PIECES.get(cell['piece'])
                    role = piece.role
                except KeyError:
                    cell = None
                    piece = None
                    role = None
                line += get_style_by_role(role)
                if cell is not None and cell['piece'] == 'ent':
                    line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)])])]
                    line += ansi(fg=Color.BRIGHT_BLUE)
                    line += 'hal' # Entrance hall atrium
                    line += get_style_by_role(role)
                    line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["s", *get_decoration_by_role(PieceRole.FIXED)])])]
                    line += ' '
                else:
                    line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)]), *([frozenset(["s"])] if cell is not None and 'S' in cell['dirs'] else [])])]
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["n", *get_decoration_by_role(role)])])]
                    if pos[0] < NCOLS - 1:
                        line += ' '
                line += ansi(reset=True)
            lines.append(f"   " + line)

        lines.append("               " + "".join([
            get_style_by_role(PieceRole.FIXED),
            GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            " ",
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["e", *get_decoration_by_role(PieceRole.FIXED)])])],
            GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(PieceRole.FIXED)]), frozenset(["n", *get_decoration_by_role(PieceRole.FIXED)])])],
            ansi(reset=True),
        ]))
        lines.append("     " + ansi(fg=Color.YELLOW) + "     ".join(COLS) + ansi(reset=True))
        return "\n".join(lines)


    def cell_info(self, pos):
        if pos not in self.grid:
            return f"{cell_str(pos)}: empty"
        c = self.grid[pos]
        pdef = PIECES[c['piece']]
        tag = " [FIXED]" if c['fixed'] else ""
        role_tag = f" <{pdef.role.value}>" if pdef.role != PieceRole.FIXED else ""
        placed = ""
        if not c['fixed']:
            placed = f", placement #{self.order.index(pos) + 1} from {cell_str(c['from'])}"
        return (f"{cell_str(pos)}: {c['type']} dirs={sorted(c['dirs'])} "
                f"piece={c['piece']} ({pdef.long}){role_tag}{tag}{placed}")
