"""Check the audit index, replay sources and imported project files.

Write new digests only for an intentional rebaseline after reviewing the
affected files. The review queue belongs to people and is never rewritten.
"""
from __future__ import annotations

import argparse
import hashlib
from pathlib import Path
import re
import subprocess


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FORMAL = ROOT / "formal"


def sha(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(ok: bool, detail: str) -> None:
    if not ok:
        raise SystemExit(detail)


def check_names(audit: Path, output: str) -> None:
    # A bare '#check failure' resolves to Alternative.failure. Require the
    # full name, and find the declaration in the intended section in order.
    remaining = output
    prefixes = ("RecursiveV3.", "FlatSpec.")
    if audit.name == "FullAudit.lean":
        prefixes = tuple(f"Compact.{ns}." for ns in (
            "Staging", "Tensor", "Packed", "Correlation", "PackOp", "Projection",
            "Translation", "Align", "TopWeights", "SplitLanes", "Emission",
        ))
    section = ""
    for kind, arg in re.findall(r"^#(eval|print|check) (.+)$", audit.read_text(), re.M):
        if kind == "eval":
            before, marker, remaining = remaining.partition(arg + "\n")
            require(bool(marker) and '"REC-' not in before, f"Missing or misplaced {arg}")
            section = arg
            continue
        name = arg.removeprefix("axioms ")
        require(name.startswith(prefixes), f"Unqualified name {name}")
        if name != arg:
            header = "^'" + re.escape(name) + "' (?:depends on axioms:|does not depend on any axioms)"
        elif kind == "check":
            header = "^" + re.escape(name) + r"(?=\s)"
        else:
            header = r"^(?:def|inductive|structure) " + re.escape(name) + r"(?=\s)"
        seen = re.search(header, remaining.partition('"REC-')[0], re.M)
        if seen is None:
            raise SystemExit(f"{section} missing declaration {name} from {audit.name}")
        remaining = remaining[seen.end():]
    require(section and '"REC-' not in remaining, f"Extra group for {audit.name}")


def check_index() -> None:
    text = (HERE / "REVIEW.md").read_text()
    printed = (HERE / "declarations.txt").read_text().splitlines()
    ids = [f"REC-{i:02}" for i in range(1, 15)]
    anchors = re.findall(r"^\| \[(REC-\d+)\]\(declarations.txt#L(\d+)\)", text, re.M)
    require([q for q, _ in anchors] == ids, "Missing, repeated or reordered audit link")
    require(re.findall(r"^### (REC-\d+) ·", text, re.M) == ids[:7], "Missing owner question")
    for q, line in anchors:
        n = int(line)
        require(0 < n <= len(printed) and printed[n-1].startswith(f'"{q}  '),
                f"Review link for {q} misses the declaration group")
    groups = re.findall(r'^"(REC-\d+)  ', "\n".join(printed), re.M)
    require(groups == ids, "Unexpected declaration groups")
    for folder, filename in [(HERE, "RecAudit.lean"), (HERE / "host", "HostAudit.lean")]:
        check_names(folder / filename, (folder / "declarations.txt").read_text())
        modules = set(re.findall(r"^([A-Za-z0-9]+) checked [1-9]\d* declarations$",
                                 (folder / "declarations.txt").read_text(), re.M))
        local = {file.stem for file in folder.glob("*.lean")
                 if file.name not in {filename, "RecCases.lean"}}
        require(local <= modules, f"No declaration count for {local - modules}")
    full = HERE / "full"
    audit = (full / "declarations.txt").read_text()
    check_names(full / "FullAudit.lean", audit)
    modules = set(re.findall(r"^([A-Za-z0-9]+) checked [1-9]\d* declarations$",
                             audit, re.M))
    needed = {f.stem for f in full.glob("Full*.lean") if f.stem != "FullAudit"} | {"Wiring"}
    require(needed == modules, "Full-parent audit modules do not match the source list")
    review = (full / "REVIEW.md").read_text()
    links = re.findall(r"^\| \[(REC-\d+)\]\(declarations.txt#L(\d+)\)", review, re.M)
    headers = [(m[1], str(i)) for i, line in enumerate(audit.splitlines(), 1)
               if (m := re.match(r'^"(REC-\d+)  ', line))]
    require(links == headers and headers, "Full-parent review links miss the checked declarations")
    print("14 recursive review links, full-parent evidence links and all three declaration lists checked")


def inputs() -> set[str]:
    names = {
        "blincs/reference/src/lib.rs", "verification/fixtures/full.sha256",
        "verification/fixtures/flat-1024.proof", "verification/fixtures/flat-1024.public",
        "formal/merge.tsv", "formal/unrank.tsv",
        "formal/lean-toolchain", "formal/lakefile.toml", "formal/lake-manifest.json",
        "verification/copy-engine.sh", "verification/rust/extract.py", "verification/rust/extraction.toml",
        "verification/rust/proofs/lean-toolchain", "verification/rust/proofs/lakefile.toml",
        "verification/rust/proofs/lake-manifest.json",
    }
    # Include all local Lean imports, even if only an intermediate definition
    # changed. External dependencies are pinned by the Lake manifests.
    work = list(HERE.glob("Rec*.lean")) + list((HERE / "full").glob("Full*.lean"))
    while work:
        source = work.pop()
        for name in re.findall(r"^(?:public |meta |private )*import ([A-Za-z0-9_.]+)",
                               source.read_text(), re.M):
            dep = FORMAL / (name.replace(".", "/") + ".lean")
            local = str(dep.relative_to(ROOT))
            if dep.is_file() and local not in names:
                names.add(local)
                work.append(dep)
    sources = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "engine", "blincs", "native-blake3", "statement"],
        cwd=ROOT, text=True,
    )
    for path in sources.split("\0"):
        if path.endswith((".rs", ".toml", "Cargo.lock", ".lean", "LICENSE-APACHE", "LICENSE-MIT")) \
                and (ROOT / path).is_file():
            names.add(path)
    return names


def check_manifest(base: Path, filename: str, files: set[str], write: bool) -> None:
    lines = [f"{sha(base / name)}  {name}\n" for name in sorted(files)]
    expected = "".join(lines)
    path = HERE / filename
    if write:
        path.write_text(expected)
    else:
        actual = path.read_text()
        if expected != actual:
            old = {s.split("  ", 1)[1]: s for s in actual.splitlines()}
            new = {s.split("  ", 1)[1]: s for s in expected.splitlines()}
            changed = sorted(n for n in old.keys() | new.keys() if old.get(n) != new.get(n))
            raise SystemExit(f"{filename} differs, review these paths: {changed}")
    print(f"{filename} covers {len(files)} files")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="replace the two source manifests")
    args = parser.parse_args()
    check_index()
    check_manifest(ROOT, "inputs.sha256", inputs(), args.write)
    local = {str(f.relative_to(HERE)) for folder in (HERE, HERE / "host", HERE / "full")
             for f in folder.iterdir() if f.is_file() and
             f.suffix in {".rs", ".lean", ".py", ".sh", ".json", ".txt", ".sha256"}
             and f.name not in {"source.sha256", "replay.txt"}}
    check_manifest(HERE, "source.sha256", local, args.write)


if __name__ == "__main__":
    main()
