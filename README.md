# Pipes Puzzle Solver (interactive REPL)

## Run it

```
python3 pipes_repl.py
```

No dependencies beyond the Python 3 standard library.

### Line editing

Arrow keys (left/right to edit, up/down for command history), Ctrl-A/E,
Ctrl-R reverse search, and Tab-completion (command names, cell references,
direction words, piece names — both short codes and long aliases) all work
out of the box on Linux/macOS via the standard `readline` module -- no setup
needed. Command history also persists across sessions in
`~/.pipes_solver_history`.

On stock Windows Python, `readline` isn't in the standard library; the script
falls back gracefully (everything still works, you just won't get history
persistence or Tab-completion -- though the Windows console/Terminal usually
provides its own basic arrow-key editing regardless). `pip install
pyreadline3` gets you the full experience there too, if you want it.

## Files

- `pipes_core.py` — grid geometry, directions, cell-type logic, and the **piece registry**: every
  one of the 45 cells is a named `PieceDef` (short code + long alias + structural type + role).
- `pipes_state.py` — the mutable puzzle state: placements, undo history, per-piece bookkeeping, the
  complete-connection graph (matched edges), BFS/distance/component queries, ASCII rendering.
- `pipes_constraints.py` — one checker function per constrained piece (rm8, gal, stu, gar, pol,
  bal, mir, boi, ...) plus global connectivity, each returning `SAT` / `VIOLATED` / `PENDING` with a
  human-readable reason.
- `pipes_verify.py` — a backtracking solver that tries to complete the *current* partial grid into
  a fully valid solution, respecting the pool and every hard constraint.
- `pipes_repl.py` — the interactive command line.

## The piece registry

Every one of the 45 cells is a distinct, named **piece**, in one of three roles:

- **FIXED** (3: `ent`/entrance-hall=C1, `fou`/foundation=B8, `ant`/antechamber=C9) — pre-placed, permanent
  position and orientation, not drawn from the pool. `ent` and `fou` are the two walk-graph
  entries.
- **CONSTRAINED** (13: `rm8`, `gal`, `stu`, `gar`, `pol`, `lok`, `pmp`, `sau`, `bal`, `frz`, `mir`,
  `obs`, `boi`) — pool pieces with a dedicated hard-constraint check in `pipes_constraints.py`.
- **FREE** (29) — the remaining pool pieces. No constraint of their own; any legal
  position/orientation is fine.

Every piece has a unique 3-letter short code and a longer alias (e.g. `gar` / `garden`), and
`place`/`clear` accept either, case-insensitively. **The roster in `pipes_core.py` right now is a
placeholder** — I invented plausible names and long aliases for the 29 free pieces (and for the 3
fixed cells, and long aliases for the 13 constrained ones, since the original spec only gave short
codes for those) matching the puzzle's required type distribution (1 X / 8 T / 7 I / 12 L / 14 D
pool pieces). Swap in your real roster by editing the `_FIXED` / `_CONSTRAINED` / `_FREE` lists
near the top of `pipes_core.py` — everything downstream (state, constraints, verifier, REPL,
completer) only depends on the shape of the `PIECES` dict, not on the specific names in it, so
replacing that block is enough. There's a sanity assertion at import time that the roster's type
counts still match the puzzle spec (1/8/7/12/14), so a typo there fails loudly instead of silently
producing a broken pool.

## Commands

Type `help` inside the REPL for the full list. The core ones:

```
place <cell> <dirs> <piece>    e.g. place A5 down gar
                                e.g. place A5 down garden   (same thing -- short
                                code or long alias, case-insensitive)
                                e.g. place D4 N,E,S pol
                                The piece is now REQUIRED on every placement --
                                every cell has an identity, including the free
                                ones. Use 'pieces' to browse what's available.
                                If <cell> already holds a piece, it's REPLACED
                                -- the old piece is returned to the pool first.
clear <cell>                    Remove whatever's at <cell> and return it to
                                the pool. (Fixed cells can't be cleared or
                                replaced.)
undo                            Reverts the last place, replace, or clear --
                                including restoring whatever a replace/clear
                                overwrote, in order.
show                            ASCII-render the grid
status                          pool counts by type: free remaining, constrained
                                placed/pending
pieces [filters...]             browse the roster -- filter by role
                                (fixed/constrained/free), type letter (x/t/i/l/d),
                                or placed/unplaced, in any combination.
                                '#' marks fixed, '*' marks constrained, free
                                pieces are unmarked.
info <cell>
dist <cell>                     BFS distance from C1 and from B8, on the CURRENT graph
check                           run all hard-constraint checks now (fast, heuristic)
verify [nodes] [seconds]        real backtracking search to try to complete the rest --
                                on SAT, prints an ordered list of place commands to get
                                there from here, not just "yes it's possible"
apply                           commit the step list from the last successful verify
                                straight to the grid
save <file> / load <file>       JSON snapshot of your placements
```

Directions accept `N,S,E,W` or `up/down/left/right` (or `U/D/L/R`), comma- or space-separated,
e.g. `place C3 N,E lnk` or `place C3 up right link`.

## `verify`'s output is actionable, not just a verdict

On `SAT`, `verify` doesn't just show the finished grid — it diffs the witness solution against
your *current* grid and prints the specific `place <cell> <dirs> <piece>` commands for exactly the
cells you haven't filled in yet, ordered by graph distance from the entries (so working through the
list top-to-bottom feels like the same "solve outward" process, just handed to you instead of
worked out by hand). Type `apply` right after and it commits every one of those placements in one
shot; or copy/paste/adapt the individual `place` lines yourself if you'd rather place them one at a
time and reconsider as you go.

