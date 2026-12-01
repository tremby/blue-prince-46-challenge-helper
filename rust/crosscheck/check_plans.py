"""Replay plans made by the Rust port (examples/plans.rs) through the Python
version's live state, checking every placement is legal there, that walking
costs agree, and that the finished layout breaks no rule.

Between equally cheap routes, the Rust port takes one leaving the elevator up
(which is never worse), where the Python version takes whichever it found
first. After such a tie, the Python player's elevator is set to match.

Needs a checkout of the Python version (see the readme), given by the
PIPES_PYTHON environment variable:

    cargo run --release --example plans 40 | PIPES_PYTHON=../pipes-python python3 crosscheck/check_plans.py
"""
import json
import os
import sys

sys.path.insert(0, os.environ['PIPES_PYTHON'])

from pipes_core import parse_cell, parse_dirs  # noqa: E402
from pipes_state import PuzzleState  # noqa: E402
import pipes_rules as rules  # noqa: E402


def player(p):
    return {'pos': parse_cell(p['pos']), 'steps': p['steps'], 'elevator': p['elevator'],
            'bal_entries': p['bal_entries']}


def main():
    n = ties = 0
    for line in sys.stdin:
        case = json.loads(line)
        s = PuzzleState()
        s.load_placements([(parse_cell(p['pos']), parse_dirs(p['dirs']), p['piece'],
                            parse_cell(p['from'])) for p in case['placed']])
        s.player = player(case['player'])
        for st in case['steps']:
            s.place(parse_cell(st['pos']), parse_dirs(st['dirs']), st['piece'], parse_cell(st['source']))
            assert s.player['steps'] == st['steps_left'], (n, st, s.player)
            if s.player['elevator'] != st['elevator']:
                assert st['elevator'] == 'up', (n, st, s.player)
                s.player['elevator'] = 'up'
                ties += 1
        assert s.player == player(case['final']), (n, s.player, case['final'])
        assert len(s.grid) == 45
        assert rules.layout_problems(s.grid) == [], n
        n += 1
    print(f"{n} plans replayed through the Python version without problems "
          f"({ties} tie(s) between routes leaving the elevator up and down).")


if __name__ == '__main__':
    main()
