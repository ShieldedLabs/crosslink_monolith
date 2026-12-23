#!/usr/bin/env python3
"""Extract exact tenderlink signing-order slices and optionally run local Kani proofs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SOURCE = ROOT / "tenderlink/src/engine.rs"
TEMPLATE = HERE / "signing_order.rs.in"


def block(text, marker):
    """Fail closed on missing/duplicate markers; copy through balanced braces."""
    if text.count(marker) != 1:
        raise ValueError(f"nonunique source marker: {marker!r}")
    start = text.index(marker)
    opening = text.index("{", start)
    depth, end = 1, opening + 1
    while depth:
        if end >= len(text):
            raise ValueError("unbalanced source block")
        depth += (text[end] == "{") - (text[end] == "}")
        end += 1
    return text[start:end], text.count("\n", 0, start) + 1


MARKERS = {
    "ERROR": "pub enum Error {",
    "KIND": "pub enum VoteKind {",
    "KIND_IMPL": "impl VoteKind {",
    "CONTENT": "pub struct VoteContent {",
    "STEP": "pub enum Step {",
    "CHECK": "fn check(&self)",
    "CHECKPOINT": "pub fn checkpoint(",
    "PUBLICATION": "pub fn publication_checkpoint(",
    "COMMIT": "fn commit(&mut self, d: Descriptor)",
    "COMMIT_WITH_HEADER": "fn commit_with_header(",
    "FINISH": "fn finish<T>(",
    "CURRENT": "fn current(&self, v: &Vote)",
    "OWN_CURRENT": "fn own_current(",
    "MATERIALIZE": "fn materialize(",
    "VOTE": "fn vote(&mut self, k: VoteKind",
}


def generate(out):
    source = SOURCE.read_text()
    template = TEMPLATE.read_text()
    records = []
    for name, marker in MARKERS.items():
        code, line = block(source, marker)
        token = f"/* EXTRACT:{name} */"
        if template.count(token) != 1:
            raise ValueError(f"nonunique template token: {token}")
        template = template.replace(token, code)
        records.append({"marker": marker, "line": line,
                        "lines": code.count("\n") + 1,
                        "sha256": hashlib.sha256(code.encode()).hexdigest()})
    if "/* EXTRACT:" in template:
        raise ValueError("unexpanded extraction token")
    out.mkdir(parents=True, exist_ok=True)
    generated = out / "signing-order-generated.rs"
    generated.write_text(template)
    manifest = {"source": str(SOURCE.relative_to(ROOT)),
                "source_sha256": hashlib.sha256(SOURCE.read_bytes()).hexdigest(),
                "template_sha256": hashlib.sha256(TEMPLATE.read_bytes()).hexdigest(),
                "driver_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                "generated_sha256": hashlib.sha256(generated.read_bytes()).hexdigest(),
                "extraction": records}
    (out / "signing-order-extraction.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return generated


class ExtractionTests(unittest.TestCase):
    def test_exact_and_line(self):
        text = "prefix\nfn foo() { if true { 1; } }\nsuffix"
        self.assertEqual(block(text, "fn foo("), ("fn foo() { if true { 1; } }", 2))

    def test_missing_and_duplicate(self):
        for text in ("", "fn foo() {} fn foo() {}"):
            with self.assertRaises(ValueError):
                block(text, "fn foo(")

    def test_all_source_slices_unchanged(self):
        text = SOURCE.read_text()
        for name, marker in MARKERS.items():
            code, line = block(text, marker)
            self.assertEqual(text.splitlines()[line - 1].lstrip(), code.splitlines()[0])
            self.assertIn(code, text)
            self.assertEqual(TEMPLATE.read_text().count(f"/* EXTRACT:{name} */"), 1)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=HERE / "results")
    p.add_argument("--kani", type=Path)
    p.add_argument("--harness")
    p.add_argument("--self-test", action="store_true")
    args = p.parse_args()
    if args.self_test:
        return not unittest.TextTestRunner(verbosity=2).run(
            unittest.defaultTestLoader.loadTestsFromTestCase(ExtractionTests)).wasSuccessful()
    generated = generate(args.out.resolve())
    print(f"Extracted {generated}", flush=True)
    if args.kani:
        command = [str(args.kani.resolve()), str(generated), "--output-format", "terse",
                   "-j", "2", "-Z", "unstable-options", "--harness-timeout", "240s"]
        if args.harness:
            command += ["--harness", args.harness, "--exact"]
        print("Command: " + " ".join(command), flush=True)
        return subprocess.call(command, env=os.environ.copy())
    return 0


if __name__ == "__main__":
    sys.exit(main())
