# Pipes Puzzle Solver (interactive REPL)

## Run it

```
python3 pipes_repl.py
```

No dependencies beyond the Python 3 standard library.
Tests: `python3 -m unittest test_pipes` (about half a minute, most of it one full solve).

### Line editing

Arrow keys, Ctrl-A/E, Ctrl-R reverse search, and Tab completion work out of the box on Linux and
macOS via the standard `readline` module.
Command history persists across sessions in `~/.pipes_solver_history`.
On stock Windows Python, `readline` isn't available and the REPL works without it;
`pip install pyreadline3` adds it.

Tab completion looks at what's already been typed for each command and at the live grid, and
offers only what could succeed.
For `place`, that's empty cells something reachable points at, unplaced pieces, direction words,
and `from` (followed by the reachable cells pointing at the target);
for `clear`, only what's on the board.

## Files

- `pipes_core.py` – grid geometry, directions, cell types, and the piece registry.
- `pipes_rules.py` – the placement-order rules: whether a single placement is legal, reachability
  (including `mir` activation), finding a legal placement order for a layout, walking routes and
  fast travel, and the global connection budget.
  Shared by everything below.
- `pipes_state.py` – the live state: placements in order with their source cells, the player's
  position, steps, and elevator, undo history, and rendering.
- `pipes_constraints.py` – the status checks behind `check`.
- `pipes_advise.py` – the quick local advice behind `hints` and `options`.
- `pipes_verify.py` – the backtracking search behind `verify`.
- `pipes_plan.py` – turns a solved layout into a walk-and-place plan, and chooses which piece goes
  where among interchangeable ones.
- `pipes_repl.py` – the interactive command line.
- `test_pipes.py` – tests.

## The piece registry

Each of the 45 cells is a named piece with a three-letter short code and a long alias
(`gar` / `garage`); `place` and `clear` accept either, case-insensitively.
Roles are FIXED (`ent` at C1, `fou` at B8, and `ant` at C9), CONSTRAINED, and FREE;
roles only affect how pieces are drawn.
Which pieces have rules is in `pipes_rules.py`.
An import-time assertion checks the roster still has 1 X, 8 T, 7 I, 12 L, and 14 D pool pieces.

## Placing pieces

The grid grows outwards from the entries (`ent` and `fou`).
A piece goes in an empty cell, placed from a reachable neighbour with a connection pointing at that
cell, and must connect back to it.
It may complete connections to other neighbours too, reachable or not.
The player starts in `ent` with 60 steps and the elevator up, and must be standing in the source
cell to place from it, so `place` walks there first by the cheapest route (fast travel included),
spending steps.
Placing costs nothing.

```
place C2 NS gal
place C8 rm8 from B8
```

The cell, directions, piece, and `from <cell>` can come in any order: each argument is recognized
by what it looks like (cell references are exactly two characters, piece names never are, and
directions are `N`, `S`, `E`, and `W`, alone or combined as in `NE` or `N,E`).
Leave out `from` and the source is the cell you're standing in, if that works, or else the
cheapest one to walk to.
Leave out the directions and they're inferred: among orientations that could be placed legally
right now, the one matching the most neighbouring connections; on a tie you're asked to choose.

Rules checked at placement time, with reasons given if a placement is refused:

- position rules: `rm8` in row 8; `gar` in A4–A8; `mir` off the edges; `boi` not in rows 1 or 9;
- `gar` points right or down;
- `rm8` can only be placed once `gal` is in the grid, and its other connection must be to the
  right of the way you walked in;
- `lok`, `pmp`, and `sau` can only be placed once `pol` is in the grid;
- `boi`'s connection immediately counter-clockwise of its gap can't be the one placed from;
- `mir` is a dead end until it's accessed via dangling connections pointing at its opposite side
  and at one other side, from reachable cells; from then on it acts as an X, including its fourth
  side being something to place from.

`clear` returns pieces to the pool, but only if every later placement could still have been made
without them (possibly from a different source); otherwise it names the cells which would be
stranded.
It doesn't refund steps.
`undo` reverts the last command, including position, steps, and the elevator.

### Steps and walking

Walking a complete connection costs a step.
Fast travel: `fou` to `ent` costs 4, needs the elevator up, and leaves it down; `ent` to `fou`
costs 3 and leaves it up.
With `gar` and `uti` both placed: `gar` to or from `ent` costs 3; `gar` to `fou` costs 4 and leaves
the elevator up; `fou` to `gar` costs 5, needs it up, and leaves it down.

Routes avoid walking into `bal` (each entry is counted as 30 steps when choosing a route, though
only real steps are spent), and entries into `bal` are counted separately.

- `steps [n | +n | -n]` – show, set, or adjust the step count (other things can add steps).
- `goto <cell>` – walk somewhere.
- `at <cell>` – say where you are, without spending anything.
- `elevator [up | down]` – show or set the elevator.
- `dist <cell>` – the cheapest walk there, and graph distances from C1 and B8.

