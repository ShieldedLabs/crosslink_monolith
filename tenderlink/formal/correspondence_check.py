#!/usr/bin/env python3
"""Compile unchanged tenderlink Rust guard slices against explicit, non-cryptographic shims.

Run from any directory with Python 3 and rustc. Only a temporary directory beside
this file is written, and it is removed on exit. No cargo, network, real keys,
wire frames or node processes are used. See CORRESPONDENCE.md for the boundary.
"""
from __future__ import annotations
import hashlib
import pathlib
import re
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SOURCES = {
    "api": ROOT / "tenderlink/src/engine.rs",
    "core": ROOT / "tenderlink/src/engine/core.rs",
}
TEXT = {name: path.read_text() for name, path in SOURCES.items()}


def unique(text: str, marker: str) -> int:
    if text.count(marker) != 1:
        raise ValueError(f"expected exactly one source marker: {marker!r}")
    return text.index(marker)


def block(name: str, marker: str) -> tuple[int, int]:
    text = TEXT[name]
    begin = unique(text, marker)
    # Keep character positions while ignoring comments and string literals.
    lexical = re.sub(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"',
                     lambda m: " " * len(m[0]), text, flags=re.S)
    opening = lexical.index("{", begin)
    depth = 0
    for end in range(opening, len(text)):
        if lexical[end] == "{":
            depth += 1
        elif lexical[end] == "}":
            depth -= 1
            if depth == 0:
                return begin, end + 1
    raise ValueError(f"unclosed source block: {marker}")


def expression(name: str, text: str) -> tuple[int, int]:
    begin = unique(TEXT[name], text)
    return begin, begin + len(text)


def sha(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def main() -> None:
    snippets = {
        "QUORUM": ("api", block("api", "pub fn quorum(")),
        "WITNESS": ("api", block("api", "pub fn witness(")),
        "HEADER_ROUND": ("api", expression("api", "p.valid_round.is_none_or(|r| r < p.round)")),
        "OWN_PROTECTED": ("core", expression("core", "signer == self.me && self.own_current(v.content.kind).is_some()")),
        "ROW_INELIGIBLE": ("core", expression("core", "v.content.round != self.d().round || v.content.kind == VoteKind::Enter")),
        "POLKA_BRANCH": ("core", block("core", "if matches!(step, Step::Prevote | Step::Precommit)")),
        "GROUP_VALID": ("core", block("core", "fn group_valid_with_outer(")),
        "JUMP": ("core", block("core", "fn jump(")),
    }
    start = unique(TEXT["core"], "let choice = self.d().slot.and_then(")
    end = unique(TEXT["core"], "if let Some(id) = choice")
    snippets["PV_CHOICE"] = ("core", (start, end))
    generated = (HERE / "correspondence_guards.rs.in").read_text()
    print("Source-extracted Rust guard conformance (not whole-engine refinement)", flush=True)
    for name, path in SOURCES.items():
        print(f"source {path.relative_to(ROOT)} sha256={sha(TEXT[name])}", flush=True)
    for tag, (name, (begin, end)) in snippets.items():
        marker = f"@{tag}@"
        unique(generated, marker)
        text = TEXT[name][begin:end]
        first = TEXT[name].count("\n", 0, begin) + 1
        last = TEXT[name].count("\n", 0, end) + 1
        print(f"slice {tag} {SOURCES[name].relative_to(ROOT)}:{first}-{last} sha256={sha(text)}", flush=True)
        generated = generated.replace(marker, text)
    if re.search(r"@[A-Z_]+@", generated):
        raise ValueError("unexpanded template marker")
    print(subprocess.check_output(["rustc", "--version"], text=True).strip(), flush=True)
    with tempfile.TemporaryDirectory(prefix="correspondence-build-", dir=HERE) as directory:
        source = pathlib.Path(directory) / "guards.rs"
        executable = pathlib.Path(directory) / "guards"
        source.write_text(generated)
        subprocess.run(["rustc", "--edition=2021", "-O", str(source), "-o", str(executable)], check=True, timeout=60)
        subprocess.run([str(executable)], check=True, timeout=90)


if __name__ == "__main__":
    main()
