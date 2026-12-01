#!/usr/bin/env python3
import sys
import os
import json
import atexit
import shlex
from pipes_core import (
    parse_cell, cell_str, parse_dirs, COLS, NROWS,
    PIECES, PieceRole, resolve_piece, ENTRIES,
    allowed_dirs, orientations_for_type, neighbor, OPPOSITE,
    PIECES_BY_TYPE,
    CONSTRAINED_PIECES, FREE_PIECES, name_position_ok,
)
from pipes_state import PuzzleState
from pipes_constraints import run_all_checks
from pipes_verify import verify, verify_parallel
import pipes_rules as rules
from itertools import zip_longest
from shutil import get_terminal_size
from math import ceil
from color import Color, ansi, wrap_ansi, ANSIString
from style import get_style_by_role, colorname

# --- optional line editing (arrow keys, history, Ctrl-R search, etc.) -------
# `readline` is standard library on Linux/macOS and makes input() support all
# of this automatically just by being imported. It generally isn't available
# on stock Windows Python; pyreadline3 (pip install pyreadline3) is a drop-in
# replacement there. Either way, the REPL works fine without it -- you just
# lose arrow-key history recall (Windows consoles usually provide their own
# basic line editing regardless).
try:
    import readline
except ImportError:
    try:
        import pyreadline3 as readline
    except ImportError:
        readline = None

HISTORY_FILE = os.path.expanduser("~/.pipes_solver_history")

ROLE_MARK = {PieceRole.FIXED: '#', PieceRole.CONSTRAINED: '*', PieceRole.FREE: ' '}

HELP = """
Commands:
  place <cell> <piece> [dir...] [from <cell>]
                                Place a piece in an empty cell. The cell,
                                direction(s), and piece name can be given in
                                ANY ORDER -- each argument is recognized by
                                what it looks like (a cell reference is
                                exactly 2 characters, a piece name never is,
                                and directions are their own fixed small set
                                of words). dirs = a combination of N,S,E,W,
                                comma- or space-separated within one
                                argument, e.g. "N,E" or "NE", or given as
                                separate arguments. <piece> names its short
                                code or long alias (case-insensitive).
                                The piece is placed FROM a reachable
                                neighbour with a connection pointing at the
                                cell, and must connect back to it. If more
                                than one neighbour could be the source, you
                                can name it with "from <cell>"; otherwise
                                it's the one you're standing in if
                                possible, or else the cheapest to walk to.
                                You walk to the source first, spending steps.
                                THE DIRECTION CAN BE OMITTED ENTIRELY: with
                                just a cell and a piece, the orientation is
                                inferred as whichever legal orientation
                                matches the most already-placed neighbors'
                                dangling connections. If more than one ties,
                                you'll be asked to specify one.
                                Example: place A5 S gar
                                Example: place S gar A5        (same thing --
                                                                 order doesn't
                                                                 matter)
                                Example: place A5 S garden     (same thing --
                                                                 short code or
                                                                 long alias)
                                Example: place D4 N,E,S pol
                                Example: place A5 gar   (direction inferred --
                                                          works whenever the
                                                          board already
                                                          determines it)
                                Example: place C8 rm8 from B8
  clear [target...]             Remove one or more pieces and return them to
                                the pool. Each target is EITHER a cell
                                reference (e.g. A5) OR a piece name, short or
                                long (e.g. gar / garden) -- mix and match
                                freely, any number. With NO arguments, clears
                                the entire grid (fixed cells kept). Every
                                later placement must still be possible
                                without the cleared pieces (if need be from a
                                different source cell), or nothing is
                                cleared. Steps aren't refunded; use undo to
                                rewind those too. A multi-target or
                                clear-everything call undoes as a single step.
                                Example: clear A5
                                Example: clear A5 gar B2 nibend
                                Example: clear             (wipes everything)
  undo                          Undo the last change as a single step, even
                                if it touched many cells at once (apply, a
                                multi-target clear, or clear-everything all
                                count as one step here). Your position,
                                steps, and the elevator are restored too.
  show                          Print the grid.
  steps [n | +n | -n]           Show the step count, or set it, or adjust it
                                (other things in play can add steps).
  goto <cell>                   Walk to a reachable cell by the cheapest
                                route (fast travel included), spending steps.
  at <cell>                     Say you're standing in <cell>, without
                                spending anything (a correction).
  elevator [up|down]            Show or set the elevator's state.
  status                        Show pool counts by type (free remaining /
                                constrained placed & pending).
  pieces [filter...]            List pieces from the roster. Filters (any
                                combination): a role (fixed/constrained/free),
                                a type letter (x/t/i/l/d), or placed/unplaced.
                                '#' marks fixed pieces, '*' marks constrained
                                ones, free ones are unmarked.
                                Example: pieces constrained
                                Example: pieces free d unplaced
  info <cell>                   Show info about one cell.
  options <cell>                 For an EMPTY cell: list every still-legal
                                (type, orientation) combination given the
                                current pool, grouped by type, ordered by how
                                many existing neighbor connections each would
                                complete. Flags the orientation 'place' would
                                auto-infer, and flags a tie as ambiguous. No
                                search involved -- just a snapshot of the
                                current board and pool, so it's cheap to run
                                after every placement.
  dist <cell>                   Show the cheapest walk to <cell> from where
                                you are, and the graph distance from C1/B8.
  check                         Status of the CURRENT grid: progress, the
                                connection budget, pieces with rules still
                                to place (and how much room they have left),
                                and the soft preferences. Hard rules are
                                enforced as each piece is placed.
  hints                          Fast LOCAL advice, not a search: for every
                                cell with an existing connection pointing at
                                it, which piece types could fully match it
                                versus only partially (adding a stub); and
                                which positionally-constrained pieces (rm8,
                                gar, mir, boi) are running low on valid
                                positions or already have none left. Cheap
                                enough to run after every placement, but it's
                                a necessary-condition check, not a proof --
                                something that looks fine here can still turn
                                out to be a problem later. Use 'verify' when
                                you need a real guarantee.
  verify [nodes] [seconds] [workers]
                                Run a real backtracking search to see if the
                                CURRENT partial grid can be completed into a
                                full legal solution. Defaults: 2000000 nodes,
                                60 seconds, and workers = your CPU count (set
                                workers to 1 to force single-process). With
                                workers > 1, the search is split at the
                                most-constrained empty cell (see the README
                                for the caveats on UNSAT/UNKNOWN). Reports SAT
                                (with a plan: each placement, the cell to
                                place it from, the walk there, and the steps
                                left after it, flagged if below 1), UNSAT
                                (provably impossible), or UNKNOWN (budget ran
                                out first).
  apply                          Commit the step list from the last successful
                                'verify' straight to the grid, as a single
                                undoable step no matter how many cells it
                                fills in. Invalidated by any place/clear/undo
                                done since -- run 'verify' again first if
                                you've changed anything.
  save <file>                   Save current state to a JSON file.
  load <file>                   Load state from a JSON file.
  help                          Show this text.
  quit / exit                   Leave.

Line editing: arrow keys, Ctrl-A/E, Ctrl-R search, and command history across
sessions all work automatically (via the standard `readline` module). Tab
completion looks at what you've already typed for each command AND the live
grid state, offering only what's still relevant and likely to succeed (e.g.
'place' won't re-suggest a cell or piece you've already given, and won't
suggest a piece that's already placed somewhere else; 'clear' only suggests
things that are actually on the board right now) rather than dumping every
kind of word at every position.
"""


