"""
Turn a solved layout into a concrete plan: which order to place the
remaining cells in, which cell to place each from, how the player walks
between them, and what that costs in steps.

The layout may contain solver placeholders ('?L' etc.) for pieces which are
interchangeable as far as hard rules go. Their real identities are chosen
here, from the plan, to suit the soft preferences:
  - obs, then lab, go to the earliest-placed L cells;
  - bal goes to an I cell the plan never walks into, if there is one (or
    else the one entered least, and latest);
  - uti goes to the earliest-placed D cell, since once it and gar are both
    placed there are more fast-travel links;
  - frz goes to the D cell with the shortest walk from sau, ties going to
    the later-placed one;
  - every other placeholder gets any remaining piece of its type.

Planning is greedy: at each point, among all placements currently legal,
walk to the cheapest one (bal entries counted as rules.BAL_ENTRY_WEIGHT
steps), preferring L cells while obs is still to place (by up to
OBS_EARLY_BONUS steps), and holding mir back until nothing else can be
placed. Several plans are made this way, the later ones with random
noise added to the walking costs, and the best kept (see plan_score). This
gives a sensible plan, not necessarily a step-optimal one.
"""
import random
from collections import defaultdict

from pipes_core import PIECES, FREE_PIECES, POOL_PIECES, cell_str
import pipes_rules as rules

# Pieces whose identity is chosen by this module to suit the preferences.
SOFT_PIECES = ('obs', 'lab', 'bal', 'frz', 'uti')

# How many extra steps the plan will walk to place an L (to become obs)
# sooner, while obs is still to place.
OBS_EARLY_BONUS = 3


class Plan:
    def __init__(self, steps, layout, final_player, mir_note=None):
        # Each step is a dict: pos, dirs, piece, source, walk (route steps),
        # bal_entries (on the walk), path, steps_left (after the walk).
        self.steps = steps
        self.layout = layout
        self.final_player = final_player
        self.mir_note = mir_note

    @property
    def lowest_steps(self):
        return min((s['steps_left'] for s in self.steps), default=self.final_player['steps'])

    @property
    def bal_entries(self):
        return sum(s['bal_entries'] for s in self.steps)


def _simulate(grid, player, layout, todo, rng=None, noise=0.0):
    """Greedy walk-and-place simulation. Returns (steps, final player), or
    None if it gets stuck (meaning the layout has no legal order). With
    `rng`, up to `noise` random extra steps are added to each option's cost,
    to explore other plans."""
    grid = dict(grid)
    player = dict(player)
    todo = list(todo)
    obs_done = any(c['piece'] == 'obs' for c in grid.values())
    steps = []
    while todo:
        reachable, active = rules.reach(grid)
        routes = rules.routes_from(grid, player['pos'], player['elevator'], reachable, active)
        best = None
        for pos in todo:
            cell = layout[pos]
            for src in rules.legal_sources(grid, reachable, active, pos, cell['dirs'], cell['piece']):
                route = rules.best_route(routes, src)
                if route is None:
                    continue
                is_mir = cell['piece'] == 'mir'
                weight = route[0] + (rng.uniform(0, noise) if rng else 0)
                if not obs_done and cell['piece'] == '?L':
                    weight -= OBS_EARLY_BONUS
                key = (is_mir, weight, pos[1], pos[0])
                if best is None or key < best[0]:
                    best = (key, pos, src, route)
        if best is None:
            return None
        _, pos, src, (weight, walk, bals, path, elev) = best
        player['pos'] = src
        player['elevator'] = elev
        player['steps'] -= walk
        player['bal_entries'] = player.get('bal_entries', 0) + bals
        cell = dict(layout[pos], **{'from': src})
        grid[pos] = cell
        todo.remove(pos)
        if cell['piece'] in ('obs', '?L'):
            obs_done = True
        steps.append({'pos': pos, 'dirs': cell['dirs'], 'piece': cell['piece'], 'source': src,
                      'walk': walk, 'bal_entries': bals, 'path': path,
                      'steps_left': player['steps']})
    return steps, player


def _walk_entries(steps, pos):
    """How many times the plan's walks enter `pos`, and the first step at
    which that happens."""
    count = 0
    first = None
    for i, st in enumerate(steps):
        for p, how in st['path'][1:]:
            if p == pos:
                count += 1
                if first is None:
                    first = i
    return count, first


