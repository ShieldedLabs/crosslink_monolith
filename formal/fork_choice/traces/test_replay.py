"""Contract and replay regressions, including deliberate corruptions."""

import json
import unittest

from contract import AUDITED_SCENE, compare_modes, contract
from replay import observations, replay, transitions


G, A, B, X, Y = (c * 64 for c in "01234")
START = f"FC-S001 1\n1 Initial 0 {G} -\n"
PREFIX = START + f"2 Commit 1 {A} {G} 1 {A} -\n3 Commit 2 {B} {A} 2 {B} 1 {A} {A}\n"
SIDE = PREFIX + f"4 Commit 1 {X} {G} 2 {B} 1 {A}\n"


class WriterTests(unittest.TestCase):
    def test_extension_and_equality(self):
        text = SIDE + f"5 Commit 3 {Y} {B} 3 {Y} 3 {Y}\n"
        rows, skipped = observations(text)
        self.assertEqual(skipped, 2)
        self.assertEqual(rows, [(3, [A, B], A), (4, [A, B], A), (5, [Y], Y)])
        result = replay(text)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_displaced_ancestor_even_if_later_repaired(self):
        bad = SIDE + f"5 Commit 2 {Y} {X} 2 {Y} 1 {A} {X}\n"
        result = replay(bad + f"6 Commit 1 {X} {G} 2 {B} 1 {A} {A}\n")
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedF1 is violated.", result.stdout)
        self.assertIn("row = 3", result.stdout)

    def test_losing_branch_marker(self):
        result = replay(PREFIX + f"4 Commit 1 {X} {G} 2 {B} 1 {X}\n")
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedF1 is violated.", result.stdout)

    def test_restored_state(self):
        rows, skipped = observations(f"FC-S001 1\n1 Initial 2 {B} 0 {G} {A} {G}\n")
        self.assertEqual(rows, [(1, [G, A, B], G)])
        self.assertEqual(skipped, 0)

    def test_incomplete_or_inconsistent_evidence(self):
        for text in (START, PREFIX[:-1], PREFIX.replace("3 Commit", "4 Commit"),
                     f"FC-S001 1\n1 Initial 2 {B} 0 {G} {A}\n",
                     PREFIX + f"4 Commit 2 {B} {X} 2 {B} 1 {A}\n",
                     PREFIX + f"4 Commit 1 {X} {G} 2 {B} -\n",
                     PREFIX.replace(A, 'bad"hash'), PREFIX.replace(f"2 {B}", f"1 {B}")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                observations(text)

    def test_contract_rejects_missing_hook_and_wrong_terminal_hash(self):
        log = (f" P  LOAD_POW (1 - {A}, parent: {G})\n"
               f" P  LOAD_POW (2 - {B}, parent: {A})\n"
               f" P  EXPECT_POW_TIP ({B})\n P  EXPECT_FINALIZED_TIP ({A})\n")
        contract(PREFIX, log)
        with self.assertRaises(ValueError):
            contract(PREFIX.replace(f"2 Commit 1 {A} {G} 1 {A} -\n", ""), log)
        with self.assertRaises(ValueError):
            contract(PREFIX.replace(f"1 {A} {A}\n", f"1 {X} {A}\n"), log)

    def test_writer_fidelity_checks_actual_heights_and_recorder_modes(self):
        log = (f" P LOAD_POW (1 - {A}, parent: {G})\n"
               f" P LOAD_POW (2 - {B}, parent: {A})\n"
               f" P EXPECT_POW_TIP ({B})\n P EXPECT_FINALIZED_TIP ({A})\n")
        kinds = ("LOAD_POW", "LOAD_POW", "EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP")
        messages = ("accepted", "accepted",
                    f'PoW tip: expected Some(block::Hash("{B}")), actually {B} @ 2',
                    f'finalized tip: expected Some(block::Hash("{A}")), actually Some((1, block::Hash("{A}")))')
        witness = [dict(type="instr", test=AUDITED_SCENE, kind=kind, index=i, accepted=True,
                        failed=False, should_fail=False, message=messages[i],
                        height=i + 1 if i < 2 else None)
                   for i, kind in enumerate(kinds)]
        witness.append(dict(type="test", test=AUDITED_SCENE, passed=True,
                            failed_count=0, instr_count=4))

        def evidence(mode, records=witness):
            return "".join(json.dumps(dict(row, run=f"fork-writer-trace-{mode}")) + "\n"
                           for row in records)

        contract(PREFIX, log, timing=evidence("on"))
        wrong_height = dict(witness[2], message=messages[2][:-1] + "3")
        for changed in (witness[:-1], witness[:2] + witness[3:],
                        witness[:2] + [wrong_height] + witness[3:]):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                contract(PREFIX, log, timing=evidence("on", changed))
        on, off = (log, evidence("on")), (log, evidence("off"))
        failed = (log + "cannot start fork trace\n", evidence("open-failure"))
        compare_modes(on, off, failed)
        with self.assertRaisesRegex(ValueError, "recorder mode off"):
            compare_modes(on, on, failed)
        with self.assertRaisesRegex(ValueError, "recorder-open failure"):
            compare_modes(on, off, (log, failed[1]))


class DecisionTests(unittest.TestCase):
    # G-A-B and its competing child X of G. All rows have independently specified outputs.
    initial = f"ForkChoice 2\n1 Initial 0 {G} 0 {G}\n"
    first = initial + f"2 Commit 1 {A} {G} 1 {A} 0 {G} {G} | 1 1 1 -\n"
    second = first + f"3 Commit 2 {B} {A} 2 {B} 1 {A} {A} | 1 1 1 {A}\n"

    def test_async_capture_requires_the_exact_end(self):
        current = self.second.replace("ForkChoice 2", "ForkChoice 4", 1)
        self.assertEqual(transitions(current + "End 3\n", "F2"), transitions(self.second, "F2"))
        for torn in (current, current + "End 3", current + "End 2\n",
                     current.replace("3 Commit", "4 Commit") + "End 3\n",
                     current + "End 3\nEnd 3\n"):
            with self.subTest(torn=torn), self.assertRaises(ValueError):
                transitions(torn, "F2")

    def check(self, text, rule, passes):
        result = replay(text, rule)
        self.assertEqual(result.returncode, 0 if passes else 12, result.stdout)
        if not passes:
            self.assertIn(f"Invariant Observed{rule} is violated.", result.stdout)

    def test_tie_and_strict_win(self):
        huge = 2**120
        prefix = self.first.replace("| 1 ", f"| {huge} ")
        switch = f"3 Commit 1 {X} {G} 1 {X} 0 {G} {G} | {huge} 1 1 -\n"
        keep = switch.replace(f"{G} 1 {X}", f"{G} 1 {A}")
        self.check(prefix + keep, "F2", True)
        self.check(prefix + switch, "F2", False)
        self.check(prefix + switch.replace(str(huge), str(huge + 1)), "F2", True)
        self.check(prefix + keep.replace(str(huge), str(huge + 1)), "F2", False)

    def test_reorg_limit_and_finality_are_separate(self):
        # Greater work cannot override either restriction alone.
        losing = f"4 Commit 1 {X} {G} 2 {B} 1 {A} | 3 1 1 -\n"
        deep_limit = (self.second + losing).replace("| 1 1 1 ", "| 1 2 1 ").replace("| 3 1 1 ", "| 3 2 1 ")
        self.check(deep_limit, "F2", True)
        no_fin = self.second.replace(f"1 {A} {A} |", f"0 {G} {A} {G} |")
        self.check(no_fin + losing.replace(f"1 {A} |", f"0 {G} |"), "F2", True)

    def test_exact_candidate_and_no_rollback(self):
        self.check(self.second, "L1", True)
        frozen = self.second.replace(f"1 {A} {A} |", f"0 {G} {A} {G} |")
        self.check(frozen, "L1", False)
        # The same snapshot is too shallow with sigma=2.
        self.check(frozen.replace(" 1 1 -", " 1 2 -").replace(f" 1 1 {A}", f" 1 2 {A}"),
                   "L1", True)
        rollback = f"4 Commit 3 {Y} {B} 3 {Y} 0 {G} {B} {A} {G} | 1 1 1 {G}\n"
        self.check(self.second + rollback, "L1", False)

    def test_bad_inputs(self):
        for text, rule in [(PREFIX, "F2"), (self.initial, "L1"),
                           (self.first.replace("| 1 ", "| 0 "), "F2"),
                           (self.second.replace(f"1 1 1 {A}", "1 1 1 ?"), "L1"),
                           (self.first.replace(" 1 1 -", " 1 1"), "F2")]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                transitions(text, rule)
