"""Keep S2's paired comparisons sensitive to changes hidden by equal aggregate results."""

import unittest

from objective import replay
from checks import expect


class IndependenceTests(unittest.TestCase):
    def test_mismatched_inputs_or_identical_markers_are_not_evidence(self):
        a = dict(kind="Roster", input="tfc", fin="A", snapshot="S", stakes=[], eligible=[], voters=[])
        b = dict(a, fin="B")
        expect(replay([dict(left=a, right=b)]), "Matched roster", states=1)
        for other in (a, dict(b, input="sibling"), dict(b, kind="Block")):
            result = replay([dict(left=a, right=other)])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Assumption", result.stdout)

    def test_same_voters_different_stakes(self):
        a = dict(kind="Roster", input="tfc", fin="A", snapshot="S", stakes=[1], eligible=[], voters=[])
        b = dict(a, fin="B", stakes=[2])
        expect(replay([dict(left=a, right=b)]), "Wrong weight", violation="ObservedS2")

    def test_same_verdict_different_withdrawal_candidate(self):
        a = dict(kind="Block", input="block", fin="A", rewards=10, actions=[True],
                 withdrawals=[("tx", "43", True)])
        b = dict(a, fin="-", withdrawals=[("tx", "44", True)])
        expect(replay([dict(left=a, right=b)]), "Wrong floor", violation="ObservedS2")
