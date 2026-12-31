"""Regression checks for incomplete and misleading P-121 evidence."""

import json
import unittest

from check import (HEADER_COUNT_CASES, INCLUSION_CASE, LINKAGE_CASE, SCHEDULE, citation_bound_rows, harness,
                   header_count_manifest, linkage_manifest, parent_bound_project, parent_project, project, verdict)


class Evidence(unittest.TestCase):
    def setUp(self):
        snapshot = "a" * 64
        values = {role: digit * 64 for role, digit in
                  (("valid", "1"), ("intrinsic", "2"), ("contextual", "3"))}
        self.log = "".join(f"P121 Candidate {r} {v} {snapshot}\n" for r, v in values.items())
        feedback = ["Feedback 1 p121"]
        records = []
        for i, (role, known) in enumerate(SCHEDULE):
            if i == 3:
                records.append(self.instruction(len(records), "LOAD_POW", True,
                    f"LOAD_POW via STP peer 0 (answered by-hash request for {snapshot}): accepted: PoW ingest ok"))
            result = verdict(role, known)
            raw, reason = ("Pass", "None") if result == "Accept" else (
                "Fail", f"NeedsBlock:{snapshot}" if result == "Defer" else "None")
            feedback.append(f"{i+1} Objective {values[role]} {snapshot} {'b'*64} - {'b'*64} - {raw} {reason}")
            message = {"Accept": "accepted", "Reject": "rejected: None", "Defer": f"pending: NeedsBlock {{ hash: {snapshot} }}"}[result]
            record = self.instruction(len(records), "CHECK_POS", result == "Accept", "CHECK_POS: " + message)
            record["should_fail"] = result == "Reject"
            records.append(record)
        feedback.append("7 End")
        self.feedback = "\n".join(feedback) + "\n"
        self.records = records
        self.end = dict(type="test", run="p121", test="crosslink_tfc_snapshot_context_controls_validation",
                        passed=True, failed_count=0, instr_count=len(records))

    def instruction(self, index, kind, accepted, message):
        return dict(type="instr", run="p121", test="crosslink_tfc_snapshot_context_controls_validation",
                    index=index, kind=kind, accepted=accepted, message=message, failed=False,
                    should_fail=False)

    def timing(self, records=None, end=None):
        return "".join(json.dumps(row) + "\n" for row in
                       [*(self.records if records is None else records), self.end if end is None else end])

    def test_complete_evidence(self):
        self.assertEqual(len(project(self.feedback, self.log, self.timing())), 6)

    def test_missing_or_duplicate_observation(self):
        for changed in (self.feedback.replace("7 End", "8 End"),
                        self.feedback.replace("1 Objective", "2 Objective")):
            with self.assertRaises(ValueError):
                project(changed, self.log, self.timing())

    def test_missing_harness_completion(self):
        with self.assertRaises(ValueError):
            project(self.feedback, self.log, self.timing().rsplit("\n", 2)[0] + "\n")

    def test_misleading_probe(self):
        with self.assertRaises(ValueError):
            project(self.feedback.replace("Fail None", "Pass None", 1), self.log, self.timing())

    def test_wrong_snapshot_delivery(self):
        records = [dict(r) for r in self.records]
        records[3]["message"] = records[3]["message"].replace("a" * 64, "c" * 64)
        with self.assertRaises(ValueError):
            project(self.feedback, self.log, self.timing(records))

    def test_delivery_before_deferrals(self):
        records = [dict(self.records[i], index=n) for n, i in enumerate((3, 0, 1, 2, 4, 5, 6))]
        with self.assertRaises(ValueError):
            project(self.feedback, self.log, self.timing(records))

    def test_contradictory_harness_flag(self):
        records = [dict(r) for r in self.records]
        records[0]["accepted"] = True
        with self.assertRaises(ValueError):
            project(self.feedback, self.log, self.timing(records))

    def test_empty_feedback(self):
        with self.assertRaises(ValueError):
            project("", self.log, self.timing())

    def test_duplicate_candidate(self):
        with self.assertRaises(ValueError):
            harness(self.log + self.log.splitlines()[0] + "\n")


