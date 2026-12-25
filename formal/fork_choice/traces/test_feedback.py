"""Opt-in negative controls for an actual three-run branch-feedback capture.

BRANCH_FEEDBACK_CAPTURE names an existing complete capture. Tests copy only the
allowlisted public trace/manifest files, never decision bodies, mined blocks,
keys or logs. No mutation touches the original evidence.
"""
import importlib
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from capture_feedback import built_binary, capture


class FeedbackRunnerTests(unittest.TestCase):
    def test_successful_artifact_required(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "build.jsonl"
            artifact = {"reason": "compiler-artifact", "executable": "/example/crosslink",
                        "target": {"name": "crosslink", "kind": ["test"]}}
            for status in (None, False, True):
                with self.subTest(status=status):
                    rows = [artifact]
                    if status is not None:
                        rows.append({"reason": "build-finished", "success": status})
                    log.write_text("".join(json.dumps(row) + "\n" for row in rows))
                    if status:
                        self.assertEqual(built_binary(log), Path(artifact["executable"]))
                    else:
                        with self.assertRaisesRegex(ValueError, "successful Cargo build"):
                            built_binary(log)

    def test_capture_keeps_original_executable_when_build_replaces_it(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            binary = root / "crosslink"
            binary.write_bytes(b"first executable")
            binary.chmod(0o700)
            destination = root / "trace"

            def scene(pinned, output, *_):
                replacement = root / "replacement"
                replacement.write_bytes(b"second executable")
                replacement.replace(binary)
                self.assertTrue(os.access(pinned, os.X_OK))
                self.assertEqual(pinned.read_bytes(), b"first executable")
                self.assertNotEqual(pinned, binary)
                return output

            with patch("capture_feedback.capture_scenes", side_effect=scene):
                self.assertEqual(capture(binary, destination), destination)
            self.assertEqual(binary.read_bytes(), b"second executable")
            self.assertEqual(list(destination.iterdir()), [])


class FeedbackCaptureTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        value = os.environ.get("BRANCH_FEEDBACK_CAPTURE")
        if not value:
            raise unittest.SkipTest("set BRANCH_FEEDBACK_CAPTURE to a complete three-run capture")
        cls.capture = Path(value)
        cls.feedback_rows = staticmethod(importlib.import_module("feedback").feedback_rows)

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(prefix="feedback-negative-")
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        for role in ("left", "right", "observer"):
            destination = self.root / role
            destination.mkdir()
            for name in ("feedback", "finality", "fork"):
                shutil.copyfile(self.capture / role / name, destination / name)
            manifest = self.capture / role / "branches.txt"
            if role != "observer" or manifest.is_file():
                shutil.copyfile(manifest, destination / "branches.txt")

    def lines(self, role="left"):
        return (self.root / role / "feedback").read_text().splitlines()

    def write(self, rows, role="left", renumber=False):
        if renumber:
            rows = [rows[0]] + [f"{index} {row.split(' ', 1)[1]}"
                                for index, row in enumerate(rows[1:], 1)]
        (self.root / role / "feedback").write_text("\n".join(rows) + "\n")

    def reject(self):
        with self.assertRaises(ValueError):
            self.feedback_rows(self.root)

    def mutate_json(self, kind, mutation, role="left"):
        rows = self.lines(role)
        matches = [index for index, row in enumerate(rows)
                   if row.split(" ", 2)[1:2] == [kind]]
        self.assertTrue(matches, f"complete capture must contain {kind}")
        index = matches[-1]
        ordinal, label, body = rows[index].split(" ", 2)
        value = json.loads(body)
        mutation(value)
        rows[index] = f"{ordinal} {label} {json.dumps(value, separators=(',', ':'))}"
        self.write(rows, role)

    def test_complete_capture(self):
        self.assertTrue(self.feedback_rows(self.root), "complete capture must produce replay rows")

    def test_duplicate_ordinal(self):
        rows = self.lines()
        rows.insert(2, rows[1])
        self.write(rows)
        self.reject()

    def test_duplicate_template_with_fresh_ordinal(self):
        rows = self.lines()
        index = next(i for i, row in enumerate(rows) if " Template " in row)
        rows.insert(index + 1, rows[index])
        self.write(rows, renumber=True)
        self.reject()

    def test_reordered_mining_events_with_fresh_ordinals(self):
        rows = self.lines()
        built = next(i for i, row in enumerate(rows) if " TemplateBlock " in row)
        mined = next(i for i, row in enumerate(rows) if " Mine " in row)
        rows[built], rows[mined] = rows[mined], rows[built]
        self.write(rows, renumber=True)
        self.reject()

    def test_ordinal_gap(self):
        rows = self.lines()
        for index in range(2, len(rows)):
            ordinal, body = rows[index].split(" ", 1)
            rows[index] = f"{int(ordinal) + 1} {body}"
        self.write(rows)
        self.reject()

    def test_missing_end(self):
        rows = self.lines()
        changed = [row for row in rows if row.split(" ", 2)[1:2] != ["End"]]
        self.assertLess(len(changed), len(rows), "positive capture must contain End")
        self.write(changed, renumber=True)
        self.reject()

    def test_missing_signed_evidence(self):
        rows = self.lines()
        changed = [row for row in rows if not any(f" {kind} " in row for kind in
                   ("SignedProposal", "SignedPrevote", "SignedPrecommit"))]
        self.assertLess(len(changed), len(rows))
        self.write(changed, renumber=True)
        self.reject()

    def test_wrong_mined_parent(self):
        self.mutate_json("Mine", lambda row: row.update(parent="0" * 64))
        self.reject()

    def test_wrong_decision_identity(self):
        rows = self.lines()
        found = False
        for index in range(len(rows) - 1, 0, -1):
            fields = rows[index].split()
            if fields[1:3] == ["Decided", "Engine"] and int(fields[3]) > 0:
                fields[4] = "0" * 64
                certificate = fields[-1].split(":")
                certificate[0] = fields[4]
                fields[-1] = ":".join(certificate)
                rows[index] = " ".join(fields)
                found = True
                break
        self.assertTrue(found, "positive capture must have a post-genesis engine decision")
        self.write(rows)
        self.reject()

    def test_missing_observer_import(self):
        rows = self.lines("observer")
        def imported(row):
            fields = row.split()
            return (fields[1:2] == ["Decided"] and fields[2] in
                    ("CertifiedImport", "Import") and int(fields[3]) > 0)
        changed = [row for row in rows if not imported(row)]
        self.assertLess(len(changed), len(rows), "observer must record actual non-genesis imports")
        self.write(changed, "observer", renumber=True)
        self.reject()

    def test_mismatched_peer_trace(self):
        for name in ("finality", "fork"):
            shutil.copyfile(self.root / "right" / name, self.root / "observer" / name)
        self.reject()

    def test_fake_template_pointer(self):
        def change(row):
            row["fat_pointer_digest"] = "0" * 64
            if "defaultroots" in row:
                row["defaultroots"]["fatpointerdigest"] = "0" * 64
        self.mutate_json("Template", change)
        self.reject()

    def test_malformed_json(self):
        rows = self.lines()
        index = next(i for i, row in enumerate(rows) if " Template " in row)
        ordinal = rows[index].split()[0]
        rows[index] = f"{ordinal} Template {{"
        self.write(rows)
        self.reject()

    def test_unknown_row_kind(self):
        rows = self.lines()
        ordinal = rows[1].split()[0]
        rows[1] = f"{ordinal} InventedEvent"
        self.write(rows)
        self.reject()

    def test_incomplete_capture_set(self):
        (self.root / "observer" / "fork").unlink()
        self.reject()


    def test_history_commitment(self):
        self.mutate_json("Template", lambda obj: obj["defaultroots"].update(
            fatpointerhistoryroot="0" * 64))
        self.reject()

    def test_fresh_check_before_each_vote(self):
        rows = self.lines()
        del rows[max(i for i, row in enumerate(rows) if " Subjective " in row)]
        self.write(rows, renumber=True)
        self.reject()

    def test_tlc_negative_controls(self):
        from unittest.mock import patch
        from replay import replay
        observations = self.feedback_rows(self.root)
        controls = [(1, "selected", "-"), (1, "fin", "0"*64),
                    (2, "position", 0), (3, "sigma", 2000), (4, "bestAfter", "-")]
        for kind, field, bad in controls:
            with self.subTest(field=field):
                witness = next(row for row in observations if row["kind"] == kind)
                with patch("feedback.feedback_rows", return_value=[{**witness, field: bad}]), patch("builtins.print"):
                    result = replay(self.root, "Feedback")
                self.assertIn("Invariant ObservedFeedback is violated", result.stdout)


if __name__ == "__main__":
    unittest.main()