def print_checks(state):
    for name, status, msg in run_all_checks(state):
        print(f"  [{status:9s}] {name:12s} {msg}")


def _route_str(path):
    """'C1 > C2 >> B8' style description of a route (>> for fast travel)."""
    out = cell_str(path[0][0])
    for pos, how in path[1:]:
        out += (" >> " if how == 'fast' else " > ") + cell_str(pos)
    return out


def _player_str(state):
    pl = state.player
    return (f"You're in {cell_str(pl['pos'])} with {pl['steps']} step(s) left; "
            f"elevator {pl['elevator']}; bal entered {pl['bal_entries']} time(s).")


def _piece_tag(short):
    pdef = PIECES[short]
    return f"{short} ({pdef.long})"


def _infer_orientation(state, pos, ctype, short=None):
    """Try to infer a placement orientation at `pos` for a piece of
    structural type `ctype`, when no direction was given at all: among every
    geometrically valid orientation, pick whichever matches the most
    already-placed neighbors' existing (unmatched) declared connections
    pointing at `pos`. Returns (best_or_None, max_score, tied):
      - If exactly one orientation achieves the max score, `best` is it.
      - If more than one ties for the max, `best` is None and `tied` holds
        all of them (genuinely ambiguous -- including the case where NO
        neighbor points here at all and more than one orientation is still
        geometrically possible).
      - If there's no valid orientation at all, everything is empty --
        caller falls through to normal validation to report the real issue.
    This one rule naturally covers both cases: a unique orientation because
    it's the only one that connects to what's already there, AND a unique
    orientation because grid-edge geometry only leaves one option regardless
    of any stub (that case just always scores the same on every candidate,
    trivially unique when there's only one candidate to begin with). With
    `short` given, only orientations it could legally be placed in right now
    are considered (if there are any)."""
    allowed = allowed_dirs(pos)
    orientations = orientations_for_type(ctype, allowed)
    if short is not None and pos not in state.grid:
        legal = [o for o in orientations if state.legal_sources(pos, o, short)]
        if legal:
            orientations = legal
    if not orientations:
        return None, 0, []

    def match_count(o):
        cnt = 0
        for d in o:
            nb = neighbor(pos, d)
            if nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']:
                cnt += 1
        return cnt

    scored = [(o, match_count(o)) for o in orientations]
    max_score = max(s for _, s in scored)
    best = [o for o, s in scored if s == max_score]
    if len(best) == 1:
        return best[0], max_score, []
    return None, max_score, best


def _classify_place_token(token):
    """Classify a single `place` argument by what it LOOKS like, not by its
    position, so the whole command can be order-independent. Returns
    (kind, value) where kind is 'cell' (value=pos), 'dirs' (value=frozenset,
    since one token can encode multiple directions e.g. "N,E" or "NE"),
    'piece' (value=short id), or 'unknown' (value=the original token)."""
    t = token.strip()
    if len(t) == 2 and t[0].upper() in COLS and t[1].isdigit():
        try:
            return ('cell', parse_cell(t))
        except ValueError:
            pass
    try:
        return ('dirs', parse_dirs(t))
    except ValueError:
        pass
    try:
        return ('piece', resolve_piece(t))
    except ValueError:
        pass
    return ('unknown', t)


