# Pipes puzzle solver

An interactive solver for a 5×9 grid-filling puzzle.
It started as a Python program; this is its Rust replacement.
The Python version is in the history, up to the patch "Add the command line, and a readme".

## Run it

```
cargo run --release
```

Tests: `cargo test` (about 20 seconds, most of it the cross-check against answers recorded from the
Python version).

Line editing, history (in `~/.pipes_solver_history`), and Tab completion work out of the box.
Completion looks at what's already been typed for each command and at the live grid, and offers
only what could succeed.
For `place`, that's empty cells something reachable points at, unplaced pieces, direction words,
and `from` (followed by the reachable cells pointing at the target);
for `clear`, only what's on the board.

## Files

- `src/geom.rs` – positions, directions, cell types, and bitboards: 45 cells fit in a `u64`, so
  sets of cells, flood fills, and neighbour sets are a few shifts.
- `src/pieces.rs` – the piece registry and position rules.
- `src/grid.rs` – a grid of placed cells, live or hypothetical, with bitboards of the connections
  in each direction.
- `src/rules.rs` – the placement-order rules: whether a single placement is legal, reachability
  (including `mir` activation), finding a legal placement order for a layout, walking routes and
  fast travel, and the connection budget.
- `src/state.rs` – the live state: placements in order with their sources, the player's position,
  steps, and elevator, and undo history.
- `src/search.rs` – the search behind `verify`.
- `src/plan.rs` – turns a solved layout into a walk-and-place plan, and chooses which piece goes
  where among interchangeable ones.
- `src/checks.rs` – the status checks behind `check`, and the advice behind `hints`.
- `src/render.rs` – drawing the grid.
- `src/save.rs` – the save format.
- `src/exits.rs` – exit types (which list of floorplans a draft draws from, by the cell and side).
- `src/rarity.rs` – the draw state (day, Veteran Mode, Room 46, counters, flags, rarity
  overrides) and what follows from it: each slot's rarity odds, deck search order and sizes,
  rooms blocked for the day, and each room's rarity at the start of the day.
- `src/repl.rs`, `src/main.rs` – the command line.
- `data/draw_data.json` – data on how draws work (rarities, decks, filters, special draws, exit
  lists), from datamining posts, a wiki, and a spreadsheet; so far only `src/rarity.rs` uses it.
  `tests/draw_data.rs` checks it against the piece registry and the hard rules.
- `tests/` – tests, including `crosscheck.rs`, which compares answers with those recorded from the
  Python version.
- `crosscheck/` – scripts which recorded the Python version's answers and replayed plans made here
  through it (see below), the Python rarity resolver with its recorder, and a corpus of grids for
  timing.
- `examples/` – `bench` times feasibility checks during simulated play; `plans` writes plans for
  `crosscheck/check_plans.py`; `probe` searches one grid (from the start, given none).

## The piece registry

Each of the 45 cells is a named piece with a three-letter short code and a long alias
(`gar` / `garage`); `place` and `clear` accept either, case-insensitively.
Roles are fixed (`ent` at C1, `fou` at B8, and `ant` at C9), constrained, and free;
roles only affect how pieces are drawn.
Which pieces have rules is in `src/rules.rs` and `src/pieces.rs`.
A test checks the roster still has 1 X, 8 T, 7 I, 12 L, and 14 D pool pieces.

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
Directions are shown as letters in N, E, S, W order, as in `NES`.

Rules checked at placement time, with reasons given if a placement is refused:

