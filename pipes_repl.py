#!/usr/bin/env python3
import sys
import os
import json
import atexit
import shlex
from pipes_core import (
    parse_cell, cell_str, parse_dirs, cell_type, all_cells, FIXED_CELLS,
    ENTRIES, NAMED_CELLS, COLS, NROWS,
    NAMES_BY_TYPE,
)
from pipes_state import PuzzleState
from pipes_constraints import run_all_checks
from pipes_verify import verify
import textwrap
from itertools import zip_longest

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

HELP = """
Commands:
  place <cell> <dirs> [name]   Place a cell. dirs = combination of N,S,E,W
                                (aliases up/down/left/right/U/D/L/R also work,
                                comma or space separated, e.g. "N,E" or "up right").
                                Optional [name] tags it as a special cell
                                (rm8, gal, stu, gar, pol, lok, pmp, sau, bal,
                                 frz, mir, obs, boi).
                                If <cell> is already occupied (and not one of
                                the fixed cells C1/C9/B8), it is REPLACED: the
                                old occupant is returned to the pool first.
                                Example: place A5 down gar
                                Example: place D4 N,E,S pol
                                Example: place A5 up        (replaces gar with
                                                              a plain L, gar
                                                              goes back to pool)
  clear <cell>                  Remove whatever is placed at <cell> and return
                                it to the pool (fixed cells can't be cleared).
  undo                          Undo the last placement, replacement, or clear.
  show                          Print the grid.
  status                        Show pool counts / named cell placements.
  info <cell>                   Show info about one cell.
  dist <cell>                   Show current graph distance from C1 and B8.
  check                         Run all hard-constraint checks on the CURRENT
                                (possibly partial) grid. Fast, heuristic-only
                                for anything not yet fully determined.
  verify [nodes] [seconds]      Run a real backtracking search to see if the
                                CURRENT partial grid can be completed into a
                                full legal solution. Defaults: 200000 nodes,
                                20 seconds. Reports SAT (shows a witness),
                                UNSAT (provably impossible), or UNKNOWN
                                (budget ran out first).
  save <file>                   Save current state to a JSON file.
  load <file>                   Load state from a JSON file.
  cells                         List all named-cell targets and whether placed.
  help                          Show this text.
  quit / exit                   Leave.

Line editing: arrow keys, Ctrl-A/E, Ctrl-R search, and command history across
sessions all work automatically (via the standard `readline` module). Press
Tab to complete command names, cell references (e.g. C1..E9), direction
words, and special-cell names (gar, rm8, etc).
"""


def print_checks(state, full=False):
    for name, status, msg in run_all_checks(state, full=full):
        print(f"  [{status:9s}] {name:12s} {msg}")


def cmd_place(state, args):
    if len(args) < 2:
        print("Usage: place <cell> <dirs> [name]")
        return
    pos = parse_cell(args[0])
    name = None
    dir_tokens = args[1:]
    if dir_tokens[-1].lower() in NAMED_CELLS:
        name = dir_tokens[-1].lower()
        dir_tokens = dir_tokens[:-1]
    dirs = parse_dirs(" ".join(dir_tokens))
    prev = state.place(pos, dirs, name)
    ct = cell_type(dirs)
    tag = f" named '{name}'" if name else ""
    if prev is not None:
        prev_tag = f" (named '{prev['name']}')" if prev['name'] else ""
        print(f"Replaced {cell_str(pos)}: was {prev['type']} {sorted(prev['dirs'])}{prev_tag}, "
              f"now {ct} {sorted(dirs)}{tag}. Old piece returned to the pool.")
    else:
        print(f"Placed {cell_str(pos)} as {ct} {sorted(dirs)}{tag}.")

    cmd_show(state, [])


def cmd_clear(state, args):
    if not args:
        print("Usage: clear <cell>")
        return
    pos = parse_cell(args[0])
    prev = state.clear(pos)
    tag = f" (named '{prev['name']}')" if prev['name'] else ""
    print(f"Cleared {cell_str(pos)}: was {prev['type']} {sorted(prev['dirs'])}{tag}. Returned to the pool.")

    cmd_show(state, [])


def cmd_undo(state, args):
    pos = state.undo()
    print(f"Undid last change at {cell_str(pos)}.")

    cmd_show(state, [])


def cmd_show(state, args):
    grid_lines = state.render().split("\n")

    status_lines = []
    for t in ['X', 'T', 'I', 'L', 'D']:
        status_lines.append(f"\"{t}\" remaining:")
        status_lines += textwrap.wrap(", ".join([n for n in NAMES_BY_TYPE[t] if n not in state.named_pos]), width=16)
        status_lines.append("")

    for (grid, status) in zip_longest(grid_lines, ([""] * 4) + status_lines):
        print(f"{grid: <34}{status or ""}")