class ParentInclusionEvidence(unittest.TestCase):
    def capture(self):
        candidates = {"contextual": "1" * 64, "valid": "2" * 64}
        log = "".join(f"P121 ParentCandidate {role} {value}\n" for role, value in candidates.items())
        feedback, timing = ["Feedback 1 p121_parent"], []
        schedule = (("contextual", "Fail", "CertificateUnproven"),
                    ("valid", "Fail", "CertificateUnproven"),
                    ("valid", "Pass", "None"), ("contextual", "Fail", "None"))
        for i, (role, status, reason) in enumerate(schedule):
            feedback.append(f"{i+1} Objective {candidates[role]} {'a'*64} {'b'*64} - {'b'*64} - {status} {reason}")
            accepted, deferred = status == "Pass", reason == "CertificateUnproven"
            message = ("CHECK_POS: accepted" if accepted else
                       "CHECK_POS: pending: CertificateUnproven" if deferred else "CHECK_POS: rejected: None")
            timing.append(dict(type="instr", run="parent", test="crosslink_" + INCLUSION_CASE,
                               index=i, kind="CHECK_POS", accepted=accepted, message=message,
                               failed=False, should_fail=not accepted and not deferred))
        feedback.append("5 End")
        timing.append(dict(type="test", run="parent", test="crosslink_" + INCLUSION_CASE,
                           passed=True, failed_count=0, instr_count=4))
        return dict(log=log, BFT_FEEDBACK_TRACE="\n".join(feedback) + "\n",
                    timing="".join(json.dumps(row) + "\n" for row in timing))

    def test_contextual_schedule_and_supplied_premises(self):
        rows = parent_project(self.capture(), INCLUSION_CASE, contextual=True)
        self.assertEqual([row["verdict"] for row in rows], ["Defer", "Defer", "Accept", "Reject"])
        self.assertEqual([row["parentKnown"] for row in rows], [False, False, True, True])
        self.assertEqual([row["contextual"] for row in rows], [False, True, True, False])
        self.assertTrue(all(row["intrinsic"] and row["known"] for row in rows))

    def test_misleading_probe_and_harness(self):
        faults = (("BFT_FEEDBACK_TRACE", "CertificateUnproven", "None"),
                  ("BFT_FEEDBACK_TRACE", "Fail None", "Pass None"),
                  ("timing", "pending: CertificateUnproven", "rejected: None"),
                  ("timing", '"accepted": false', '"accepted": true'),
                  ("timing", '"should_fail": false', '"should_fail": true'))
        for key, before, after in faults:
            with self.subTest(key=key, before=before):
                capture = self.capture()
                capture[key] = capture[key].replace(before, after, 1)
                with self.assertRaises(ValueError):
                    parent_project(capture, INCLUSION_CASE, contextual=True)

    def test_missing_verdict(self):
        capture = self.capture()
        lines = capture["BFT_FEEDBACK_TRACE"].splitlines()
        del lines[1]
        lines[1:] = [str(i) + " " + line.split(" ", 1)[1] for i, line in enumerate(lines[1:], 1)]
        capture["BFT_FEEDBACK_TRACE"] = "\n".join(lines) + "\n"
        with self.assertRaises(ValueError):
            parent_project(capture, INCLUSION_CASE, contextual=True)


class HeaderCountEvidence(unittest.TestCase):
    def capture(self, kind):
        capture = ParentInclusionEvidence().capture()
        case = HEADER_COUNT_CASES[kind]
        capture["log"] = capture["log"].replace("contextual", "intrinsic")
        capture["log"] += f"P121 HeaderCount {kind} 3 {2 if kind == 'short' else 4} 3\n"
        capture["BFT_FEEDBACK_TRACE"] = capture["BFT_FEEDBACK_TRACE"].replace("CertificateUnproven", "None", 1)
        rows = [json.loads(line) for line in capture["timing"].splitlines()]
        for row in rows:
            row["test"] = "crosslink_" + case
        rows[0].update(should_fail=True, message="CHECK_POS: rejected: None")
        params = dict(rows[0], kind="SET_PARAMS", should_fail=False, accepted=True,
                      message="file bc_confirmation_depth_sigma: 3, node bc_confirmation_depth_sigma: 3")
        for row in rows[:-1]:
            row["index"] += 1
        rows[-1]["instr_count"] += 1
        params["index"] = 0
        capture["timing"] = "".join(json.dumps(row) + "\n" for row in [params, *rows])
        return capture

    def test_both_intrinsic_count_schedules(self):
        for kind, case in HEADER_COUNT_CASES.items():
            capture = self.capture(kind)
            header_count_manifest(capture, kind)
            rows = parent_project(capture, case)
            self.assertEqual([row["verdict"] for row in rows], ["Reject", "Defer", "Accept", "Reject"])
            self.assertEqual([row["intrinsic"] for row in rows], [False, True, True, False])
            self.assertEqual([row["parentKnown"] for row in rows], [False, False, True, False])
            self.assertTrue(all(row["known"] and row["contextual"] for row in rows))

    def test_intrinsic_invalid_cannot_defer_or_pass(self):
        for replacement in ("Fail CertificateUnproven", "Pass None"):
            capture = self.capture("short")
            capture["BFT_FEEDBACK_TRACE"] = capture["BFT_FEEDBACK_TRACE"].replace("Fail None", replacement, 1)
            with self.assertRaises(ValueError):
                parent_project(capture, HEADER_COUNT_CASES["short"])

    def test_count_metadata_matches_actual_parameter(self):
        for field, before, after in (("log", "short 3 2 3", "short 3 3 3"),
                                     ("timing", "bc_confirmation_depth_sigma: 3", "bc_confirmation_depth_sigma: 4")):
            capture = self.capture("short")
            capture[field] = capture[field].replace(before, after)
            with self.assertRaises(ValueError):
                header_count_manifest(capture, "short")


