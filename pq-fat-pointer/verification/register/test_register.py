"""Small deterministic tests of coverage, evidence and review invalidation."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import anchors, examples, rosters
from .__main__ import check, delta, preserve_history, write
from .build import catalog, modules, original_declarations, packets
from .core import closure, digest
from .capture import completed_inputs, patched_tree, reference, sha, ROOT, V, read
from .performance import measurement

# Synthetic inputs only. These examples are never published by the driver.
SRC = "3" * 40
QUESTION = "EX-01"


def fixture_git(root: Path, *args: str) -> str:
    """Prevent inherited Git settings from redirecting test writes elsewhere."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    command = ["git", "--git-dir=" + str(root / ".git"), "--work-tree=" + str(root),
               "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
               "-c", "commit.gpgsign=false", "-c", "core.hooksPath=" + os.devnull, *args]
    return subprocess.check_output(command, cwd=root, text=True, stderr=subprocess.PIPE, env=env).strip()


def item(name, kind, deps=None, proof_deps=None):
    return {"name": name, "kind": kind, "module": "Example", "unsafe": False,
            "partial": False, "private": False, "axioms": [], "line": 10,
            "sha256": "f" * 64, "proofSha256": ("0" * 64 if kind == "theorem" else None),
            "typeDeps": deps or [], "valueDeps": [], "proofDeps": proof_deps or [], "external": {}}