def cmd_status(state, args):
    print(state.pool_report())
    print()
    print("Named placements:")
    for name in NAMED_CELLS:
        if name in state.named_pos:
            print(f"  {name}: {cell_str(state.named_pos[name])}")
        else:
            print(f"  {name}: (not placed)")
    print()
    filled = len(state.grid)
    print(f"Filled {filled}/45 cells ({45 - filled} remaining).")


def cmd_info(state, args):
    if not args:
        print("Usage: info <cell>")
        return
    pos = parse_cell(args[0])
    print(state.cell_info(pos))


def cmd_dist(state, args):
    if not args:
        print("Usage: dist <cell>")
        return
    pos = parse_cell(args[0])
    d_c1 = state.bfs_from([parse_cell('C1')])
    d_b8 = state.bfs_from([parse_cell('B8')])
    dc1 = d_c1.get(pos, 'unreachable')
    db8 = d_b8.get(pos, 'unreachable')
    print(f"{cell_str(pos)}: distance from C1 = {dc1}, distance from B8 = {db8}")


def cmd_check(state, args):
    print_checks(state, full=False)


def cmd_verify(state, args):
    nodes = int(args[0]) if len(args) > 0 else 200000
    seconds = float(args[1]) if len(args) > 1 else 20.0
    print(f"Running backtracking verification (node budget={nodes}, time budget={seconds}s)...")
    res = verify(state, node_budget=nodes, time_budget=seconds)
    print(f"Result: {res.result}  (nodes explored: {res.nodes}, time: {res.elapsed:.2f}s)")
    if res.note:
        print(res.note)
    if res.result == 'SAT':
        tmp = PuzzleState.__new__(PuzzleState)
        tmp.grid = res.assignment
        tmp.named_pos = {}
        for pos, c in res.assignment.items():
            if c['name']:
                tmp.named_pos[c['name']] = pos
        tmp.placed_unnamed = {}
        tmp.history = []
        print()
        print(tmp.render())
        print()
        print("Full-grid constraint check on this witness solution:")
        for name, status, msg in run_all_checks(tmp, full=True):
            print(f"  [{status:9s}] {name:12s} {msg}")


def cmd_cells(state, args):
    for name, ctype in NAMED_CELLS.items():
        where = cell_str(state.named_pos[name]) if name in state.named_pos else "-"
        print(f"  {name:5s} ({ctype})  -> {where}")


def serialize(state):
    data = {'placed': []}
    for pos, c in state.grid.items():
        if c['fixed']:
            continue
        data['placed'].append({
            'pos': cell_str(pos),
            'dirs': sorted(c['dirs']),
            'name': c['name'],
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
    if not args:
        print("Usage: load <file>")
        return
    with open(args[0]) as f:
        data = json.load(f)
    new_state = PuzzleState()
    for item in data['placed']:
        pos = parse_cell(item['pos'])
        dirs = parse_dirs(" ".join(item['dirs']))
        new_state.place(pos, dirs, item['name'])
    state.grid = new_state.grid
    state.named_pos = new_state.named_pos
    state.placed_unnamed = new_state.placed_unnamed
    state.history = new_state.history
    print(f"Loaded {args[0]} ({len(state.history)} placements).")

    cmd_show(state, [])


DISPATCH = {
    'place': cmd_place, 'p': cmd_place,
    'clear': cmd_clear, 'x': cmd_clear,
    'undo': cmd_undo, 'u': cmd_undo,
    'show': cmd_show, 's': cmd_show,
    'status': cmd_status, 'st': cmd_status,
    'info': cmd_info, 'i': cmd_info,
    'dist': cmd_dist,
    'check': cmd_check, 'c': cmd_check,
    'verify': cmd_verify, 'v': cmd_verify,
    'cells': cmd_cells,
    'save': cmd_save,
    'load': cmd_load,
}

CONTROL_WORDS = ['help', 'h', '?', 'quit', 'exit', 'q']
COMMAND_WORDS = sorted(set(DISPATCH.keys()) | set(CONTROL_WORDS))
DIRECTION_WORDS = ['N', 'S', 'E', 'W', 'up', 'down', 'left', 'right', 'U', 'D', 'L', 'R']
CELL_WORDS = [f"{c}{r}" for r in range(1, NROWS + 1) for c in COLS]
NAME_WORDS = sorted(NAMED_CELLS.keys())
ARG_VOCAB = sorted(set(DIRECTION_WORDS + CELL_WORDS + NAME_WORDS), key=str.lower)


def _make_completer():
    """Tab-completion: command names at the start of the line, cell refs /
    direction words / special-cell names anywhere after that."""
    def completer(text, state_idx):
        line = readline.get_line_buffer()
        begidx = readline.get_begidx()
        before = line[:begidx]
        if before.strip() == '':
            pool = COMMAND_WORDS
        else:
            pool = ARG_VOCAB
        matches = [w for w in pool if w.lower().startswith(text.lower())]
        if state_idx < len(matches):
            return matches[state_idx]
        return None
    return completer


def _setup_readline():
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
        readline.set_completer(_make_completer())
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
    _setup_readline()
    state = PuzzleState()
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
