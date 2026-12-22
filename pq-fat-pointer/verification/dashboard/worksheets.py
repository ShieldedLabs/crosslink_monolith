"""Read-only worksheets for reviewing one question away from the website."""
from __future__ import annotations

from pathlib import Path
import re

from manual.book import EVIDENCE, REPO, STATUS, expression, source_url
from register.capture import ROOT, git, sha

# A report can be generated before it is committed. Only identify a Git
# release once its inputs and presentation have a clean, immutable revision.
REVIEW_FILES = (
    "verification/dashboard", "verification/manual", "verification/register", "verification/observations",
    "verification/CROSSWALK.md", "verification/ENGINE.md", "verification/README.md", "verification/REVIEW.md",
)


def review_pin() -> str:
    if git(ROOT, "status", "--porcelain", "--untracked-files=all", "--", *REVIEW_FILES):
        return ""
    revision = git(ROOT, "log", "-1", "--format=%H", "--", *REVIEW_FILES)
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Unknown Git revision for the review material")
    return revision


def worksheet(code: str, report: dict, index: dict, revision: str, digest: str) -> str:
    p = report["packets"][code]
    roots = p["roots"]
    lines = [
        "# " + code + " · " + p["title"], "",
        "BLINCS-128 · M2 design review · Flat only · Recursion excluded", "",
        p["question"], "", p["meaning"], "", p["limit"], "",
        "## Scope of the claim", "",
        "* " + STATUS[p["formal"]],
        "* " + EVIDENCE[p["implementation"]],
        "* Human review · " + p["human"],
        "* Evidence since review · " + p["reviewedBuild"],
        "* Named declarations · " + str(len(roots)),
        "* Additional types and definitions · " + str(p["semanticCount"] - len(roots)),
        "* Additional proof dependencies · " + str(p["evidenceCount"] - p["semanticCount"]),
        "* Logical axioms used · " + (", ".join(p["axioms"]) or "None"),
        "", "## Assumptions and responsibilities", "",
    ]
    for key in ["foundation", *p["trust"]]:
        lines.extend(["### " + key, "", report["trust"][key], ""])
    lines.extend([
        "## Record to verify", "",
        "Proof inputs · " + report["source"],
        "Meaning · " + p["meaningHash"],
        "Build evidence · " + p["evidenceHash"],
        "Register SHA-256 · " + digest,
    ])
    if revision:
        path = "pq-fat-pointer/verification"
        lines.extend([
            "Review material · " + revision, "",
            f"[Original register]({REPO}/blob/{revision}/{path}/register/register.json)",
            f"[Reproduce the checks]({REPO}/tree/{revision}/{path}#reproduce-the-combined-check)",
            f"[Review process]({REPO}/tree/{revision}/{path}/register)",
        ])
    else:
        lines += ["Local preview. The review material has no clean revision."]
    lines.extend([
        "", "From pq-fat-pointer/verification with an official replay directory in $replay, run", "",
        '    python3 -B -m dashboard.inspect_lean "$replay" ' + code, "",
        "## Reviewer notes", "",
        "These prompts are for private working notes. This file cannot record an approval.", "",
        "1. Which conclusion and quantifiers did you check against the intended rule?",
        "2. Which assumptions, parameter values or inputs need further justification?",
        "3. Which dependency paths and rejection cases did you inspect?",
        "4. Which questions remain unresolved and what should change?", "",
        "## Named Lean declarations", "",
        "These are readable elaborated expressions. Check the pinned source and canonical "
        "terms for the exact meaning. Transitive dependencies and proof bodies are outside "
        "this worksheet. A theorem can be conditional on premises requiring independent evidence.",
    ])
    for i, name in enumerate(roots, start=1):
        row = index[name]
        lines.extend([
            "", f"### {i}. {name}", "",
            f"[{row['module']}.lean]({source_url(report, row)})",
            "Declaration SHA-256 · " + row["sha256"], "",
            expression(row, index),
        ])
    return "\n".join(lines) + "\n"


def produce(out: Path, report: dict, index: dict, revision: str) -> str:
    # The exact register identifies human decisions too. URLs change even
    # if a new review leaves both the statement and evidence unchanged.
    digest = sha(out / "register.json")
    target = out / "worksheets" / digest
    target.mkdir(parents=True)
    for code in sorted(report["packets"]):
        (target / (code + ".txt")).write_text(worksheet(code, report, index, revision, digest))
    return digest


def check(out: Path, report: dict, index: dict, revision: str) -> None:
    digest = sha(out / "register.json")
    base = out / "worksheets"
    expected = {base / digest / (code + ".txt") for code in report["packets"]}
    if expected != {file for file in base.rglob("*") if file.is_file()}:
        raise ValueError("Missing or extra review worksheet")
    for path in expected:
        text = worksheet(path.stem, report, index, revision, digest)
        if path.read_bytes() != text.encode("utf-8"):
            raise ValueError("Review worksheet differs from the register for " + path.stem)
