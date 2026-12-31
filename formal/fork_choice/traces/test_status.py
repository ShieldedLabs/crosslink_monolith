"""S1 compares exact block identities, including a stale read after a reorg."""

import json
import unittest

from replay import replay, transitions
from status import (
    basic_finality_markers, compare_recorder_modes, observed_status_answers, status_contract, status_rows,
    status_overlap_contract,
)

G, A, B, X, U = (f"{i:064x}" for i in range(5))
WRITER = f"""ForkChoice 2
1 Initial 0 {G} -
2 Commit 1 {A} {G} 1 {A} - | 1 99 1 -
3 Commit 1 {B} {G} 1 {A} - | 1 99 1 -
4 Commit 2 {X} {B} 2 {X} 1 {B} {B} | 1 99 1 {B}
"""
READS = f"""BlockStatus 1
1 {A} - NotYetFinalized
2 {A} {B} CantBeFinalized
3 {B} {B} Finalized
4 {G} {B} Finalized
5 {X} {B} NotYetFinalized
6 {U} {B} CantBeFinalized
"""


class StatusTests(unittest.TestCase):
    def test_new_capture_must_complete_the_status_rows(self):
        writer = transitions(WRITER, "S1")
        current = READS.replace("BlockStatus 1", "BlockStatus 2", 1)
        self.assertEqual(status_rows(writer, current + "End 6\n"), status_rows(writer, READS))
        for missing in ("", "End 5\n", "End 6"):
            with self.subTest(footer=missing), self.assertRaises(ValueError):
                status_rows(writer, current + missing)

    def test_concurrent_rpc_requires_an_observed_switch_and_exact_answers(self):
        witness = dict(
            before=dict(tip=A, at_ns=1, fin=None),
            after=dict(tip=X, at_old_height=B, at_ns=4, fin=None),
            sampled_ns=3,
            reads=[
                dict(hash=A, answer="NotYetFinalized", start_ns=2, end_ns=5),
                dict(hash=A, answer="CantBeFinalized", start_ns=6, end_ns=7),
                dict(hash=B, answer="NotYetFinalized", start_ns=8, end_ns=9),
            ],
        )
        trace = f"BlockStatus 1\n1 {A} - NotYetFinalized\n2 {A} - CantBeFinalized\n3 {B} - NotYetFinalized\n"
        status_overlap_contract(trace, witness)
        for bad_witness in (
            dict(witness, after=dict(witness["after"], at_ns=10)),
            dict(witness, after=dict(witness["after"], at_old_height=A)),
            dict(witness, after=dict(witness["after"], fin=G)),
            dict(witness, reads=witness["reads"][1:]),
        ):
            with self.subTest(bad_witness=bad_witness), self.assertRaises(ValueError):
                status_overlap_contract(trace, bad_witness)
        with self.assertRaisesRegex(ValueError, "differ"):
            status_overlap_contract(trace.replace(f"2 {A}", f"2 {B}"), witness)

    def test_final_prefix(self):
        result = replay(WRITER, "S1", status=READS)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_wrong_answers(self):
        for n in range(1, 7):
            with self.subTest(query=n):
                lines = READS.splitlines()
                prefix, answer = lines[n].rsplit(" ", 1)
                wrong = "NotYetFinalized" if answer == "Finalized" else "Finalized"
                lines[n] = prefix + " " + wrong
                result = replay(WRITER, "S1", status="\n".join(lines) + "\n")
                self.assertEqual(result.returncode, 12, result.stdout)
                self.assertIn("Invariant ObservedS1 is violated", result.stdout)

    def test_bad_capture(self):
        for text in (READS[:-1], "BlockStatus 1\n", READS.replace("\n2 ", "\n3 ", 1),
                     READS.replace("CantBeFinalized", "Missing"), READS.replace(f"{A} {B}", f"{A} {U}")):
            with self.assertRaises(ValueError):
                status_rows(transitions(WRITER, "S1"), text)
        with self.assertRaises(ValueError):
            replay(WRITER, "S1")

    def test_probe_contract(self):
        queries = [f" P  EXPECT_POW_BLOCK_FINALITY ({q} => Some({a}))"
                   for _, q, _, a in (line.split() for line in READS.splitlines()[1:])]
        log = "\n".join([f" P  LOAD_POW (1 - {A}, parent: {G})", queries[0],
                         f" P  LOAD_POW (1 - {B}, parent: {G})",
                         f" P  LOAD_POW (2 - {X}, parent: {B})", *queries[1:]])
        status_contract(WRITER, READS, log)
        for wrong in (READS.replace(f"{X} {B}", f"{X} -"), READS.replace("CantBe", "NotYet"),
                      "\n".join(READS.splitlines()[:-1]) + "\n",
                      READS.replace(f"2 {A} {B} CantBeFinalized", f"2 {X} {B} NotYetFinalized"),
                      READS.replace(f"1 {A} - NotYetFinalized", f"1 {A} {B} NotYetFinalized")):
            with self.assertRaises(ValueError):
                status_contract(WRITER, wrong, log)

    def test_marker_oracle_waits_until_the_citing_load(self):
        ids = [f"{i:064x}" for i in range(9)]
        parents = {}
        instructions = []
        for i in range(1, len(ids)):
            if i > 2:
                first = ids[i - 1]
                instructions.append(f"LOAD_POS ({10 + i:064x}, snapshot: {U}, hdrs: [{first} .. {first}])")
            instructions.append(f"LOAD_POW ({i} - {ids[i]}, parent: {ids[i-1]})")
            parents[ids[i]] = ids[i-1]
        self.assertEqual(basic_finality_markers(instructions, parents), ["-"] * 3 + ids[1:7])
        with self.assertRaisesRegex(ValueError, "earlier PoW input"):
            basic_finality_markers([instructions[2], *instructions[:2], *instructions[3:]], parents)

    @staticmethod
    def timing_fixture(mode, count=450):
        run, test = f"s1-status-trace-{mode}", "crosslink_test_basic_finality"
        message = (f"PoW block finality at hash={A}, height=Some(Height(1)): "
                   "expected Some(NotYetFinalized), actually Some(NotYetFinalized)")
        instructions = [dict(type="instr", run=run, test=test, index=index,
                             kind="EXPECT_POW_BLOCK_FINALITY", should_fail=False,
                             accepted=True, failed=False, message=message)
                        for index in range(count)]
        completion = dict(type="test", run=run, test=test, passed=True, failed_count=0, instr_count=count)
        return "\n".join(json.dumps(row) for row in [*instructions, completion]) + "\n"

    def test_actual_service_responses_reject_missing_wrong_or_mislabeled_evidence(self):
        timing = self.timing_fixture("on")
        self.assertEqual(len(observed_status_answers(timing, "", "on")), 450)
        bad = {
            "missing": self.timing_fixture("on", 449),
            "wrong actual value": timing.replace("actually Some(NotYetFinalized)", "actually Some(Finalized)", 1),
            "missing actual value": timing.replace("actually Some(NotYetFinalized)", "no verdict", 1),
            "wrong mode": self.timing_fixture("off"),
            "shuffled completion": timing.splitlines()[-1] + "\n" + timing,
        }
        for name, evidence in bad.items():
            with self.subTest(fault=name), self.assertRaises(ValueError):
                observed_status_answers(evidence, "", "on")

    def test_compare_recorder_modes_requires_actual_responses_and_writer_equivalence(self):
        on = WRITER, "", self.timing_fixture("on")
        off = WRITER, "", self.timing_fixture("off")
        failed = WRITER, "cannot open block status trace\n", self.timing_fixture("open-failure")
        compare_recorder_modes(on, off, failed)
        with self.assertRaisesRegex(ValueError, "open failure"):
            compare_recorder_modes(on, off, (failed[0], "", failed[2]))
        with self.assertRaisesRegex(ValueError, "writer state"):
            compare_recorder_modes(on, (WRITER + "\n", *off[1:]), failed)
        with self.assertRaisesRegex(ValueError, "ordered block status"):
            compare_recorder_modes(on, (*off[:2], off[2].replace("NotYetFinalized", "Finalized", 2)), failed)
