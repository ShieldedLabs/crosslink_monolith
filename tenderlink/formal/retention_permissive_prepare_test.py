#!/usr/bin/env python3
"""Fail-closed source-transform checks; no subprocess or model-checker oracle."""
import hashlib
import sys
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
import retention_permissive_prepare as subject


class RetentionPermissiveTransformTests(unittest.TestCase):
    def setUp(self):
        self.source = subject.SOURCE.read_bytes()

    def test_committed_model_is_exact_and_deterministic(self):
        result = subject.transform(self.source)
        self.assertEqual(result, subject.transform(self.source))
        self.assertEqual(result, subject.OUTPUT.read_bytes())

    def test_inverse_changes_only_names_and_one_verdict(self):
        text = subject.transform(self.source).decode()
        self.assertTrue(text.startswith(subject.NOTICE))
        text = text[len(subject.NOTICE):]
        self.assertEqual(text.count(subject.NEW), 1)
        text = text.replace(subject.NEW, subject.OLD, 1)
        for old, new in subject.RENAMES.items():
            text = text.replace(f"module {new} {{", f"module {old} {{", 1)
        self.assertEqual(text.count("import retention_permissive("), 3)
        text = text.replace("import retention_permissive(", "import retention(")
        self.assertEqual(text.encode(), self.source)

    def test_any_unreviewed_source_drift_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "unreviewed retention source"):
            subject.transform(self.source + b"\n// drift\n")

    def assert_rejected_after_repin(self, data, message):
        with patch.object(subject, "SOURCE_SHA256", hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, message):
                subject.transform(data)

    def test_missing_or_duplicate_verdict_is_rejected_after_repin(self):
        self.assert_rejected_after_repin(
            self.source.replace(subject.OLD.encode(), b"false"), "exactly one")
        self.assert_rejected_after_repin(
            self.source + b"\n// " + subject.OLD.encode(), "exactly one")

    def test_missing_or_duplicate_module_is_rejected_after_repin(self):
        self.assert_rejected_after_repin(
            self.source.replace(b"module retention_ok {", b"module other {"), "declaration")
        self.assert_rejected_after_repin(
            self.source + b"\nmodule retention_ok {}\n", "declaration")

    def test_missing_instance_import_is_rejected_after_repin(self):
        self.assert_rejected_after_repin(
            self.source.replace(b"import retention(", b"import other(", 1), "instance imports")


if __name__ == "__main__":
    unittest.main()