The plan is tied to the exact grid state it was computed against: any `place`, `clear`, or `undo`
in between invalidates it (silently, at the state level), so `apply` will refuse and tell you to
run `verify` again rather than risk applying a plan that no longer matches what's on the board.

## Performance note on `verify` and free pieces

Free pieces are interchangeable — no constraint ever looks at *which* free D-cell is where, only
that some D-cell is there. So the backtracking search in `pipes_verify.py` deliberately does **not**
branch on free-piece identity: while searching, it only tracks "a free piece of type D goes here"
(a placeholder), and only after a full solution's shape is found does it do one cheap pass assigning
real, distinct free-piece ids to those placeholder cells (this is also what `verify`'s printed step
list reflects — the actual ids you'd type). Branching on identity during the search itself would
multiply the search space by roughly `9!` for no benefit, since any assignment of the 9 free D
pieces to 9 D-shaped cells is equally valid. Constrained and fixed pieces are still tracked by real
identity throughout the search, since checks depend on exactly which one they are.

## `check` vs `verify` — read this

- **`check`** is instant and purely local: it evaluates each constraint against whatever is placed
  right now. Anything not yet determinable (a named cell not yet placed, a path that could still
  open up later) is reported as `PENDING`, not as a false pass or fail. Only things that are
  *already* structurally impossible (e.g. a cell that's orphaned and has no unfilled neighbor left
  to ever connect through) are reported `VIOLATED` early. Use this after every placement — it's
  cheap and will catch mistakes immediately.

- **`verify`** is a real search: it tries to fill in every remaining empty cell with real pool
  pieces (respecting orientation, the pool's finite counts, and *every* hard constraint including
  full-grid connectivity) and tells you:
  - **SAT** — here's an actual full completion (shown, plus the step-by-step `place` commands to
    reach it and an `apply` shortcut), which passed every hard-constraint check.
  - **UNSAT** — the search space was *fully* explored within budget: no completion exists from
    this partial state. You should undo/rethink your last few placements.
  - **UNKNOWN** — the node/time budget ran out before the search finished either way. This is not
    a "no," it's "couldn't tell in time." Increase the budget (`verify 2000000 60`) or, more
    effectively, place a few more cells yourself to narrow the search before asking again.

  **Performance note:** the full-grid connectivity requirement (every one of the 45 cells must be
  reachable from an entry) is a tight global constraint, and from a nearly-empty board the search
  space is enormous — `verify` will very likely return `UNKNOWN` rather than a fast SAT/UNSAT. It
  gets dramatically more tractable the more you've already placed by hand, which fits the
  "solve outward from the entries" workflow you described: place a ring of cells, `check`, and
  periodically `verify` with a modest budget as a sanity pass; save the big-budget `verify` runs
  for when most of the board is already filled and you want a real guarantee, or when you want to
  confirm a specific near-final state is actually completable.

## Modeling notes / interpretation calls

A few of the rules required picking a concrete interpretation; documented here so you can push
back if I read something differently than you intended:

- **rm8's rotate-CW rule**: for each of rm8's two connections independently, I check whether it leads
  (via a complete connection, and then any path at all -- not necessarily the shortest -- that doesn't
  pass back through rm8 itself) to *some* entry. If **only one** of the two connections has such a
  path, that one is "the" entry side, and the rule is enforced: the direction of travel when walking
  in through that door (i.e. the opposite of the door's own compass label), rotated 90° clockwise,
  must equal rm8's other connection. If **both** connections independently reach an entry (rm8 sits
  on a loop/bridge between two entry-connected paths), the rule isn't binding -- there's more than
  one way to first arrive, so no single orientation is forced. If **neither** connection reaches an
  entry yet, the result is `PENDING` until the board is more complete (or `VIOLATED` once the grid is
  full and it's still disconnected -- that's really the general connectivity constraint kicking in).
- **"Reachable without passing through X"** (gal/rm8, pol/lok/pmp/sau): implemented exactly as you
  specified — BFS from either entry with the named cell(s) removed as a node from the graph
  entirely (can't be an intermediate hop, but can still be an endpoint itself elsewhere).
- **boi's arrival rule**: checked as an existence condition — at least one of the two *allowed*
  directions must be a complete connection to a neighbor that is itself connected to an entry.
  I don't require it to be the *shortest* path, just *a* path, per your confirmation.
- **stu's distance-3 rule**: measured strictly within C1's own BFS tree (not the union with B8's
  component), per your clarification.
- **bal ↔ D cell, or both-sides-reach-an-entry**: satisfied by *either* of two branches. Branch 1
  (the original rule): a complete connection directly to a D cell, on either side — mere grid
  adjacency doesn't count. Branch 2: both of bal's two connections independently reach *some* entry
  (same entry, different entries, or paths that later merge — all fine), via a path that doesn't
  double back through bal itself. That last part matters: if one side of bal dead-ends into a branch
  whose *only* route back to anything is through bal, that side doesn't count, even if the other side
  reaches an entry easily — I check this by running the entry-reachability search with bal's own
  position removed from the graph, so a dead-end branch is correctly seen as cut off rather than
  "reachable by going back through bal."

## Soft preferences (not enforced by `check`/`verify`)

These are only "nice to have" per the spec and are **not** hard-checked: lok/pmp/sau being farther
than pol from a shared entry path, bal being far from any entry, frz being close to sau, mir being
far from any entry, obs being a "medium" distance from an entry, and a single connected graph being
preferred over two. `verify`'s witness solution is the *first* one the search happens to find that
satisfies all the hard constraints — it is not optimized for these soft goals. If you want, I can
add a scoring/ranking mode later that reports these distances for a candidate solution, or biases
the search toward better soft-constraint scores.