def cmd_place(state, args):
    if not args:
        print("Usage: place <cell> <piece> [dir...]  (any order; the direction(s) can be "
              "omitted entirely if they're inferable -- see 'help')")
        return

    cell_val, extra_cells = None, []
    piece_val, extra_pieces = None, []
    dirs_accum = set()
    unknown = []
    source = None

    args = list(args)
    if 'from' in [a.lower() for a in args]:
        i = [a.lower() for a in args].index('from')
        if i + 1 >= len(args):
            print("'from' needs a cell after it, e.g. 'from C1'.")
            return
        source = parse_cell(args[i + 1])
        del args[i:i + 2]

    for tok in args:
        kind, val = _classify_place_token(tok)
        if kind == 'cell':
            if cell_val is None:
                cell_val = val
            else:
                extra_cells.append(tok)
        elif kind == 'dirs':
            dirs_accum |= val
        elif kind == 'piece':
            if piece_val is None:
                piece_val = val
            else:
                extra_pieces.append(tok)
        else:
            unknown.append(tok)

    inferred_note = None
    can_try_inference = (
        not dirs_accum and cell_val is not None and piece_val is not None
        and not unknown and not extra_cells and not extra_pieces
    )
    if can_try_inference:
        ctype = PIECES[piece_val].type
        best, score, tied = _infer_orientation(state, cell_val, ctype, piece_val)
        if best is not None:
            dirs_accum = set(best)
            if score > 0:
                matched_from = sorted(
                    cell_str(neighbor(cell_val, d)) for d in best
                    if neighbor(cell_val, d) in state.grid
                    and OPPOSITE[d] in state.grid[neighbor(cell_val, d)]['dirs']
                )
                inferred_note = (f"orientation inferred as {sorted(best)} -- matches existing "
                                  f"connection(s) from {', '.join(matched_from)}")
            else:
                inferred_note = f"orientation inferred as {sorted(best)} -- the only orientation that fits here"
        elif tied:
            options = "; ".join(",".join(sorted(o)) for o in tied)
            print(f"Can't infer an orientation for {piece_val} at {cell_str(cell_val)}: "
                  f"{len(tied)} orientations tie for the most matched connections ({score}) -- "
                  f"please specify one explicitly. Tied options: {options}")
            return
        # else: no valid orientation exists at all -- fall through so the
        # normal validation below reports the real problem (piece/position
        # mismatch), rather than a misleading "no direction given" message.

    problems = []
    if unknown:
        problems.append(f"don't recognize {', '.join(map(repr, unknown))} as a cell, direction, or piece")
    if extra_cells:
        problems.append(f"more than one cell reference given (extra: {', '.join(extra_cells)})")
    if extra_pieces:
        problems.append(f"more than one piece name given (extra: {', '.join(extra_pieces)})")
    if cell_val is None:
        problems.append("no cell reference given (e.g. A5)")
    if not dirs_accum:
        problems.append("no direction given (e.g. N, S, E, W), and none could be inferred")
    if piece_val is None:
        problems.append("no piece name given (e.g. gar, garden)")
    if problems:
        print("Usage: place <cell> <piece> [dir...]  (any order; direction can often be omitted). "
              + "; ".join(problems) + ".")
        return

    pos = cell_val
    dirs = frozenset(dirs_accum)
    src, route = state.place(pos, dirs, piece_val, source)
    msg = (f"Placed {cell_str(pos)} as {state.grid[pos]['type']} {sorted(dirs)} "
           f"[{_piece_tag(piece_val)}] from {cell_str(src)}.")
    if inferred_note:
        msg += f"  ({inferred_note})"
    print(msg)
    if route is not None:
        print(f"Walked {_route_str(route[3])}: {route[1]} step(s)"
              + (f", entering bal {route[2]} time(s)" if route[2] else "") + ".")

    cmd_show(state, [])


def _resolve_clear_target(state, token):
    """A token is a grid reference if it's exactly 2 characters (every valid
    cell reference is exactly 1 column letter + 1 digit, since rows are 1-9);
    otherwise it's a piece name (short code or long alias). Piece names are
    never 2 characters, so there's no ambiguity. Raises ValueError with a
    clear reason if the target can't be cleared; never mutates state."""
    if len(token) == 2:
        pos = parse_cell(token)
        if pos not in state.grid:
            raise ValueError(f"{cell_str(pos)} is already empty.")
        if state.grid[pos]['fixed']:
            raise ValueError(f"{cell_str(pos)} is a fixed cell and cannot be cleared.")
        return pos
    short = resolve_piece(token)
    if short not in state.piece_pos:
        raise ValueError(f"{token} ({short}) is not currently placed anywhere.")
    pos = state.piece_pos[short]
    if state.grid[pos]['fixed']:
        raise ValueError(f"{token} is a fixed piece and cannot be cleared.")
    return pos


