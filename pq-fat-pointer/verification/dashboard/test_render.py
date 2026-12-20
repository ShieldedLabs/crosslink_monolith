"""Round-trip and integrity tests of the public declaration explorer."""

from __future__ import annotations

from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from inventory.index import digest
from .render import pack, render, seal_page, write_terms
from . import brief, checksums, comparisons, engine, inspect_lean, offline, reproduce, review_changes, separation, worksheets
from .validate import check_page, check_terms, StaticLinks


def sample(name, *, defs=(), types=(), proofs=()) -> dict:
    # The browser must preserve this numeral even when JSON numbers on a
    # JavaScript client would otherwise be rounded to 53 bits of precision.
    kernel = [name, "term", 2**129 + 3, ["λ", "→"]]
    return {"name": name, "kernel": kernel, "kind": "def", "sha256": digest("statement", kernel),
            "module": "Fixture", "line": 12, "private": False, "typeDeps": list(types),
            "valueDeps": list(defs), "proofDeps": list(proofs)}


class Explorer(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)
        # Deliberately add recursion, a proof-only edge, an external
        # dependency, a self-reference and a redundant pair of edges.
        self.index = {
            "α": sample("α", types=["Nat", "β"], defs=["α", "β"], proofs=["γ"]),
            "β": sample("β", defs=["α"]),
            "γ": sample("γ", types=["β"]),
        }
        self.uses = {"α": "review", "β": "meaning", "γ": "evidence"}
        write_terms(self.out, self.index, self.uses, size=20)
        self.names = self.out / "names.json"
        self.coords = json.loads(self.names.read_text())
        self.chunk = self.out / "terms" / (self.coords["chunks"][0] + ".json")

    def check(self):
        check_terms(self.out, self.index, self.uses)

    def test_integers_round_trip_and_edges(self):
        self.check()
        self.assertEqual(3, len(self.coords["chunks"]))
        self.assertEqual([[1], [1], [2]], self.coords["edges"][0])
        row = json.loads(self.chunk.read_text())[0]
        self.assertEqual(["β"], row["usedBy"])
        self.assertIn(str(2**129 + 3), row["kernelJson"])

    def test_one_declaration_cannot_disappear(self):
        self.coords["names"].pop()
        self.names.write_text(pack(self.coords))
        with self.assertRaisesRegex(ValueError, "Missing declaration"):
            self.check()

    def test_nonlocal_or_negative_indices_refused(self):
        for n in [-1, 3, None, False]:
            with self.subTest(n=n):
                self.coords["edges"][0][2] = [n]
                self.names.write_text(pack(self.coords))
                with self.assertRaisesRegex(ValueError, "Invalid dependency position"):
                    self.check()

    def test_missing_proof_edge(self):
        self.coords["edges"][0][2].clear()
        self.names.write_text(pack(self.coords))
        with self.assertRaisesRegex(ValueError, "proofDeps graph"):
            self.check()

    def test_wrong_role(self):
        self.uses["α"] = "meaning"
        with self.assertRaisesRegex(ValueError, "Incorrect index"):
            self.check()

    def test_mismatched_chunk_digest(self):
        self.chunk.write_bytes(self.chunk.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "chunk hash"):
            self.check()

    def test_rehashed_but_changed_term(self):
        rows = json.loads(self.chunk.read_text())
        rows[0]["kernelJson"] = "[]"
        raw = pack(rows).encode()
        key = sha256(raw).hexdigest()
        self.coords["chunks"][0] = key
        self.names.write_text(pack(self.coords))
        (self.chunk.parent / (key + ".json")).write_bytes(raw)
        with self.assertRaisesRegex(ValueError, "Exported declaration changed"):
            self.check()

    def test_complete_static_release(self):
        for name in ["index.html", "manual/index.html", "surface.tsv", "register.json"]:
            target = self.out / name
            target.parent.mkdir(exist_ok=True)
            target.write_text("test " + name)
        listing = self.out / checksums.FILE
        listing.write_bytes(checksums.catalogue(self.out))
        expected = sha256(listing.read_bytes()).hexdigest()
        self.assertEqual(checksums.verify(self.out, expected), expected)
        with self.assertRaisesRegex(ValueError, "requested checksum"):
            checksums.verify(self.out, "0"*64)
        self.chunk.write_text("changed")
        with self.assertRaisesRegex(ValueError, "file list or contents"):
            checksums.verify(self.out, expected)
        listing.write_bytes(checksums.catalogue(self.out))
        with self.assertRaisesRegex(ValueError, "requested checksum"):
            checksums.verify(self.out, expected)
        (self.out / "extra.txt").write_text("unlisted")
        with self.assertRaisesRegex(ValueError, "file list or contents"):
            checksums.verify(self.out)
        (self.out / "link.txt").symlink_to(self.chunk)
        with self.assertRaisesRegex(ValueError, "Unexpected release path"):
            checksums.verify(self.out)

    def test_mixed_releases(self):
        (self.out / "index.html").write_text("<html><head></head></html>")
        (self.out / "register.json").write_text("{}")
        seal_page(self.out)
        check_page(self.out)
        self.names.write_text("{}")
        with self.assertRaisesRegex(ValueError, "names"):
            check_page(self.out)

    def prepare_worksheet(self, revision="2"*40):
        packet = {
            "roots": ["α", "β"], "title": "Review question", "question": "Is it exact?",
            "meaning": "The formal property.", "limit": "A scoped claim.", "formal": "open",
            "implementation": "none", "human": "pending", "reviewedBuild": "unreviewed",
            "semanticCount": 2, "evidenceCount": 3, "axioms": ["propext"],
            "trust": ["caller"], "meaningHash": "3"*64, "evidenceHash": "4"*64,
        }
        report = {"source": "1"*40, "packets": {"TEST-01": packet},
                  "modules": {"Fixture": {"path": "formal/Fixture.lean"}},
                  "trust": {"foundation": "Foundation.", "caller": "External input."}}
        for name in packet["roots"]:
            self.index[name]["type"] = "Type " + name
        data = json.dumps(report).encode()
        (self.out / "register.json").write_bytes(data)
        digest = worksheets.produce(self.out, report, self.index, revision)
        self.assertEqual(digest, sha256(data).hexdigest())
        worksheets.check(self.out, report, self.index, revision)
        return report, self.out / "worksheets" / digest / "TEST-01.txt"

    def test_worksheet_has_both_pins_and_all_named_types(self):
        report, path = self.prepare_worksheet()
        data = path.read_text()
        for text in ["Recursion excluded", "Human review · pending", "1"*40, "2"*40, "3"*64,
                     "4"*64, "Type α", "Type β", "Foundation.", "External input.", path.parent.name]:
            self.assertIn(text, data)
        with self.assertRaisesRegex(ValueError, "differs"):
            worksheets.check(self.out, report, self.index, "5"*40)

    def test_worksheet_has_no_default_approval_or_false_revision(self):
        _, path = self.prepare_worksheet("")
        data = path.read_text()
        self.assertIn("Local preview", data)
        self.assertIn("cannot record an approval", data)
        self.assertNotIn("Review material ·", data)

    def test_worksheet_rejects_changed_content_or_missing_file(self):
        report, path = self.prepare_worksheet()
        path.write_text(path.read_text().replace("pending", "reviewed"))
        with self.assertRaisesRegex(ValueError, "differs"):
            worksheets.check(self.out, report, self.index, "2"*40)
        path.unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            worksheets.check(self.out, report, self.index, "2"*40)

    def test_offline_review_bundle(self):
        ref = "2"*40
        report, sheet = self.prepare_worksheet(ref)
        decisions = [{"question": "Which vote?", "recommendation": "Check it.",
                      "codes": ["TEST-01"], "support": []}]
        for name in ("surface.tsv", "examples.tsv", comparisons.TRIALS):
            (self.out / name).write_text(name)
        pairs = [{"title": "What changed?", "intro": "Compare two examples.", "meaning": "A check.",
                  "questions": ["TEST-01"], "samples": [{"scope": "vote", "name": "all 3",
                  "caption": "One vote", "detail": "All positions signed."}]}]
        path = offline.path(self.out, ref)
        path.write_bytes(offline.contents(self.out, report, decisions, ref, pairs))
        offline.check(self.out, report, decisions, ref, pairs)
        with ZipFile(path) as archive:
            self.assertIsNone(archive.testzip())
            self.assertEqual(archive.read("questions/TEST-01.txt"), sheet.read_bytes())
            self.assertIn(b"Which vote?", archive.read("README.md"))
            self.assertIn(b"[rosters.tsv](rosters.tsv)", archive.read("README.md"))
            self.assertEqual(archive.read("rosters.tsv"), b"rosters.tsv")
            self.assertIn(b"What changed?", archive.read("README.md"))
            self.assertIn(b"All positions signed.", archive.read("README.md"))
            self.assertEqual(archive.read("ENGINE.md"), engine.DOC.read_bytes())
            self.assertEqual(archive.read("dashboard/" + engine.FILE), engine.TABLE.read_bytes())
            hashes = {name: value for line in archive.read("checksums.txt").decode().splitlines()
                      for value, name in [line.split("  ")]}
            self.assertEqual(set(hashes), set(archive.namelist()) - {"checksums.txt"})
            for name, digest in hashes.items():
                self.assertEqual(sha256(archive.read(name)).hexdigest(), digest)
        with self.assertRaisesRegex(ValueError, "Offline collection"):
            offline.check(self.out, report, decisions, "3"*40, pairs)
        sheet.write_text("replaced")
        with self.assertRaisesRegex(ValueError, "Offline collection"):
            offline.check(self.out, report, decisions, ref, pairs)

    def test_partial_receipt_refused(self):
        for record in [{"full": False}, {"full": True, "fresh": ""}]:
            with self.assertRaisesRegex(ValueError, "Publication requires"):
                render({"checked": record}, self.index, self.uses, "", self.out / "not-built")
        self.assertFalse((self.out / "not-built").exists())

    def test_ambiguous_static_section(self):
        page = StaticLinks()
        with self.assertRaisesRegex(ValueError, "Duplicate section"):
            page.feed('<section id="title"></section><p id="title">Again</p>')


