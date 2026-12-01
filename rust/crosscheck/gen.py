"""Record the Python version's answers on random partial grids, for the Rust
port to be checked against (see tests/crosscheck.rs).

Needs a checkout of the Python version (see the readme), given by the
PIPES_PYTHON environment variable:

    PIPES_PYTHON=../pipes-python python3 crosscheck/gen.py [cases] [seed] [verify seconds]

Writes tests/crosscheck.json.
"""
import json
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.environ['PIPES_PYTHON'])

from pipes_core import (  # noqa: E402
    PIECES, POOL_PIECES, DIRS, OPPOSITE, all_cells, allowed_dirs, cell_str, neighbor,
    orientations_for_type, type_slack,
)
from pipes_state import PuzzleState  # noqa: E402
import pipes_rules as rules  # noqa: E402
import pipes_verify  # noqa: E402

TYPES = ('X', 'T', 'I', 'L', 'D')


def dirs_str(dirs):
    return "".join(d for d in "NESW" if d in dirs)


def cells(positions):
    return sorted(cell_str(p) for p in positions)


def frontier(state):
    reachable, active = state.reach()
    out = set()
    for p in reachable:
        for d in rules.effective_dirs(state.grid, p, active):
            nb = neighbor(p, d)
            if nb is not None and nb not in state.grid:
                out.add(nb)
    return sorted(out)


def tidy(s, pos, oris):
    """Orientations which match every filled neighbor exactly: connecting to
    those pointing at `pos`, and not to the others."""
    out = []
    for o in oris:
        ok = True
        for d in DIRS:
            nb = neighbor(pos, d)
            if nb is not None and nb in s.grid:
                if (d in o) != (OPPOSITE[d] in s.grid[nb]['dirs']):
                    ok = False
        if ok:
            out.append(o)
    return out


def random_state(rng, n, neat):
    """Make up to `n` random legal placements; if `neat`, avoid making stubs
    where possible, as real play would."""
    s = PuzzleState()
    for _ in range(n):
        for _attempt in range(200):
            targets = frontier(s)
            if not targets:
                return s
            pos = rng.choice(targets)
            short = rng.choice(s.remaining_pool_pieces())
            oris = orientations_for_type(PIECES[short].type, allowed_dirs(pos))
            if neat and _attempt < 150:
                oris = tidy(s, pos, oris)
            if not oris:
                continue
            dirs = rng.choice(oris)
            sources = s.legal_sources(pos, dirs, short)
            if sources:
                s.place(pos, dirs, short, rng.choice(sources))
                break
    return s


def random_query(rng, s):
    targets = frontier(s)
    empty = [p for p in all_cells() if p not in s.grid]
    if not empty:
        pos = rng.choice(list(s.grid))
    elif targets and rng.random() < 0.7:
        pos = rng.choice(targets)
    else:
        pos = rng.choice(empty)
    if rng.random() < 0.2:
        t = rng.choice(TYPES)
        piece = '?' + t
    else:
        piece = rng.choice(list(POOL_PIECES))
        t = PIECES[piece].type
    if rng.random() < 0.1:
        # Possibly pointing off the grid.
        k = {'X': 4, 'T': 3, 'I': 2, 'L': 2, 'D': 1}[t]
        dirs = frozenset(rng.sample(DIRS, k))
    else:
        oris = orientations_for_type(t, allowed_dirs(pos)) or orientations_for_type(t, frozenset(DIRS))
        dirs = rng.choice(oris)
    nbs = [nb for d in DIRS if (nb := neighbor(pos, d)) is not None]
    source = rng.choice(nbs)
    reachable, active = s.reach()
    probs = rules.placement_problems(s.grid, reachable, active, pos, dirs, piece, source)
    return {'pos': cell_str(pos), 'dirs': dirs_str(dirs), 'piece': piece,
            'source': cell_str(source), 'legal': not probs}