class Register(unittest.TestCase):
    def setUp(self):
        self.index = {row["name"]: row for row in [
            item("claim", "theorem", ["strict"], ["aux"]), item("strict", "def"),
            item("aux", "theorem", ["strict"])]}
        self.spec = {"version": 1, "trust": {"foundation": "standard", "caller": "expected vote",
                                              "extraction": "pinned model"},
                     "packet": {QUESTION: {"title": "Example", "area": "Example",
                         "question": "Review the claim?", "meaning": "A strict inequality.",
                         "limit": "Local", "implementation": "kernel", "formal": "proved",
                         "roots": ["claim"], "trust": ["caller"]}}}
        self.base = {"historical": {}, "adapt": {}, "reuse": {}}
        self.added = {"application": {"Example": "A sample."}}
        self.checked = {"pins": {"lean": "lean", "formalManifest": "a" * 64,
                                 "pilotManifest": "b" * 64},
                        "inputs": "0" * 64, "kernel": ["lean"], "fresh": "Replay",
                        "agreement": [], "admission": [], "raw": [], "full": True,
                        "examplesDigest": "f" * 64, "rosterTests": 1, "direct": [], "regions": [2, 1],
                        "screen": [], "placements": [], "compressions": 1, "orderedCalls": 1,
                        "wires": 1, "corrupted": 1, "sparse": [], "layouts": 1, "traced": 1,
                        "signing": None, "rosters": []}
        self.reviews = {"reviewers": [], "decisions": []}
        self.packet = self.spec["packet"][QUESTION]

    def report(self):
        roster = modules(self.index, self.base, self.added)
        ps = packets(self.index, self.spec, roster, self.reviews, self.base, self.checked)
        _, api = catalog(self.index, roster, ps)
        return {"modules": roster, "packets": ps, "checked": deepcopy(self.checked),
                "people": deepcopy(self.reviews["reviewers"])}, api

    def status(self):
        return self.report()[0]["packets"][QUESTION]

    def record(self):
        p = self.status()
        self.reviews = {"reviewers": [
            {"id": "human", "name": "Test only", "packets": [QUESTION],
             "appointment": "https://example.org/appointment"}],
            "decisions": [
                {"id": QUESTION, "person": "human", "decision": "reviewed", "date": "2020-01-01",
                 "source": SRC, "meaning": p["meaningHash"], "evidence": p["evidenceHash"],
                 "release": "2" * 40, "register": "3" * 64,
                 "record": "https://example.org/test", "note": "Regression test only."}]}

    def test_review_never_granted_by_run(self):
        self.assertEqual(self.status()["human"], "pending")
        self.checked["fresh"] = "different"
        self.assertEqual(self.status()["human"], "pending")
        self.assertEqual(self.reviews["decisions"], [])

    def test_direct_and_slice_tests_are_evidence(self):
        self.record()
        old = deepcopy(self.checked)
        for field in ("regions", "screen", "direct", "placements", "orderedCalls", "signing", "rosters"):
            self.checked = deepcopy(old)
            self.checked[field] = [9, 7]
            with self.subTest(field=field):
                p = self.status()
                self.assertEqual((p["human"], p["reviewedBuild"]), ("reviewed", "changed"))

    def test_transitive_change_invalidates(self):
        self.record()
        self.assertEqual(self.status()["human"], "reviewed")
        self.index["strict"]["sha256"] = "1" * 64
        self.assertEqual(self.status()["human"], "stale")

    def test_proof_change_retains_meaning(self):
        self.record()
        self.index["aux"]["proofSha256"] = "2" * 64
        p = self.status()
        self.assertEqual((p["human"], p["reviewedBuild"]), ("reviewed", "changed"))
        self.index["claim"]["axioms"] = ["Classical.choice"]
        self.assertEqual(self.status()["human"], "stale")

    def test_caller_and_lean_pin(self):
        self.record()
        self.spec["trust"]["caller"] = "another caller"
        self.assertEqual(self.status()["human"], "stale")
        self.spec["trust"]["caller"] = "expected vote"
        self.checked["pins"]["formalManifest"] = "b" * 64
        self.assertEqual(self.status()["human"], "stale")

    def test_features_and_extraction(self):
        self.added = {"extraction": {"Example": "Extracted code"}}
        with self.assertRaisesRegex(ValueError, "Undeclared extraction"):
            self.status()
        self.packet["trust"].append("extraction")
        self.checked["extraction"] = {
            "profile": {"features": ["portable"]}, "release_cfg": ["x86_64"],
            "files": {"src/lib.rs": "e" * 64, "Cargo.toml": "a" * 64, "Cargo.lock": "b" * 64}}
        self.record()
        self.checked["extraction"]["profile"]["features"] = ["accelerated"]
        self.assertEqual(self.status()["human"], "stale")
        self.checked["extraction"]["profile"]["features"] = ["portable"]
        self.checked["extraction"]["release_cfg"] = ["aarch64"]
        self.assertEqual(self.status()["human"], "stale")
        self.checked["extraction"]["release_cfg"] = ["x86_64"]
        self.checked["extraction"]["files"]["src/lib.rs"] = "a" * 64
        self.assertEqual(self.status()["human"], "stale")

    def test_removed_claim_and_repoint(self):
        self.record()
        self.packet["roots"] = ["aux"]
        self.assertEqual(self.status()["human"], "stale")
        self.packet["roots"] = ["claim"]
        del self.index["claim"]
        with self.assertRaisesRegex(ValueError, "Missing declarations"):
            self.status()

    def test_new_modules_and_exclusions(self):
        self.index["aux"]["module"] = "Recursive"
        with self.assertRaisesRegex(ValueError, "unregistered"):
            self.status()
        self.base["historical"]["Recursive"] = "Old proof"
        with self.assertRaisesRegex(ValueError, "Excluded"):
            self.status()

    def test_opaque_partial_and_new_axiom(self):
        old = self.index["aux"]
        for field, val in [("kind", "opaque"), ("kind", "axiom"), ("partial", True),
                           ("unsafe", True), ("axioms", ["sorryAx"]), ("proofSha256", None)]:
            self.index["aux"] = {**old, field: val}
            with self.subTest(field=field, value=val), self.assertRaises(ValueError):
                self.status()

    def test_closure_cycle_and_missing_edge(self):
        self.index["strict"]["valueDeps"] = ["claim"]
        self.assertEqual(closure(self.index, ["claim"]), {"claim", "strict"})
        self.assertEqual(closure(self.index, ["claim"], proofs=True), {"claim", "strict", "aux"})
        self.index["strict"]["valueDeps"] = ["lost"]
        with self.assertRaisesRegex(ValueError, "Unresolved"):
            self.status()

    def test_external_proof_only_edge(self):
        before = self.status()
        self.index["claim"]["proofDeps"].append("extra")
        self.index["claim"]["external"] = {"extra": "Mathlib.Example"}
        after = self.status()
        self.assertEqual(before["meaningHash"], after["meaningHash"])
        self.assertNotEqual(before["evidenceHash"], after["evidenceHash"])

    def test_source_display_does_not_authorize_anything(self):
        old = self.status()
        self.index["claim"].update({"line": 89, "type": "different pretty print"})
        self.assertEqual(self.status(), old)
        self.index["claim"]["private"] = True
        with self.assertRaisesRegex(ValueError, "public Lean source"):
            self.status()

    def test_unappointed_and_invalid_reviews(self):
        self.record()
        old = deepcopy(self.reviews)
        for field, val in [("person", "unknown"), ("id", "EX-02"), ("date", "2099-01-01"),
                           ("source", "HEAD"), ("release", "HEAD"), ("register", "x"),
                           ("decision", "approved"), ("note", ""),
                           ("record", "file:///evidence"), ("meaning", "...")]:
            self.reviews = deepcopy(old)
            self.reviews["decisions"][0][field] = val
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.status()
        self.reviews = old
        withdrawn = dict(old["decisions"][0], decision="withdrawn")
        self.reviews["decisions"].append(withdrawn)
        self.assertEqual(self.status()["human"], "pending")

    def test_lock_and_new_public_claim(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            old, api = self.report()
            write(old, api, root)
            check(old, api, root)
            self.index["new"] = item("new", "theorem")
            updated, next_api = self.report()
            self.assertIn("Example changed declarations", delta(old, updated))
            with self.assertRaisesRegex(ValueError, "surface changed"):
                check(updated, next_api, root)
            self.assertIn("new", next_api)
            self.checked["full"] = False
            with self.assertRaisesRegex(ValueError, "Full signed fixtures"):
                write(*self.report(), root)

    def test_review_history_is_append_only(self):
        self.record()
        events = self.reviews["decisions"]
        withdrawal = dict(events[0], decision="withdrawn")
        events.append(withdrawal)
        prior, api = self.report()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write(prior, api, root)
            events.pop()
            with self.assertRaisesRegex(ValueError, "append-only"):
                write(*self.report(), root)
            events.append(dict(withdrawal, note="Different note"))
            with self.assertRaisesRegex(ValueError, "append-only"):
                write(*self.report(), root)
            check(prior, api, root)
            events[-1] = withdrawal
            events.append(dict(events[0], date="2020-02-01", record="https://example.org/again"))
            updated, api2 = self.report()
            preserve_history(prior, updated)
            self.assertEqual(updated["packets"][QUESTION]["human"], "reviewed")
            old = deepcopy(updated)
            old["people"][0]["name"] = "Other"
            with self.assertRaisesRegex(ValueError, "assignment"):
                preserve_history(old, updated)
            del updated["packets"][QUESTION]
            with self.assertRaisesRegex(ValueError, "append-only"):
                preserve_history(prior, updated)

    def test_unmatched_withdrawal(self):
        self.record()
        events = self.reviews["decisions"]
        withdrawal = dict(events[0], decision="withdrawn")
        events.append(dict(withdrawal, source="a" * 40))
        with self.assertRaisesRegex(ValueError, "Withdrawal requires"):
            self.status()
        events[:] = [withdrawal]
        with self.assertRaisesRegex(ValueError, "Withdrawal requires"):
            self.status()

    def test_explicit_legacy_root_always_visible(self):
        self.added = {}
        self.base["reuse"]["Example"] = "Inherited"
        _, api = self.report()
        self.assertEqual(api.splitlines()[1:], ["Example\ttheorem\treview\tclaim"])

    def test_pilot_needs_correspondence_and_explicit_boundaries(self):
        self.packet["implementation"] = "pilot"
        with self.assertRaisesRegex(ValueError, "Pilot coverage"):
            self.status()
        self.added = {"extraction": {"Example": "Extracted code"}}
        self.packet["trust"].append("extraction")
        with self.assertRaisesRegex(ValueError, "machine assumptions"):
            self.status()

    def test_legacy_source_cannot_silently_change(self):
        rows = sorted([d["name"], d["kind"], d["module"], d["sha256"], d["proofSha256"], []]
                      for d in self.index.values())
        base = {"lean_inventory": digest("baseline-lean", rows), "theorems": 2,
                "definitions": 1, "additional_type_declarations": 0}
        roster = {"Example": {"role": "reuse"}}
        self.assertEqual(original_declarations(self.index, roster, base)["total"], 3)
        self.index["aux"]["proofSha256"] = "1" * 64
        with self.assertRaisesRegex(ValueError, "preserved Lean baseline"):
            original_declarations(self.index, roster, base)

    def test_generated_lemma_still_has_its_original_owner(self):
        helper = item("strict.eq_1", "theorem", ["strict"])
        helper.update(line=None, equationFor="strict")
        index = {helper["name"]: helper}
        roster = {"Before": {"role": "application"}, "Example": {"role": "reuse"}}
        rows = [["strict.eq_1", "theorem", "Example", "f" * 64, "0" * 64, []]]
        base = {"lean_inventory": digest("baseline-lean", rows), "theorems": 1,
                "definitions": 0, "additional_type_declarations": 0}
        original = original_declarations(index, roster, base)
        helper.update(module="Before", alsoIn=["Example"])
        self.assertEqual(original_declarations(index, roster, base), original)
        for changes in ({"alsoIn": []}, {"sha256": "1" * 64}, {"proofSha256": "2" * 64},
                        {"axioms": ["Classical.choice"]}):
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, "preserved Lean baseline"):
                original_declarations({helper["name"]: helper | changes}, roster, base)

    def test_new_owner_cannot_hide_excluded_origin(self):
        self.base["historical"]["Old"] = "Excluded"
        self.index["strict.eq_1"] = dict(item("strict.eq_1", "theorem", ["strict"]),
                                         line=None, equationFor="strict", alsoIn=["Old"])
        self.index["claim"]["proofDeps"].append("strict.eq_1")
        with self.assertRaisesRegex(ValueError, "Excluded or unadapted"):
            self.status()

    def test_fixtures_are_build_evidence(self):
        prior = self.status()
        self.checked["examplesDigest"] = "e" * 64
        current = self.status()
        self.assertEqual(prior["meaningHash"], current["meaningHash"])
        self.assertNotEqual(prior["evidenceHash"], current["evidenceHash"])

    def test_per_case_decisions_must_be_checked(self):
        with tempfile.TemporaryDirectory() as tmp:
            file = Path(tmp) / examples.FILE
            header = bytearray(238)
            header[64], header[75], header[76], header[78] = 1, 128, 1, 1
            rows = [examples.describe("admission", "full", bytes(header), bytes(132), "132"),
                    examples.describe("vote", "short batch", bytes(238), b"", "reject")]
            results = {"Lean": ["132", "reject traced"], "Rust": ["132", "reject"],
                       "Header": ["eligible", "reject"], "Aeneas": ["132", "outside"]}
            examples.record(file, rows, results)
            original = file.read_bytes()
            digest = sha(file)
            examples.confirm(original, digest)
            self.assertEqual(examples.parse(original)[1][11], "yes")
            self.assertEqual(examples.parse(original)[0][12:], ["52", "80", "0"])
            with self.assertRaisesRegex(ValueError, "differs from the replay"):
                examples.confirm(original.replace(b"full", b"new"), digest)
            with self.assertRaises(FileExistsError):
                examples.record(file, rows, results)
            for bad in (original.replace(b"132\t132\t132", b"132\t133\t132"),
                        original.replace(b"132\t132\t132", b"134\t134\t134"),
                        original.replace(b"reject\treject", b"accept\treject"),
                        original.replace(b"eligible", b"reject"),
                        original.replace(b"eligible\t132", b"eligible\t133"),
                        original.replace(b"outside", b"reject"),
                        original.replace(b"full", b"=full"),
                        original.replace(b"52\t80\t0", b"51\t81\t0"),
                        original.replace(b"52\t80\t0", b"52\t80\t1"),
                        original.replace(b"52\t80\t0", b"-\t-\t-"),
                        original.replace(b"52\t80\t0", b"52\t80\t00"),
                        original.replace(b"-\t-\t-", b"52\t80\t0"),
                        original + original.removeprefix(examples.HEADER.encode())):
                with self.assertRaises(ValueError):
                    examples.parse(bad)

    def test_public_header(self):
        raw = bytearray(238)
        raw[64], raw[75], raw[76], raw[78] = 1, 128, 1, 1
        self.assertEqual(examples.header_expected(raw), "eligible")
        for offset, bad in [(64, 0), (75, 127), (76, 0), (77, 4), (78, 0), (78, 2), (205, 128)]:
            changed = raw.copy()
            changed[offset] = bad
            self.assertEqual(examples.header_expected(changed), "reject")
        self.assertEqual(examples.header_expected(raw[:-1]), "reject")
        raw[76], raw[77], raw[78], raw[205] = 0, 4, 0, 128
        self.assertEqual(examples.header_expected(raw), "eligible")

    def test_build_tool_change(self):
        before = self.status()
        self.checked["pins"]["rustc"] = "different test compiler"
        after = self.status()
        self.assertEqual(before["meaningHash"], after["meaningHash"])
        self.assertNotEqual(before["evidenceHash"], after["evidenceHash"])

    def test_hiding_an_open_goal(self):
        self.packet["roots"] = ["strict"]
        with self.assertRaisesRegex(ValueError, "Status disagrees"):
            self.status()
        self.packet["formal"] = "open"
        with self.assertRaisesRegex(ValueError, "Open end-to-end"):
            self.status()