class CasePairs(unittest.TestCase):
    def setUp(self):
        self.pair = next(pair for pair in comparisons.PAIRS if pair[0] == "limit")
        self.report = {"packets": dict.fromkeys(self.pair[5])}

    def describe(self, *, right_name="oversize proof", statement="a", model="reject",
                 sections=("52", "80", "1048444")):
        lines = [
            ["payload at byte limit", "238", "1048576", "a"*64, "b"*64,
             "132", "132", "132", "eligible", "132", "no", *sections],
            [right_name, "238", "1048577", statement*64, "c"*64,
             "reject", "reject", "reject", "eligible", model, "no", "-", "-", "-"],
        ]
        data = comparisons.examples.HEADER + "".join(
            "admission\t" + "\t".join(row) + "\n" for row in lines)
        with patch.object(comparisons, "PAIRS", [self.pair]):
            return comparisons.describe(self.report, data.encode())

    def test_limit_examples_use_the_same_public_bytes(self):
        self.assertEqual(self.describe()[0]["samples"][1]["name"], "oversize proof")
        with self.assertRaisesRegex(ValueError, "input relationship"):
            self.describe(statement="f")

    def test_model_must_have_run_on_both_limit_cases(self):
        with self.assertRaisesRegex(ValueError, "direct model runs"):
            self.describe(model="skipped")

    def test_missing_case_or_question_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "Unexpected example"):
            self.describe(right_name="other input")
        self.report["packets"].popitem()
        with self.assertRaisesRegex(ValueError, "Missing review questions"):
            self.describe()

    def test_trial_table_records_two_statement_sources(self):
        cases = {("vote", name): ["vote", name, "238", "3", s*64, b*64]
                 for name, s, b in [("origin", "1", "2"), ("signed", "3", "4")]}
        row = dict(name="trial", mode="fixed", pins="origin", vote="signed", size=316,
                   admitted=True, matched=False, proof="5"*64, roster="6"*64)
        result = comparisons.trial_line(row, cases)
        self.assertEqual(len(result), len(comparisons.TRIAL_HEADER))
        self.assertEqual(result, ("trial", "fixed", "origin", "signed", "316", "admit", "reject",
                                  "1"*64, "3"*64, "4"*64, "5"*64, "6"*64))
        row.update(admitted=False, roster=None)
        rejected = comparisons.trial_line(row, cases)
        self.assertEqual(rejected[5:7], ("reject", "reject"))
        self.assertEqual(rejected[-1], "-")

    def test_every_case_name_can_be_linked(self):
        keys = [pair[0] for pair in comparisons.PAIRS]
        self.assertEqual(len(keys), len(set(keys)))
        for pair in comparisons.PAIRS:
            self.assertRegex(pair[0], "^[a-z]+$")
            self.assertNotEqual(pair[6][:2], pair[7][:2])


