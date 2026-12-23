#!/usr/bin/env python3
"""Fast extraction integrity tests; no compiler/download/service needed."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
DRIVER = runpy.run_path(str(HERE / "machine_arithmetic.py"))


class ExtractionIntegrity(unittest.TestCase):
    def test_nested_brace_block(self):
        text = "prefix\nfn guard(x: u64) { if x > 0 { x; } }\nsuffix"
        actual, line = DRIVER["block"](text, "fn guard(")
        self.assertEqual(actual, "fn guard(x: u64) { if x > 0 { x; } }")
        self.assertEqual(line, 2)

    def test_missing_and_duplicate_markers_rejected(self):
        for text in ("fn other() {}", "fn guard() {}\nfn guard() {}"):
            with self.assertRaises(ValueError):
                DRIVER["block"](text, "fn guard(")

    def test_generated_methods_are_exact_source(self):
        with tempfile.TemporaryDirectory(prefix="machine-arithmetic-test-", dir=HERE / "results") as tmp:
            generated = DRIVER["generate"](Path(tmp))
            text = generated.read_text()
            self.assertNotIn("/* EXTRACT:", text)
            for key, marker in (("engine", "pub fn quorum("),
                                ("engine", "pub fn witness("),
                                ("engine", "fn at(self, kind: usize, r: Round)"),
                                ("chain", "pub(super) fn vote_bytes("),
                                ("core", "fn group_valid_with_outer("),
                                ("bft", "pub fn to_bytes(&self) -> [u8; 76]"),
                                ("bft", "pub fn from_bytes(bytes: &[u8; 76]) -> Vote")):
                original = DRIVER["SOURCES"][key].read_text()
                source_block, _ = DRIVER["block"](original, marker)
                self.assertEqual(text.count(source_block), 1, marker)

    def test_manifest_pins_generated_and_all_sources(self):
        with tempfile.TemporaryDirectory(prefix="machine-arithmetic-test-", dir=HERE / "results") as tmp:
            out = Path(tmp)
            generated = DRIVER["generate"](out)
            manifest = json.loads((out / "machine-arithmetic-extraction.json").read_text())
            self.assertEqual(manifest["generated_sha256"], hashlib.sha256(generated.read_bytes()).hexdigest())
            for path, digest in manifest["source_sha256"].items():
                self.assertEqual(digest, hashlib.sha256((DRIVER["ROOT"] / path).read_bytes()).hexdigest())
            first = generated.read_bytes()
            first_manifest = (out / "machine-arithmetic-extraction.json").read_bytes()
            self.assertEqual(DRIVER["generate"](out).read_bytes(), first)
            self.assertEqual((out / "machine-arithmetic-extraction.json").read_bytes(), first_manifest)


if __name__ == "__main__":
    unittest.main(verbosity=2)