class JoinedCases(unittest.TestCase):
    def setUp(self):
        self.records, self.inputs = {}, {}
        for label, values in rosters.COVERAGE.items():
            row = dict(zip(rosters.KEYS, values, strict=True))
            row.update(name=label, proof="a"*64, roster="b"*64 if row["admitted"] else None)
            if label in ("different order", "different stake"):
                row.update(proof="e"*64, roster="f"*64)
            self.records[label] = row
            for name in [row["vote"], row["pins"]]:
                self.inputs["vote", name] = ["vote", name, "238", "0", "1"*64, "2"*64, "accept"]
        self.records["preserved suffix"]["proof"] = "3"*64
        self.inputs["vote", "bitmap 011"][4] = "4"*64
        self.inputs["vote", "wrong public vote"][4] = "5"*64
        self.inputs["admission", "signed fixture"] = [
            "admission", "signed fixture", "238", "445680", "1"*64, "a"*64, "135168",
            "135168", "135168", "eligible", "skipped", "no", "53248", "81920", "310512"]

    def verify(self, full=True):
        return rosters.check(list(self.records.values()), self.inputs, full)

    def test_combined_scope_keeps_each_required_case(self):
        self.assertEqual(len(self.verify()), 13)
        del self.records["signed fixture"]
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.verify()
        self.assertEqual(len(self.verify(False)), 12)
        del self.records["different order"]
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.verify(False)

    def test_bitmap_policy_changes_with_the_same_files(self):
        self.records["fixed bitmap"]["proof"] = "5"*64
        with self.assertRaisesRegex(ValueError, "only the caller"):
            self.verify()

    def test_renaming_a_case_does_not_establish_membership(self):
        self.records["other vote"]["vote"] = "bitmap 011"
        with self.assertRaisesRegex(ValueError, "Inconsistent"):
            self.verify()

    def test_unchanged_roster_does_not_show_a_difference(self):
        self.records["different order"]["roster"] = "b"*64
        with self.assertRaisesRegex(ValueError, "different bytes"):
            self.verify()

    def test_full_fixture_must_use_the_same_statement_and_prefix(self):
        self.inputs["admission", "signed fixture"][4] = "a"*64
        with self.assertRaisesRegex(ValueError, "1,024-member"):
            self.verify()

    def test_combined_comparison_requires_digest_strings(self):
        self.records["different stake"]["roster"] = 10
        with self.assertRaisesRegex(ValueError, "Malformed"):
            self.verify()

    def test_preserved_suffix_retains_member_bytes(self):
        self.records["preserved suffix"]["roster"] = "6"*64
        with self.assertRaisesRegex(ValueError, "shared member"):
            self.verify()

    def test_caller_policy_cases_have_different_requested_and_submitted_bitmaps(self):
        self.inputs["vote", "bitmap 011"][4] = "1"*64
        with self.assertRaisesRegex(ValueError, "distinct submitted statement"):
            self.verify()

    def test_fixture_prefix_digest_and_proof_digest_have_separate_checks(self):
        proof = bytes(53248) + b"other bytes"
        row = dict(size=len(proof), proof=hashlib.sha256(proof).hexdigest(),
                   roster=hashlib.sha256(bytes(53248)).hexdigest())
        rosters.verify_fixture(row, proof)
        with self.assertRaisesRegex(ValueError, "archived"):
            rosters.verify_fixture({**row, "roster": row["proof"]}, proof)
        with self.assertRaisesRegex(ValueError, "archived"):
            rosters.verify_fixture(row, proof[:-1] + b"x")

    def test_matched_batch_must_be_accepted_by_the_raw_checker(self):
        self.inputs["vote", "bitmap 011"][6] = "reject"
        with self.assertRaisesRegex(ValueError, "contradicts"):
            self.verify()