def cmd_clear(state, args):
    if not args:
        targets = [pos for pos, c in state.grid.items() if not c['fixed']]
        if not targets:
            print("Nothing to clear -- the grid only has the fixed cells on it.")
            return
        state.clear_many(targets)
        print(f"Cleared the entire grid: {len(targets)} cell(s) returned to the pool "
              f"(fixed cells kept). Undo reverts all of it in one step.")

        cmd_show(state, [])
        return

    # Resolve (and validate) every target BEFORE clearing anything, so a bad
    # argument anywhere in the list fails the whole command instead of
    # leaving a partially-cleared grid.
    resolved = []
    seen = set()
    for tok in args:
        pos = _resolve_clear_target(state, tok)
        if pos in seen:
            raise ValueError(f"{tok!r} refers to {cell_str(pos)}, which is already "
                              f"targeted by another argument in this command.")
        seen.add(pos)
        resolved.append((tok, pos))

    removed = state.clear_many([pos for _, pos in resolved])
    cleared = [(pos, removed[pos]) for _, pos in resolved]

    if len(cleared) == 1:
        pos, prev = cleared[0]
        print(f"Cleared {cell_str(pos)}: was {prev['type']} {sorted(prev['dirs'])} "
              f"[{_piece_tag(prev['piece'])}]. Returned to the pool.")
    else:
        summary = ", ".join(f"{cell_str(pos)} [{prev['piece']}]" for pos, prev in cleared)
        print(f"Cleared {len(cleared)} cell(s) in one step: {summary}. Returned to the pool.")

    cmd_show(state, [])


def cmd_undo(state, args):
    positions = state.undo()
    if not positions:
        print("Undid last change.")
    elif len(positions) == 1:
        print(f"Undid last change at {cell_str(positions[0])}.")
    else:
        cells = ", ".join(cell_str(p) for p in positions)
        print(f"Undid last change ({len(positions)} cell(s) in one step): {cells}.")

    cmd_show(state, [])


def cmd_show(state, args):
    grid_width = 32
    min_gap = 1
    max_gap = 2
    min_status_width = len(".x. remaining: nn")
    min_width = grid_width + min_gap + min_status_width
    term_width = get_terminal_size().columns
    gap_width = min(max_gap, max(min_gap, term_width - min_width))
    width = max(min_width, term_width)
    status_width = width - gap_width - grid_width

    grid_lines = state.render().split("\n")

    status_lines = []
    types = ['X', 'T', 'I', 'L', 'D']
    for i, t in enumerate(types):
        remaining = sorted([PIECES.get(n) for n in PIECES_BY_TYPE[t] if n not in state.piece_pos], key=lambda p: p.long)
        status_lines.append(f"\"{t}\" remaining: {len(remaining)}")
        status_lines += wrap_ansi(", ".join([
            "".join([
                get_style_by_role(p.role),
                colorname(p.long, p.color),
                ansi(reset=True),
            ]) for p in remaining
        ]), width=status_width)
        if i < len(types) - 1:
            status_lines.append("")

    if len(status_lines) < len(grid_lines):
        buffer = len(grid_lines) - len(status_lines)
        padding = ceil(buffer / 2)
        status_lines[0:0] = [""] * padding

    for (grid, status) in zip_longest(grid_lines, status_lines):
        print(f"{(grid or ""): <{grid_width + len(grid or "") - len(ANSIString(grid or ""))}}{" "*gap_width}{status or ""}")
    print(_player_str(state))


def cmd_status(state, args):
    print(state.pool_report())
    print()
    filled = len(state.grid)
    print(f"Filled {filled}/45 cells ({45 - filled} remaining). Use 'pieces' for the full roster.")


def cmd_pieces(state, args):
    filt = [a.lower() for a in args]
    role_filter = next((a for a in filt if a in ('fixed', 'constrained', 'free')), None)
    type_filter = next((a.upper() for a in filt if a.upper() in ('X', 'T', 'I', 'L', 'D')), None)
    placed_only = 'placed' in filt
    unplaced_only = 'unplaced' in filt

    for role in (PieceRole.FIXED, PieceRole.CONSTRAINED, PieceRole.FREE):
        if role_filter and role.value != role_filter:
            continue
        items = sorted((s, p) for s, p in PIECES.items() if p.role == role)
        items.sort(key=lambda sp: (sp[1].type, sp[0]))
        shown = []
        for short, pdef in items:
            if type_filter and pdef.type != type_filter:
                continue
            placed = short in state.piece_pos
            if placed_only and not placed:
                continue
            if unplaced_only and placed:
                continue
            where = cell_str(state.piece_pos[short]) if placed else '-'
            shown.append(f"  {ROLE_MARK[role]} {short:4s} {pdef.long:12s} ({pdef.type})  -> {where}")
        if shown:
            print(f"-- {role.value.upper()} ({len(shown)}/{len(items)} shown) --")
            print("\n".join(shown))


def cmd_info(state, args):
    if not args:
        print("Usage: info <cell>")
        return
    pos = parse_cell(args[0])
    print(state.cell_info(pos))


