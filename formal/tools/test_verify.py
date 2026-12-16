"""Exercise the registry checks without building a node or starting TLC."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import verify


class CorrespondenceTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.spec = root / "Claims.tla"
        self.spec.write_text("First == TRUE\nSecond == FALSE\n")
        (root / "Replay.tla").write_text("EXTENDS Claims\n")
        (root / "input.rs").write_text("fn capture() {}\n")
        self.config = root / "Replay.cfg"
        self.config.write_text("INVARIANTS\n First\n Second\nPROPERTY Progress\n")
        self.claims = [
            dict(id="P-C01", kind="coverage", invariant="First", claim="First claim"),
            dict(id="P-C02", kind="behaviour", invariant="Second", claim="Second claim"),
            dict(id="P-C03", kind="manual", claim="Inspect the input", inspect=["Input#capture"]),
        ]
        group = dict(model="Replay.tla", spec="Claims.tla", configs=["Replay.cfg"],
                     claims=self.claims)
        self.entry = dict(id="P", directory=root, artifacts={"Input": root / "input.rs"},
                          correspondence={"replay": group})

    def test_registered_claims(self):
        verify.review_correspondence(self.entry)
        self.config.write_text("INVARIANTS First Second\n")
        verify.review_correspondence(self.entry)

    def test_config_drift(self):
        for body, error in [
            ("INVARIANT First\n\\* INVARIANT Second", "disabled .*Second"),
            ("INVARIANTS First Second Third", "unregistered .*Third"),
        ]:
            with self.subTest(body=body):
                self.config.write_text(body)
                with self.assertRaisesRegex(ValueError, error):
                    verify.review_correspondence(self.entry)

    def test_missing_statement(self):
        self.spec.write_text("First == TRUE\n(*\nSecond == FALSE\n*)\n")
        with self.assertRaisesRegex(ValueError, "missing statements.*Second"):
            verify.review_correspondence(self.entry)

    def test_new_config(self):
        self.config.with_name("Extra.cfg").write_text("INVARIANT First\n")
        with self.assertRaisesRegex(ValueError, "unregistered.*Extra.cfg"):
            verify.review_correspondence(self.entry)

    def test_duplicate_id(self):
        self.claims[-1]["id"] = "P-C01"
        with self.assertRaisesRegex(ValueError, "duplicate claim ID"):
            verify.review_correspondence(self.entry)

    def test_missing_function(self):
        self.claims[-1]["inspect"] = ["Input#missing"]
        with self.assertRaisesRegex(ValueError, "missing function"):
            verify.review_correspondence(self.entry)

    def test_manual_claim_needs_evidence(self):
        self.claims[-1]["inspect"] = []
        with self.assertRaisesRegex(ValueError, "manual review"):
            verify.review_correspondence(self.entry)
