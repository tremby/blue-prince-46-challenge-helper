"""Tests for the rules, the interactive state, and the planner.

Run with: python3 -m unittest test_pipes
"""
import unittest

from pipes_core import parse_cell as c, parse_dirs as d
from pipes_state import PuzzleState
import pipes_rules as rules
import pipes_verify
import pipes_plan


def placed(*steps):
    """A state with the given (cell, dirs, piece) placements made in order."""
    s = PuzzleState()
    for cell, dirs, piece in steps:
        s.place(c(cell), d(dirs), piece)
    return s


class SourceSideRules(unittest.TestCase):
    def test_rm8_turns_right(self):
        # Entering from the east (heading west), right is north.
        self.assertTrue(rules.source_side_ok('rm8', d('NE'), 'E'))
        # Entering from the north (heading south), right is west, not east.
        self.assertFalse(rules.source_side_ok('rm8', d('NE'), 'N'))

    def test_boi_forbidden_side(self):
        # Oriented left/down/right: placed from below is fine; the left
        # connection may not be the one used.
        self.assertTrue(rules.source_side_ok('boi', d('WSE'), 'S'))
        self.assertTrue(rules.source_side_ok('boi', d('WSE'), 'E'))
        self.assertFalse(rules.source_side_ok('boi', d('WSE'), 'W'))
        # The four examples from the rules.
        self.assertFalse(rules.source_side_ok('boi', d('SEN'), 'S'))
        self.assertFalse(rules.source_side_ok('boi', d('ENW'), 'E'))
        self.assertFalse(rules.source_side_ok('boi', d('NWS'), 'N'))


class Placement(unittest.TestCase):
    def test_must_connect_back(self):
        s = PuzzleState()
        with self.assertRaises(ValueError):
            s.place(c('C2'), d('EW'), 'gal')

    def test_source_must_be_reachable(self):
        s = PuzzleState()
        # ant points down at C8, but nothing has reached ant yet.
        with self.assertRaises(ValueError):
            s.place(c('C8'), d('N'), 'stu', c('C9'))

    def test_can_connect_to_unreachable_neighbour(self):
        # An L at C8 placed from B8 also connects up to ant, reaching it.
        s = placed(('C8', 'WN', 'lab'))
        self.assertIn(c('C9'), s.reach()[0])

    def test_prerequisites(self):
        s = PuzzleState()
        with self.assertRaises(ValueError):
            s.place(c('C8'), d('WS'), 'rm8')
        s.place(c('C2'), d('NS'), 'gal')
        s.place(c('C8'), d('WS'), 'rm8')
        with self.assertRaises(ValueError):
            s.place(c('D1'), d('W'), 'sau')

    def test_rm8_wrong_turn(self):
        s = placed(('C2', 'NS', 'gal'))
        # From B8, heading east: right is south, so W+N turns left.
        with self.assertRaises(ValueError):
            s.place(c('C8'), d('WN'), 'rm8')

    def test_gar_orientation(self):
        s = placed(('C2', 'NS', 'gal'), ('C3', 'SW', 'obs'), ('B3', 'EW', 'wor'),
                   ('A3', 'EN', 'lab'))
        with self.assertRaises(ValueError):
            s.place(c('A4'), d('N'), 'gar')  # can't connect back anyway
        s2 = placed(('C2', 'NS', 'gal'), ('C3', 'SW', 'obs'), ('B3', 'EW', 'wor'),
                    ('A3', 'EN', 'lab'))
        s2.place(c('A4'), d('S'), 'gar')


class MirActivation(unittest.TestCase):
    def setUp(self):
        self.s = placed(('C2', 'NSEW', 'rot'), ('B2', 'EN', 'obs'), ('D2', 'WN', 'lab'),
                        ('C3', 'S', 'mir'), ('B3', 'SE', 'par'), ('D3', 'SN', 'wor'),
                        ('D4', 'SW', 'pan'))

    def test_needs_opposite_side(self):
        self.assertEqual(self.s.reach()[1], frozenset())

    def test_activates(self):
        self.s.place(c('C4'), d('ES'), 'bil')
        reachable, active = self.s.reach()
        self.assertEqual(active, frozenset({c('C3')}))
        self.assertEqual(rules.mir_activation_sides(self.s.grid, c('C3'), reachable), ('N', 'W'))

    def test_cant_place_from_inactive_mir(self):
        # mir's east side faces D3, already filled; try its west side via a
        # fresh grid instead: mir with nothing else around it.
        s = placed(('C2', 'NS', 'gal'), ('C3', 'S', 'mir'))
        with self.assertRaises(ValueError):
            s.place(c('B3'), d('E'), 'stu', c('C3'))


class StateHistory(unittest.TestCase):
    def test_walk_and_undo(self):
        s = placed(('C2', 'NS', 'gal'), ('C3', 'SE', 'obs'))
        self.assertEqual(s.player['pos'], c('C2'))
        self.assertEqual(s.player['steps'], 59)
        s.move_to(c('B8'))  # C2 > C1, then fast travel to fou for 3
        self.assertEqual(s.player['steps'], 55)
        self.assertEqual(s.player['elevator'], 'up')
        s.undo()
        self.assertEqual(s.player['pos'], c('C2'))
        self.assertEqual(s.player['steps'], 59)

    def test_elevator(self):
        s = PuzzleState()
        s.move_to(c('B8'))
        s.set_elevator('down')
        self.assertIsNone(s.route_to(c('C1')))

    def test_clear_refuses_to_strand(self):
        s = placed(('C2', 'NS', 'gal'), ('C3', 'SE', 'obs'), ('D3', 'WN', 'lab'))
        with self.assertRaises(ValueError):
            s.clear(c('C3'))
        s.clear_many([c('C3'), c('D3')])
        self.assertEqual(s.order, [c('C2')])

    def test_load_infers_order(self):
        s = PuzzleState()
        s.load_placements([(c('D3'), d('WN'), 'lab', None), (c('C3'), d('SE'), 'obs', None),
                           (c('C2'), d('NS'), 'gal', None)])
        self.assertEqual(s.order, [c('C2'), c('C3'), c('D3')])


class Budget(unittest.TestCase):
    def test_caps(self):
        self.assertEqual(rules.connection_cap(True, False), 1)
        self.assertEqual(rules.connection_cap(False, False), 3)
        self.assertEqual(rules.connection_cap(True, True), 4)
        self.assertEqual(rules.connection_cap(False, True), 6)


class SolveAndReplay(unittest.TestCase):
    """A full solve from a partly filled grid, then the plan replayed through
    the interactive state, which must accept every step and end where the
    plan says."""

    def test_solve(self):
        s = placed(('C2', 'NS', 'gal'))
        res = pipes_verify.verify(s, node_budget=10 ** 9, time_budget=120)
        self.assertEqual(res.result, 'SAT', res.note)
        self.assertEqual(rules.layout_problems(res.assignment), [])
        for st in res.plan.steps:
            s.place(st['pos'], st['dirs'], st['piece'], st['source'])
        self.assertEqual(s.player, res.plan.final_player)
        self.assertEqual(len(s.grid), 45)


if __name__ == '__main__':
    unittest.main()