def cmd_options(state, args):
    """Show every still-legal (structural type, orientation) combination at
    an empty cell, grouped by type, ordered within each type by how many
    already-placed neighbors' dangling connections it would complete. This
    is a pure snapshot of the CURRENT pool and CURRENT board -- no search --
    so it's cheap enough to run after every placement."""
    if not args:
        print("Usage: options <cell>")
        return
    pos = parse_cell(args[0])

    if pos in state.grid:
        c = state.grid[pos]
        if c['fixed']:
            print(f"{cell_str(pos)} is a fixed cell ({c['piece']}) -- nothing to place there.")
        else:
            print(f"{cell_str(pos)} already holds {_piece_tag(c['piece'])}. "
                  f"'clear {cell_str(pos)}' first to see fresh options.")
        return

    allowed = allowed_dirs(pos)

    # What's already reaching toward this (still-empty) cell right now?
    incoming = []
    for d in ('N', 'S', 'E', 'W'):
        nb = neighbor(pos, d)
        if nb is not None and nb in state.grid and OPPOSITE[d] in state.grid[nb]['dirs']:
            incoming.append((d, nb))
    if incoming:
        stubs_desc = ", ".join(f"{d} (from {cell_str(nb)})" for d, nb in incoming)
        print(f"{cell_str(pos)}: empty. Incoming connection(s) waiting here: {stubs_desc}")
    else:
        print(f"{cell_str(pos)}: empty. No neighbor currently has a connection pointing here.")

    def match_count(o):
        return sum(1 for d in o if any(d == inc_d for inc_d, _ in incoming))

    any_shown = False
    for t in ('X', 'T', 'I', 'L', 'D'):
        orientations = orientations_for_type(t, allowed)
        if not orientations:
            continue

        free_left = sum(1 for s in FREE_PIECES if FREE_PIECES[s].type == t and s not in state.piece_pos)
        constrained_here = sorted(
            s for s, p in CONSTRAINED_PIECES.items()
            if p.type == t and s not in state.piece_pos and name_position_ok(s, pos)
        )
        if free_left == 0 and not constrained_here:
            continue  # geometrically possible, but nothing left in the pool that could fill it

        any_shown = True
        avail_bits = []
        if free_left:
            avail_bits.append(f"{free_left} free")
        if constrained_here:
            avail_bits.append(", ".join(constrained_here))
        print(f"\n  {t}  ({'; '.join(avail_bits)})")

        scored = sorted(((o, match_count(o)) for o in orientations), key=lambda x: -x[1])
        best_score = scored[0][1]
        best_orientations = [o for o, s in scored if s == best_score]
        unique_best = len(best_orientations) == 1
        for o, score in scored:
            flag = ""
            if score == best_score:
                if unique_best:
                    flag = ("  <- would be auto-inferred" if best_score > 0
                            else "  <- only orientation possible here")
                else:
                    flag = "  <- tied for best (ambiguous)"
            print(f"      {sorted(o)}   ({score}/{len(o)} connection(s) matched){flag}")

    if not any_shown:
        print("\n  Nothing in the current pool can legally go here.")


def cmd_dist(state, args):
    if not args:
        print("Usage: dist <cell>")
        return
    pos = parse_cell(args[0])
    d_c1 = state.bfs_from([parse_cell('C1')])
    d_b8 = state.bfs_from([parse_cell('B8')])
    dc1 = d_c1.get(pos, 'unreachable')
    db8 = d_b8.get(pos, 'unreachable')
    print(f"{cell_str(pos)}: graph distance from C1 = {dc1}, from B8 = {db8}")
    route = state.route_to(pos)
    if route is None:
        print(f"Can't walk there from {cell_str(state.player['pos'])}.")
    else:
        _, steps, bals, path, elev = route
        print(f"Cheapest walk from {cell_str(state.player['pos'])}: {_route_str(path)}, "
              f"{steps} step(s)" + (f", entering bal {bals} time(s)" if bals else "")
              + f"; elevator {elev} afterwards.")


def cmd_steps(state, args):
    if args:
        a = args[0]
        if a[0] in '+-':
            state.set_steps(state.player['steps'] + int(a))
        else:
            state.set_steps(int(a))
    print(_player_str(state))


def cmd_goto(state, args):
    if not args:
        print("Usage: goto <cell>")
        return
    route = state.move_to(parse_cell(args[0]))
    print(f"Walked {_route_str(route[3])}: {route[1]} step(s)"
          + (f", entering bal {route[2]} time(s)" if route[2] else "") + ".")
    print(_player_str(state))


def cmd_at(state, args):
    if not args:
        print("Usage: at <cell>")
        return
    state.set_position(parse_cell(args[0]))
    print(_player_str(state))


def cmd_elevator(state, args):
    if args:
        state.set_elevator(args[0].lower())
    print(_player_str(state))


def cmd_check(state, args):
    print_checks(state)


