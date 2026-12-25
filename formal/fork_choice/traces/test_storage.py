"""Negative controls must fail specifically at the L2 invariant."""

import json
import unittest

from replay import replay, storage_rows
from storage_contract import TEST, compare_modes, storage_contract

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
        log = "RESTART at instruction 7: aborting\nRESTART at instruction 9: exiting\n"
        text = "1 Load -\n"
        for i, key in enumerate(keys, 1):
            log += f" P LOAD_POW ({i} - {key},\n P LOAD_POS ({key}, snapshot: {key},\n"
            for j, event in enumerate(("Synced", "Cache", "Notify"), 3*i-1):
                text += f"{j} {event} {i}:{key}\n"
        log += f" P EXPECT_FINALIZED_TIP ({keys[-1]})\n" * 3
        text += "".join(f"{j} {event} 3:{keys[-1]}\n" for j, event in
                        enumerate(("Load", "Cache", "Notify"), 1)) * 2
        for bad in (text[:text.rindex("3 Notify")],
                    text.replace("3 Cache", "3 Notify", 1),
                    text.replace("2 Synced", "2 Cache", 1),
                    text.replace("3 Cache 1:", "3 Cache 2:", 1)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                storage_contract(bad, log)
        self.check_harness_results(text, log, keys[-1])

    def check_harness_results(self, text, log, key):
        read = (f'finalized tip: expected Some(block::Hash("{key}")), '
                f'actually Some((3, block::Hash("{key}")))')
        kinds = ["SET_PARAMS", "LOAD_POW", "LOAD_POS", "LOAD_POW", "LOAD_POS", "LOAD_POS",
                 "EXPECT_FINALIZED_TIP", None, "EXPECT_FINALIZED_TIP", None, "EXPECT_FINALIZED_TIP"]
        rows = [
            dict(type="instr", test=TEST, index=index, kind=kind, accepted=True,
                 failed=False, should_fail=False,
                 message=read if kind == "EXPECT_FINALIZED_TIP" else "ok")
            for index, kind in enumerate(kinds) if kind is not None
        ]
        rows.append(dict(type="test", test=TEST, passed=True, instr_count=1, failed_count=0))

        def timing(mode, records=rows):
            return "".join(json.dumps(dict(row, run=f"l2-restart-trace-{mode}")) + "\n"
                           for row in records)

        storage_contract(text, log, timing("on"))
        wrong_read = dict(rows[7], message=read.replace("((3,", "((4,"))
        for bad in (rows[:-1], rows[:7] + rows[8:], rows[:8] + rows[7:],
                    rows[:7] + [wrong_read] + rows[8:]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                storage_contract(text, log, timing("on", bad))
        on, off = (log, timing("on")), (log, timing("off"))
        failed = (log + "cannot open finality trace\n" * 3, timing("open-failure"))
        compare_modes(on, off, failed)
        with self.assertRaisesRegex(ValueError, "recorder mode off"):
            compare_modes(on, on, failed)
        with self.assertRaisesRegex(ValueError, "recorder-open failure"):
            compare_modes(on, off, (log, failed[1]))
