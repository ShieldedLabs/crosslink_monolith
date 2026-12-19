"""Negative controls must fail specifically at the L2 invariant."""

import unittest

from replay import replay, storage_rows
from storage_contract import storage_contract

A, B, C = (f"{n}:" + s * 64 for n, s in zip((1, 2, 2), "abc"))
START = f"1 Load -\n2 Synced {A}\n3 Cache {A}\n4 Notify {A}\n"


class StorageTests(unittest.TestCase):
    def check_l2(self, trace, ok, process_only=False):
        result = replay(trace, "L2", process_only)
        self.assertEqual(result.returncode, 0 if ok else 12, result.stdout)
        if not ok:
            self.assertIn("Invariant ObservedL2 is violated.", result.stdout)

    def test_crash_between_sync_and_report(self):
        self.check_l2(START + f"5 Synced {B}\n1 Load {B}\n2 Cache {B}\n3 Notify {B}\n", True)
        self.check_l2(START + f"5 Synced {B}\n1 Load {A}\n", False)

    def test_machine_and_process_differ(self):
        trace = START.replace("Synced", "Written") + f"1 Load {A}\n"
        self.check_l2(trace, True, process_only=True)
        self.check_l2(trace, False)

    def test_failed_write(self):
        self.check_l2(START + f"5 Failed {B}\n1 Load {A}\n", True)
        self.check_l2(START + f"5 Failed {B}\n6 Cache {B}\n", False)

    def test_wrong_identity_or_order(self):
        for suffix in (f"5 Cache {B}\n6 Synced {B}\n", f"5 Synced {B}\n6 Notify {C}\n",
                       f"5 Synced {B}\n1 Load {C}\n", "1 Load -\n"):
            with self.subTest(suffix=suffix):
                self.check_l2(START + suffix, False)

    def test_bad_capture(self):
        for text in ("", "1 Load -\n", START[:-1], START.replace("4 Notify", "5 Notify"),
                     START.replace("1 Load -\n", ""), START.replace("1:", "4294967296:"),
                     START.replace("Cache", "Report"), START.replace("a", '"')):
            with self.subTest(text=text), self.assertRaises(ValueError):
                storage_rows(text)

    def test_contract_detects_missing_publication(self):
        keys = [c * 64 for c in "abc"]
        log = "RESTART at instruction 1: aborting\nRESTART at instruction 2: exiting\n"
        text = "1 Load -\n"
        for i, key in enumerate(keys, 1):
            log += f" P LOAD_POW ({i} - {key},\n P LOAD_POS ({key}, snapshot: {key},\n"
            for j, event in enumerate(("Synced", "Cache", "Notify"), 3*i-1):
                text += f"{j} {event} {i}:{key}\n"
        log += f" P EXPECT_FINALIZED_TIP ({keys[-1]})\n" * 3
        text += "".join(f"{j} {event} 3:{keys[-1]}\n" for j, event in
                        enumerate(("Load", "Cache", "Notify"), 1)) * 2
        storage_contract(text, log)
        with self.assertRaises(ValueError):
            storage_contract(text[:text.rindex("3 Notify")], log)