def cmd_hints(state, args):
    import pipes_advise as adv

    b = adv.budget_status(state)
    print(f"Global connection budget so far: stubs + 2 * loops = {b['used']} "
          f"(at most {b['cap']} in the finished grid).")
    print("(This is a fast LOCAL advisor, not a search -- it can tell you a cell or piece is "
          "definitely stuck, but a cell that looks fine here can still turn out to be a problem "
          "several moves later. Use 'verify' for a real guarantee.)")
    print()

    frontier = adv.frontier_report(state)
    if not frontier:
        print("No dangling connections yet -- nothing to advise on.")
    else:
        print(f"-- {len(frontier)} cell(s) with an existing connection pointing at them --")
        for row in frontier:
            pos, requested = row['pos'], row['requested']
            req_str = ",".join(sorted(requested))
            line = f"  {cell_str(pos):3s} requests {req_str:5s}"
            if row['can_fully_match']:
                line += f"  full match OK with: {','.join(row['can_fully_match'])}"
            else:
                line += "  ** NOTHING left in the pool can fully match here **"
            if row['can_only_partially']:
                line += f"  (would add a stub if using: {','.join(row['can_only_partially'])})"
            print(line)

    print()
    lc = adv.last_chance_report(state)
    unsatisfiable = [x for x in lc if len(x[2]) == 0]
    low = [x for x in lc if 0 < len(x[2]) <= 2]
    if unsatisfiable:
        print("-- ALREADY UNSATISFIABLE --")
        for short, pdef, _ in unsatisfiable:
            print(f"  {short} ({pdef.long}): no valid position left at all.")
    if low:
        print("-- Last chance / running low on room --")
        for short, pdef, candidates in low:
            print(f"  {short} ({pdef.long}): only {len(candidates)} valid position(s) left: "
                  f"{', '.join(cell_str(p) for p in candidates)}")
    if not unsatisfiable and not low:
        print("No positionally-constrained piece is running low on room yet.")


def cmd_verify(state, args):
    nodes = int(args[0]) if len(args) > 0 else 2000000
    seconds = float(args[1]) if len(args) > 1 else 60.0
    default_workers = max(1, os.cpu_count() or 1)
    workers = int(args[2]) if len(args) > 2 else default_workers

    if workers > 1:
        print(f"Running backtracking verification across {workers} worker process(es) "
              f"(node budget={nodes}, time budget={seconds}s)...")
        res = verify_parallel(state, node_budget=nodes, time_budget=seconds, workers=workers)
    else:
        print(f"Running backtracking verification (node budget={nodes}, time budget={seconds}s)...")
        res = verify(state, node_budget=nodes, time_budget=seconds)

    print(f"Result: {res.result}  (nodes explored: {res.nodes}, time: {res.elapsed:.2f}s)")
    if res.note:
        print(res.note)
    if res.result != 'SAT':
        return

    plan = res.plan
    tmp = PuzzleState()
    tmp.grid = res.assignment
    tmp.piece_pos = {c['piece']: pos for pos, c in res.assignment.items()}
    print()
    print(tmp.render())

    if not plan.steps:
        print()
        print("The current grid IS already the full solution -- nothing left to place.")
        return

    state.pending_plan = plan.steps
    print()
    print(f"To reach this solution from the CURRENT grid, place these {len(plan.steps)} piece(s) "
          f"in this order (cheapest walk first; '!' marks step counts below 1):")
    for i, st in enumerate(plan.steps, 1):
        dirs_str = ",".join(sorted(st['dirs']))
        pdef = PIECES[st['piece']]
        walk = f"walk {st['walk']:2d}" if st['walk'] else "       "
        flag = "!" if st['steps_left'] < 1 else " "
        bal = "  (enters bal)" if st['bal_entries'] else ""
        print(f"  {i:2d}. place {cell_str(st['pos']):3s} {dirs_str:5s} {st['piece']} "
              f"from {cell_str(st['source'])}   {walk}  steps left {st['steps_left']:3d}{flag}"
              f"   ({pdef.long}, {pdef.type}){bal}")
    print()
    print(f"Projected steps left at the end: {plan.final_player['steps']}"
          + (f" -- below 1 at the lowest ({plan.lowest_steps}), so you'd need more steps."
             if plan.lowest_steps < 1 else ".")
          + f" bal entered {plan.bal_entries} time(s) on the way.")
    if plan.mir_note:
        print(plan.mir_note)
    print("Type 'apply' to commit all of these to the grid now, or run the place commands yourself.")


def cmd_apply(state, args):
    plan = state.pending_plan
    if not plan:
        print("No pending verify solution to apply. Run 'verify' first (and don't change the "
              "grid in between -- any change invalidates the pending plan).")
        return
    applied = 0
    with state.batch():
        for step in plan:
            try:
                state.place(step['pos'], step['dirs'], step['piece'], step['source'])
                applied += 1
            except Exception as e:
                print(f"Stopped after applying {applied}/{len(plan)} placements: {e}")
                print("(The grid may have changed since 'verify' ran -- run 'verify' again for a fresh plan.)")
                return
    print(f"Applied all {applied} placement(s) from the last verify solution "
          f"(undo reverts all of it in one step).")

    cmd_show(state, [])


def serialize(state):
    data = {'placed': [], 'player': {
        'pos': cell_str(state.player['pos']),
        'steps': state.player['steps'],
        'elevator': state.player['elevator'],
        'bal_entries': state.player['bal_entries'],
    }}
    for pos in state.order:
        c = state.grid[pos]
        data['placed'].append({
            'pos': cell_str(pos),
            'dirs': sorted(c['dirs']),
            'piece': c['piece'],
            'from': cell_str(c['from']),
        })
    return data


def cmd_save(state, args):
    if not args:
        print("Usage: save <file>")
        return
    with open(args[0], 'w') as f:
        json.dump(serialize(state), f, indent=2)
    print(f"Saved to {args[0]}.")


