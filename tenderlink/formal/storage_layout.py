#!/usr/bin/env python3
"""Extract unchanged durable layout/guard bodies; optionally run local Kani."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TEMPLATE = HERE / "storage_layout.rs.in"
SOURCES = {"durable": ROOT / "tenderlink/src/engine/durable.rs",
           "engine": ROOT / "tenderlink/src/engine.rs"}
BLOCKS = {
    "ERROR": ("engine", "pub enum Error {"),
    "LIMITS": ("durable", "pub struct Limits {"),
    "SIZE": ("durable", "pub fn image_size("),
    "REGIONS": ("durable", "pub fn image_regions("),
    "BODY_CACHE": ("durable", "struct BodyCache {"),
    "NEEDS_UPDATE": ("durable", "fn needs_update("),
    "READY": ("durable", "fn ready(&self)"),
    "MUTATION_RESULT": ("durable", "fn mutation_result("),
    "FLUSH": ("durable", "fn flush(&mut self) -> Result<()> {"),
    "FLUSH_PUBLICATION": ("durable", "fn flush_publication(&mut self) -> Result<()> {"),
}
CONSTANTS = ("SCALAR_BYTES", "MEMBER_BYTES", "OPTIONAL_VOTE_BYTES")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def block(text, marker):
    """Reviewed brace-balanced source slices, not a general Rust parser."""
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


def constant(text, name):
    marker = f"const {name}:"
    if text.count(marker) != 1:
        raise ValueError(f"nonunique constant marker: {marker!r}")
    start = text.index(marker)
    end = text.index("\n", start)
    return text[start:end], text.count("\n", 0, start) + 1


def render(sources, template):
    records = []
    for name, (source_name, marker) in BLOCKS.items():
        code, line = block(sources[source_name], marker)
        token = f"/* EXTRACT:{name} */"
        if template.count(token) != 1:
            raise ValueError(f"nonunique template token: {token}")
        template = template.replace(token, code)
        records.append({"name": name, "source": str(SOURCES[source_name].relative_to(ROOT)),
                        "line": line, "lines": code.count("\n") + 1,
                        "sha256": digest(code.encode())})
    for name in CONSTANTS:
        code, line = constant(sources["durable"], name)
        token = f"/* EXTRACT:{name} */"
        if template.count(token) != 1:
            raise ValueError(f"nonunique template token: {token}")
        template = template.replace(token, code)
        records.append({"name": name, "source": str(SOURCES["durable"].relative_to(ROOT)),
                        "line": line, "lines": 1, "sha256": digest(code.encode())})
    if "/* EXTRACT:" in template:
        raise ValueError("unexpanded extraction token")
    return template, records


def generate(out):
    sources = {name: path.read_text() for name, path in SOURCES.items()}
    code, records = render(sources, TEMPLATE.read_text())
    out.mkdir(parents=True, exist_ok=True)
    generated = out / "storage-layout-generated.rs"
    generated.write_text(code)
    manifest = {"sources": {str(path.relative_to(ROOT)): digest(path.read_bytes())
                            for path in SOURCES.values()},
                "template_sha256": digest(TEMPLATE.read_bytes()),
                "driver_sha256": digest(Path(__file__).read_bytes()),
                "generated_sha256": digest(generated.read_bytes()),
                "extraction": records}
    (out / "storage-layout-extraction.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return generated


def kani_command(kani, proof_input, output_format, harness, timeout):
    command = [str(kani.resolve()), str(proof_input), "--output-format", output_format,
               "-Z", "unstable-options", "--harness-timeout", f"{timeout}s"]
    # Serial even for terse output: each solver may use the full memory cap.
    if output_format == "terse":
        command += ["-j", "1"]
    if harness:
        command += ["--harness", harness, "--exact"]
    return command


class ExtractionTests(unittest.TestCase):
    def test_exact_balanced_block_and_line(self):
        text = "prefix\nfn foo() { if true { 1; } }\nsuffix"
        self.assertEqual(block(text, "fn foo("), ("fn foo() { if true { 1; } }", 2))

    def test_missing_duplicate_unbalanced_markers(self):
        for text in ("", "fn foo() {} fn foo() {}", "fn foo() {"):
            with self.assertRaises(ValueError):
                block(text, "fn foo(")
        for text in ("", "const X: usize = 1;\nconst X: usize = 2;\n"):
            with self.assertRaises(ValueError):
                constant(text, "X")

    def test_all_blocks_unchanged_and_deterministic(self):
        sources = {name: path.read_text() for name, path in SOURCES.items()}
        template = TEMPLATE.read_text()
        rendered, records = render(sources, template)
        self.assertEqual((rendered, records), render(sources, template))
        for name, (source_name, marker) in BLOCKS.items():
            code, line = block(sources[source_name], marker)
            self.assertIn(code, rendered)
            self.assertIn(code.encode(), SOURCES[source_name].read_bytes(),
                          "copied body must also match the actual source bytes")
            record = next(r for r in records if r["name"] == name)
            self.assertEqual(record["sha256"], digest(code.encode()))
            self.assertEqual(record["line"], line)
            self.assertEqual(sources[source_name].splitlines()[line - 1].lstrip(), code.splitlines()[0])
        for name in CONSTANTS:
            code, _ = constant(sources["durable"], name)
            self.assertIn(code, rendered)
        with tempfile.TemporaryDirectory(dir=HERE / "results") as tmp:
            a = generate(Path(tmp)).read_bytes()
            manifest = (Path(tmp) / "storage-layout-extraction.json").read_bytes()
            self.assertEqual(a, generate(Path(tmp)).read_bytes())
            self.assertEqual(manifest, (Path(tmp) / "storage-layout-extraction.json").read_bytes())

    def test_template_fail_closed(self):
        sources = {name: path.read_text() for name, path in SOURCES.items()}
        template = TEMPLATE.read_text()
        token = "/* EXTRACT:SIZE */"
        for bad in (template.replace(token, ""), template + token,
                    template + "/* EXTRACT:UNKNOWN */"):
            with self.assertRaises(ValueError):
                render(sources, bad)

    def test_driver_serial_defaults_and_exact_harness(self):
        kani, proof = Path("kani-driver"), Path("generated.rs")
        base = [str(kani.resolve()), str(proof), "--output-format", "regular",
                "-Z", "unstable-options", "--harness-timeout", "240s"]
        self.assertEqual(kani_command(kani, proof, "regular", None, 240), base)
        self.assertEqual(kani_command(kani, proof, "terse", "exact_name", 900),
                         base[:3] + ["terse"] + base[4:7] + ["900s", "-j", "1",
                         "--harness", "exact_name", "--exact"])


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=HERE / "results" / "followup-storage")
    p.add_argument("--kani", type=Path)
    p.add_argument("--harness")
    p.add_argument("--self-test", action="store_true")
    p.add_argument("--output-format", choices=("regular", "terse"), default="regular")
    p.add_argument("--harness-timeout", type=int, choices=range(1, 1201), default=240,
                   metavar="SECONDS", help="per-harness deadline, 1..1200 (default 240)")
    args = p.parse_args()
    if args.self_test:
        return not unittest.TextTestRunner(verbosity=2).run(
            unittest.defaultTestLoader.loadTestsFromTestCase(ExtractionTests)).wasSuccessful()
    generated = generate(args.out.resolve())
    print(f"Extracted {generated}", flush=True)
    if args.kani:
        # Keep compiler/CBMC scratch objects away from retained evidence files.
        build = args.out.resolve() / "storage-layout-private" / "build"
        build.mkdir(parents=True, exist_ok=True)
        proof_input = build / generated.name
        proof_input.write_bytes(generated.read_bytes())
        assert digest(proof_input.read_bytes()) == digest(generated.read_bytes())
        command = kani_command(args.kani, proof_input, args.output_format,
                               args.harness, args.harness_timeout)
        print("Command: " + " ".join(command), flush=True)
        return subprocess.call(command, env=os.environ.copy())
    return 0


if __name__ == "__main__":
    sys.exit(main())
