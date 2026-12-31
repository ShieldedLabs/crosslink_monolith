#!/usr/bin/env python3
"""Extract narrow production Rust boundaries; invoke pinned Kani without Cargo.

This is not a whole-crate refinement: see MACHINE_ARITHMETIC.md for glue/stubs.
No production file is written. Generated artifacts stay beneath --out.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SOURCES = {
    "engine": ROOT / "tenderlink/src/engine.rs",
    "chain": ROOT / "tenderlink/src/engine/chain.rs",
    "bft": ROOT / "librustzcash/zcash_primitives/src/bft.rs",
    "core": ROOT / "tenderlink/src/engine/core.rs",
}


def block(text, marker):
    """Brace-balanced extraction, requiring a unique exact marker."""
    if text.count(marker) != 1:
        raise ValueError(f"nonunique source marker: {marker!r}")
    start = text.index(marker)
    opening = text.index("{", start)
    depth = 1
    end = opening + 1
    while depth:
        depth += (text[end] == "{") - (text[end] == "}")
        end += 1
    return text[start:end], text.count("\n", 0, start) + 1


def generate(out):
    texts = {k: p.read_text() for k, p in SOURCES.items()}
    records = []

    def take(key, marker):
        code, line = block(texts[key], marker)
        records.append({"source": str(SOURCES[key].relative_to(ROOT)),
                        "marker": marker, "line": line,
                        "lines": code.count("\n") + 1,
                        "sha256": hashlib.sha256(code.encode()).hexdigest()})
        return code

    def take_snippet(key, snippet, count=1):
        if texts[key].count(snippet) != count:
            raise ValueError(f"unexpected source snippet count: {snippet!r}")
        start = texts[key].index(snippet)
        records.append({"source": str(SOURCES[key].relative_to(ROOT)),
                        "snippet": snippet, "occurrences": count,
                        "line": texts[key].count("\n", 0, start) + 1,
                        "sha256": hashlib.sha256(snippet.encode()).hexdigest()})
        return snippet

    methods = [take("engine", m) for m in (
        "pub fn quorum(", "pub fn witness(", "fn check_round(", "fn valid_id(")]
    # Keep the entire constructor validation/checked arithmetic prefix exactly.
    build = take("engine", "fn build(")
    build = build[:build.index("        let mut h = blake3::Hasher::new();")]
    constructor_prefix_sha256 = hashlib.sha256(build.encode()).hexdigest()
    build += "        Ok(Self { members, total, crosslink })\n    }"
    methods.append(build)
    pieces = {
        "STATUS": take("engine", "pub enum Status {"),
        "STEP": take("engine", "pub enum Step {"),
        "PV_CHOICE": take("core", "let choice = self.d().slot.and_then(|s|") + ");",
        "PC_BRANCH": take("core", "if matches!(step, Step::Prevote | Step::Precommit)"),
        "HEADER_ROUND": take_snippet("engine", "p.valid_round.is_none_or(|r| r < p.round)"),
        "MEMBER": take("engine", "pub struct Member {"),
        "TIMEOUTS": take("engine", "pub struct Timeouts {"),
        "TIMEOUT_AT": take("engine", "fn at(self, kind: usize, r: Round)"),
        "VOTE_KIND": take("engine", "pub enum VoteKind {"),
        "VOTE_CONTENT": take("engine", "pub struct VoteContent {"),
        "CONFIG_METHODS": "\n".join(methods),
        "CHAIN_VOTE_BYTES": take("chain", "pub(super) fn vote_bytes("),
        "CHAIN_SERIALIZE": take("bft", "pub fn to_bytes(&self) -> [u8; 76]"),
        "CHAIN_DESERIALIZE": take("bft", "pub fn from_bytes(bytes: &[u8; 76]) -> Vote"),
        "CERT_KIND": take("engine", "pub enum CertKind {"),
        "VOTES": take("engine", "pub enum Votes<'a> {"),
        "VOTES_IMPL": take("engine", "impl<'a> Votes<'a> {"),
        "GROUP": take("engine", "pub struct Group<'a> {"),
        "GROUP_VALID": take("core", "fn group_valid_with_outer("),
        "MAX_ROUND": take_snippet("chain", "pub const MAX_ROUND: Round = 0x7fff_ffff;"),
        "ROUND_INCREMENT": take_snippet("core", "r.checked_add(1).ok_or(Error::Exhausted)?", 2),
        "GENERATION_INCREMENT": take_snippet("core", "d.next_generation = d.next_generation.checked_add(1).ok_or(Error::Exhausted)?;"),
    }
    template = ((HERE / "machine_arithmetic_harness.rs").read_text() + "\n" +
                (HERE / "machine_arithmetic_guards.rs").read_text())
    for key, value in pieces.items():
        token = "/* EXTRACT:" + key + " */"
        if template.count(token) != 1:
            raise ValueError(f"template token not unique: {token}")
        template = template.replace(token, value)
    if "/* EXTRACT:" in template:
        raise ValueError("unexpanded extraction token")
    out.mkdir(parents=True, exist_ok=True)
    generated = out / "machine-arithmetic-generated.rs"
    generated.write_text(template)
    manifest = {
        "extraction": records,
        "constructor_prefix_sha256": constructor_prefix_sha256,
        "template_sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                            for p in (HERE / "machine_arithmetic_harness.rs", HERE / "machine_arithmetic_guards.rs")},
        "source_sha256": {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
                          for p in SOURCES.values()},
        "generated_sha256": hashlib.sha256(generated.read_bytes()).hexdigest(),
        "glue": "machine_arithmetic_harness.rs; constructor truncated after checks; key validation overapproximated",
    }
    (out / "machine-arithmetic-extraction.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return generated


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=HERE / "results")
    parser.add_argument("--kani", type=Path, help="official kani-driver path (no install performed)")
    parser.add_argument("--harness", help="run one exact Kani proof harness")
    args = parser.parse_args()
    generated = generate(args.out.resolve())
    print(f"Extracted {generated}", flush=True)
    if args.kani:
        command = [str(args.kani.resolve()), str(generated), "--output-format", "terse", "-j", "2",
                   "-Z", "unstable-options", "--harness-timeout", "240s"]
        if args.harness:
            command += ["--harness", args.harness, "--exact"]
        print("Command: " + " ".join(command), flush=True)
        return subprocess.call(command, env=os.environ.copy())
    return 0


if __name__ == "__main__":
    sys.exit(main())