def cmd_load(state, args):
    """Load a saved state. Files saved before placement order was recorded
    have no source cells; their placements are put in a legal order
    automatically, if there is one."""
    if not args:
        print("Usage: load <file>")
        return
    with open(args[0]) as f:
        data = json.load(f)
    placements = []
    for item in data['placed']:
        placements.append((
            parse_cell(item['pos']),
            parse_dirs(" ".join(item['dirs'])),
            resolve_piece(item['piece']),
            parse_cell(item['from']) if item.get('from') else None,
        ))
    with state.batch():
        new_state = PuzzleState()
        new_state.load_placements(placements)
        state.grid = new_state.grid
        state.piece_pos = new_state.piece_pos
        state.order = new_state.order
        pl = data.get('player')
        if pl:
            state.player = {'pos': parse_cell(pl['pos']), 'steps': pl['steps'],
                            'elevator': pl['elevator'], 'bal_entries': pl.get('bal_entries', 0)}
    print(f"Loaded {args[0]} ({len(state.order)} placements).")

    cmd_show(state, [])


DISPATCH = {
    'place': cmd_place, 'p': cmd_place,
    'clear': cmd_clear, 'x': cmd_clear,
    'undo': cmd_undo, 'u': cmd_undo,
    'show': cmd_show, 's': cmd_show,
    'status': cmd_status, 'st': cmd_status,
    'pieces': cmd_pieces, 'cells': cmd_pieces,
    'info': cmd_info, 'i': cmd_info,
    'options': cmd_options, 'o': cmd_options,
    'dist': cmd_dist,
    'steps': cmd_steps,
    'goto': cmd_goto, 'g': cmd_goto,
    'at': cmd_at,
    'elevator': cmd_elevator,
    'check': cmd_check, 'c': cmd_check,
    'hints': cmd_hints,
    'verify': cmd_verify, 'v': cmd_verify,
    'apply': cmd_apply, 'a': cmd_apply,
    'save': cmd_save,
    'load': cmd_load,
}

CONTROL_WORDS = ['help', 'h', '?', 'quit', 'exit', 'q']
COMMAND_WORDS = sorted(set(DISPATCH.keys()) | set(CONTROL_WORDS))
DIRECTION_WORDS = ['N', 'S', 'E', 'W']
CELL_WORDS = [f"{c}{r}" for r in range(1, NROWS + 1) for c in COLS]
FILTER_WORDS = ['fixed', 'constrained', 'free', 'placed', 'unplaced', 'x', 't', 'i', 'l', 'd']
# Fixed pieces (org/zen/gat) can never be manually placed or cleared -- they're
# always pre-placed and rejected outright -- so leave them out of these two
# completion pools rather than ever suggesting a guaranteed-to-fail token.
POOL_PIECE_TOKENS = sorted(
    {short for short, p in PIECES.items() if p.role != PieceRole.FIXED}
    | {p.long for p in PIECES.values() if p.role != PieceRole.FIXED}
)

# Per-command completion: given (a) the list of argument tokens ALREADY fully
# typed (not including the command word, not including the word currently
# being completed) and (b) the live PuzzleState, return the vocabulary to
# offer for the next word. A command not listed here (or a function
# returning []) offers no word-completions for that slot -- e.g. 'verify's
# numeric arguments, or 'save'/'load's filenames, which aren't in any of our
# vocabularies anyway.
_CELL_ONLY_FIRST = lambda prior, state: CELL_WORDS if len(prior) == 0 else []
_NO_ARGS = lambda prior, state: []


def _place_completion(prior, state):
    """`place` takes its cell/directions/piece in ANY order (see
    _classify_place_token), plus an optional "from <cell>". Every category
    that hasn't been given yet stays on the table: the target cell (only
    empty cells something reachable points at), direction words (always --
    more than one can be given), piece names (only unplaced ones), and
    "from". Right after "from", only reachable cells are offered (the
    target's neighbours pointing at it, if the target is known)."""
    import pipes_constraints
    has_cell = has_piece = has_from = False
    target = None
    for i, tok in enumerate(prior):
        if tok.lower() == 'from':
            has_from = True
            continue
        if i > 0 and prior[i - 1].lower() == 'from':
            continue
        kind, val = _classify_place_token(tok)
        if kind == 'cell':
            has_cell = True
            target = val
        elif kind == 'piece':
            has_piece = True
    reachable, active = state.reach()
    if prior and prior[-1].lower() == 'from':
        if target is not None:
            return [cell_str(nb) for d in DIRECTION_WORDS
                    if (nb := neighbor(target, d)) is not None and nb in reachable
                    and OPPOSITE[d] in rules.effective_dirs(state.grid, nb, active)]
        return [cell_str(p) for p in reachable]
    pool = list(DIRECTION_WORDS)
    if not has_from:
        pool.append('from')
    if not has_cell:
        pool += [cell_str(p) for p in pipes_constraints.frontier(state, reachable, active)]
    if not has_piece:
        already_placed = set(state.piece_pos.keys())
        pool += [tok for tok in POOL_PIECE_TOKENS if resolve_piece(tok) not in already_placed]
    return pool


