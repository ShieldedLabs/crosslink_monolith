"""Offline checks for the property browser."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import export
import verify


class BrowserTests(unittest.TestCase):
    def test_catalogue(self):
        data = export.catalogue()
        ids = [p["id"] for p in data["entries"]]
        self.assertEqual(len(ids), len(set(ids)))
        seed = next(p for p in data["entries"] if p["id"] == "NET-S001")
        self.assertEqual({link["title"]: link["path"] for link in seed["links"]},
                         seed["artifacts"])
        self.assertNotIn("report", seed)
        statement = seed["operators"][0]
        self.assertIn("MeetsSeedDeadline(rows) ==", statement["code"])
        self.assertIn("OnTime(a.at, b.at)", statement["code"])
        self.assertNotIn("====", statement["code"])
        self.assertIn("WeightedPacketJump", export.render(data))

    def test_export_escapes_script_end(self):
        self.assertNotIn("</script><script>", export.render({"text": "</script><script>"}))

    def test_refresh_lines_and_commit(self):
        path = "example.tla"
        for head, offset in [("first", 0), ("second", 2)]:
            sources = export.Sources(head)
            sources.read = lambda _: ("\n" * offset + "Check ==\n    TRUE\nNext == FALSE", True)
            link = sources.operator(path, "Check")
            self.assertTrue(link["url"].endswith(f"/{head}/example.tla#L{1+offset}-L{2+offset}"))
            self.assertEqual(link["code"], "Check ==\n    TRUE")
            sources.read = lambda _: ("Check == FALSE", False)
            self.assertIsNone(sources.operator(path, "Check")["url"])

    def test_report_requires_same_inputs(self):
        with TemporaryDirectory() as tmp, patch.object(verify, "fingerprint", return_value="now"):
            path = Path(tmp) / "results.json"
            report = dict(property={"id": "NET-S001"}, tier="fast", checks=[], stable=True,
                          head=verify.version("git", "rev-parse", "HEAD"), dirty=True,
                          started="2026-12-15", passed=True)
            for digest in ("old", "now"):
                path.write_text(json.dumps(dict(report, digest=digest)))
                properties = export.catalogue(path)["entries"]
                seed = next(p for p in properties if p["id"] == "NET-S001")
                self.assertEqual(seed["report"]["matches"], digest == "now")

    def test_multiple_fork_reports(self):
        with TemporaryDirectory() as tmp, patch.object(verify, "fingerprint", return_value="inputs"):
            reports = []
            for key, passed in [("FC-S002", False), ("FC-S003", True)]:
                path = Path(tmp) / f"{key}.json"
                report = dict(property={"id": key}, tier="all", checks=[], stable=True,
                              head=verify.version("git", "rev-parse", "HEAD"), dirty=True,
                              started="2026-12-18", passed=passed, digest="inputs")
                path.write_text(json.dumps(report))
                reports.append(path)
            props = {p["id"]: p for p in export.catalogue(reports)["entries"]}
            self.assertFalse(props["FC-S002"]["report"]["passed"])
            self.assertTrue(props["FC-S003"]["report"]["passed"])
            self.assertNotIn("report", props["FC-S001"])
