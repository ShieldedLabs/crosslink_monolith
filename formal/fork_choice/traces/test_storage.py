"""Negative controls must fail specifically at the L2 invariant."""

import json
import unittest

from replay import replay, storage_rows
from storage_contract import (
    DELAYED_WATCH_TEST, PREFIX_TEST, TEST, compare_modes, compare_watch_modes, storage_contract, storage_watch_contract,
)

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

    def test_live_watch_requires_both_updates_and_both_quiet_boundaries(self):
        root, a, b, sibling, next_a, next_b, stale = [c * 64 for c in "0abcdef"]
        results = []

        def record(summary, message, accepted=True):
            results.append((summary, message, accepted))

        def pow_block(height, block, parent, accepted=True):
            description = f"LOAD_POW ({height} - {block}, parent: {parent})"
            if not accepted:
                description += " [ SHOULD_DEFER ]"
            record(description, "accepted: PoW ingest ok" if accepted else "pending: obsolete branch", accepted)

        def decision(id, first, snapshot):
            record(f"LOAD_POS ({id}, snapshot: {snapshot}, hdrs: [{first} .. {first}])",
                   "accepted: PoS force feed ok")

        def cache(marker, height=None):
            expected = f'Some(block::Hash("{marker}"))' if marker else "None"
            actual = f'Some(({height}, block::Hash("{marker}")))' if marker else "None"
            record(f"EXPECT_FINALIZED_TIP ({marker})", f"finalized tip: expected {expected}, actually {actual}")

        first, second = f"1:{a}", f"2:{b}"
        pow_block(1, a, root)
        pow_block(2, b, a)
        pow_block(2, sibling, a)
        pow_block(3, next_b, b)
        for key in "123":
            decision(key * 64, b, a)
        subscribe = len(results)
        record("FIN_WATCH (subscribe)", "fin watch: subscribed marker -")
        decision("4" * 64, next_b, b)
        cache(None)
        record("FIN_WATCH (unchanged)", "fin watch: changed false, marker -")
        pow_block(3, next_a, sibling)
        cache(a, 1)
        record(f"FIN_WATCH (changed {a})", f"fin watch: changed true, marker {first}")
        pow_block(4, "5" * 64, next_b)
        cache(b, 2)
        record(f"FIN_WATCH (changed {b})", f"fin watch: changed true, marker {second}")
        pow_block(4, stale, next_a, accepted=False)
        cache(b, 2)
        record("FIN_WATCH (unchanged)", f"fin watch: changed false, marker {second}")

        def witness(mode, rows=results, warnings=None):
            log = "".join(f" P {summary}\n" for summary, _, _ in rows)
            if warnings is None:
                warnings = int(mode == "open-failure")
            log += "cannot open finality trace\n" * warnings
            identity = dict(run=f"l2-watch-trace-{mode}", test=PREFIX_TEST, failed=False)
            timing = [dict(identity, type="instr", index=i, kind=summary.partition(" ")[0],
                           message=message, accepted=accepted, should_fail=False)
                      for i, (summary, message, accepted) in enumerate(rows)]
            timing.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(rows)))
            return log, "".join(json.dumps(row) + "\n" for row in timing)

        trace = START + f"5 Synced {second}\n6 Cache {second}\n7 Notify {second}\n"
        on = witness("on")
        storage_watch_contract(trace, *on)
        compare_watch_modes(on, witness("off"), witness("open-failure"))
        for bad in (trace.replace(f"4 Notify {first}\n", "").replace("5 Synced", "4 Synced")
                         .replace("6 Cache", "5 Cache").replace("7 Notify", "6 Notify"),
                    trace.replace(f"4 Notify {first}", f"4 Notify {second}"),
                    trace.replace(f"2 Synced {first}", f"2 Written {first}")):
            with self.assertRaises(ValueError):
                storage_watch_contract(bad, *on)
        for fault in (
            on[1].replace(f"changed true, marker {first}", "changed false, marker -"),
            on[1].replace(f"changed true, marker {second}", f"changed true, marker 2:{sibling}"),
            on[1].replace(f"changed true, marker {first}", f"changed true, marker 2:{a}"),
            on[1].replace(f"changed false, marker {second}", f"changed true, marker {second}"),
            "\n".join(on[1].splitlines()[:-1]) + "\n",
        ):
            with self.assertRaises(ValueError):
                storage_watch_contract(trace, on[0], fault)
        late = results[:subscribe] + [results[subscribe + 1], results[subscribe]] + results[subscribe + 2:]
        with self.assertRaises(ValueError):
            storage_watch_contract(trace, *witness("on", late))
        for off, failed in ((on, witness("open-failure")), (witness("off"), witness("open-failure", warnings=0))):
            with self.assertRaises(ValueError):
                compare_watch_modes(on, off, failed)

        self.check_delayed_watch(results, trace, first, second)

    def check_delayed_watch(self, original, trace, first, second):
        rows = [row for row in original if row[1] != f"fin watch: changed true, marker {first}"]
        restart = len(rows)
        rows.append(("RESTART (abort)", None, None))
        # Reopening restores the same exact height and hash after the subscriber
        # consumed only the second advance.
        rows.append(rows[-3])
        self.assertEqual(rows[-1][0].partition(" ")[0], "EXPECT_FINALIZED_TIP")
        resumed_trace = trace + f"1 Load {second}\n2 Cache {second}\n3 Notify {second}\n"

        def witness(mode, data=rows, warnings=None):
            log = "".join(f" P {summary}\n" for summary, _, _ in data)
            log += f"RESTART at instruction {restart}: aborting\n"
            if warnings is None:
                warnings = 2 if mode == "open-failure" else 0
            log += "cannot open finality trace\n" * warnings
            identity = dict(run=f"l2-delayed-watch-trace-{mode}", test=DELAYED_WATCH_TEST, failed=False)
            timing = [dict(identity, type="instr", index=i, kind=summary.partition(" ")[0],
                           message=message, accepted=accepted, should_fail=False)
                      for i, (summary, message, accepted) in enumerate(data) if i != restart]
            timing.append(dict(identity, type="test", passed=True, failed_count=0,
                               instr_count=len(data) - restart - 1))
            return log, "".join(json.dumps(row) + "\n" for row in timing)

        on = witness("on")
        storage_watch_contract(resumed_trace, *on, delayed=True)
        compare_watch_modes(on, witness("off"), witness("open-failure"), delayed=True)
        for bad in (
            resumed_trace.replace(f"1 Load {second}", f"1 Load {first}"),
            resumed_trace.replace(f"7 Notify {second}\n", ""),
            resumed_trace.replace(f"4 Notify {first}", f"4 Notify {second}"),
        ):
            with self.assertRaises(ValueError):
                storage_watch_contract(bad, *on, delayed=True)
        for fault in (
            on[1].replace(f"changed true, marker {second}", f"changed true, marker {first}"),
            on[1].replace(f"changed false, marker {second}", f"changed true, marker {second}"),
            "\n".join(on[1].splitlines()[:-1]) + "\n",
        ):
            with self.assertRaises(ValueError):
                storage_watch_contract(resumed_trace, on[0], fault, delayed=True)
        sibling = second.split(":", 1)[0] + ":" + "9" * 64
        with self.assertRaises(ValueError):
            storage_watch_contract(
                resumed_trace, on[0],
                on[1].replace(f"changed true, marker {second}", f"changed true, marker {sibling}"),
                delayed=True,
            )
        missing_subscriber = [
            ("WAIT", None, None) if message == f"fin watch: changed true, marker {second}"
            else (summary, message, accepted)
            for summary, message, accepted in rows
        ]
        with self.assertRaises(ValueError):
            storage_watch_contract(resumed_trace, *witness("on", missing_subscriber), delayed=True)
        for count in (0, 1):
            with self.assertRaises(ValueError):
                compare_watch_modes(on, witness("off"), witness("open-failure", warnings=count),
                                    delayed=True)
        # A subscribed watch can skip an update; a durable publisher cannot.
        removed_first = resumed_trace.replace(f"4 Notify {first}\n", "")
        with self.assertRaises(ValueError):
            storage_watch_contract(removed_first, *on, delayed=True)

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