def plan_score(sim, layout):
    """Lower is better: first how far steps fall below 1 at the lowest,
    then entries into bal, then how late the first L (obs) is placed, then
    (more steps left being better) the final step count."""
    steps, final_player = sim
    lowest = min((st['steps_left'] for st in steps), default=final_player['steps'])
    first_l = next((i for i, st in enumerate(steps) if layout[st['pos']]['piece'] == '?L'),
                   len(steps))
    return (max(0, 1 - lowest), sum(st['bal_entries'] for st in steps), first_l,
            -final_player['steps'])


def make_plan(state_grid, player, layout, tries=200, seed=0):
    """Plan the placement of every cell in `layout` not yet in `state_grid`,
    starting from `player` ({'pos', 'steps', 'elevator', 'bal_entries'}).
    Returns a Plan with real piece identities, or None if no legal order
    exists."""
    layout = {p: dict(c) for p, c in layout.items()}
    placed = {c['piece'] for c in state_grid.values()}
    todo = [p for p in layout if p not in state_grid]
    order_index = {}

    # First pass: plan with placeholders, to decide where bal and uti go.
    first = _simulate(state_grid, player, layout, todo)
    if first is None:
        return None
    steps, _ = first
    order_index = {st['pos']: i for i, st in enumerate(steps)}
    if 'uti' not in placed:
        ds = sorted((p for p in todo if layout[p]['piece'] == '?D'), key=order_index.get)
        if ds:
            layout[ds[0]]['piece'] = 'uti'
    if 'bal' not in placed:
        candidates = [p for p in todo if layout[p]['piece'] == '?I']
        if candidates:
            def bal_key(p):
                count, first_entry = _walk_entries(steps, p)
                return (count, -(first_entry if first_entry is not None else len(steps)),
                        -order_index[p])
            layout[min(candidates, key=bal_key)]['piece'] = 'bal'

    # Second pass: re-plan knowing where bal and uti are, so walks avoid bal
    # and use gar's fast-travel links; keep the best of several tries.
    best = _simulate(state_grid, player, layout, todo)
    if best is None:
        return None
    rng = random.Random(seed)
    for _ in range(tries - 1):
        cand = _simulate(state_grid, player, layout, todo, rng, noise=rng.choice((1, 2, 4, 8)))
        if cand is not None and plan_score(cand, layout) < plan_score(best, layout):
            best = cand
    steps, final_player = best
    order_index = {st['pos']: i for i, st in enumerate(steps)}

    # obs, then lab, to the earliest L cells.
    early_ls = sorted((p for p in todo if layout[p]['piece'] == '?L'), key=order_index.get)
    for short in ('obs', 'lab'):
        if short not in placed and early_ls:
            layout[early_ls.pop(0)]['piece'] = short

    # frz to the D cell nearest sau (by walking), ties to the later one.
    if 'frz' not in placed:
        ds = [p for p in todo if layout[p]['piece'] == '?D']
        sau = next((p for p, c in layout.items() if c['piece'] == 'sau'), None)
        if ds:
            full = {p: dict(c) for p, c in layout.items()}
            dist = _walk_distances(full, sau) if sau is not None else {}
            far = len(layout) + 1
            layout[min(ds, key=lambda p: (dist.get(p, far), -order_index[p]))]['piece'] = 'frz'

    # Everything else: any remaining piece of the right type.
    available = defaultdict(list)
    used = placed | {c['piece'] for c in layout.values()}
    for short, pdef in POOL_PIECES.items():
        if short not in used and short not in SOFT_PIECES and short not in rules.HARD_RULE_PIECES:
            available[pdef.type].append(short)
    for short in SOFT_PIECES:
        if short not in used:
            available[PIECES[short].type].append(short)
    for t in available:
        available[t].sort(reverse=True)
    for p in todo:
        piece = layout[p]['piece']
        if rules.is_placeholder(piece):
            layout[p]['piece'] = available[piece[1]].pop()

    for st in steps:
        st['piece'] = layout[st['pos']]['piece']

    mir_note = None
    mir_pos = next((p for p, c in layout.items() if c['piece'] == 'mir'), None)
    if mir_pos is not None:
        _, active = rules.reach(layout)
        if mir_pos in active:
            mir_note = ("This plan uses mir activated as an X. The step counts don't include "
                        "walking into mir from its opposite side and one other side to activate it.")
    return Plan(steps, layout, final_player, mir_note)


def _walk_distances(grid, start):
    _, active = rules.reach(grid)
    dist = {start: 0}
    frontier = [start]
    while frontier:
        nxt = []
        for cur in frontier:
            for nb in rules.walk_neighbors(grid, cur, active):
                if nb not in dist:
                    dist[nb] = dist[cur] + 1
                    nxt.append(nb)
        frontier = nxt
    return dist
