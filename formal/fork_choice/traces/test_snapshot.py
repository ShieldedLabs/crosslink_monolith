"""B1 checks both readers after each publication, including historical replay."""

import unittest

from replay import replay, snapshot_rows
from snapshot_contract import snapshot_contract

G, A, B, T, U, V = (digit * 64 for digit in "012345")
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

    def test_contract_uses_first_header_edges_and_detects_omissions(self):
        log = "RESTART at instruction 8: aborting\nRESTART at instruction 9: exiting\n"
        trace = START
        for i, (tfc, child, parent) in enumerate([(T, A, G), (U, B, A), (V, T, B)]):
            log += f" P LOAD_POW ({i+1} - {child}, parent: {parent})\n"
            # Deliberately unreliable snapshot field, as the harness shares the Rust accessor.
            log += f" P LOAD_POS ({tfc}, snapshot: {V}, hdrs: [{child} .. {child}])\n"
            trace += f"Applied {i} {tfc} {parent} {parent} {tfc} {parent}\n"
        trace += trace.replace("Applied", "Restored") * 2
        snapshot_contract(trace, log, "restart")
        for bad in (trace.rsplit("Restored 2", 1)[0], trace.replace(f"{T} {G}", f"{T} {B}")):
            with self.assertRaises(ValueError):
                snapshot_contract(bad, log, "restart")
        with self.assertRaises(ValueError):
            snapshot_contract(trace, log.replace(f"parent: {G}", f"parent: {V}"), "restart")
