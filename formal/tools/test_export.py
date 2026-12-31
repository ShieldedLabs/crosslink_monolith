"""Offline checks for the property browser."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import export
import verify


class BrowserTests(unittest.TestCase):
    def test_human_review_summary_is_exported_without_approving_properties(self):
        summary = {"FC-S001": {"aspects": {"intent": {
            "count": 1, "rows": [{"reviewer": "example", "verdict": "disagree",
                                  "note": "</script><script>alert(1)</script>"}]}}}}
        with patch.object(export.human_review, "review_summary", return_value=summary):
            data = export.catalogue()
        self.assertEqual(data["human_reviews"], summary)
        html = export.render(data)
        self.assertNotIn("</script><script>alert(1)</script>", html)
        self.assertIn("Human reviews", html)
        self.assertTrue(all("approved" not in p for p in data["entries"]))

    def test_catalogue(self):
        data = export.catalogue()
        ids = [p["id"] for p in data["entries"]]
        self.assertEqual(len(ids), len(set(ids)))
        aliases = [a for p in data["entries"] for a in p.get("aliases", [])]
        self.assertEqual(len(ids + aliases), len(set(ids + aliases)))
        tl1 = next(p for p in data["entries"] if p["id"] == "TL-S001")
        self.assertIn("P-035", tl1["aliases"])
        votes = next(p for p in data["entries"] if p["id"] == "TL-V001")
        self.assertTrue({"P-048", "P-049", "P-050"}.issubset(votes["aliases"]))
        self.assertNotIn("P-071", ids + aliases)
        bound = next(o for o in votes["obligations"] if o["id"] == "P-071")
        self.assertEqual(bound["predicate"], "VoteTableBound")
        self.assertEqual(bound["category"], "Resources")
        retention = next(p for p in data["entries"] if p["id"] == "P-072")
        self.assertNotIn("P-073", ids + aliases)
        self.assertEqual([(o["id"], o["predicate"]) for o in retention["obligations"]],
                         [("P-073", "ReferenceIntegrity")])
        self.assertEqual(votes["rule"]["source"]["title"], "Equivocation")
        seed = next(p for p in data["entries"] if p["id"] == "NET-S001")
        self.assertTrue({"P-100", "P-101", "P-102"}.issubset(seed["aliases"]))
        self.assertEqual({link["title"]: link["path"] for link in seed["links"]},
                         seed["artifacts"])
        self.assertNotIn("report", seed)
        statement = seed["operators"][0]
        self.assertIn("MeetsSeedDeadline(rows) ==", statement["code"])
        self.assertIn("OnTime(a.at, b.at)", statement["code"])
        self.assertNotIn("====", statement["code"])
        self.assertIn("WeightedPacketJump", export.render(data))

    def test_review_groups_preserve_ids_and_sources(self):
        entries = {p["id"]: p for p in export.catalogue()["entries"]}
        for key, ids in {"P-069": [74], "P-076": [77, 105], "P-078": [79, 80],
                         "P-090": [99], "P-091": [106], "P-093": [94]}.items():
            expected = [f"P-{i:03}" for i in ids]
            self.assertTrue(entries.keys().isdisjoint(expected))
            self.assertEqual([o["id"] for o in entries[key]["obligations"]], expected)
        for name, alias in [("NET-L001", "P-103"), ("NET-S002", "P-104")]:
            self.assertIn(alias, entries[name]["aliases"])
            self.assertNotIn("human_review", entries[name])
        self.assertIn("transport.rs", [s["title"] for s in entries["P-076"]["links"]])
        self.assertEqual(entries["P-081"]["prerequisites"], [f"P-08{i}" for i in range(2, 6)])
        self.assertIn("P-081", entries["P-085"]["required_by"])
        self.assertNotIn("P-081", entries["TL-L001"]["impact"]["rerun"])
        fairness = entries["P-091"]["obligations"][0]
        self.assertIn("NET-L001", fairness["required_by"])

    def test_review_links(self):
        for targets in (["missing"], ["A"], ["B", "B"], "B"):
            with self.assertRaises(ValueError):
                export.review_links({"A": dict(id="A", prerequisites=targets), "B": dict(id="B")})
        with self.assertRaises(ValueError):
            export.review_links({"A": dict(id="A", prerequisites=["B"]),
                                 "B": dict(id="B", prerequisites=["A"])})
        export.review_links({"A": dict(id="A", review_with=["B"]),
                             "B": dict(id="B", review_with=["A"])})

    def test_signing_obligations(self):
        entries = {p["id"]: p for p in export.catalogue()["entries"]}
        signer = entries["P-026"]
        self.assertIn("human_review", signer)
        self.assertEqual(entries["P-068"]["human_review"]["statements"], ["StopOnWriteError"])
        ids = [o["id"] for o in signer["obligations"]]
        self.assertEqual(ids, [f"P-{i:03}" for i in range(59, 66)])
        self.assertTrue(entries.keys().isdisjoint(ids))
        checked = {o["id"] for o in signer["obligations"] if o.get("predicate")}
        self.assertEqual(checked, {"P-060", "P-061", "P-062", "P-063", "P-064"})
        self.assertEqual([s["title"] for s in signer["links"]], list(signer["artifacts"]))

    def test_explainers(self):
        entries = export.catalogue()["entries"]
        rows = {row["id"]: row for item in entries for row in [item, *item.get("obligations", [])]}
        expected = {"P-026": "SignOnce", "P-060": "WriteBeforeSigning",
                    "P-061": "WriteBeforeSigning", "P-062": "PersistBeforePublication",
                    "P-063": "RestoreChoices",
                    "P-064": "NoRetiredSigning", "P-066": "AtomicCheckpoint",
                    "P-067": "ImageAdmission", "P-068": "StopOnWriteError",
                    "P-071": "VoteTableBound", "P-072": "PoolBound", "P-073": "ReferenceIntegrity"}
        for key, name in expected.items():
            info = rows[key]["explainer"]
            self.assertTrue(info["operator"]["code"].startswith(name + "("))
            compile(info["python"], key, "exec")
        for key in ("P-059", "P-065"):
            self.assertNotIn("operator", rows[key]["explainer"])
        for key, row in rows.items():
            if code := row.get("explainer", {}).get("python"):
                compile(code, key, "exec")
        guides = ["P-026", *(f"P-{i:03}" for i in range(59, 69))]
        for key, successor in zip(guides, guides[1:]):
            self.assertEqual(rows[key]["explainer"]["next"]["id"], successor)
        for key, successor in [("P-071", "P-072"), ("P-072", "P-073")]:
            self.assertEqual(rows[key]["explainer"]["next"]["id"], successor)

    def test_explainer_validation(self):
        entries = {"P": {"id": "P"}}
        for guides in ({"unknown": {"explanation": "Example"}},
                       {"P": {"explanation": "Example", "next": "missing"}},
                       {"P": {"explanation": "Example", "predicate": "missing#Test"}},
                       {"P": {"explanation": "Example", "pyhton": "typo"}}):
            with self.assertRaises(ValueError):
                export.attach_explainers(entries, None, guides)

    def test_rule_hierarchy(self):
        data = export.catalogue()
        rules = {p["impact"]["id"]: p["impact"] for p in data["entries"] if "impact" in p}
        self.assertEqual(set(data["order"]), set(rules))
        self.assertEqual(set(rules["B4"]["used_by"]), {"L1", "B3", "B2"})
        self.assertEqual(set(rules["B4"]["rerun"]), {
            "B4", "L1", "B3", "B2", "F1", "L2", "FC-S006", "R1", "L4", "C2", "C3", "S1", "S2",
            "Votes", *(f"TL{i}" for i in range(13)), "TL-L001", "TL-A001",
        })
        self.assertEqual(rules["B2"]["rerun"], ["B2", "R1"])
        for name, rule in rules.items():
            rerun = rule["rerun"]
            self.assertEqual(rerun[0], name)
            self.assertEqual(rerun, [key for key in data["order"] if key in rerun])
        self.assertEqual(rules["FC-S006"]["depends_on"], ["F2", "L1"])
        self.assertIn("TL-A001", rules["TL4"]["rerun"])
        for rule in (p["rule"] for p in data["entries"] if "rule" in p):
            if rule["id"] != "Votes":
                self.assertEqual(rule["source"]["title"], "Rule " + rule["id"].removeprefix("TL"))
            if rule["source"]["url"]:
                self.assertRegex(rule["source"]["url"], r"\.md#L\d+$")

    def test_discover_reports(self):
        with TemporaryDirectory() as tmp, patch.object(verify, "REPORTS", Path(tmp)), \
                patch.object(verify, "fingerprint", return_value="now"):
            report = dict(property={"id": "FC-S011"}, tier="fast", checks=[], stable=False,
                          head=verify.version("git", "rev-parse", "HEAD"), dirty=False,
                          started="2026-12-19", passed=True, digest="now")
            (Path(tmp) / "FC-S011.json").write_text(json.dumps(report))
            (Path(tmp) / "results.json").write_text("ignored")
            entries = {p["id"]: p for p in export.catalogue(all_reports=True)["entries"]}
            self.assertNotIn("report", entries["FC-S001"])
            self.assertFalse(entries["FC-S011"]["report"]["matches"])
            (Path(tmp) / "FC-S001.json").write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "Unexpected property"):
                export.catalogue(all_reports=True)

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
            # Committing unchanged checked inputs changes HEAD without changing evidence.
            path.write_text(json.dumps(dict(report, digest="now", head="earlier-commit")))
            properties = export.catalogue(path)["entries"]
            seed = next(p for p in properties if p["id"] == "NET-S001")
            self.assertTrue(seed["report"]["matches"])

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