class LinkageEvidence(unittest.TestCase):
    def test_intrinsic_linkage_schedule_and_false_deferral(self):
        capture = HeaderCountEvidence().capture("short")
        capture["log"] = "".join(line + "\n" for line in capture["log"].splitlines()
                                  if not line.startswith("P121 HeaderCount "))
        capture["log"] += "P121 HeaderLinkage 3 3 1\n"
        records = [json.loads(line) for line in capture["timing"].splitlines()]
        for row in records:
            row["test"] = "crosslink_" + LINKAGE_CASE
        capture["timing"] = "".join(json.dumps(row) + "\n" for row in records)
        linkage_manifest(capture)
        for metadata in ("3 2 1", "3 3 2", "4 4 1"):
            with self.subTest(metadata=metadata), self.assertRaises(ValueError):
                linkage_manifest(dict(capture, log=capture["log"].replace("3 3 1", metadata)))
        rows = parent_project(capture, LINKAGE_CASE)
        self.assertEqual([row["intrinsic"] for row in rows], [False, True, True, False])
        self.assertEqual([row["verdict"] for row in rows], ["Reject", "Defer", "Accept", "Reject"])
        self.assertTrue(all(row["known"] and row["contextual"] for row in rows))
        capture["BFT_FEEDBACK_TRACE"] = capture["BFT_FEEDBACK_TRACE"].replace("Fail None", "Fail CertificateUnproven", 1)
        with self.assertRaises(ValueError):
            parent_project(capture, LINKAGE_CASE)


class CitationBoundEvidence(unittest.TestCase):
    def test_retry_preserves_pointer_pow_parent_and_heights(self):
        pointer = "a" * 64
        parents = [str(i) * 64 for i in range(1, 4)]
        lines = [f"P121 Citation {pointer} {parent} {height} {bound} {verdict}"
                 for bound, verdicts in (("-", ["Defer"] * 3), ("150", ["Reject", "Accept", "Accept"]))
                 for parent, height, verdict in zip(parents, (149, 150, 151), verdicts)]
        self.assertEqual(len(citation_bound_rows("\n".join(lines))), 6)
        with self.assertRaises(ValueError):
            citation_bound_rows("\n".join(lines + ["P121 Citation malformed row"]))
        for index, changed in ((1, lines[1].replace(pointer, parents[0])),
                               (2, lines[2].replace(parents[2], parents[0])),
                               (3, lines[3].replace(" 149 ", " 148 ")),
                               (4, lines[4].replace(" 150 Accept", " 151 Accept"))):
            altered = lines.copy()
            altered[index] = changed
            with self.assertRaises(ValueError):
                citation_bound_rows("\n".join(altered))


class ParentBoundEvidence(unittest.TestCase):
    def test_host_feedback_must_bind_the_same_parent_snapshot_and_candidates(self):
        parent, snapshot = "a" * 64, "b" * 64
        keys = [str(i) * 64 for i in range(1, 4)]
        schedule = [(150, "Fail"), (300, "Pass"), (450, "Pass")]
        log = "".join(f"P121 ParentBound {parent} 300 {key} {bound} {bound} {status}\n"
                      for key, (bound, status) in zip(keys, schedule))
        feedback = ["Feedback 1 host", f"1 Objective {parent} {snapshot} - - - - Pass None"]
        for ordinal, (key, (_, status)) in enumerate(zip(keys, schedule), 2):
            feedback.append(f"{ordinal} Objective {key} {snapshot} - - - - {status} None")
        trace = "\n".join(feedback + ["5 End", ""])
        rows = parent_bound_project(log, trace)
        self.assertEqual([r["verdict"] for r in rows], ["Reject", "Accept", "Accept"])
        for changed in (trace.replace(parent, keys[0], 1),
                        trace.replace(keys[0], keys[1], 1),
                        trace.replace(f"{keys[0]} {snapshot}", f"{keys[0]} {parent}"),
                        trace.replace("Fail None", "Pass None")):
            with self.assertRaises(ValueError):
                parent_bound_project(log, changed)


if __name__ == "__main__":
    unittest.main()