def _clear_completion(prior, state):
    """`clear` can only validly target something that's actually ON the
    board right now and isn't fixed, so completion suggests exactly that set
    -- currently-placed non-fixed cells and pieces, short and long form --
    rather than every cell/piece that exists in the abstract. Also drops
    whatever's already been given as a target earlier in this same command,
    so Tab won't walk you straight into the "already targeted" error."""
    already_given = set()
    for tok in prior:
        try:
            already_given.add(_resolve_clear_target(state, tok))
        except ValueError:
            pass  # an invalid/duplicate prior token shouldn't break completion for the rest
    pool = []
    for pos, c in state.grid.items():
        if c['fixed'] or pos in already_given:
            continue
        pool.append(cell_str(pos))
        pool.append(c['piece'])
        pool.append(PIECES[c['piece']].long)
    return pool


_COMPLETION_SPECS = {
    'place': _place_completion,
    'p':     _place_completion,
    'clear': _clear_completion,
    'x':     _clear_completion,
    'info':  _CELL_ONLY_FIRST,
    'i':     _CELL_ONLY_FIRST,
    'dist':  _CELL_ONLY_FIRST,
    'goto':  _CELL_ONLY_FIRST,
    'g':     _CELL_ONLY_FIRST,
    'at':    _CELL_ONLY_FIRST,
    'steps': _NO_ARGS,
    'elevator': lambda prior, state: ['up', 'down'] if len(prior) == 0 else [],
    'options': _CELL_ONLY_FIRST,
    'o':       _CELL_ONLY_FIRST,
    'pieces': lambda prior, state: FILTER_WORDS,
    'cells':  lambda prior, state: FILTER_WORDS,
    'undo': _NO_ARGS, 'u': _NO_ARGS,
    'show': _NO_ARGS, 's': _NO_ARGS,
    'status': _NO_ARGS, 'st': _NO_ARGS,
    'check': _NO_ARGS, 'c': _NO_ARGS,
    'hints': _NO_ARGS,
    'verify': _NO_ARGS, 'v': _NO_ARGS,
    'apply': _NO_ARGS, 'a': _NO_ARGS,
    'save': _NO_ARGS,
    'load': _NO_ARGS,
    'help': _NO_ARGS, 'h': _NO_ARGS, '?': _NO_ARGS,
    'quit': _NO_ARGS, 'exit': _NO_ARGS, 'q': _NO_ARGS,
}


def _make_completer(state):
    """Tab-completion that knows which command is being typed, inspects the
    arguments already typed (by content, not just count) to decide what's
    still needed, and checks the LIVE state so it only ever suggests things
    that could actually succeed."""
    def completer(text, state_idx):
        line = readline.get_line_buffer()
        begidx = readline.get_begidx()
        before = line[:begidx]
        try:
            tokens = shlex.split(before)
        except ValueError:
            tokens = before.split()  # unbalanced quote while mid-typing -- best effort

        if not tokens:
            pool = COMMAND_WORDS
        else:
            cmd = tokens[0].lower()
            prior_args = tokens[1:]  # already-completed arguments (excludes the word being typed now)
            spec = _COMPLETION_SPECS.get(cmd, _NO_ARGS)
            pool = spec(prior_args, state)

        matches = sorted({w for w in pool if w.lower().startswith(text.lower())}, key=str.lower)
        if state_idx < len(matches):
            return matches[state_idx]
        return None
    return completer


def _setup_readline(state):
    """Best-effort: enables arrow-key editing/history (free once readline is
    imported), persists history across runs, and adds Tab-completion. No-op
    if readline isn't available on this platform."""
    if readline is None:
        return
    try:
        if os.path.exists(HISTORY_FILE):
            readline.read_history_file(HISTORY_FILE)
    except Exception:
        pass
    try:
        readline.set_history_length(2000)
    except Exception:
        pass

    def _save():
        try:
            readline.write_history_file(HISTORY_FILE)
        except Exception:
            pass
    atexit.register(_save)

    try:
        readline.set_completer(_make_completer(state))
        readline.set_completer_delims(' \t\n,')
        # libedit (default readline shim on macOS) uses a different bind syntax
        # than GNU readline.
        if getattr(readline, '__doc__', None) and 'libedit' in readline.__doc__:
            readline.parse_and_bind("bind ^I rl_complete")
        else:
            readline.parse_and_bind("tab: complete")
    except Exception:
        pass


def main():
    state = PuzzleState()
    _setup_readline(state)
    print("Pipes puzzle solver. Type 'help' for commands.")
    while True:
        try:
            line = input("\n> ").strip()
        except (EOFError, KeyboardInterrupt):
            print()
            break
        if not line:
            continue
        try:
            parts = shlex.split(line)
        except ValueError as e:
            print(f"Parse error: {e}")
            continue
        cmd, args = parts[0].lower(), parts[1:]
        if cmd in ('quit', 'exit', 'q'):
            break
        if cmd in ('help', 'h', '?'):
            print(HELP)
            continue
        fn = DISPATCH.get(cmd)
        if fn is None:
            print(f"Unknown command {cmd!r}. Type 'help'.")
            continue
        try:
            fn(state, args)
        except Exception as e:
            print(f"Error: {e}")


if __name__ == '__main__':
    main()
