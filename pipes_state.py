from collections import deque
import copy
import contextlib
from pipes_core import (
    COLS, NROWS, NCOLS, DIRS, DELTA, OPPOSITE, CW,
    parse_cell, cell_str, all_cells, neighbor, allowed_dirs, parse_dirs,
    cell_type, orientations_for_type,
    PIECES, PieceRole, FIXED_PIECES, POOL_PIECES, CONSTRAINED_PIECES,
    FREE_PIECES, PIECES_BY_TYPE, POOL_TOTALS, resolve_piece, name_position_ok,
)
from color import Color, ansi
from style import get_style_by_role, colorname


class PuzzleState:
    def __init__(self):
        # grid[pos] = {'dirs': frozenset, 'type': str, 'piece': short_id, 'fixed': bool}
        self.grid = {}
        self.piece_pos = {}          # short piece id -> pos, for EVERY placed piece (fixed + pool)
        # history is a stack of FRAMES; each frame is a list of one or more
        # raw actions {'pos': pos, 'prev': entry_or_None, 'new': entry_or_None}.
        # A frame normally holds exactly one action (an ordinary place/clear),
        # but operations that touch multiple cells at once (apply, a
        # multi-target clear, clear-everything) record all of their actions
        # into ONE shared frame via the batch() context manager below, so a
        # single undo() reverts the whole operation in one step.
        # 'prev' is the cell entry that occupied pos before an action (None
        # if it was empty). 'new' is the cell entry after it (None if the
        # action cleared it).
        self.history = []
        self._batch_stack = []       # supports nested batch() calls
        # set by cmd_verify when it finds a SAT witness; a list of steps the
        # REPL's 'apply' command can commit. Invalidated on any further
        # mutation (place/clear/undo) so a stale plan can't silently be
        # applied to a grid it no longer matches.
        self.pending_plan = None
        for short, pdef in FIXED_PIECES.items():
            self.grid[pdef.pos] = {'dirs': pdef.dirs, 'type': pdef.type, 'piece': short, 'fixed': True}
            self.piece_pos[short] = pdef.pos

    # ---------------- batching (single-undo multi-cell operations) ----------------

    @contextlib.contextmanager
    def batch(self):
        """Group every place()/clear() call made inside this `with` block into
        a single history frame, so one undo() reverts all of them together.
        Safe to call with zero actions inside (nothing gets recorded then) and
        safe if an exception propagates out partway through (whatever
        succeeded before the exception is still recorded as one frame, since
        it already happened -- only future actions are prevented, undo isn't
        retroactive)."""
        frame = []
        self._batch_stack.append(frame)
        try:
            yield frame
        finally:
            self._batch_stack.pop()
            if frame:
                self.history.append(frame)
            self.pending_plan = None

    def _record_action(self, action):
        if self._batch_stack:
            self._batch_stack[-1].append(action)
        else:
            self.history.append([action])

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
        self._record_action({'pos': pos, 'prev': prev_copy, 'new': dict(new_entry)})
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
        self._record_action({'pos': pos, 'prev': prev_copy, 'new': None})
        self.pending_plan = None
        return prev_copy

    def undo(self):
        """Reverts the most recent history FRAME (which may hold one action,
        for an ordinary place/clear, or several, for a batched operation like
        apply or a multi-target clear) as a single step. Returns the list of
        positions touched, in the order they were reverted."""
        if not self.history:
            raise ValueError("Nothing to undo.")
        frame = self.history.pop()
        positions = []
        for action in reversed(frame):
            pos = action['pos']
            if action['new'] is not None:
                del self.piece_pos[action['new']['piece']]
                del self.grid[pos]
            if action['prev'] is not None:
                self.grid[pos] = dict(action['prev'])
                self.piece_pos[action['prev']['piece']] = pos
            positions.append(pos)
        self.pending_plan = None
        return positions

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
                    pretend_isolated = is_ant and not obs_present
                except KeyError:
                    cell = None
                    role = None
                    is_ant = False
                    pretend_isolated = False
                line += get_style_by_role(role)
                line += GLYPHS[frozenset([frozenset(["s", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)])])]
                if is_ant and not pretend_isolated:
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)]), frozenset(["n"])])]
                elif not pretend_isolated and cell is not None and 'N' in cell['dirs']:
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
                    pretend_isolated = cell['piece'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    piece = None
                    role = None
                    pretend_isolated = False
                line += get_style_by_role(role)
                if not pretend_isolated and cell is not None and cell['piece'] == 'gar' and uti_present:
                    line += ' ' # Potentially-open garage
                else:
                    line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(role)]), frozenset(["s", *get_decoration_by_role(role)]), *([frozenset(["w"])] if not pretend_isolated and cell is not None and 'W' in cell['dirs'] else [])])]
                if cell is not None and cell['piece'] is not None:
                    line += colorname(piece.short, piece.color)
                    if piece.color is not None:
                        line += get_style_by_role(role)
                else:
                    line += '   '
                line += GLYPHS[frozenset([frozenset(["n", *get_decoration_by_role(role)]), frozenset(["s", *get_decoration_by_role(role)]), *([frozenset(["e"])] if not pretend_isolated and cell is not None and 'E' in cell['dirs'] else [])])]
                try:
                    nextcell = self.grid[(col + 1, row)]
                    next_pretend_isolated = nextcell['piece'] == 'ant' and not obs_present
                except KeyError:
                    nextcell = None
                    next_pretend_isolated = False
                if pos[0] >= NCOLS - 1:
                    pass
                elif cell is not None and nextcell is not None and not pretend_isolated and not next_pretend_isolated and 'E' in cell['dirs'] and 'W' in nextcell['dirs']:
                    line += GLYPHS[frozenset([frozenset(["w"]), frozenset(["e"])])]
                elif cell is not None and not pretend_isolated and 'E' in cell['dirs']:
                    line += GLYPHS[frozenset([frozenset(["w"])])]
                elif nextcell is not None and not next_pretend_isolated and 'W' in nextcell['dirs']:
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
                    pretend_isolated = cell['piece'] == 'ant' and not obs_present
                except KeyError:
                    cell = None
                    piece = None
                    role = None
                    pretend_isolated = False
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
                    line += GLYPHS[frozenset([frozenset(["w", *get_decoration_by_role(role)]), frozenset(["e", *get_decoration_by_role(role)]), *([frozenset(["s"])] if not pretend_isolated and cell is not None and 'S' in cell['dirs'] else [])])]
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
        return (f"{cell_str(pos)}: {c['type']} dirs={sorted(c['dirs'])} "
                f"piece={c['piece']} ({pdef.long}){role_tag}{tag}")

    def snapshot(self):
        return copy.deepcopy((self.grid, self.piece_pos, self.history))

    def restore(self, snap):
        self.grid, self.piece_pos, self.history = copy.deepcopy(snap)
        self._batch_stack = []
