"""Tests for the proof-only experiment and the accounting of partial checks."""
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
import csv
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from register import capture

from . import compare as c, kernels as k, rewrite


class Rewrite(unittest.TestCase):
    def setUp(self):
        self.original = (rewrite.FORMAL / rewrite.FILE).read_bytes()
        self.body = rewrite.TEMPLATE.read_bytes()

    def test_change_is_local(self):
        candidate = rewrite.replace(self.original, self.body)
        for delim, part in ((b"theorem identity_eval ", 0), (b"theorem identity_cost ", 1)):
            self.assertEqual(self.original.split(delim)[part], candidate.split(delim)[part])
        self.assertNotEqual(candidate, self.original)

    def test_different_proof_source_or_statement(self):
        for original, replacement in ((self.original + b"\n", self.body),
                                      (self.original, self.body + b"\n"),
                                      (self.original, self.body.replace(b"theorem", b"axiom")),
                                      (self.original, self.body.replace(b"65", b"75"))):
            with self.subTest(replacement=replacement[:8]), self.assertRaises(ValueError):
                rewrite.replace(original, replacement)

    def test_existing_target_is_untouched(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(FileExistsError):
                rewrite.prepare(Path(d))
            self.assertEqual(list(Path(d).iterdir()), [])


class Comparison(unittest.TestCase):
    def setUp(self):
        row = dict(kind="theorem", module="ApplicationTrace", private=False,
                   sha256="a" * 64, kernel=[["Test"], "theorem"], axioms=[],
                   proofSha256="b" * 64)
        self.old = {c.TARGET: row, "Other": deepcopy(row)}
        self.new = deepcopy(self.old)
        self.new[c.TARGET]["proofSha256"] = "c" * 64

    def test_expected_difference(self):
        self.assertEqual(c.named(self.old, self.new, set(self.old)), [c.TARGET])
        with self.assertRaises(ValueError):
            c.named(self.old, self.old, set(self.old))

    def test_extra_changes(self):
        for key in self.old["Other"]:
            with self.subTest(field=key), self.assertRaises(ValueError):
                changed = deepcopy(self.new)
                changed["Other"][key] = None
                c.named(self.old, changed, set(self.old))

    def test_missing_rows(self):
        with self.assertRaises(ValueError):
            k.isolate({}, Path(), Path(), None, {"ALL": {}}, [])

    def test_intersection_and_union(self):
        packets = {"A": {"roots": ["a", "b"]}, "B": {"roots": ["b", "c", "d"]}}
        rows = ["A\t2\tx\taccepted\taccepted\n", "B\t3\ty\taccepted\tincomplete\n"]
        observed = {}

        def question(env, bin_dir, folder, name, roots):
            observed[name] = roots
            return f"{name}\t1\tx\taccepted\t" + ("incomplete" if name == "d" else "accepted") + "\n"

        with tempfile.TemporaryDirectory() as d, ThreadPoolExecutor(max_workers=1) as pool:
            with patch.object(k, "question", side_effect=question), patch("builtins.print"):
                k.isolate({}, Path(), Path(d), pool, packets, rows)
        self.assertEqual(observed, {"c": ["c"], "d": ["d"], "covered": ["a", "b", "c"]})


class RecordedResults(unittest.TestCase):
    def test_normalized_coverage(self):
        folder = Path(__file__).resolve().parent
        report = json.loads((folder / "coverage.json").read_text())
        self.assertEqual(report["sha256"], k.PIN)
        self.assertEqual(report["questions"], capture.sha(folder / "per-question.tsv"))
        self.assertEqual(sorted(report["axioms"]), k.ALLOWED)
        with (folder / "per-question.tsv").open() as stream:
            packets = list(csv.DictReader(stream, delimiter="\t"))
        review = json.loads((capture.REGISTER / "register.json").read_text())["packets"]
        self.assertEqual(len(review), 58)
        self.assertEqual([row["question"] for row in packets], sorted(review))
        accepted = set()
        for row in packets:
            roots = set(review[row["question"]]["roots"])
            self.assertEqual(len(roots), int(row["names"]))
            if all(row[tool] == "accepted" for tool in k.EXTRA):
                accepted.update(roots)
        self.assertEqual(len(accepted), 466)
        self.assertEqual([row["question"] for row in packets if
                          any(row[tool] != "accepted" for tool in k.EXTRA)], list(c.RETRY))
        individual = (folder / "individual.tsv").read_text().splitlines()[1:]
        all_names = {name for item in review.values() for name in item["roots"]}
        self.assertEqual([r.split("\t")[0] for r in individual], sorted(all_names - accepted))
        self.assertEqual(len(individual), 39)
        self.assertEqual(sum(map(k.both, individual)), 31)
        union = (folder / "combined.tsv").read_text()
        self.assertTrue(k.both(union))
        self.assertEqual(union.split("\t")[1], "497")

    def test_reader_and_alternative(self):
        folder = Path(__file__).resolve().parent
        original, alternate, reader = [
            json.loads((folder / (name + ".json")).read_text())
            for name in ("coverage", "alternate", "reader")]
        for report in (alternate, reader):
            self.assertEqual(report["axioms"], k.ALLOWED)
            self.assertEqual(report["format"], original["format"])
            self.assertEqual(report["checkers"], {cmd: "accepted" for cmd in k.CHECKS + k.EXTRA})
            self.assertNotEqual(report["sha256"], original["sha256"])
        self.assertEqual(reader["roots"], {"theorem": 5})
        self.assertEqual(alternate["roots"], original["roots"])
        self.assertEqual(alternate["originalSource"], rewrite.ORIGINAL)
        self.assertEqual(alternate["alternateSource"], rewrite.ALTERNATE)
        self.assertEqual(alternate["binaries"], json.loads((folder / "binaries.json").read_text()))
        self.assertEqual(alternate["retry"], capture.sha(folder / "retry.tsv"))
        rows = (folder / "retry.tsv").read_text().splitlines()[1:]
        self.assertEqual([row.split("\t")[0] for row in rows], list(c.RETRY))
        self.assertTrue(all(map(k.both, rows)))
        proof = alternate["comparison"]
        self.assertEqual(proof["changedNamedProofs"], [c.TARGET])
        self.assertEqual(proof["changedProofClosures"], list(c.RETRY))
        self.assertEqual(proof["identicalMeanings"], 58)
        self.assertEqual(proof["identicalNamedStatements"], 505)
        self.assertEqual(proof["originalDeclarations"], 5844)
        self.assertEqual(proof["alternateDeclarations"], 5845)
