# Pipes puzzle solver (Rust)

A port of the Python version in the parent directory, which it is to replace.

## Run it

```
cargo run --release
```

Tests: `cargo test` (about 20 seconds, most of it the cross-check against the Python version).

Line editing, history (in `~/.pipes_solver_history`), and Tab completion work as in the Python
version.
Completion looks at what's already been typed for each command and at the live grid, and offers
only what could succeed.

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
- `src/save.rs` – the save format, the same JSON as the Python version's.
- `src/repl.rs`, `src/main.rs` – the command line.
- `tests/` – tests, including `crosscheck.rs`, which compares answers against those recorded from
  the Python version.
- `crosscheck/` – scripts which record the Python version's answers, and replay plans made here
  through it, plus a corpus of grids for timing.
- `examples/` – `bench` times feasibility checks during simulated play; `plans` writes plans for
  `crosscheck/check_plans.py`; `probe` searches one grid (from the start, given none).

## Commands

The same as the Python version's; `help` lists them.
Differences:

- Directions are shown as letters in N, E, S, W order (`NES`), rather than as sorted lists.
- Between equally cheap routes, the one leaving the elevator up is taken, since that's never worse;
  the Python version took whichever it found first.
- `verify [nodes] [seconds] [threads]` has no node limit by default, and uses threads, not
  processes.
  Its time limit is shared by every thread, and it reports UNSAT only once the whole search space
  has been covered.

## How the search works

As in the Python version, it searches layouts rather than orders, placing placeholders by type for
pieces without hard rules, and checks a legal order exists once the grid is full.
The pruning is the Python version's (the connection budget and the lower bound on what's still to
come, hopeless order rules, dead regions, and type counts), plus:

- **Joined or apart.**
  Unless the entries are already joined, layouts in which they join and those in which they never
  do are searched separately, the first first.
  Once joined, the cap on stubs + 2 * loops is 1, so nearly every move is forced; while they must
  stay apart, no cell may connect to both graphs.
  Searching both at once wasted a lot of time among hopeless layouts which keep the entries apart.
- **Chessboard balance.**
  Colour the grid like a chessboard: every complete connection joins a black cell and a white one,
  so the connection ends on black cells, less those on white ones, equal the stubs on black cells
  less those on white ones.
  The stubs are limited by the budget, so the pieces still to place have to be shared out between
  the colours to fit.
  All three fixed cells are black.
- **Restarts.**
  The search starts with a series of short runs (the Luby sequence, from 2,000 nodes) which break
  ties at random, using up to half the time; most solutions turn up there far sooner than in one
  long run, which can get lost in a hopeless corner.
  Then a complete run takes the rest of the time.
  A run which finishes inside its limit has covered everything, so it still proves there's nothing
  there.

The mir-as-X pass is gone: activating `mir` never makes the puzzle easier.
A grid where it's already activated is searched with it as an X.

From the empty grid, `verify` takes well under a tenth of a second, plan included
(the Python version took about 30 seconds).
`examples/bench` simulates play with a feasibility check before every placement, the way the
drawing assistant will, on the corpus of 668 grids in `crosscheck/corpus.txt`:

```
cargo run --release --example bench run crosscheck/corpus.txt 1
```

At 1 second per check, every solvable grid there is found within 0.7 seconds, and from 30 cells
on, every check is decided, nearly all within a tenth of a second.
Below 30 cells, 72 of 412 checks are still undecided after a second; given longer, few of those
turn out solvable, so an undecided check most likely means an unsolvable grid.

## Planning

As in the Python version.
