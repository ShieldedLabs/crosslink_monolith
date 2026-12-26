"""Guard the separation between decisions, Lean proofs and human audits."""
from __future__ import annotations

from copy import deepcopy
import csv
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from . import brief, progress, render, validate


def example():
    # A refers through two helpers to B, B to C. D has two paths to C,
    # one through B and one bypassing B. The helpers also refer to each other.
    names = ["A", "B", "C", "D", "helper", "again"]
    edges = [
        [[4], [], []], [[], [2], []], [[], [], []],
        [[], [1], [2]], [[], [], [5]], [[4], [1], []],
    ]
    questions = {x: {"roots": [x]} for x in names[:4]}
    questions["A"]["roots"].append("C")  # A secondary root does not add an edge.
    return questions, {"names": [[x] for x in names], "edges": edges}


class Dependencies(unittest.TestCase):
    def test_all_edge_kinds_and_stopping_at_primary(self):
        packets, data = example()
        self.assertEqual(progress.graph(packets, data),
                         {"A": ["B"], "B": ["C"], "C": [], "D": ["B", "C"]})

    def test_primary_cycle_rejected(self):
        packets, data = example()
        data["edges"][2][0] = [0]
        with self.assertRaisesRegex(ValueError, "Cycle"):
            progress.graph(packets, data)

    def test_shared_root_rejected(self):
        packets, data = example()
        packets["B"]["roots"] = ["A"]
        with self.assertRaisesRegex(ValueError, "primary"):
            progress.graph(packets, data)

    def test_invalid_reference_rejected(self):
        for bad in [False, -1, 6, "4"]:
            packets, data = example()
            data["edges"][0][0] = [bad]
            with self.assertRaisesRegex(ValueError, "Invalid"):
                progress.graph(packets, data)

    def test_disagreement_with_reverse_edges(self):
        packets, data = example()
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            (out / "terms").mkdir()
            used = {"A": [], "B": ["D", "again"], "C": ["B", "D"],
                    "D": [], "helper": ["A", "again"], "again": ["helper"]}
            (out / "terms/one.json").write_text(json.dumps([
                {"name": name, "usedBy": readers} for name, readers in used.items()]))
            links = progress.graph(packets, data)
            progress.check_reverse(out, packets, links)
            links["D"] = ["B"]
            with self.assertRaisesRegex(ValueError, "reverse"):
                progress.check_reverse(out, packets, links)

    def test_link_check(self):
        self.assertEqual(progress.lean_links("[goal](../../formal/FlatGoals.lean#L53-L65)"),
                         [["goal", "formal/FlatGoals.lean#L53-L65"]])
        self.assertEqual(progress.lean_links("[goal](issued-only/FlatIssuedGoals.lean#L25-L64)"),
                         [["goal", "verification/protocol/issued-only/FlatIssuedGoals.lean#L25-L64"]])
        for bad in ("issued-only/../FlatProtocol.lean", "issued-only/FlatPrior.lean#L100000",
                    "https://invalid.test", "../../formal/FlatGoals.lean#L21-L19",
                    "../FlatGoals.lean", "FlatProtocol.lean#L0", "FlatProtocol.lean#L99999"):
            with self.assertRaises(ValueError):
                progress.lean_links("[invalid](" + bad + ")")


