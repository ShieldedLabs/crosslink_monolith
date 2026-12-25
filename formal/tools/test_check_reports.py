"""Focused tests for complete, fail-closed baseline report checks."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import check_reports
import verify


class ReportTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.reports = Path(temporary.name)
        self.properties = {"P-001": {}, "P-002": {}}
        self.expected = [("Fast", "model"), ("Medium", "replay")]
        self.good = dict(property={"id": "P-001"}, tier="all",
                         checks=[{"group": group, "name": name, "ok": True}
                                 for group, name in self.expected],
                         passed=True, stable=True, head="abc", dirty=False, digest="digest")

    def write(self, key="P-001", report=None):
        (self.reports / f"{key}.json").write_text(json.dumps(self.good if report is None else report))

    def check(self):
        with patch.object(verify, "planned_checks", return_value=self.expected):
            return check_reports.check_reports(self.properties, self.reports, "abc", "digest")

    def test_complete_and_missing(self):
        self.write()
        self.assertEqual(self.check(), {"P-001": [], "P-002": ["missing report"]})
        self.write("P-002", self.good | {"property": {"id": "P-002"}})
        self.assertEqual(self.check(), {"P-001": [], "P-002": []})

    def test_failure_modes_are_distinct(self):
        bad = self.good | {"checks": [self.good["checks"][0] | {"ok": False},
                                     self.good["checks"][1]], "passed": False, "stable": False,
                           "head": "other", "dirty": True, "digest": "other"}
        self.write(report=bad)
        self.assertEqual(self.check()["P-001"], [
            "failed check", "failed or missing pass flag", "unstable run", "wrong revision",
            "dirty run", "mismatched input digest"])

    def test_invalid_and_inconsistent_reports(self):
        for report, expected in [
            (self.good | {"property": {"id": "P-002"}}, "wrong property ID"),
            (self.good | {"tier": "fast"}, "wrong tier (expected all)"),
            (self.good | {"checks": []}, "missing or invalid checks"),
            (self.good | {"checks": [self.good["checks"][0] | {"ok": False},
                                        self.good["checks"][1]]}, "failed check"),
            (self.good | {"checks": [{"ok": 1}]}, "missing or invalid checks"),
        ]:
            with self.subTest(expected=expected):
                self.write(report=report)
                self.assertIn(expected, self.check()["P-001"])
        (self.reports / "P-001.json").write_text("{")
        self.assertIn("unreadable report", self.check()["P-001"][0])

    def test_missing_required_check(self):
        self.write(report=self.good | {"checks": self.good["checks"][:1]})
        self.assertIn("missing required checks: [('Medium', 'replay')]", self.check()["P-001"])

    def test_duplicate_or_reordered_check(self):
        for checks, expected in [
            (self.good["checks"] + self.good["checks"][:1], "unexpected checks"),
            (list(reversed(self.good["checks"])), "wrong check order"),
        ]:
            with self.subTest(expected=expected):
                self.write(report=self.good | {"checks": checks})
                self.assertTrue(any(expected in problem for problem in self.check()["P-001"]))

    def test_input_applicability_retains_provenance_without_relaxing_strict_api(self):
        tested = "a" * 40
        selected = "b" * 40
        self.write(report=self.good | {"head": tested})
        path = self.reports / "P-001.json"
        original = path.read_bytes()
        with patch.object(verify, "planned_checks", return_value=self.expected):
            self.assertEqual(check_reports.check_reports(
                self.properties, self.reports, selected, "digest")["P-001"], ["wrong revision"])
            problems, provenance = check_reports.inspect_reports(
                self.properties, self.reports, selected, "digest", exact_revision=False)
        self.assertEqual(problems, {"P-001": [], "P-002": ["missing report"]})
        self.assertEqual(provenance, {"P-001": {"tested_head": tested, "digest": "digest"}})
        self.assertEqual(path.read_bytes(), original)

    def test_input_applicability_rejects_other_report_defects(self):
        cases = [
            ({"property": {"id": "OTHER"}}, "wrong property ID"),
            ({"tier": "fast"}, "wrong tier (expected all)"),
            ({"checks": []}, "missing or invalid checks"),
            ({"checks": self.good["checks"][:1]}, "missing required checks"),
            ({"checks": list(reversed(self.good["checks"]))}, "wrong check order"),
            ({"checks": [self.good["checks"][0] | {"ok": False}, self.good["checks"][1]]}, "failed check"),
            ({"passed": False}, "failed or missing pass flag"),
            ({"stable": False}, "unstable run"),
            ({"dirty": True}, "dirty run"),
            ({"digest": "changed"}, "mismatched input digest"),
            *[({"head": value}, "invalid tested revision") for value in
              (None, "", "short", "A" * 40, 123, ["a" * 40])],
        ]
        for changes, expected in cases:
            with self.subTest(changes=changes):
                self.write(report=self.good | {"head": "a" * 40} | changes)
                with patch.object(verify, "planned_checks", return_value=self.expected):
                    problems, provenance = check_reports.inspect_reports(
                        self.properties, self.reports, "b" * 40, "digest", exact_revision=False)
                self.assertTrue(any(expected in issue for issue in problems["P-001"]))
                self.assertNotIn("P-001", provenance)

    def test_provenance_uses_the_same_single_report_read_as_validation(self):
        report = self.good | {"head": "a" * 40}
        self.write(report=report)
        path = self.reports / "P-001.json"
        reads = []
        original = Path.read_text

        def read(target, *args, **kwargs):
            if target == path:
                reads.append(target)
                self.assertEqual(len(reads), 1)
            return original(target, *args, **kwargs)

        with patch.object(Path, "read_text", read), \
                patch.object(verify, "planned_checks", return_value=self.expected):
            problems, provenance = check_reports.inspect_reports(
                self.properties, self.reports, "b" * 40, "digest", exact_revision=False)
        self.assertEqual(problems["P-001"], [])
        self.assertEqual(provenance["P-001"]["tested_head"], report["head"])
        self.assertEqual(len(reads), 1)


class PlanTests(unittest.TestCase):
    def test_every_registered_property_has_checks_in_each_tier(self):
        properties = verify.registry()
        self.assertTrue(properties)
        for prop in properties.values():
            for tier in ("fast", "medium", "extensive", "all"):
                with self.subTest(property=prop["id"], tier=tier):
                    rows = verify.planned_checks(prop, tier)
                    self.assertTrue(rows)
                    self.assertEqual(len(rows), len(set(rows)))

    def test_registered_fork_report_rejects_omitted_row(self):
        prop = verify.registry()["FC-S001"]
        rows = [{"group": group, "name": name, "ok": True}
                for group, name in verify.planned_checks(prop, "all")]
        report = dict(property={"id": prop["id"]}, tier="all", checks=rows,
                      passed=True, stable=True, head="abc", dirty=False, digest="digest")
        with TemporaryDirectory() as temporary:
            path = Path(temporary) / "FC-S001.json"
            path.write_text(json.dumps(report))
            check = lambda: check_reports.check_reports(
                {prop["id"]: prop}, Path(temporary), "abc", "digest")[prop["id"]]
            self.assertEqual(check(), [])
            path.write_text(json.dumps(report | {"checks": rows[:-1]}))
            self.assertTrue(any("missing required checks" in issue for issue in check()))


if __name__ == "__main__":
    unittest.main()