- position rules: `rm8` in row 8; `gar` in A4–A8; `mir` off the edges; `boi` not in rows 1 or 9;
- `gar` points right or down;
- `rm8` can only be placed with key 8, picked up on first walking into `gal` (placing `gal`
  isn't enough), and its other connection must be to the right of the way you walked in;
- `lok`, `pmp`, and `sau` can only be placed once `pol` is in the grid;
- `boi`'s connection immediately counter-clockwise of its gap can't be the one placed from, and in
  columns A and E it can't be placed from the column inside (B or D);
- in B1, D1, B9, and D9 (beside `ent` and `ant`), `uti` can only be placed from the side; in B1
  and D1, `pmp` only from above; in B9 and D9, `sau` only from below;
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
Between equally cheap routes, the one leaving the elevator up is taken, since that's never worse.

The first time you walk into `spr`, you get as many steps as there are filled cells, the fixed ones
and `spr` itself included; that's added automatically.
Running out of steps ends the game, except on the step into `spr`, which may take them to 0; a walk
which runs out on the way to `spr` gets no bonus.
Other steps picked up are recorded with `pickup`.
Walking into `gal` picks up key 8, a special item needed to place `rm8` (and not one of the keys
counted with `res`); the status line says whether you have it.


`rot` is an X as far as the rules and the search go, but at any moment it can only be walked into
through two adjacent sides, an L.
Standing in it, you can turn it freely, so you can leave by (or place from) any side; it stays
as you leave it.
So routes only enter `rot` through its open sides, and leave it open towards the way out and, if
that's next to it, the way they came in, so the way back stays open.
When placing it, give its L as offered, which must include the side it's placed from:
`place D5 rot NE`.
Without one, only that side is taken to be open; the planner assumes the same of a `rot` it
places, since the other side is random.
`check` warns if `rot`'s open sides leave placed cells you can't walk to from where you are.

- `steps [n | +n | -n]` – show, set, or adjust the step count (other things can add steps).
- `goto <cell>` – walk somewhere.
- `at <cell>` – say where you are, without spending anything.
- `elevator [up | down]` – show or set the elevator.
- `pickup <what> <steps>` – record steps picked up, from `lunch` (`din`'s lunch box), `dinner`,
  `pan`, `obs`, `lok`, `mir`, or `other`; or from `spr`, if its bonus wasn't picked up
  automatically.
  `pickups` lists them.
- `res [<resource> <n | +n | -n> ...]` – show, set, or adjust resource counts (dice, coins, gems,
  keys, and stars), as in `res gems 5 keys +1`, and whether you have the bracelet, as in
  `res bracelet yes`.
  Gems paid for pieces, and for rotating them, are taken off when placing; otherwise the counts
  are only updated by you, so may be out of date.
  They help weigh choices, but never rule anything out.
- `rot [L]` – show or correct the sides `rot` can be walked into through: an L like `NE`, or one
  side if the other isn't known.
- `dist <cell>` – the cheapest walk there, and graph distances from C1 and B8.

### Other commands

- `show`, `status`, `pieces [filters]`, `info <cell>` – look at things.
- `options <cell>` – every type and orientation still possible in an empty cell, given the pool.
- `check` – progress, the connection budget, rule pieces still to place and how much room they
  have, and the soft preferences so far.
- `hints` – quick local advice: what could fully match each cell with something pointing at it,
  and which constrained pieces are running out of room.
  Necessary conditions only, not a proof.
- `verify [nodes] [seconds] [threads]` and `apply` – see below.
- `save <file>`, `load <file>` – JSON, including order, sources, the player, `rot`'s open sides,
  the steps picked up, and resource counts (with the bracelet).
  Older files without sources load in a legal order if there is one.
- `help` lists everything.

## Drafting

Drafting fills one cell: standing in a cell, you commit to an empty one it points at, and the
draft is complete when a piece is placed there.
Each draft has at least one draw: three options, each with an orientation which can be rotated
clockwise, through the legal ones, for a gem each (free when drafting from `rot`).
Redraws are sometimes possible.
Some pieces cost gems, paid on committing to one (`place`), unless you have the bracelet; a draw
may offer pieces you can't afford.
`att` and `tro` have had their costs axed (in the game this tool is set up for), so they're free.
`rm8` is never drawn: it's placed with key 8, from `gal`, used at a locked edge pointing into
row 8.
So `draw` won't take it, and when it could go in the drafted cell, `draft` says to `place rm8` if
the edge is locked.
Whether an edge is locked isn't modelled yet.

The cells worth drafting at next are numbered on the grid, and listed under it, from a quick plan
(a `verify` of up to a second, made again whenever something changes).
A `!` marks those where it matters: the plan has a piece there with a priority of 2 or more, or
with hard rules of its own.
`draft` says more about them.

```
draft C5
draw boi:nes, stu
place stu
```

`draft C5` starts a draft at C5, from the cell you're in if that points at it, or else the
cheapest one to walk to (or `draft C5 from C4`).
It says what would keep the grid solvable there and what wouldn't, by type and orientation, and
for pieces with hard rules of their own; for each type, it names the pieces of note still in the
pool.
Pieces without hard rules are interchangeable as far as solvability goes, so a check per type and
orientation covers them all.
Each check takes up to a second, shared out between threads; one undecided by then is most likely
unsolvable.

`draw` records a draw's options and advises on them.
An option is a piece with its orientation as offered, as in `boi:nes`; the connection back to the
cell drafted from can be left out, and so can the orientation if only one is possible.
`other` is a piece outside the 45, and missing options are `other`.
Options are separated by spaces, commas, or both.
For each option, it says what it costs, and whether it keeps the grid solvable as offered, and
rotated (with the gems that costs), and recommends one: of those keeping the grid solvable which
you can afford by your counts, the one with the highest priority, less a weight per gem spent; or,
if none does, a redraw, saying how by your counts.
Gems are scarcer early, so a gem counts as 2 steps of priority up to 15 cells filled, falling
evenly to 1 at 35.
Gems are also kept for the next 2 needed pieces which cost them (by the quick plan's order, then
by priority; the advice says what's left for them): each gem spent which leaves too few for them
counts 3 steps more.
So rotating, or a piece of little use, is avoided when the gems are needed for those, but is still
advised if nothing else keeps the grid solvable.
With the bracelet, pieces cost nothing, nothing is kept back, and a gem (now only for rotating)
counts half a step.

`obs` is worth fishing for: while it's still to place, and an L in the drafted cell could keep the
grid solvable, the advice is to redraw unless `obs` is offered, or something of priority 2 or
more (`cck` or `gar`), also saying what to take if you can't.
When steps are critically low (you have fewer than 5, or the quick plan expects to go below 5
within its next 3 placements; further ahead, plans are too pessimistic, not counting on pickups),
it fishes for `obs` first (its cheap redraws make fishing for steps easier next time), and then
for pieces which give steps, or could: `spr`, `pan`, `din`, `lok`, and `pol`.
Below 3, it's only the latter.
Then, unless one is offered (the first in that order, if several are), it's a redraw whatever
else is.
In either case, only pieces still to place which could keep the grid solvable in the drafted cell
are fished for, and only with the gems to pay for them.
Dice aren't kept back: any redraw advised is worth one.

While drafting, `place` takes the drafted cell and cell drafted from, so `place stu` is enough;
a piece from the last draw takes its orientation as drawn unless given.
`draft cancel` drops a draft, as a correction; undo also works.
The draft, with its draws, is saved.

## `verify` and `apply`

`verify` searches for a way to complete the current grid (defaults: no node limit, 60 seconds, and
a thread per CPU, all sharing the time limit).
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
(`rm8`, `gal`, `gar`, `pol`, `lok`, `pmp`, `sau`, `mir`, `boi`, and `uti`).
Every other piece is interchangeable with others of its type as far as hard rules go, so the
search places a placeholder ("some D") and the planner decides identities afterwards (see
"Planning").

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
  with no entry and nothing left open, or `gal` only reachable through `rm8` (since key 8 is
  needed first).
  Once the entries are joined (and so the grid is a tree), pieces with a rule on the side they're
  placed from (`rm8`, `boi`, `pmp`, `sau`, `uti`) must also suit the side they join through.
- **Chessboard balance.**
  Colour the grid like a chessboard: every complete connection joins a black cell and a white one,
  so the connection ends on black cells, less those on white ones, equal the stubs on black cells
  less those on white ones.
  The stubs are limited by the budget, so the pieces still to place have to be shared out between
  the colours to fit.
  All three fixed cells are black.
- **Dead regions and type counts.**
  A connected region with no entry and nothing left open is dead; so is a type with more pieces
  left than cells which could hold it.

Unless the entries are already joined, layouts in which they join and those in which they never
do are searched separately, the first first.
Once joined, the cap is 1, so nearly every move is forced; while they must stay apart, no cell may
connect to both graphs.

The search starts with a series of short runs (the Luby sequence, from 2,000 nodes) which break
ties at random, using up to half the time; most solutions turn up there far sooner than in one
long run, which can get lost in a hopeless corner.
Then a complete run takes the rest of the time.
A run which finishes inside its limit has covered everything, so it still proves there's nothing
there.
With several threads, the complete run's first choices are shared out between them.

The split, the balance check, and the restarts only help together; the commit adding them has the
measurements.

`mir` is searched as a plain D: activating it never makes the puzzle easier, since it costs
connections and makes loops.
A grid where it's already activated is searched with it as an X.

From the empty grid, `verify` takes well under a tenth of a second, plan included
(the Python version took about 30 seconds).
`examples/bench` simulates play with a feasibility check before every placement, the way the
drafting assistant will, on the corpus of 668 grids in `crosscheck/corpus.txt`:

```
cargo run --release --example bench run crosscheck/corpus.txt 1
```

At 1 second per check, every solvable grid there is found within 0.7 seconds, and from 30 cells
on, every check is decided, nearly all within a tenth of a second.
Below 30 cells, 72 of 412 checks are still undecided after a second; given longer, few of those
turn out solvable, so an undecided check most likely means an unsolvable grid.

### Planning

Pieces have priorities: how many extra steps a plan will walk to place one sooner, or, if
negative, later.

| Pieces | Steps |
| --- | --- |
| `obs` (allows redraws) | 3 |
| `cck` (what it holds), `gar` and `rm8` (tight rules) | 2 |
| `lab` | 1.5 |
| `uti` (makes `gar` more useful); `spr`, `par`, and `clo` (not blue); `boi`, `pmp`, and `sau` (constrained positions) | 1 |
| `pol` and `gal` (prerequisites) | 0.5 |
| `frz` | −1 |
| `lok` (better once `cnf` exists) | −2 |

The table is `plan::priority`.
Priorities count in full with at least 30 steps left, and less in proportion with fewer.

The planner simulates the player: at each point it walks to the cheapest legal placement, less
its priority (for a placeholder, the highest of the pieces it could still become), and holds `mir`
back until nothing else is possible.
It makes 200 such plans: two without noise, with priorities in full and ignored, and the rest
with random noise added to walking costs and priorities counted in full, in part, or not at all.
It keeps the best by: least shortfall below 1 step, then fewest `bal` entries, then
high-priority pieces placed earliest, then most steps left.
So priorities don't cost steps a plan can't afford, if another plan can avoid it.
Plans are sensible, not optimal.

Of the steps there are to pick up, plans only count on `spr`'s, and only once `spr` is placed,
since until then it's just some I as far as the search goes.
Its bonus grows as the grid fills, so it's kept in reserve: a walk which would take steps below 1
goes by way of `spr` first, if that leaves more.
Walks which happen to pass through it pick it up anyway.
Likewise, without key 8, `rm8` is placed after a walk by way of `gal`, unless the walk passes
through it anyway; the plan says so.

Then it decides identities for the placeholders: `bal` to an I cell the plan never walks into (or
the one entered least and latest), `frz` to the D cell nearest `sau`, and the rest by priority,
the earliest cells of each type to the highest-priority pieces (so `obs`, then `lab`, to the
earliest L cells).
Then it makes the same placements again with the real pieces, so `spr`'s bonus is counted where
it's picked up.

## Soft preferences

Reported by `check`, and used by the planner and when choosing identities, but never enforced:

- `obs` as early as possible (ideally one of the first), then `lab`;
- `mir` as late as possible;
- `bal` never entered (its far end dangling, or connected from elsewhere), or else entered once,
  late;
- `frz` near `sau`, or else late.

## The cross-check

`tests/crosscheck.json` holds the Python version's answers on 100 random partial grids, and
`tests/crosscheck.rs` checks this version gives the same ones.
The scripts which recorded them, and replayed plans made here through the Python state, need a
checkout of the Python version; point `PIPES_PYTHON` at it:

```
git worktree add ../pipes-python "$(git log --format=%H -1 --grep='^Add the command line, and a readme')"
PIPES_PYTHON=../pipes-python python3 crosscheck/gen.py
cargo run --release --example plans 20 | PIPES_PYTHON=../pipes-python python3 crosscheck/check_plans.py
```

`tests/draw_state.json` likewise holds the Python rarity resolver's answers on 522 draw states,
and `tests/rarity.rs` checks `src/rarity.rs` against them.
The resolver is in this repository, so recording them again needs no checkout:

```
python3 crosscheck/draw_state_gen.py
```