class DesignRecord(unittest.TestCase):
    def setUp(self):
        self.raw = (progress.V / "register/register.json").read_bytes()
        self.report = json.loads(self.raw)
        # The actual release is checked separately. These empty edges isolate
        # design status from theorem coverage in this test.
        packets = self.report["packets"]
        self.data = {"names": [[p["roots"][0]] for p in packets.values()],
                     "edges": [[[], [], []] for _ in packets],
                     "decisions": brief.decisions(self.report)}

    def test_no_implied_audit_or_proof(self):
        original = deepcopy(self.report)
        result = progress.records(self.report, self.data)
        self.assertEqual(original, self.report)
        self.assertEqual(len(result["agreed"]), 8)
        self.assertEqual(len(result["protocol"]), 9)
        self.assertEqual(result["requirements"].keys(), self.report["packets"].keys())
        self.assertEqual(self.report["summary"]["human"], {"pending": 58})
        for key, row in self.report["packets"].items():
            if row["formal"] == "open":
                self.assertIn(key, result["notes"])
                self.assertEqual(row["human"], "pending")
        for r in result["protocol"].values():
            self.assertTrue(r["decision"] and r["evidence"] and r["remaining"])
            self.assertTrue(r["sources"]["evidence"])

    def test_full_pair_scope_and_latest_owner_updates(self):
        result = progress.records(self.report, self.data)
        current = result["current"]
        self.assertEqual(len(current["updates"]), 28)
        self.assertEqual(len(current["recursion"]), 14)
        self.assertEqual(len(current["metal"]), 7)
        self.assertEqual((current["cases"], current["accepted"]), (42, 1))
        printed = (progress.V / "compact/v5/declarations.txt").read_text().splitlines()
        for key, declaration in {"digest": "Standard.hash_laws", "pair": "Pair.Public",
                                 "seed": "Standard.statement_hash", "cursor": "TapeCursor.framing",
                                 "scalar": "TapeScalar.exact_read", "root": "TapeDigest.read_root",
                                 "opening": "TapeOod.replay_prefix", "schedule": "TapeSchedule.kernel_agreement",
                                 "sponge": "TapeSponge.squeeze_exact",
                                 "buffer": "TapeBufferReader.begin_exact",
                                 "nonce": "TapeBufferReader.nonce_slot",
                                 "physical": "PhysicalKernel.kernel_agreement",
                                 "geometry": "ReaderGeometry.shape_exact",
                                 "controls": "CompositeKernel.kernel_agreement",
                                 "childReplay": "Pair.Relay.exact_events",
                                 "orderedClaim": "Pair.Relay.claim",
                                 "twoPass": "NativeSchedule.kernel_agreement",
                                 "pathLink": "PathLink.check_eq",
                                 "nonceCheck": "ReaderNonce.checked17_window",
                                 "initialRead": "FrontReader.first_exact",
                                 "scalarBatch": "ReaderTranscript.scalars_window",
                                 "sampleBatch": "ReaderTranscript.samples_window",
                                 "merkleLevel": "ReaderMerkle.supported_parents",
                                 "readComparison": "ReadStore.comparison",
                                 "storedPremises": "ReadStore.bound",
                                 "parent": "Parent.profile", "contracts": "Portable.Laws"}.items():
            line = int(current["anchors"][key].removeprefix("L"))
            self.assertIn(declaration, printed[line - 1])
        self.assertIn("optional", result["notes"]["THR-01"])
        self.assertIn("optional", result["notes"]["SEC-02"])
        self.assertIn("exactly two", current["recursion"]["REC-02"]["decision"])
        self.assertIn("complete roster", current["recursion"]["REC-06"]["decision"])
        self.assertIn("inside", current["recursion"]["REC-09"]["decision"])
        self.assertEqual(current["fullDeclarations"], 2017)
        self.assertEqual(current["storageAnchor"], "L230")
        counts = [int(row.split()[2]) for row in printed if row.endswith(" declarations")
                  and len(row.split()) == 4 and row.split()[1] == "checked"]
        self.assertEqual((current["modules"], current["declarations"]), (len(counts), sum(counts)))
        self.assertEqual([len(current["recursion"][code]["models"])
                          for code in ("REC-10", "REC-11", "REC-12")], [3, 7, 2])
        full = (progress.V / "recursion/full/declarations.txt").read_text().splitlines()
        for code in ("REC-10", "REC-11", "REC-12"):
            for model in current["recursion"][code]["models"]:
                self.assertTrue(model["question"].endswith("?"))
                self.assertTrue(full[int(model["anchor"][1:]) - 1].startswith('"' + code + "  "))
        self.assertNotIn("models", current["recursion"]["REC-01"])
        self.assertEqual(current["metal"]["M7-01"]["anchor"], "L9-L10")
        self.assertIn("public", result["notes"]["ENC-01"])
        seen = set()
        for key, entry in current["recursion"].items():
            self.assertTrue(set(entry["parents"]) <= seen)
            seen.add(key)
        for path in ("compact/REVIEW.md", "compact/v5/declarations.txt",
                     "compact/v5/cases/mixed.tsv", "compact/v5/replay.txt",
                     "recursion/full/declarations.txt",
                     "recursion/full/replay.txt", "recursion/REVIEW.md", "recursion/declarations.txt"):
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaises(ValueError):
                    progress.records(self.report, self.data)

    def test_metal_pilot_is_pinned_separately_from_the_original_questions(self):
        self.assertEqual(len(self.report["packets"]), 58)
        for path in ("metal/replay.txt", "metal/declarations.txt",
                     "metal/source.sha256", "metal/inputs.sha256"):
            self.assertIn(path, progress.PINS)
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    progress.records(self.report, self.data)

    def test_issued_only_decision_and_origins(self):
        data = progress.records(self.report, self.data)
        group = data["issued"]
        self.assertEqual(group["total"], 224)
        self.assertEqual(group["declarations"], 413)
        self.assertEqual(group["accounting"], 48)
        self.assertEqual(len(group["cases"]), 28)
        self.assertEqual({key for key, duty in group["cases"].items() if duty == "prior"},
                         {"exact", "duplicate", "earlier", "miss-then-hit"})
        for case in ("import", "private", "submission", "future", "failed", "proof-last",
                     "bitmap", "split-across-records"):
            self.assertEqual(group["cases"][case], "extract")
        self.assertEqual(group["cases"]["rejected-exact"], "reject")
        rule = data["protocol"]["M3-08"]
        self.assertIn("issuedOnly", rule["decision"])
        self.assertIn("issuedOnly", " ".join(data["agreed"]))
        self.assertEqual(set(group["updates"]), {"SEC-02", "SEC-03", "SEC-04", "TRUST-02",
                                                  "THR-03", "THR-05", "THR-07",
                                                  "THR-10", "THR-11", "THR-12", "THR-13"})
        for key, (note, source) in group["updates"].items():
            self.assertIn(key, rule["related"])
            self.assertTrue(note)
            self.assertRegex(source, r"^verification/protocol/issued-only/Flat[A-Za-z]+[.]lean#L\d+-L\d+$")
            self.assertEqual(self.report["packets"][key]["human"], "pending")
        for name in ("source.sha256", "replay.txt", "cases.tsv", "inbox.tsv", "declarations.txt"):
            path = "protocol/issued-only/" + name
            self.assertIn(path, progress.PINS)
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    progress.records(self.report, self.data)

    def test_issued_statements_match_every_lean_print_and_source_line(self):
        study = progress.V / "protocol/issued-only"
        review = progress.issued_review(progress.V)
        groups = review["guide"]
        self.assertEqual(set(groups), set(progress.UPDATES) | {"M3-08"})
        lines = (study / "declarations.txt").read_text().splitlines()
        all_items = [item for g in groups.values() for item in g["items"]]
        self.assertEqual(len(all_items), 84)
        rows = sorted(all_items, key=lambda row: row["line"])
        self.assertEqual([row["name"] for row in rows],
                         [line.split("FlatIssued.", 1)[1] for line in
                          (study / "IssuedAudit.lean").read_text().splitlines()
                          if line.startswith(("#print ", "#check "))])
        start = rows[0]["line"] - 1
        for row in rows:
            self.assertEqual(row["line"], start + 1)
            self.assertIn(row["kind"], {"def", "theorem", "structure"})
            body = row["text"].splitlines()
            self.assertEqual(body, lines[start:start + len(body)])
            start += len(body)
        self.assertEqual(start, len(lines))
        self.assertEqual(review["printedHash"], progress.PINS["protocol/issued-only/declarations.txt"])
        with patch.dict(progress.READING, {"M3-08": ("", "", "", "Setup.origin")}):
            with self.assertRaisesRegex(ValueError, "coverage"):
                progress.issued_statements(study)
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            script = (study / "IssuedAudit.lean").read_text()
            (path / "IssuedAudit.lean").write_text(script.replace("#print FlatIssued.Secure",
                                                                 "#check FlatIssued.Secure"))
            (path / "declarations.txt").write_text("\n".join(lines) + "\n")
            with self.assertRaisesRegex(ValueError, "differ"):
                progress.issued_statements(path)

    def test_issued_rejects_unmeasured_or_incorrect_outcomes(self):
        rows = (progress.V / "protocol/issued-only/cases.tsv").read_text().splitlines()
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "cases.tsv"
            for wrong in (rows[:-1], rows + [rows[1]], rows + ["h12\texact\tprior"],
                          ["fixture\tcase\tother"] + rows[1:],
                          [r.replace("h11\timport\textract", "h11\timport\tprior") for r in rows],
                          [r.replace("s1\trejected-exact\treject", "s1\trejected-exact\tprior")
                           for r in rows]):
                path.write_text("\n".join(wrong) + "\n")
                with self.assertRaises(ValueError):
                    progress.issued_cases(path)

    def test_inbox_accounting_covers_every_case_and_resource(self):
        rows = (progress.V / "protocol/issued-only/inbox.tsv").read_text().splitlines()
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "inbox.tsv"
            for wrong in (rows[:-1], rows + [rows[1]], [rows[0] + "\tnew"] + rows[1:],
                          [r.replace("absent\tcall\tbase", "unknown\tcall\tbase") for r in rows],
                          [r.replace("1048816", "1048817") for r in rows]):
                path.write_text("\n".join(wrong) + "\n")
                with self.assertRaises(ValueError):
                    progress.inbox_cases(path)
            for index in range(3, 12):
                fields = rows[4].split("\t")
                fields[index] = str(int(fields[index]) + 1)
                path.write_text("\n".join(rows[:4] + ["\t".join(fields)] + rows[5:]) + "\n")
                with self.assertRaisesRegex(ValueError, "Inconsistent inbox cost"):
                    progress.inbox_cases(path)

    def test_issued_checks_lean_and_rejects_untracked_modules(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            study = root / "protocol/issued-only"
            shutil.copytree(progress.V / "protocol/issued-only", study)
            progress.issued_review(root)
            added = study / "FlatOther.lean"
            added.write_text("")
            with self.assertRaisesRegex(ValueError, "Unaccounted"):
                progress.issued_review(root)
            added.unlink()
            goal = study / "FlatIssuedGoals.lean"
            goal.write_bytes(goal.read_bytes() + b"\n")
            with self.assertRaisesRegex(ValueError, "source FlatIssuedGoals"):
                progress.issued_review(root)

    def test_relay_evidence_has_its_own_pinned_revision(self):
        result = progress.records(self.report, self.data)
        self.assertRegex(result["relay"], r"^[0-9a-f]{40}$")
        self.assertNotIn(result["relay"], [result["study"], result["revision"]])
        for name in ("source.sha256", "replay.txt", "cases.txt"):
            path = "protocol/relay/" + name
            self.assertIn(path, progress.PINS)
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    progress.records(self.report, self.data)

    def test_public_verifier_evidence(self):
        result = progress.records(self.report, self.data)
        self.assertRegex(result["access"], r"^[0-9a-f]{40}$")
        self.assertNotIn(result["access"], [result[x] for x in ("study", "revision", "relay")])
        for name in ("source.sha256", "replay.txt", "events.tsv", "declarations.txt"):
            path = "protocol/public-access/" + name
            self.assertIn(path, progress.PINS)
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    progress.records(self.report, self.data)
        study = progress.V / "protocol/public-access"
        with (study / "events.tsv").open() as data:
            rows = list(csv.DictReader(data, delimiter="\t"))
        self.assertEqual(len(rows), 8)
        self.assertEqual(sum(int(r["events"]) for r in rows), 5526)
        self.assertEqual(sum(int(r["framing_checks"]) for r in rows), 128)
        self.assertEqual([int(r["events"]) for r in rows if r["signers"] == "1024"], [814, 814])
        declarations = (study / "declarations.txt").read_text().splitlines()
        self.assertEqual(sum(int(line.split()[2]) for line in declarations
                             if line.startswith(("FlatAccess", "FlatPublicView ", "FlatSingleRead "))
                             and line.endswith(" declarations")), 263)

    def test_issuance_evidence(self):
        result = progress.records(self.report, self.data)
        self.assertRegex(result["issuance"], r"^[0-9a-f]{40}$")
        self.assertNotIn(result["issuance"], [result[x] for x in ("study", "revision", "relay", "access")])
        self.assertEqual(result["coverage"], {"a": 896, "b": 896, "overlap": 768, "union": 1024})
        for name in ("source.sha256", "replay.txt", "pairs.tsv", "joins.tsv",
                     "splits.sha256", "declarations.txt"):
            path = "protocol/issuance/" + name
            self.assertIn(path, progress.PINS)
            with patch.dict(progress.PINS, {path: "0" * 64}):
                with self.assertRaisesRegex(ValueError, "pinned"):
                    progress.records(self.report, self.data)
        study = progress.V / "protocol/issuance"
        with (study / "pairs.tsv").open() as data:
            pairs = list(csv.DictReader(data, delimiter="\t"))
        self.assertEqual(len(pairs), 8)
        self.assertTrue(all(r["outside_input_bytes"] == "0" for r in pairs))
        self.assertEqual([int(r["managed_input_bytes"]) for r in pairs if r["signers"] == "1024"],
                         [6_886_852, 6_886_852])
        declarations = (study / "declarations.txt").read_text().splitlines()
        modules = {f.stem for f in study.glob("Flat*.lean")}
        checked = {parts[0]: int(parts[2]) for line in declarations if
                   line.endswith(" declarations") and (parts := line.split())[0] in modules}
        self.assertEqual(checked.keys(), modules)
        self.assertEqual(sum(checked.values()), 513)

    def test_issuance_coverage_rejects_inconsistent_counts(self):
        with tempfile.TemporaryDirectory() as temp:
            bad = Path(temp) / "join.tsv"
            fixture = (progress.V / "protocol/issuance/joins.tsv").read_text()
            for before, after in [("768", "769"), ("896", "895"), ("h10", "other")]:
                bad.write_text(fixture.replace(before, after))
                with self.assertRaisesRegex(ValueError, "coverage"):
                    progress.coverage(bad)

    def test_changed_decision_fails_closed(self):
        with patch.dict(progress.PINS, {"protocol/REVIEW.md": "0" * 64}):
            with self.assertRaisesRegex(ValueError, "pinned"):
                progress.records(self.report, self.data)
        self.data["decisions"][0]["recommendation"] = "Revised"
        with self.assertRaisesRegex(ValueError, "brief"):
            progress.records(self.report, self.data)

    def test_cached_progress_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            (folder / "index.html").write_text("<html><head></head></html>")
            (folder / "names.json").write_text(json.dumps(self.data))
            (folder / "register.json").write_bytes(self.raw)
            (folder / "terms").mkdir()
            (folder / "terms/one.json").write_text(json.dumps([
                {"name": name, "usedBy": []} for [name] in self.data["names"]]))
            render.seal_page(folder, "1" * 40)
            progress.attach(folder)
            validate.check_page(folder)
            with self.assertRaisesRegex(ValueError, "unsealed"):
                progress.attach(folder)
            (folder / "progress.json").write_text("{}")
            with self.assertRaisesRegex(ValueError, "progress"):
                validate.check_page(folder)