def random_layout(rng, s):
    """The grid plus random extra cells, as a layout to order."""
    layout = {p: dict(c) for p, c in s.grid.items()}
    unused = [x for x in POOL_PIECES if x not in s.piece_pos]
    rng.shuffle(unused)
    empty = [p for p in all_cells() if p not in layout]
    rng.shuffle(empty)
    extra = []
    for pos in empty[:rng.randint(1, max(1, min(len(empty), 12)))]:
        for short in list(unused):
            oris = [o for o in orientations_for_type(PIECES[short].type, allowed_dirs(pos))
                    if rules.static_ok(short, pos, o)]
            if oris:
                dirs = rng.choice(oris)
                layout[pos] = {'dirs': dirs, 'type': PIECES[short].type, 'piece': short,
                               'fixed': False}
                unused.remove(short)
                extra.append({'pos': cell_str(pos), 'dirs': dirs_str(dirs), 'piece': short})
                break
    res = rules.find_order(layout)
    return {'extra': extra, 'ok': res.ok, 'stuck': cells(res.stuck)}


def case(rng, n, verify_seconds):
    neat = rng.random() < 0.6
    s = random_state(rng, n, neat)
    reachable, active = s.reach()
    b = rules.budget(s.grid)
    slack = type_slack(s.grid, s.piece_pos)
    out = {
        'neat': neat,
        'placed': [{'pos': cell_str(p), 'dirs': dirs_str(s.grid[p]['dirs']),
                    'piece': s.grid[p]['piece'], 'from': cell_str(s.grid[p]['from'])}
                   for p in s.order],
        'player': {'pos': cell_str(s.player['pos']), 'steps': s.player['steps'],
                   'elevator': s.player['elevator'], 'bal_entries': s.player['bal_entries']},
        'reachable': cells(reachable),
        'active': cells(active),
        'budget': {k: b[k] for k in ('stubs', 'loops', 'cap', 'joined', 'mir_active')},
        'type_slack': [[slack[t]['legal_cells'], slack[t]['unplaced']] for t in TYPES],
        'queries': [random_query(rng, s) for _ in range(40)],
    }
    routes = []
    for elevator in ('up', 'down'):
        r = rules.routes_from(s.grid, s.player['pos'], elevator, reachable, active)
        for dest in sorted(reachable, key=lambda p: (p[1], p[0])):
            best = rules.best_route(r, dest)
            routes.append({'elevator': elevator, 'dest': cell_str(dest),
                           'route': None if best is None else [best[0], best[1], best[2]]})
    out['routes'] = routes
    out['orders'] = [random_layout(rng, s) for _ in range(3)]
    if verify_seconds:
        start = time.time()
        res = pipes_verify.verify(s, node_budget=10 ** 9, time_budget=verify_seconds)
        elapsed = time.time() - start
        mir_x = False
        if res.result == 'SAT':
            mir_x = res.plan.mir_note is not None
        out['verify'] = {'result': res.result, 'seconds': round(elapsed, 3), 'mir_x': mir_x}
    return out


def main():
    n_cases = int(sys.argv[1]) if len(sys.argv) > 1 else 60
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    verify_seconds = float(sys.argv[3]) if len(sys.argv) > 3 else 10
    rng = random.Random(seed)
    cases = []
    for i in range(n_cases):
        n = rng.choice((rng.randint(0, 40), rng.randint(20, 40), rng.randint(28, 42)))
        cases.append(case(rng, n, verify_seconds))
        v = cases[-1].get('verify', {})
        print(f"{i + 1}/{n_cases}: {len(cases[-1]['placed'])} placed (neat {cases[-1]['neat']}), verify {v.get('result')} "
              f"in {v.get('seconds')} s", file=sys.stderr)
    path = os.path.join(HERE, 'tests', 'crosscheck.json')
    with open(path, 'w') as f:
        # One case per line.
        f.write('[\n' + ',\n'.join(json.dumps(c, separators=(',', ':')) for c in cases) + '\n]\n')


if __name__ == '__main__':
    main()
