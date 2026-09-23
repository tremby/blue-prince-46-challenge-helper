# Pipes Puzzle Solver (interactive REPL)

## Run it

```
python3 pipes_repl.py
```

No dependencies beyond the Python 3 standard library.

### Line editing

Arrow keys (left/right to edit, up/down for command history), Ctrl-A/E,
Ctrl-R reverse search, and Tab-completion all work out of the box on
Linux/macOS via the standard `readline` module -- no setup needed. Command
history also persists across sessions in `~/.pipes_solver_history`.

Tab-completion is context-aware AND state-aware: for each command, it looks
at what's *already been typed* (not just how many arguments) and at the
*live grid*, offering only what's still relevant and likely to succeed.
`place`'s arguments can come in any order (see below), so its completion just
tracks which categories are still missing -- cell references are offered
until one's given, piece names until one's given, and direction words always
(more than one can be given) -- while also checking the board: the 3 fixed
cells are never offered as targets (place always rejects them, unlike an
ordinary occupied cell, which IS a valid target since place replaces it), the
3 fixed pieces are never offered (can't be manually placed), and a piece
that's already placed somewhere else is never offered (placing a duplicate
always fails). `clear` only suggests cells and pieces that are actually *on
the board* right now and not fixed -- an empty cell or an unplaced piece can
never be a valid clear target -- and drops whatever's already been given as
a target earlier in the same command. `info`/`dist` never offer anything past their one
argument, and `pieces` only offers its filter words. Commands that take no
arguments (`undo`, `show`, `apply`, ...) don't clutter Tab with irrelevant
suggestions
either.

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

## Order-independent `place`

`place`'s three kinds of argument -- a cell reference, one or more directions,
and a piece name -- can be given in any order, not just `<cell> <dirs>
<piece>`. Each argument is classified by what it looks like, not by its
position:

- **Cell reference**: exactly 2 characters, a column letter followed by a
  digit (e.g. `A5`). Case-insensitive.
- **Piece name**: resolves via the piece registry (a short code or long
  alias). Never 2 characters, so it can't be confused with a cell reference.
- **Direction**: one of `N`/`S`/`E`/`W` (case-insensitive), including a
  comma-joined or compact-letter combination in a single argument (`N,E` or
  `NE`).

There's an import-time sanity check in `pipes_core.py` guaranteeing no piece
name (short or long) collides with a direction letter, so this classification
is never genuinely ambiguous for whatever roster is loaded -- if you swap in
your real roster and accidentally give a piece the single-letter name `n`,
`s`, `e`, or `w`, you'll get a clear assertion error at startup rather than
silent misbehavior.

Validation happens after classifying every argument: `place` reports
specifically what's wrong (no cell given, no direction given, more than one
piece name given, a token that isn't recognized as any of the three, etc.)
rather than a generic usage error, and -- like a normal placement -- nothing
is applied to the grid unless the whole command is valid.

## Inferring the direction

The direction argument can be left out entirely -- `place A5 gar` instead of
`place A5 S gar` -- whenever it's determinable from what's already on the
board. `_infer_orientation()` enumerates every geometrically valid
orientation for that piece's structural type at that position (e.g. a D
piece has one direction, an I piece has one of two opposite pairs, and so
on, filtered by which directions don't point off the grid there), and scores
each one by how many of its directions match an already-placed neighbor's
existing dangling connection. If exactly one orientation achieves the
highest score, that's the one used -- and the placement message says so,
naming which neighbor(s) it connects to. This one rule covers both of the
cases you'd expect:

- **Only one orientation actually connects to what's there.** A single
  matching stub is enough to pin down a D piece's one direction, or to break
  the tie between an I piece's two axis choices, etc.
- **Only one orientation is geometrically possible at all**, independent of
  any neighbor -- e.g. an I piece on the leftmost column can only ever be
  N/S, since E/W would need a connection off the edge of the grid. This
  falls out of the same rule for free: with only one candidate orientation
  to begin with, it's trivially the unique highest scorer even if its score
  is zero.

If more than one orientation ties for the highest score -- including a tie
at zero, when nothing nearby connects to it and more than one orientation is
still geometrically possible -- `place` doesn't guess: it reports the tie
and lists the tied candidates so you can specify one explicitly. Nothing is
ever placed on an ambiguous inference.

## Commands

