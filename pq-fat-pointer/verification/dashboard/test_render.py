"""Round-trip and integrity tests of the public declaration explorer."""

from __future__ import annotations

from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest
from zipfile import ZipFile

from inventory.index import digest
from .render import pack, render, seal_page, write_terms
from . import brief, checksums, engine, inspect_lean, offline, separation, worksheets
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
        for name in ("surface.tsv", "examples.tsv"):
            (self.out / name).write_text(name)
        path = offline.path(self.out, ref)
        path.write_bytes(offline.contents(self.out, report, decisions, ref))
        offline.check(self.out, report, decisions, ref)
        with ZipFile(path) as archive:
            self.assertIsNone(archive.testzip())
            self.assertEqual(archive.read("questions/TEST-01.txt"), sheet.read_bytes())
            self.assertIn(b"Which vote?", archive.read("README.md"))
            self.assertEqual(archive.read("ENGINE.md"), engine.DOC.read_bytes())
            self.assertEqual(archive.read("dashboard/" + engine.FILE), engine.TABLE.read_bytes())
            hashes = {name: value for line in archive.read("checksums.txt").decode().splitlines()
                      for value, name in [line.split("  ")]}
            self.assertEqual(set(hashes), set(archive.namelist()) - {"checksums.txt"})
            for name, digest in hashes.items():
                self.assertEqual(sha256(archive.read(name)).hexdigest(), digest)
        with self.assertRaisesRegex(ValueError, "Offline collection"):
            offline.check(self.out, report, decisions, "3"*40)
        sheet.write_text("replaced")
        with self.assertRaisesRegex(ValueError, "Offline collection"):
            offline.check(self.out, report, decisions, ref)

    def test_partial_receipt_refused(self):
        for record in [{"full": False}, {"full": True, "fresh": ""}]:
            with self.assertRaisesRegex(ValueError, "Publication requires"):
                render({"checked": record}, self.index, self.uses, "", self.out / "not-built")
        self.assertFalse((self.out / "not-built").exists())

    def test_ambiguous_static_section(self):
        page = StaticLinks()
        with self.assertRaisesRegex(ValueError, "Duplicate section"):
            page.feed('<section id="title"></section><p id="title">Again</p>')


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

    def test_common_spec_and_two_separate_readers(self):
        data = separation.review(self.index)
        self.assertEqual(data["shared"], ["RosterSpec.Admits"])
        self.assertEqual(len(data["entries"]), len(separation.SCOPE))

    def test_importing_the_rust_model_fails_even_via_a_proof(self):
        self.index["RosterReference.check"]["proofDeps"] = ["RustRoster.prefix_len"]
        with self.assertRaisesRegex(ValueError, "Unexpected local dependency"):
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