class Reproduction(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)
        (self.out / "manual").mkdir()
        for name in ("index.html", "manual/index.html", "names.json", "surface.tsv"):
            (self.out / name).write_text(name)
        release = "1" * 40
        files = {"register": self.out / "register.json", "examples": self.out / "examples.tsv",
                 "offline": offline.path(self.out, release)}
        self.record = {"source": "2"*40, "review": release, "inventory": "3"*64}
        for key, path in files.items():
            path.write_text(key)
            self.record[key] = sha256(path.read_bytes()).hexdigest()
        data = checksums.catalogue(self.out)
        (self.out / checksums.FILE).write_bytes(data)
        self.record["checksums"] = sha256(data).hexdigest()
        self.text = "Test\n```toml\n" + "".join(
            f'{k} = "{v}"\n' for k, v in self.record.items()) + "```\n"
        self.report = {"source": self.record["source"], "checked": {
            "examplesDigest": self.record["examples"], "inventory": self.record["inventory"]}}

    def test_one_unambiguous_release(self):
        self.assertEqual(reproduce.parse_record(self.text), self.record)
        for edit in ("", self.text * 2, self.text.replace("source =", "old ="),
                     self.text.replace(self.record["review"], "main"),
                     self.text.replace(self.record["checksums"], self.record["checksums"][:40])):
            with self.assertRaises(ValueError):
                reproduce.parse_record(edit)

    def test_input_fields_match_the_measured_revision(self):
        def check(record):
            reproduce.confirm_sources(record, self.report, self.record["review"], self.record["register"])
        check(self.record)
        for key in ("review", "source", "inventory", "register", "examples"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                check(dict(self.record, **{key: "9"*len(self.record[key])}))

    def test_output_record_covers_the_offline_package(self):
        reproduce.verify_files(self.out, self.record)
        for key in ("register", "examples", "checksums", "offline"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                reproduce.verify_files(self.out, dict(self.record, **{key: "9"*64}))

    def test_each_rendered_file_must_match(self):
        (self.out / "manual/index.html").write_text("changed")
        with self.assertRaisesRegex(ValueError, "contents"):
            reproduce.verify_files(self.out, self.record)
        (self.out / checksums.FILE).write_bytes(checksums.catalogue(self.out))
        with self.assertRaisesRegex(ValueError, "requested checksum"):
            reproduce.verify_files(self.out, self.record)


class EngineDependencies(unittest.TestCase):
    def setUp(self):
        self.project = Path.cwd().resolve()
        self.lock = {"package": [
            {"name": "crosslink-engine", "version": "0.1.0"},
            {"name": "unit", "version": "1.0",
             "source": "registry+https://github.com/rust-lang/crates.io-index", "checksum": "a"*64},
            {"name": "unit", "version": "2.0",
             "source": "registry+https://github.com/rust-lang/crates.io-index", "checksum": "b"*64},
            {"name": "model", "version": "1.2.3"}
        ]}
        self.root = f"0crosslink-engine v0.1.0 ({self.project}/engine)|host-products,default\n"
        self.deps = f"1unit v1.0 (proc-macro)|\n1model v1.2.3 ({self.project}/model)|\n2unit v1.0|\n"

    def build(self, deps):
        return engine.graph(self.root + deps, self.lock, self.project)

    def test_engine_deduplicates_edges_with_portable_paths(self):
        tsv = self.build(self.deps)
        self.assertNotIn(str(self.project), tsv)
        self.assertIn("default,host-products\tmodel,unit", tsv)
        self.assertEqual(tsv.count("a"*64), 1)
        self.assertEqual(len(tsv.splitlines()), 4)

    def test_engine_rejects_unrecognised_or_mixed_sources(self):
        for extra in ("1absent v1.0|\n", "1unit v2.0|\n", "1unit v1.0|other\n",
                      "1model v1.2.3 (/outside)|\n", "1model v1.2.3|\n", "1unit v1.0 (*)|\n",
                      "4unit v1.0|\n", self.root):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                self.build(self.deps + extra)

    def test_engine_checks_manifest_and_features(self):
        self.root = self.root.replace("host-products,default", "default")
        with self.assertRaisesRegex(ValueError, "host-products"):
            self.build(self.deps)

    def test_engine_checks_pin_and_location(self):
        self.lock["package"][1]["checksum"] = ""
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.build(self.deps)
        with self.assertRaisesRegex(ValueError, "Source location"):
            engine.check_line(Path(__file__), "1", "main")


class DecisionBrief(unittest.TestCase):
    def test_missing_open_goals_and_redirected_links(self):
        report = {"packets": {"APP-01": {"formal": "open"}, "THR-01": {"formal": "conditional"}}}
        source = """## Read these questions first

| Decision | Recommendation | Primary review |
| --- | --- | --- |
| Meaning? | Decide this. | [APP-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-01) |

## How the original Lean results fit

## Complete reading order

| First question | Supporting questions |
| --- | --- |
| APP-01 | THR-01 |

## Assumptions to challenge
"""
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "Review.md"
            path.write_text(source)
            self.assertEqual(brief.decisions(report, path)[0]["codes"], ["APP-01"])
            self.assertEqual(brief.decisions(report, path)[0]["support"], ["THR-01"])
            for extra in ["APP-01", "THR-01 THR-01", "NO-01"]:
                with self.assertRaisesRegex(ValueError, "every question exactly once"):
                    path.write_text(source.replace("THR-01", extra))
                    brief.decisions(report, path)
            path.write_text(source.replace("| APP-01 |", "| THR-01 |"))
            with self.assertRaisesRegex(ValueError, "Mismatched reading order"):
                brief.decisions(report, path)
            path.write_text(source)
            report["packets"]["APP-02"] = {"formal": "open"}
            with self.assertRaisesRegex(ValueError, "Open goals missing"):
                brief.decisions(report, path)
            path.write_text(source.replace("question/APP-01", "question/APP-02"))
            with self.assertRaisesRegex(ValueError, "Invalid review decision"):
                brief.decisions(report, path)


class IndependentReaders(unittest.TestCase):
    def setUp(self):
        def row(name, module, *, types=(), proof=(), external=None):
            external = external or {}
            return {"name": name, "module": module, "typeDeps": list(types),
                    "valueDeps": list(external), "proofDeps": list(proof), "external": external}
        self.index = {
            name: row(name, name.split(".", 1)[0]) for name in separation.SCOPE
        }
        def replace(name, module, **kwargs):
            self.index[name] = row(name, module, **kwargs)
        replace("FlatContract.screen", "FlatPublic")
        replace("FlatContract.Caller.read", "FlatPublic", types=["FlatContract.screen"])
        replace("RustPilot.execute", "Pilot", types=["RustRoster.prefix_len"])
        replace("RustPilot.packed_eq", "Pilot")
        replace("RustPilot.execute_correct", "Pilot", proof=["RustPilot.packed_eq"])
        replace("Admission.execute_agrees", "Admission", types=["RustPilot.execute", "RosterReference.check"],
                proof=["RustPilot.execute_correct", "RosterReference.check_iff"])
        replace("RosterReference.check", "RosterReference", external={"Nat": "Init.Prelude"})
        replace("RustRoster.prefix_len", "RustRoster", external={"bytes": "Aeneas.Std"})
        replace("RosterReference.check_iff", "RosterConformance",
                types=["RosterSpec.Admits", "RosterReference.check"])
        replace("Admission.rust_bytes", "Admission", types=["RosterSpec.Admits", "RustRoster.prefix_len"])
        replace("Admission.agree", "Admission", proof=["Admission.rust_bytes", "RosterReference.check_iff"])
        replace("RosterReference.admit", "RosterReference", types=["RosterReference.check"])
        replace("RosterReference.admit_iff", "RosterConformance",
                types=["RosterReference.admit", "RosterSpec.Parts"])
        replace("RosterReference.admit_none_iff", "RosterConformance")
        replace("RustRoster.admit", "RustRoster", types=["RustRoster.prefix_len"])
        replace("RustPilot.partition", "Pilot")
        replace("RustPilot.bytes", "Pilot.Read")
        replace("RustPilot.readParts", "Pilot", types=["RustPilot.bytes"])
        replace("RustPilot.admit_spec", "Pilot",
                types=["RustRoster.admit", "RustPilot.readParts", "RustPilot.partition"])
        replace("RustPilot.executeParts", "Pilot", types=["RustRoster.admit", "RustPilot.readParts"])
        replace("RustPilot.executeParts_correct", "Pilot", proof=["RustPilot.admit_spec", "RustPilot.packed_eq"])
        replace("Admission.executeParts_agrees", "Admission",
                types=["RustPilot.executeParts", "RosterReference.admit"],
                proof=["RustPilot.executeParts_correct", "RosterReference.check_iff"])
        replace("Admission.admit_agrees", "Admission",
                types=["RustRoster.admit", "RustPilot.readParts", "RosterReference.admit"],
                proof=["RustPilot.admit_spec", "RosterReference.check_iff"])
        replace("FlatSpec.parts_iff", "RosterEncoding")
        replace("FlatSpec.Admissible", "FlatStatement")
        replace("FlatSpec.rosterBytes", "FlatStatement")
        replace("Admission.admit_typed", "Admission",
                types=["RustRoster.admit", "RosterSpec.Admits", "FlatSpec.Admissible",
                       "FlatSpec.rosterBytes", "RustPilot.readParts"],
                proof=["Admission.admit_agrees", "RosterReference.admit_iff",
                       "RosterReference.admit_none_iff", "FlatSpec.parts_iff"])
        replace("Admission.bad_lengths", "Admission", types=["RustRoster.admit", "RustRoster.prefix_len"])
        replace("Blake3Chunk.compress", "Blake3Chunk")
        replace("Blake3Chunk.keyed", "Blake3Chunk", types=["Blake3Chunk.compress"])
        replace("Blake3Chunk.derive", "Blake3Chunk", types=["Blake3Chunk.compress"])
        replace("FatPointer.Blake3.wires", "Compression")
        replace("FatPointer.Blake3.wires_iff", "Compression")
        replace("Blake3Agreement.compression", "Blake3Agreement")
        for proof, endpoints in separation.HASH_LINKS.items():
            replace(proof, "Blake3Agreement", types=endpoints)
        self.index["Blake3Agreement.gates"]["proofDeps"] = [
            "FatPointer.Blake3.wires_iff", "Blake3Agreement.compression"]
        replace("FatPointer.Wots.digits", "Unrank")
        replace("WotsAgreement.matches_iff", "WotsAgreement",
                types=["WotsPlacement.Matches", "FatPointer.Wots.digits"])
        replace("FlatSpec.ValidFatPointer", "FlatApplication")
        replace("FlatSpec.Disclosed.checkArrays", "DisclosedVote", types=["FlatSpec.ValidFatPointer"])

        replace("FlatSpec.roster_unique", "FlatWitness")
        replace("FlatSpec.Disclosed.parse", "DisclosedVote")
        replace("FlatSpec.checkWitness", "FlatWitness")
        replace("FlatContract.Caller.Matches", "FlatPublic")
        replace("FlatContract.RosterComparison.compareParts", "FlatRosterComparison",
                types=["FlatContract.Caller.read", "FlatSpec.Disclosed.parse", "FlatSpec.checkWitness",
                       "FlatSpec.rosterBytes"])
        common = ["FlatContract.RosterComparison.compareParts", "RosterReference.admit"]
        replace("FlatContract.RosterComparison.checkArrays", "FlatRosterComparison", types=common)
        replace("FlatContract.RosterComparison.check_iff", "FlatRosterComparison")
        replace("FlatContract.RosterComparison.reject_iff", "FlatRosterComparison")
        replace("FlatContract.RosterComparison.fixed_iff", "FlatRosterComparison",
                types=common + ["FlatSpec.ValidFatPointer"],
                proof=["FlatContract.RosterComparison.check_iff", "FlatSpec.roster_unique"])
        replace("Admission.compare_rosters", "Admission",
                types=common + ["RustRoster.admit", "RustPilot.readParts",
                                "FlatSpec.ValidFatPointer", "FlatContract.Caller.Matches"],
                proof=["Admission.admit_agrees", "FlatContract.RosterComparison.check_iff",
                       "FlatContract.RosterComparison.reject_iff"])

    def test_comparison_needs_actual_roster_and_signature_checks(self):
        name = "FlatContract.RosterComparison.compareParts"
        deps = self.index[name]["typeDeps"]
        for omitted in deps:
            with self.subTest(omitted=omitted):
                self.index[name]["typeDeps"] = [d for d in deps if d != omitted]
                with self.assertRaisesRegex(ValueError, "Incomplete roster comparison"):
                    separation.review(self.index)

    def test_comparison_stays_separate_from_the_rust_algorithm(self):
        self.index["FlatContract.RosterComparison.checkArrays"]["proofDeps"] = ["RustRoster.admit"]
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_fixed_roster_proof_needs_uniqueness(self):
        self.index["FlatContract.RosterComparison.fixed_iff"]["proofDeps"].remove("FlatSpec.roster_unique")
        with self.assertRaisesRegex(ValueError, "must use uniqueness"):
            separation.review(self.index)

    def test_substitution_needs_both_sides_of_the_comparison(self):
        name = "Admission.compare_rosters"
        deps = self.index[name]["proofDeps"]
        for omitted in deps:
            with self.subTest(omitted=omitted):
                self.index[name]["proofDeps"] = [d for d in deps if d != omitted]
                with self.assertRaisesRegex(ValueError, "Substitution needs"):
                    separation.review(self.index)

    def test_common_spec_and_two_separate_readers(self):
        data = separation.review(self.index)
        self.assertEqual(data["shared"], ["RosterSpec.Admits"])
        self.assertEqual(len(data["entries"]), len(separation.SCOPE))

    def test_importing_the_rust_model_fails_even_via_a_proof(self):
        self.index["RosterReference.check"]["proofDeps"] = ["RustRoster.prefix_len"]
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_the_split_adapter_executes_the_rust_split(self):
        self.index["RustPilot.executeParts"]["typeDeps"] = ["RustRoster.prefix_len"]
        with self.assertRaisesRegex(ValueError, "must call RustRoster.admit"):
            separation.review(self.index)

    def test_the_independent_split_cannot_import_the_model(self):
        self.index["RosterReference.admit"]["valueDeps"].append("RustRoster.admit")
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_the_typed_statement_mentions_the_roster(self):
        self.index["Admission.admit_typed"]["typeDeps"].remove("FlatSpec.rosterBytes")
        with self.assertRaisesRegex(ValueError, "intended split"):
            separation.review(self.index)

    def test_the_typed_proof_needs_the_negative_case(self):
        self.index["Admission.admit_typed"]["proofDeps"].remove("RosterReference.admit_none_iff")
        with self.assertRaisesRegex(ValueError, "each split correctness proof"):
            separation.review(self.index)

    def test_the_executable_regions_use_the_same_adapter_conversion(self):
        self.index["RustPilot.executeParts_correct"]["proofDeps"].remove("RustPilot.packed_eq")
        with self.assertRaisesRegex(ValueError, "each split correctness proof"):
            separation.review(self.index)

    def test_only_the_byte_conversion_can_be_reused_by_the_split_adapter(self):
        self.index["RustPilot.other"] = dict(self.index["RustPilot.bytes"], name="RustPilot.other")
        self.index["RustPilot.executeParts"]["valueDeps"].append("RustPilot.other")
        with self.assertRaisesRegex(ValueError, "Only the byte conversion"):
            separation.review(self.index)

    def test_the_length_lemma_exception_is_narrow(self):
        adapter = self.index["RustPilot.executeParts"]
        adapter["external"]["unrelated"] = "Mathlib.Order.Basic"
        adapter["proofDeps"].append("unrelated")
        with self.assertRaisesRegex(ValueError, "Unexpected library helper"):
            separation.review(self.index)

    def test_the_split_proofs_cannot_share_a_parser(self):
        self.index["RustPilot.admit_spec"]["proofDeps"].append("RosterSpec.Parts")
        with self.assertRaisesRegex(ValueError, "separate byte definitions"):
            separation.review(self.index)

    def test_public_screen_does_not_consult_a_witness(self):
        self.index["FlatContract.screen"]["valueDeps"].append("FlatSpec.ValidFatPointer")
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_test_adapter_really_runs_the_translation(self):
        self.index["RustPilot.execute"]["typeDeps"] = []
        with self.assertRaisesRegex(ValueError, "must invoke the generated"):
            separation.review(self.index)

    def test_slice_bound_allows_mathlib_only_through_a_proof(self):
        model = self.index["RustPilot.execute"]
        model["external"]["Eq.trans_le"] = "Mathlib.Order.Basic"
        model["proofDeps"].append("Eq.trans_le")
        entries = {item["name"]: item for item in separation.review(self.index)["entries"]}
        self.assertIn("Mathlib", entries["RustPilot.execute"]["all"]["libraries"])
        self.assertNotIn("Mathlib", entries["RustPilot.execute"]["meaning"]["libraries"])
        model["valueDeps"].append("Eq.trans_le")
        with self.assertRaisesRegex(ValueError, "Unexpected imported dependency"):
            separation.review(self.index)

    def test_equivalence_needs_the_slice_proof(self):
        self.index["RustPilot.execute_correct"]["proofDeps"] = []
        with self.assertRaisesRegex(ValueError, "input conversion"):
            separation.review(self.index)

    def test_placement_equations_cannot_call_the_decoder(self):
        self.index["WotsPlacement.Matches"]["valueDeps"].append("FatPointer.Wots.digits")
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_direct_hash_must_be_independent_of_the_circuit(self):
        self.index["Blake3Chunk.compress"]["valueDeps"].append("FatPointer.Blake3.wires")
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_indexed_hash_cannot_reuse_the_new_spec(self):
        self.index["ApplicationHash.xof"]["valueDeps"].append("Blake3Chunk.compress")
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
            separation.review(self.index)

    def test_gate_agreement_needs_the_wire_proof(self):
        self.index["Blake3Agreement.gates"]["proofDeps"].remove("FatPointer.Blake3.wires_iff")
        with self.assertRaisesRegex(ValueError, "wire and compression proofs"):
            separation.review(self.index)

    def test_hash_agreement_needs_both_definitions_in_the_statement(self):
        self.index["Blake3Agreement.keyed"]["typeDeps"].remove("ApplicationHash.xof")
        self.index["Blake3Agreement.keyed"]["proofDeps"].append("ApplicationHash.xof")
        with self.assertRaisesRegex(ValueError, "direct and modeled hash"):
            separation.review(self.index)

    def test_external_aeneas_reference_in_lean_reader(self):
        self.index["RosterReference.check"]["external"]["Nat"] = "Aeneas.Std"
        with self.assertRaisesRegex(ValueError, "Unexpected imported dependency"):
            separation.review(self.index)

    def test_both_correctness_theorems_must_mention_the_spec(self):
        self.index["Admission.rust_bytes"]["typeDeps"] = ["RustRoster.prefix_len"]
        self.index["Admission.rust_bytes"]["proofDeps"] = ["RosterSpec.Admits"]
        with self.assertRaisesRegex(ValueError, "no longer joins"):
            separation.review(self.index)

    def test_agreement_uses_both_theorems(self):
        self.index["Admission.agree"]["proofDeps"] = ["RosterReference.check_iff"]
        with self.assertRaisesRegex(ValueError, "both correctness proofs"):
            separation.review(self.index)


class ReviewChanges(unittest.TestCase):
    def setUp(self):
        root = sample(review_changes.ROOT, types=[review_changes.CONSTRUCTOR])
        root.update(kind="theorem", type="test", proofSha256="1"*64)
        ctor = sample(review_changes.CONSTRUCTOR)
        ctor.update(kind="ctor", proofSha256=None)
        for row in (root, ctor):
            row.update(axioms=[], partial=False, unsafe=False, external={})
        self.index = {r["name"]: r for r in (root, ctor)}

    def test_proof_and_rule_have_separate_effects(self):
        root, ctor = review_changes.ROOT, review_changes.CONSTRUCTOR
        proof = {**self.index, root: {**self.index[root], "proofSha256": "2"*64}}
        policy = {**proof, ctor: {**proof[ctor], "sha256": "3"*64}}
        old = review_changes.fingerprints(self.index)
        p = review_changes.compare(self.index, proof, proof_only=True)
        q = review_changes.compare(self.index, policy, proof_only=False)
        self.assertEqual(p[0], old[0])
        self.assertNotEqual(q[0], old[0])
        self.assertEqual(len({p[1], q[1], old[1]}), 3)
        with self.assertRaisesRegex(ValueError, "constructor"):
            review_changes.compare(self.index, policy, proof_only=True)
        with self.assertRaisesRegex(ValueError, "different proof"):
            review_changes.compare(self.index, self.index, proof_only=True)

    def test_changing_the_top_level_claim_invalidates_the_example(self):
        root = review_changes.ROOT
        changed = {**self.index, root: {**self.index[root], "type": "different"}}
        with self.assertRaisesRegex(ValueError, "immediate theorem"):
            review_changes.compare(self.index, changed, proof_only=False)

    def test_cannot_rewrite_a_missing_or_ambiguous_declaration(self):
        text = (Path(__file__).resolve().parents[2] / "formal/FlatStatement.lean").read_text()
        changed = review_changes.variants(text)
        self.assertNotEqual(changed["quorum"], changed["proof"])
        self.assertIn("2 * totalStake r < 3 * signedStake r", changed["proof"])
        self.assertIn("2 * totalStake r ≤ 3 * signedStake r", changed["quorum"])
        self.assertEqual(changed["proof"].replace("r < 3 * signedStake r", "r ≤ 3 * signedStake r"),
                         changed["quorum"])
        for invalid in ("", text * 2, *changed.values()):
            with self.assertRaisesRegex(ValueError, "Review the example"):
                review_changes.variants(invalid)


class LeanReader(unittest.TestCase):
    def setUp(self):
        self.index = {"Test.Check": {"private": False, "kind": "theorem", "axioms": ["propext"]},
                      "Test.Data": {"private": False, "kind": "def", "axioms": []}}
        self.report = {"packets": {"TEST-01": {"roots": list(self.index)},
                                   "TEST-02": {"roots": ["Test.Check"]}}}

    def test_checks_each_root_once(self):
        source = inspect_lean.commands(self.report, self.index, ["TEST-01", "TEST-02"])
        self.assertTrue(source.startswith("import Replay"))
        self.assertIn("#check @Test.Check", source)
        self.assertIn("#print Test.Data", source)
        self.assertEqual(source.count("#print axioms "), 2)

    def test_question_and_identifier_selection(self):
        for code in ["TEST-03", "TEST-01\n#check Nat", "../file"]:
            with self.assertRaisesRegex(ValueError, "Unknown review"):
                inspect_lean.commands(self.report, self.index, [code])
        self.report["packets"]["TEST-02"]["roots"] = ["X\n#eval 0"]
        with self.assertRaisesRegex(ValueError, "public Lean identifier"):
            inspect_lean.commands(self.report, self.index, ["TEST-02"])
        self.index["Test.Data"]["private"] = True
        with self.assertRaisesRegex(ValueError, "public Lean identifier"):
            inspect_lean.commands(self.report, self.index, ["TEST-01"])

    def test_printed_axiom_sets(self):
        sample = ("'Test.Check' depends on axioms: [propext]\n"
                  "'Test.Data' does not depend on any axioms\n")
        inspect_lean.check_axioms(sample, self.index, set(self.index))
        for invalid in [sample * 2, "", sample.replace("propext", "Classical.choice"),
                        sample.replace("Test.Data", "Test.Other")]:
            with self.assertRaises(ValueError):
                inspect_lean.check_axioms(invalid, self.index, set(self.index))

if __name__ == "__main__":
    unittest.main()