Type `help` inside the REPL for the full list. The core ones:

```
place <cell> <piece> [dir...]  e.g. place A5 S gar
                                e.g. place S gar A5         (same thing --
                                cell/directions/piece can come in ANY ORDER;
                                each argument is recognized by what it looks
                                like -- see "order-independent place" below)
                                e.g. place A5 S garden      (same thing -- short
                                code or long alias, case-insensitive)
                                e.g. place D4 N,E,S pol
                                e.g. place A5 gar           (direction omitted
                                -- inferred from the board when unambiguous;
                                see "inferring the direction" below)
                                The piece is required on every placement --
                                every cell has an identity, including the free
                                ones. Use 'pieces' to browse what's available.
                                If <cell> already holds a piece, it's REPLACED
                                -- the old piece is returned to the pool first.
clear [target...]               Remove one or more pieces and return them to
                                the pool. Each target is EITHER a cell
                                reference (e.g. A5) OR a piece name, short or
                                long (e.g. gar / garden) -- mix and match
                                freely, in any number, in one call. With NO
                                arguments, clears the ENTIRE grid (fixed cells
                                kept). Validates every target before touching
                                anything, so a bad target anywhere aborts the
                                whole command with nothing cleared. Whether
                                it's one cell or the whole board, one `undo`
                                reverts it all as a single step.
                                e.g. clear A5
                                e.g. clear A5 gar B2 nibend
                                e.g. clear             (wipes everything)
undo                            Reverts the last change as a single step --
                                including a whole `apply` or multi-target/
                                clear-everything `clear`, no matter how many
                                cells it touched.
show                            ASCII-render the grid
status                          pool counts by type: free remaining, constrained
                                placed/pending
pieces [filters...]             browse the roster -- filter by role
                                (fixed/constrained/free), type letter (x/t/i/l/d),
                                or placed/unplaced, in any combination.
                                '#' marks fixed, '*' marks constrained, free
                                pieces are unmarked.
info <cell>
options <cell>                  For an EMPTY cell: every still-legal (type,
                                orientation) combination given the current
                                pool, grouped by type, ordered by how many
                                existing neighbor connections each would
                                complete. Flags the orientation `place` would
                                auto-infer, and flags a tie as ambiguous. No
                                search -- a cheap snapshot of the board and
                                pool, safe to run after every placement.
dist <cell>                     BFS distance from C1 and from B8, on the CURRENT graph
check                           run all hard-constraint checks now (fast, heuristic)
hints                            Fast LOCAL advice across the whole board, not a
                                search: for every cell with an existing connection
                                pointing at it, which piece types could fully
                                match it versus only partially (spending part of
                                the global stub budget); and which positionally-
                                constrained pieces (rm8/gar/mir/boi) are running
                                low on valid positions or already have none left.
                                See "hints vs verify" below for what this can and
                                can't guarantee.
verify [nodes] [seconds]        real backtracking search to try to complete the rest --
                                on SAT, prints an ordered list of place commands to get
                                there from here, not just "yes it's possible"
apply                           commit the step list from the last successful verify
                                straight to the grid, as a single undoable step
save <file> / load <file>       JSON snapshot of your placements
```

## `hints` vs `verify`

Both `options` and `hints` are built on `pipes_advise.py`, which is deliberately **not** a
search: everything in it runs in time roughly proportional to the number of placed/unplaced
cells (geometry checks, remaining-pool counts, simple position counting), never exponential in
the remaining board, so it's cheap enough to run after every single placement. The tradeoff for
that speed is that these are all *necessary*-condition checks, not proof: `hints` can tell you
with certainty that nothing left in the pool fully matches a given stub, or that a
positionally-constrained piece has zero valid cells left -- those are hard facts, not guesses.
What it *can't* do is certify that a cell which looks perfectly fine right now won't turn out to
be a problem several placements later -- that deeper, sufficient-condition reasoning is exactly
what the exponential search in `verify` is for. Think of `hints` as a cheap early-warning system
you can lean on constantly, and `verify` as the real guarantee you reach for once the board (or
your confidence) needs it.

Directions are `N`, `S`, `E`, `W` only (case-insensitive), comma- or space-separated,
e.g. `place C3 N,E lnk` or `place C3 NE lnk`.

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

## How `verify` is optimized

Several layers, roughly in order of how much they matter:

**Reduced duplicated effort:**
- `allowed_dirs(pos)` and `orientations_for_type(ctype, allowed)` are pure functions of tiny, fixed
  inputs (45 positions; ~9 distinct edge/corner direction-sets × 5 types) but were being freshly
  recomputed — including an `itertools.combinations` call — on every single domain query. They're
  now `@lru_cache`d, so each distinct input is computed once, ever.
- Which CONSTRAINED pieces can even legally sit at a given position (`name_position_ok`, filtered by
  type) doesn't depend on search state at all, so it's precomputed once at import time into
  `_STATIC_CANDIDATES` rather than re-scanned against all 13 constrained pieces on every domain query.
- The MRV variable-selection loop was calling `domain_for()` on the winning cell *twice* — once while
  ranking it against the other candidates, then again after picking it, needlessly redoing the same
  work. Fixed to reuse the first computation.
- Leaf-level validation (`run_all_checks`) now supports short-circuiting on the first failing check
  instead of always running all 9 checks to completion — most failing leaves fail on connectivity,
  which is checked first, so this skips the other 8 in the common case. (The REPL's own `check` /
  witness-display calls still run every check, since you want to *see* every status there.)

**Stronger pruning ("prune impossible branches"):** the original pruning only asked "can this one
cell ever gain a matched edge at all?" — which misses a small *cluster* of cells that are jointly
sealed off (each has a matched edge to another member of the cluster, so neither looks "isolated"
individually) but the cluster as a whole has no entry and no remaining open direction to grow
through. `any_dead_component_nearby()` generalizes the check to the whole connected component after
each placement: flood-fill outward through complete connections only, and if that component contains
no entry and none of its members has an unfilled neighbor left to grow into, the branch is dead —
detected immediately rather than only once the whole board is filled in and the final connectivity
check finally runs. (I confirmed this catches cases the old single-cell check missed — see the
sealed-2-cell-pair example I tested directly.)

**Search from the entries outward, not from an arbitrary cell:** every one of the 45 cells must end
up connected to an entry, so the search now restricts *which cell to fill next* to the actual
dangling ends of the network — unfilled cells that some already-placed, entry-connected cell has
already declared (but not yet matched) a direction toward (`compute_frontier` / `_derive_frontier`).
Previously, MRV would happily go fill in a highly-constrained cell on the far side of the board
before it had any established link to either entry, potentially spending a lot of search effort on
a region that later turns out to be unreachable anyway. Restricting to the frontier means every
placement immediately either extends the real network or gets caught by the dead-component check —
there's no way to build disconnected islands. Two things make this affordable rather than trading
one bottleneck for another:
- `entry_reach` (the set of cells currently reachable from an entry) is maintained *incrementally* —
  extended by a cheap, size-bounded flood-fill after each placement and rolled back exactly on
  backtrack — rather than recomputed via a full-board BFS on every node like the earlier version did.
