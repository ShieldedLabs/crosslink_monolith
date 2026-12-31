"""Keep S2's paired comparisons sensitive to changes hidden by equal aggregate results."""

import unittest
from types import SimpleNamespace
from unittest.mock import patch

from objective import compare, replay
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


class TransientSiblingTests(unittest.TestCase):
    """Independent, synthetic shapes for the paired roster harness; no captured hashes."""

    def fixture(self):
        common = [f"b{i}" for i in range(1, 23)]
        balance = SimpleNamespace(bonds={}, banks={}, pools=())
        ledgers = []
        for branch, snapshot, fin in (("early", "s1", "genesis"),
                                      ("late", "s2", common[0])):
            commits, paths = {}, {"genesis": ["genesis"]}
            keys = common[:12] + [branch] + common[12:]
            for index, child in enumerate(keys):
                parent = "genesis" if index == 0 else common[index - 1 if index < 12 else index - 2]
                if index == 12 or index == 13:
                    parent = common[11]
                paths[child] = paths[parent] + [child]
                commits[child] = dict(args=[child, parent, snapshot if index == 12 else "-", "-"],
                                      before=fin if index > 12 else "-",
                                      fin=fin if index >= 12 else "-")
            blocks = {key: SimpleNamespace(issue=10, miner=5, paid=balance,
                                           after=balance, actions=[]) for key in keys}
            ledgers.append(SimpleNamespace(rules="same", sigma=3, commits=commits,
                                           paths=paths, cited={branch: snapshot}, blocks=blocks))
        rosters = [[], []]
        decisions = [[], []]
        for side, fin in enumerate(("genesis", common[0])):
            for index in range(4):
                rosters[side].append(dict(tfc=f"t{index}", rules=[], cap=4,
                                          snapshot=f"s{index}", dropped=False,
                                          source=[], selected=[("node", 10)],
                                          eligible=[("node", 10)], active=[("node", 10)]))
                decisions[side].append(dict(decided=True, before=fin if index == 3 else "-",
                                            snapshot=f"s{index}"))
        return (*ledgers, *rosters, *decisions)

    def compare_fixture(self, data, *, transient=True):
        a, b, first_rosters, second_rosters, first_decisions, second_decisions = data
        with (patch("objective.Ledger", side_effect=[a, b]),
              patch("objective.roster_rows", side_effect=[first_rosters, second_rosters]),
              patch("objective.history", side_effect=[first_decisions, second_decisions])):
            return compare({"STAKING_TRACE": "left", "BFT_FINALITY_TRACE": "left",
                            "BFT_ROSTER_TRACE": "left", "BFT_SNAPSHOT_TRACE": "left"},
                           {"STAKING_TRACE": "right", "BFT_FINALITY_TRACE": "right",
                            "BFT_ROSTER_TRACE": "right", "BFT_SNAPSHOT_TRACE": "right"},
                           transient=transient)

    def test_exact_transient_shape_keeps_all_common_inputs(self):
        rows = self.compare_fixture(self.fixture())
        self.assertEqual([r["left"]["kind"] for r in rows], ["Roster"] + ["Block"] * 10)
        self.assertTrue(all(r["left"]["input"] == r["right"]["input"]
                            and r["left"]["fin"] != r["right"]["fin"] for r in rows))
        with self.assertRaisesRegex(ValueError, "missing matching admission"):
            self.compare_fixture(self.fixture(), transient=False)

    def test_no_other_unmatched_admission_or_changed_ancestry(self):
        def lose_shared(data):
            right = data[1]
            event = right.commits.pop("b22")
            right.commits["extra"] = dict(event, args=["extra", "b21", "-", "-"])
            right.paths["extra"] = right.paths["b21"] + ["extra"]

        def reorder(data):
            right = data[1]
            rows = list(right.commits.items())
            rows[12], rows[13] = rows[13], rows[12]
            right.commits = dict(rows)

        def change_ancestor(data):
            data[1].paths["b22"] = ["genesis", "b22"]

        def change_parent(data):
            right = data[1]
            right.commits["late"]["args"][1] = "b11"
            right.paths["late"] = right.paths["b11"] + ["late"]

        def change_citation(data):
            data[1].cited["late"] = "s1"

        def change_roster_snapshot(data):
            data[2][1]["snapshot"] = "wrong"

        def change_marker(data):
            data[1].commits["late"]["fin"] = "genesis"

        def collapse_suffix_markers(data):
            data[1].commits["b22"]["before"] = "genesis"

        def change_final_marker(data):
            data[5][-1]["before"] = "b2"

        def extra_admission(data):
            right = data[1]
            right.commits["extra"] = dict(right.commits["b22"])
            right.paths["extra"] = right.paths["b22"][:-1] + ["extra"]

        def change_transient_result(data):
            data[1].blocks["late"].issue = 11

        def change_prefix_result(data):
            data[1].blocks["b3"].issue = 11

        def change_prefix_roster(data):
            data[3][1]["selected"] = [("node", 11)]

        def move_marker_difference(data):
            data[5][2]["before"] = "b1"

        controls = (
            (lose_shared, "roster pair differs outside"),
            (reorder, "roster pair differs outside"),
            (change_ancestor, "missing matching admission or inconsistent ancestry"),
            (change_parent, "transient siblings do not match"),
            (change_citation, "transient siblings do not match"),
            (change_roster_snapshot, "transient siblings do not match"),
            (change_marker, "transient siblings do not match"),
            (collapse_suffix_markers, "transient siblings do not match"),
            (change_final_marker, "transient siblings do not match"),
            (extra_admission, "roster pair differs outside"),
            (change_transient_result, "transient siblings changed ledger results"),
            (change_prefix_result, "shared roster prefix changed ledger results"),
            (change_prefix_roster, "shared roster prefix changed voting results"),
            (move_marker_difference, "roster pair differs outside"),
        )
        for mutate, error in controls:
            with self.subTest(fault=mutate.__name__), self.assertRaisesRegex(ValueError, error):
                data = self.fixture()
                mutate(data)
                self.compare_fixture(data)
