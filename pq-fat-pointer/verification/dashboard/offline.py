"""Deterministic read-only collection for reviewers who work offline."""
from __future__ import annotations

from hashlib import sha256
from io import BytesIO
from pathlib import Path
from zipfile import ZIP_STORED, ZipFile, ZipInfo

from manual.book import ROOT as MANUAL, STATUS
from register.capture import sha
from . import comparisons, engine


def path(out: Path, revision: str) -> Path:
    return out / ("review-" + (revision or sha(out / "register.json")) + ".zip")


def introduction(report: dict, decisions: list[dict], revision: str, digest: str, pairs: list[dict]) -> str:
    lines = [
        "# BLINCS-128 flat certificate review", "",
        "**Recursion excluded.** This collection covers the proposed M2 contract for a single flat "
        "certificate. The full compact protocol, independent Lean verifier and production "
        "correspondence remain open.", "",
        "Read [the technical chapters](chapters.md) for the application bytes and proof goals. "
        "Begin each decision with its primary questions, then follow the supporting statements. "
        "Reviewers need to check assumptions and definitions as well as theorem statements. "
        "Use [the test cases](examples.tsv) to compare concrete results.", "",
        "Every worksheet is a text file with the named Lean expressions, limitations and pinned "
        "source links. The worksheet is a reading aid. It omits transitive terms and cannot record "
        "approval. Reproduce the official build and check the links against the exact source "
        "before recording a decision.", "",
        f"* Checked inputs · `{report['source']}`",
        f"* Review material · `{revision or 'local preview'}`",
        f"* Register SHA-256 · `{digest}`",
        "* [Question register](register.json) and [declaration roles](surface.tsv)",
        "* [Existing Rust paths](ENGINE.md) and [build dependencies](dashboard/engine-dependencies.tsv)",
        "* [File checksums](checksums.txt) for comparing the unpacked files. "
        "Use a separately trusted release digest to authenticate the download.", "",
    ]
    for i, item in enumerate(decisions, 1):
        lines += [f"## {i}. {item['question']}", "", item["recommendation"], ""]
        for kind, label in [("codes", "Primary questions"), ("support", "Supporting questions")]:
            lines += [f"### {label}", ""]
            for code in item[kind]:
                p = report["packets"][code]
                lines.append(f"* [{code} · {p['title']}](questions/{code}.txt) · "
                             f"{STATUS[p['formal']]} · Human review {p['human']}")
            lines.append("")
    lines += ["## Reading the examples in pairs", "",
              "Use the domain and case name to find each outcome in [examples.tsv](examples.tsv). "
              "The explanations describe these measured inputs. The linked worksheets cover the precise claims.", ""]
    for pair in pairs:
        lines += ["### " + pair["title"], "", pair["intro"], ""]
        for sample in pair["samples"]:
            lines.append(f"* `{sample['scope']}` · `{sample['name']}` · {sample['caption']}. {sample['detail']}")
        lines += ["", pair["meaning"], "", " · ".join(
            f"[{code}](questions/{code}.txt)" for code in pair["questions"]), ""]
    lines += ["## Compare the caller, batch and proof roster", "",
              "Open [rosters.tsv](rosters.tsv) alongside [examples.tsv](examples.tsv). Both case columns "
              "refer to vote rows. The caller case supplies the expected statement. The vote case supplies "
              "the submitted statement and raw signatures. The proof is a third file. The table identifies "
              "each file by SHA-256.", "",
              "Rust admission checks the prefix. Lean also checks the exact members, caller policy and "
              "disclosed signatures. A dash means that admission returned no member region. Compare the "
              "fixed and submitted bitmap rows to see how one policy choice changes the result. "
              "The hint contents and proof body remain unchecked.", ""]
    return "\n".join(lines)


def contents(out: Path, report: dict, decisions: list[dict], revision: str, pairs: list[dict]) -> bytes:
    digest = sha(out / "register.json")
    folder = out / "worksheets" / digest
    files = {"README.md": introduction(report, decisions, revision, digest, pairs).encode(),
             "chapters.md": (MANUAL / "chapters.md").read_bytes(),
             "ENGINE.md": engine.DOC.read_bytes(),
             "dashboard/" + engine.FILE: engine.TABLE.read_bytes()}
    for file in ["register.json", "surface.tsv", "examples.tsv", comparisons.TRIALS]:
        files[file] = (out / file).read_bytes()
    for code in report["packets"]:
        name = code + ".txt"
        files["questions/" + name] = (folder / name).read_bytes()
    files["checksums.txt"] = "".join(
        f"{sha256(files[f]).hexdigest()}  {f}\n" for f in sorted(files)).encode("ascii")
    # No host timestamps, filesystem owners, compression dependency or
    # platform write permissions should influence the release bytes.
    buf = BytesIO()
    with ZipFile(buf, "w", ZIP_STORED) as archive:
        for name in sorted(files):
            entry = ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, files[name])
    return buf.getvalue()


def check(out: Path, report: dict, decisions: list[dict], revision: str, pairs: list[dict]) -> None:
    expected = path(out, revision)
    if (set(out.rglob("*.zip")) != {expected} or
            expected.read_bytes() != contents(out, report, decisions, revision, pairs)):
        raise ValueError("Offline collection differs from the checked review files")