- Full-board MRV (scanning every remaining cell's domain to catch one that just became impossible)
  is now only re-triggered at the specific moment a free-piece type's pool hits zero — the only
  moment some *other*, non-frontier cell's domain could newly become empty — instead of unconditionally
  on every node.

One consequence is dramatic enough to demonstrate directly: if the entry-connected network becomes
fully sealed (every declared direction from every entry-reachable cell is either matched or points at
another already-decided cell) while cells remain unfilled elsewhere, that's now detected as an
instant, zero-search proof of `UNSAT` — no backtracking needed at all, since placed orientations never
change once set. I tested this directly: a hand-built board where C1 and B8 are each boxed into a
6-cell dead island came back `UNSAT` in 0 search nodes and effectively 0 time, on both `verify` and
`verify_parallel`. The honest tradeoff is that the per-node cost is a bit higher now (component
flood-fills instead of O(1) neighbor checks), so raw nodes/sec is somewhat lower than the pre-frontier
version — but the search finds real answers (or proves impossibility) in dramatically fewer total
nodes for anything where connectivity is the binding constraint, which is the whole puzzle.

**Global stub/loop connection-count budget (your derivation):** the pool's total declared
connections across all 45 cells is fixed at 89 (1×4 [X] + 11×3 [T, 8 pool + 3 fixed] + 7×2 [I] +
12×2 [L] + 14×1 [D]). Each complete connection consumes 2 of these declared "ends", so at most
⌊89/2⌋ = 44 complete connections can ever exist — at least 1 declared direction is always left
unmatched (a "stub"). A connected spanning structure over 45 nodes needs ≥44 edges as one graph or
≥43 as two (V − k, and k can't exceed 2 since a 3rd component would have no entry). Combined with
the 44-edge cap: one graph → exactly 44 edges, 0 loops, exactly 1 stub; two graphs → either 43 edges
(0 loops, 3 stubs) or 44 edges (1 loop in one of the two, 1 stub). So across the whole board, total
loops is always ≤1 and total stubs is always exactly 1 or 3 — never 0, 2, or ≥4.

Both counts are monotonic during search — a confirmed stub or loop never un-confirms, since
orientations never change once placed — so `count_stubs_and_loops()` initializes the running totals
once (from whatever's already on the board: just the 3 fixed cells, a partially-filled REPL session,
or one pre-applied root move in the parallel path), and `stub_and_loop_deltas()` cheaply computes how
many *new* stubs/loops each candidate placement would add (using the same component-flood-fill
machinery already in place for the frontier/dead-component tracking, via the standard
edges − nodes + components identity for the loop count). The moment either running total would
exceed its cap, the branch is rejected immediately — and if the *starting* grid already violates the
budget (say, from earlier REPL placements), `verify`/`verify_parallel` prove `UNSAT` in zero search
nodes before even beginning.

I verified this rigorously before trusting it: unit tests of the counting/delta functions against
hand-built grids (including a case where a single placement closes multiple loops at once), a
differential test that temporarily asserted the incrementally-maintained counters matched a full
recount from scratch at *every single node* of two real searches (including backtracking, and the
multi-process path) with zero mismatches, and an instrumented run showing this check firing roughly
5× more often than the existing dead-component check over the same search — real, substantial
pruning power, not a marginal addition.

**Memoization:** true state memoization (a transposition table keyed on board state) isn't a good

fit here — the state space of "which specific piece sits where" is astronomically large and branches
essentially never revisit the same state, so a hash table would cost more than it'd ever save. What
*is* memoized is the small set of pure geometric facts above (orientations, allowed directions,
per-position piece eligibility), which really do get queried with the same inputs over and over.

**Parallelization:** `verify_parallel()` (wired into the REPL's `verify` command — see below) splits
the search at the root: each candidate for the single most-constrained empty cell defines a fully
independent subtree, so each one runs in its own OS process via `concurrent.futures.ProcessPoolExecutor`.
Python's GIL makes threads useless for CPU-bound work like this, so this uses real separate processes.
If one process finds SAT, the result returns immediately (already-running sibling processes aren't
forcibly killed — Python can only cancel futures that haven't started yet — so they may keep running
briefly in the background, but this doesn't affect correctness). If the root cell has more candidates
than there are workers, the per-branch time/node budget is divided by the number of sequential rounds
needed, so `verify 200000 20 4` still takes roughly 20 seconds total rather than silently scaling up
to `ceil(candidates / workers) × 20s`. The tradeoff: dividing an already-fixed budget across more
branches than you have workers means each branch gets *less* time than a single-process run would
give it, so `UNKNOWN` becomes more likely than a straight `UNSAT` in that regime — parallelism buys
wall-clock speed, most usefully when the root cell's candidate count is roughly the worker count or
fewer.

*(Honest caveat: I benchmarked all of this in a sandbox with exactly 1 CPU core, where spawning
multiple worker processes can only add overhead, not speed things up — I confirmed the multiprocessing
plumbing itself works correctly there (real processes spawn, results come back, budgets are honored),
and separately unit-tested the SAT/UNSAT/UNKNOWN aggregation logic directly against fabricated
results so it doesn't depend on genuinely parallel hardware to verify. On your actual multi-core
machine, `verify`'s default worker count is `os.cpu_count()`, and you should see a real wall-clock
speedup roughly proportional to how many of the root cell's candidates get spread across your cores.)*

**What none of this changes:** the fundamental point from before still holds — full-grid connectivity
is a tight global constraint, and a nearly-empty board has a genuinely enormous search space. These
optimizations make each unit of search faster and prune more aggressively, and parallelism adds real
wall-clock throughput on real hardware, but none of it turns an inherently exponential search into a
fast one from scratch. `verify` remains most useful once a good chunk of the board is already filled
in by hand, per the "solve outward" workflow.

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
