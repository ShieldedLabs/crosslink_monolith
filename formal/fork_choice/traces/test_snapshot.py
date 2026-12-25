"""B1 checks both readers after each publication, including historical replay."""

import unittest

from replay import replay, snapshot_rows
from snapshot_contract import compare_snapshot_modes, snapshot_contract
from snapshot_recovery import check_publications, check_writer

G, A, B, T, U, V, C, D, W = (digit * 64 for digit in "012345678")
START = "BftSnapshot 1\n"
INITIAL = START + f"Applied 0 {T} {G} {G} {T} {G}\n"
CHAIN = INITIAL + f"Applied 1 {U} {A} {A} {U} {A}\n"


class SnapshotTests(unittest.TestCase):
    def check_b1(self, text, ok):
        result = replay(text, "B1")
        self.assertEqual(result.returncode, 0 if ok else 12, result.stdout)
        if not ok:
            self.assertIn("Invariant ObservedB1 is violated", result.stdout)

    def test_repeated_genesis_snapshot_requires_new_certificate(self):
        self.check_b1(INITIAL + f"Applied 1 {U} {G} {G} {U} {G}\n", True)
        self.check_b1(INITIAL + f"Applied 1 {U} {G} {G} {T} {G}\n", False)

    def test_both_readers_and_missing_values(self):
        for chain, published in [(B, A), (A, B), ("-", A), (A, "-")]:
            with self.subTest(chain=chain, published=published):
                self.check_b1(INITIAL + f"Applied 1 {U} {A} {chain} {U} {published}\n", False)

    def test_no_fallback_to_old_snapshot_on_restart(self):
        for kind in ("Restored", "Dropped"):
            restart = CHAIN + CHAIN.replace("Applied", kind)
            self.check_b1(restart, True)
            self.check_b1(CHAIN + INITIAL.replace("Applied", kind)
                          + f"{kind} 1 {U} {A} {G} {U} {G}\n", False)

    def test_incomplete_and_invalid(self):
        for text in ("", START, CHAIN[:-1], CHAIN + START, CHAIN.replace("Applied 1", "Restored 2"),
                     INITIAL.replace(T, "-"), CHAIN.replace("Applied", "Unknown")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                snapshot_rows(text)

    def import_fixture(self, scene):
        log, trace = "", START
        imports = [(T, A, G), (U, B, A), (V, C, B)]
        if scene != "restart":
            imports.append((W, D, C))
        for i, (tfc, child, parent) in enumerate(imports):
            log += f" P LOAD_POW ({i+1} - {child}, parent: {parent})\n"
            # Deliberately unreliable snapshot field, as the harness shares the Rust accessor.
            log += f" P LOAD_POS ({tfc}, snapshot: {V}, hdrs: [{child} .. {child}])\n"
            trace += f"Applied {i} {tfc} {parent} {parent} {tfc} {parent}\n"
        if scene == "fork":
            log += f" P EXPECT_POW_BLOCK_FINALITY ({C} => Some(CantBeFinalized))\n"
        else:
            check = (f" P EXPECT_BFT_DROPPED (true over {C})\n" if scene == "drop"
                     else f" P EXPECT_FINALIZED_TIP ({B})\n")
            first = 2 * len(imports) + 1
            summary = f"{check} P RESTART (abort)\n{check} P RESTART (exit)\n{check}"
            log = (f"RESTART at instruction {first}: aborting\n"
                   f"RESTART at instruction {first + 2}: exiting\n" + log + summary)
            trace += trace.replace("Applied", "Dropped" if scene == "drop" else "Restored") * 2
        return trace, log

    def test_contract_uses_first_header_edges_and_rejects_trace_faults(self):
        trace, log = self.import_fixture("restart")
        snapshot_contract(trace, log, "restart")
        rows = trace.splitlines()
        cases = {
            "missing": trace.rsplit("Restored 2", 1)[0],
            "duplicate": trace.replace(rows[3], f"{rows[3]}\n{rows[3]}", 1),
            "reordered": trace.replace(f"{rows[1]}\n{rows[2]}",
                                       f"{rows[2].replace('Applied 1', 'Applied 0')}\n"
                                       f"{rows[1].replace('Applied 0', 'Applied 1')}", 1),
            "coherent wrong parent": trace.replace(G, B),
            "wrong chain reader": trace.replace(f"Applied 0 {T} {G} {G}", f"Applied 0 {T} {G} {A}", 1),
            "stale watch identity": trace.replace(f"{A} {A} {U} {A}", f"{A} {A} {T} {A}", 1),
            "wrong watch snapshot": trace.replace(f"{A} {A} {U} {A}", f"{A} {A} {U} {G}", 1),
        }
        for name, bad in cases.items():
            with self.subTest(fault=name), self.assertRaises(ValueError):
                snapshot_contract(bad, log, "restart")

    def test_contract_rejects_conflicting_or_late_header_evidence(self):
        trace, log = self.import_fixture("restart")
        with self.assertRaises(ValueError):
            snapshot_contract(trace, log.replace(f"parent: {G}", f"parent: {V}"), "restart")
        first_edge = f" P LOAD_POW (1 - {A}, parent: {G})\n"
        with self.assertRaisesRegex(ValueError, "conflicting PoW"):
            snapshot_contract(trace, log + first_edge.replace(G, B), "restart")
        first_load = f" P LOAD_POS ({T}, snapshot: {V}, hdrs: [{A} .. {A}])\n"
        with self.assertRaisesRegex(ValueError, "out-of-order"):
            snapshot_contract(trace, log.replace(first_edge + first_load, first_load + first_edge), "restart")

    def test_dropped_replay_requires_one_matching_stop_per_lifetime(self):
        trace, log = self.import_fixture("drop")
        snapshot_contract(trace, log, "drop")
        check = f" P EXPECT_BFT_DROPPED (true over {C})\n"
        # Keep the same stop rows and consistent restart indexes but move a check
        # to the preceding lifetime.
        restart = " P RESTART (abort)\n"
        bad = log.replace(f"{restart}{check}", f"{check}{restart}", 1)
        bad = bad.replace("instruction 9:", "instruction 10:")
        with self.assertRaisesRegex(ValueError, "dropped BFT marker"):
            snapshot_contract(trace, bad, "drop")
        with self.assertRaisesRegex(ValueError, "restart execution"):
            snapshot_contract(trace, log.replace("instruction 9:", "instruction 8:"), "drop")

    def test_bootstrap_binds_roster_parent_and_first_outbound_proposal(self):
        trace = INITIAL.replace(G, A) + f"Applied 1 {U} {B} {B} {U} {B}\n"
        proposal = f"BFT_SNAPSHOT_HARNESS_PROPOSAL 1.0 {U} {C}\n"
        log = (" P SET_PARAMS (3 FromChain { activation_height: 0, roster_offset: 1, "
               "finality_offset: 3 }, roster 100)\n"
               f" P LOAD_POW (1 - {A}, parent: {G})\n"
               f" P LOAD_POW (2 - {B}, parent: {A})\n"
               f" P LOAD_POW (3 - {C}, parent: {B})\n"
               " P EXPECT_BFT_STEP (2.0 step 255)\n" + proposal)
        snapshot_contract(trace, log, "bootstrap")
        with self.assertRaisesRegex(ValueError, "wrong roster ancestor"):
            snapshot_contract(trace.replace(A, B), log, "bootstrap")
        with self.assertRaisesRegex(ValueError, "snapshot reader"):
            snapshot_contract(trace.replace(f"{U} {B}\n", f"{T} {B}\n"), log, "bootstrap")
        with self.assertRaisesRegex(ValueError, "outbound proposal"):
            snapshot_contract(trace.replace(B, A), log, "bootstrap")
        with self.assertRaisesRegex(ValueError, "outbound proposal"):
            snapshot_contract(trace.replace(U, V), log, "bootstrap")
        with self.assertRaisesRegex(ValueError, "outbound proposal"):
            snapshot_contract(trace, log.replace(proposal, ""), "bootstrap")
        with self.assertRaisesRegex(ValueError, "outbound proposal"):
            snapshot_contract(trace, log + proposal, "bootstrap")

    def test_recorder_mode_controls_require_matching_outcomes_and_actual_failure(self):
        trace, log = self.import_fixture("fork")
        snapshot_contract(trace, log, "fork")
        failed = log + "cannot start BFT snapshot trace\n"
        compare_snapshot_modes(log, log, failed)
        with self.assertRaisesRegex(ValueError, "outcomes differ"):
            compare_snapshot_modes(log, log[:log.rfind(" P ")], failed)
        with self.assertRaisesRegex(ValueError, "open failure"):
            compare_snapshot_modes(log, log, log)

    def test_stored_publication_rejects_omission_duplicate_or_wrong_parent(self):
        expected = [(T, G), (U, A), (V, B), (W, C)]
        rows = snapshot_rows("".join(
            START + "".join(f"{event} {i} {tfc} {parent} {parent} {tfc} {parent}\n"
                            for i, (tfc, parent) in enumerate(expected))
            for event in ("Applied", "Restored")
        ))
        check_publications(rows, expected)
        for damaged in (rows[:-1], rows + [rows[-1]], rows[:-1] + [dict(rows[-1], firstParent=B)]):
            with self.assertRaisesRegex(ValueError, "exact admitted TFC history"):
                check_publications(damaged, expected)

    def test_late_replay_requires_exact_pending_identity_and_earlier_admission(self):
        tfc = "01234567" * 8
        writer_id = bytes.fromhex(tfc)[::-1].hex()
        expected = [(T, G), (U, A), (V, B), (tfc, C)]
        original = [(A, G), (B, A), (C, B)]

        def row(sequence, event, *, args=None, snapshot="-", **fields):
            return dict(boot=event == "Boot", commit=event == "Commit", decided=event == "Decision",
                        event=event, sequence=sequence, args=args, snapshot=snapshot, **fields)

        original_run = [
            row(1, "Boot"), row(2, "Commit", args=[A, G]), row(3, "Commit", args=[B, A]),
            row(4, "Commit", args=[C, B]),
            *[row(i, "Decision", snapshot=parent) for i, (_, parent) in enumerate(expected, 5)],
        ]
        boot = row(9, "Boot", snapshot=B, best=[G, A, B], suspended=True, pending=writer_id)
        restored = row(10, "Commit", args=[C, B])
        replayed = row(11, "Replay", args=[writer_id], snapshot=C, held=True,
                       aggregate=True, suspended=False, pending="-")
        check_writer(original_run + [boot, restored, replayed], expected, original, [C], "missing")
        for damaged in ([boot, restored], [dict(boot, pending=tfc), restored, replayed],
                        [boot, dict(replayed, sequence=10), dict(restored, sequence=11)],
                        [boot, restored, dict(replayed, aggregate=False)], [boot, restored, replayed, replayed]):
            with self.assertRaises(ValueError):
                check_writer(original_run + damaged, expected, original, [C], "missing")
        control = dict(boot, snapshot=C, best=[G, A, B, C], suspended=False, pending="-")
        check_writer(original_run + [control], expected, original, [C], "control")
        with self.assertRaisesRegex(ValueError, "control did not hold"):
            check_writer(original_run + [control, replayed], expected, original, [C], "control")