class PatchedCheckout(unittest.TestCase):
    def test_performance_uses_the_same_executable(self):
        base = read(V / "baseline.toml")
        self.assertEqual(24, measurement(ROOT, base)["profile"]["rows_per_build"])
        base["measurement"]["binary_sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "executables"):
            measurement(ROOT, base)

    def test_frozen_performance_cannot_drift(self):
        base = read(V / "baseline.toml")
        base["measurement"]["prove_seconds"] = 1.0
        with self.assertRaisesRegex(ValueError, "baseline mismatch in prove_seconds"):
            measurement(ROOT, base)

    def test_rust_comparison_includes_external_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            project = Path(tmp) / "pq-fat-pointer"
            config = project / "blincs/reference/Cargo.toml"
            config.parent.mkdir(parents=True)
            path = "crosslink_zkp_epoch/src/blincs.rs"
            file = Path(tmp) / path
            config.write_text('[lib]\npath = "../../../' + path + '"\n')
            base = {"blincs_reference": path, "blincs_reference_sha256": ""}
            with self.assertRaisesRegex(ValueError, "Check out"):
                reference(project, base)
            file.parent.mkdir(parents=True)
            file.write_text("original comparison code")
            base["blincs_reference_sha256"] = sha(file)
            self.assertEqual(("../" + path, sha(file)), reference(project, base))
            file.write_text("different comparison code")
            with self.assertRaisesRegex(ValueError, "baseline"):
                reference(project, base)
            config.write_text('[lib]\npath = "other.rs"\n')
            (config.parent / "other.rs").write_text("original comparison code")
            with self.assertRaisesRegex(ValueError, "different BLINCS"):
                reference(project, base)

    def test_initial_and_final_inputs_required(self):
        with tempfile.TemporaryDirectory() as tmp:
            work, state = Path(tmp), {"ok": 1}
            before, after = work / "inputs.json", work / "complete.json"
            with self.assertRaisesRegex(ValueError, "beginning"):
                completed_inputs(work, state)
            before.write_text('{"ok":1}')
            with self.assertRaisesRegex(ValueError, "final input"):
                completed_inputs(work, state)
            after.write_text('{"ok":2}')
            with self.assertRaisesRegex(ValueError, "final input"):
                completed_inputs(work, state)
            after.write_bytes(before.read_bytes())
            completed_inputs(work, state)
            with self.assertRaisesRegex(ValueError, "beginning"):
                completed_inputs(work, {"ok": 2})

    def test_exact_patch_stack_and_working_source(self):
        with tempfile.TemporaryDirectory() as name:
            upstream = Path(name) / "upstream"
            upstream.mkdir()

            def git(*args):
                return fixture_git(upstream, *args)

            git("init", "--quiet")
            code = upstream / "file.rs"
            code.write_text("old\n")
            git("add", "file.rs")
            git("commit", "--quiet", "-m", "test")
            code.write_text("patched\n")
            (upstream.parent / "model.patch").write_text(git("diff") + "\n")
            git("add", "file.rs")
            tree = git("write-tree")
            base = {"leanvm": git("rev-parse", "HEAD"), "leanvm_patches": ["model"],
                    "leanvm_patched_tree": tree}
            self.assertEqual(tree, patched_tree(upstream, base))
            self.assertEqual(tree, git("write-tree"))
            with self.assertRaisesRegex(ValueError, "Regenerated"):
                patched_tree(upstream, dict(base, leanvm_patched_tree="0" * 40))
            code.write_text("other\n")
            with self.assertRaisesRegex(ValueError, "Local leanVM"):
                patched_tree(upstream, base)
            code.write_text("patched\n")
            (upstream / "extra.rs").write_text("unapproved\n")
            with self.assertRaisesRegex(ValueError, "Local leanVM"):
                patched_tree(upstream, base)


class DecisionEvidence(unittest.TestCase):
    """Only disposable objects are committed. No approval data touches the real repository."""

    def git(self, *args):
        return fixture_git(self.root, *args)

    def commit(self, label):
        self.git("add", ".")
        self.git("commit", "-q", "-m", label)
        return self.git("rev-parse", "HEAD")

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.files = self.root / anchors.FOLDER
        self.files.mkdir(parents=True)
        self.git("init", "--quiet", "--object-format=sha1")
        example = self.files / "examples.tsv"
        example.write_text("fixture\n")
        self.source = self.commit("test sources")
        self.report = {
            "version": 1, "source": self.source,
            "checked": {"revision": self.source, "full": True, "fresh": "Replay",
                        "examplesDigest": sha(example)},
            "packets": {QUESTION: {"meaningHash": "5"*64, "evidenceHash": "6"*64}},
        }
        self.lock = self.files / "register.json"
        self.lock.write_text(json.dumps(self.report) + "\n")
        self.revision = self.commit("test register")
        snapshot = anchors.release(self.revision, self.root)
        self.item = dict(anchors.coordinates(QUESTION, self.revision, snapshot), id=QUESTION)

    def test_exact_snapshot_survives_later_source_edits(self):
        self.assertEqual(self.item["register"], sha(self.lock))
        self.lock.write_text("new work\n")
        self.commit("new work")
        anchors.verify([self.item], self.root)
        with self.assertRaisesRegex(ValueError, "absent"):
            anchors.verify([dict(self.item, id="EX-02")], self.root)

    def test_fixture_ignores_inherited_git_targets(self):
        with tempfile.TemporaryDirectory() as name:
            foreign = Path(name)
            fixture_git(foreign, "init", "--quiet")
            (foreign / "private").write_text("unrelated")
            state = {"GIT_DIR": str(foreign / ".git"), "GIT_WORK_TREE": name,
                     "GIT_INDEX_FILE": str(foreign / "index")}
            with patch.dict(os.environ, state):
                (self.root / "only-here").write_text("local fixture")
                self.commit("isolated change")
            self.assertEqual(self.git("show", "HEAD:only-here"), "local fixture")
            self.assertFalse((foreign / "index").exists())
            self.assertFalse(fixture_git(foreign, "ls-files"))
            self.assertFalse(fixture_git(foreign, "for-each-ref"))

    def test_every_field_is_bound(self):
        for field in ("meaning", "evidence", "source", "register", "release"):
            bad = dict(self.item)
            bad[field] = "a" * len(bad[field])
            with self.subTest(field=field), self.assertRaises(ValueError):
                anchors.verify([bad], self.root)
        with self.assertRaisesRegex(ValueError, "full review revision"):
            anchors.release("HEAD", self.root)

    def test_unrelated_review_commit(self):
        self.git("checkout", "-q", "--detach", self.source)
        with self.assertRaisesRegex(ValueError, "unrelated revision"):
            anchors.verify([self.item], self.root)

    def test_review_cannot_name_a_partial_release(self):
        for key, value in [("full", False), ("fresh", "skipped"), ("revision", "9"*40),
                           ("examplesDigest", "9"*64)]:
            draft = deepcopy(self.report)
            draft["checked"][key] = value
            self.lock.write_text(json.dumps(draft))
            new = self.commit("incomplete check")
            with self.subTest(key=key), self.assertRaises(ValueError):
                anchors.release(new, self.root)

    def test_wrong_fixture_rejected_even_with_unmodified_register(self):
        (self.files / "examples.tsv").write_text("replacement\n")
        rev = self.commit("mismatched example")
        self.assertEqual(sha(self.lock), self.item["register"])
        with self.assertRaisesRegex(ValueError, "examples"):
            anchors.release(rev, self.root)


if __name__ == "__main__":
    unittest.main()