### Other commands

- `show`, `status`, `pieces [filters]`, `info <cell>` – look at things.
- `options <cell>` – every type and orientation still possible in an empty cell, given the pool.
- `check` – progress, the connection budget, rule pieces still to place and how much room they
  have, and the soft preferences so far.
- `hints` – quick local advice: what could fully match each cell with something pointing at it,
  and which positionally-restricted pieces are running out of room.
  Necessary conditions only, not a proof.
- `verify [nodes] [seconds] [workers]` and `apply` – see below.
- `save <file>`, `load <file>` – JSON, including order, sources, and the player.
  Older files without sources load in a legal order if there is one.

## `verify` and `apply`

`verify` searches for a way to complete the current grid (defaults: 2,000,000 nodes, 60 seconds,
and as many worker processes as CPUs).
It reports SAT with a plan, UNSAT if there's provably no completion, or UNKNOWN if the budget ran
out first.

The plan lists each placement in order, with the cell to place it from, the walk to get there, and
the steps left afterwards, flagged with `!` below 1.
Plans projecting below 1 are shown, not rejected, since steps can be added along the way.
If the plan relies on `mir` activated as an X, it says so; the step counts don't include walking
into `mir` from its two other sides to activate it.
`apply` commits the plan as one undoable step; any change to the grid in between invalidates it.

### How the search works

It searches layouts, not orders.
At each node it fills one cell on the frontier (an empty cell some entry-reachable cell points
at), choosing the cell with the fewest viable candidates.
When the grid is full, it checks a legal placement order exists, with a greedy pass that places
anything legal until stuck.
That's complete, because placing a cell never makes another unplaceable: every rule only gets
easier to satisfy as the grid fills up.

Only pieces with a hard rule of their own keep their identity during the search
(`rm8`, `gal`, `gar`, `pol`, `lok`, `pmp`, `sau`, `mir`, and `boi`).
Every other piece is interchangeable with others of its type as far as hard rules go, so the
search places a placeholder ("some D") and `pipes_plan` decides identities afterwards, from the
plan: `obs` then `lab` to the earliest L cells, `bal` to an I cell the plan never walks into (or
the one entered least and latest), `uti` to the earliest D cell (opening `gar`'s fast travel
sooner), and `frz` to the D cell nearest `sau`.

Pruning, roughly in order of importance:

- **Connection budget.**
  The 45 cells have 89 connection ends between them (92 with `mir` activated as an X).
  With E complete connections, S stubs (dangling ends), L loops, and k graphs (1 or 2):
  S = ends − 2E and L = E − 45 + k, so S + 2L = 2k − 1 exactly (2k + 2 with `mir` as an X).
  Stubs and loops only ever increase as cells are added, so a branch dies as soon as S + 2L
  exceeds the cap.
  Once the entries join, k = 1 and the cap is 1: the finished grid is a tree with one stub.
- **A lower bound on what's still to come.**
  Each empty cell next to filled cells has some neighbours pointing at it and some not; the
  cheapest piece still available leaves at least some mismatches (stubs), or loops.
  Those costs are counted against filled neighbours only, so they add up to a lower bound on what
  the rest of the grid must add.
  Candidates costing more than their cell's minimum plus the remaining slack are dropped before
  choosing which cell to branch on, which turns most choices into forced moves.
- **Order rules already hopeless,** e.g. `rm8` whose only valid source side leads to a region
  with no entry and nothing left open, or `gal` only reachable through `rm8`.
  Once the entries are joined (and so the grid is a tree), `rm8` and `boi` must also suit the
  side they join through.
- **Dead regions and type counts.**
  A connected region with no entry and nothing left open is dead; so is a type with more pieces
  left than cells which could hold it.

`mir` is searched as a plain D first, with the tighter budget; only if that's UNSAT is it searched
as an activated X, once per position and orientation.

From an empty grid a solution takes about 30 seconds on one core.

`verify` with several workers splits the search at the root cell, one process per candidate.
Budgets are shared out so the total time stays close to what was asked for; with more candidates
than workers, each gets less time than a single process would, so UNKNOWN is more likely.

### Planning

The planner simulates the player: at each point it walks to the cheapest legal placement, prefers
an L while `obs` is still to place (by up to 3 steps), and holds `mir` back until nothing else is
possible.
It makes 200 such plans, all but the first with random noise added to walking costs, and keeps the
best by: least shortfall below 1 step, then fewest `bal` entries, then earliest `obs`, then most
steps left.
Plans are sensible, not optimal.

## Soft preferences

Reported by `check`, and used by the planner and when choosing identities, but never enforced:

- `obs` as early as possible (ideally one of the first), then `lab`;
- `mir` as late as possible;
- `bal` never entered (its far end dangling, or connected from elsewhere), or else entered once,
  late;
- `frz` near `sau`, or else late.
