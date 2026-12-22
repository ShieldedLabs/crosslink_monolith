"""Current requirements layered on the original, immutable Lean audit packets."""
from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# These edges describe review order. Never mix them with Lean import edges.
RECURSION = [
    ("Separate quorums", []),
    ("Two flat proofs", [1]),
    ("Attribution", [1]),
    ("Forwarding", [3]),
    ("Completeness", [2]),
    ("Private rosters", [2]),
    ("Security goals", [3, 4, 5]),
    ("Public binding", [2, 6]),
    ("Full child checks", [8]),
    ("Merkle paths", [9]),
    ("Row equations", [10]),
    ("Batching", [11]),
    ("Size bounds", [5, 6, 9]),
    ("Evidence", [7, 12, 13]),
]


def current(packets: dict) -> dict:
    updates, recursive, bookmarks = {}, {}, {}
    for line, text in enumerate((ROOT / "compact/REVIEW.md").read_text().splitlines(), 1):
        if m := re.fullmatch(r"\| ([A-Z]+-\d+) \| (.+) \|", text):
            code = m[1]
            if code not in packets or code in updates or not m[2].strip():
                raise ValueError(f"Check compact review {code}")
            updates[code] = {"line": line, "text": m[2]}
    required = {f"{prefix}-{i:02}" for prefix, ids in [
        ("APP", [11]), ("ENC", range(1, 4)), ("HASH", range(1, 9)),
        ("SIG", range(1, 5)), ("IMP", [1, 2, 3, 5]), ("THR", range(1, 9))] for i in ids}
    if updates.keys() != required:
        raise ValueError("Check the compact verifier design list")
    source = (ROOT / "recursion/REVIEW.md").read_text()
    statements = (ROOT / "recursion/declarations.txt").read_text().splitlines()
    for n, (title, parents) in enumerate(RECURSION, 1):
        code = f"REC-{n:02}"
        rows = re.findall(r"^\| \[" + code + r"\]\(declarations.txt#L(\d+)\) \| (.+?) \|", source, re.M)
        if len(rows) != 1 or not statements[int(rows[0][0]) - 1].startswith('"' + code + "  "):
            raise ValueError(f"Review {code} declaration link")
        anchor, decision = rows[0]
        if n < 8:
            if not decision.startswith(("**Agreed.** ", "**Revised.** ")):
                raise ValueError(f"Check owner decision {code}")
            decision = decision.split("** ", 1)[1]
        else:
            decision, = re.findall(r"^\* \*\*" + code + r"\.\*\* (.+)$", source, re.M)
        recursive[code] = {"title": title, "parents": [f"REC-{p:02}" for p in parents],
                           "decision": decision, "anchor": f"L{anchor}"}
    if ("complete roster" not in recursive["REC-06"]["decision"]
            or "two full-size" not in recursive["REC-13"]["decision"]
            or "exactly two" not in recursive["REC-02"]["decision"]):
        raise ValueError("Incorrect recursion scope")
    for row in (ROOT / "metal/README.md").read_text().splitlines():
        if not row.startswith('| <a id="m7-'):
            continue
        name, evidence, question, status = row[2:-2].split(" | ")
        code, title = re.search(r"\[(M7-\d+)\]\(.+?\) · (.+)", name).groups()
        anchor, = re.findall(r"declarations\.txt#(L\d+-L\d+)", evidence)
        if code != f"M7-{len(bookmarks)+1:02}" or not status.startswith("Pending"):
            raise ValueError("Review the Metal bookmark list")
        bookmarks[code] = {"title": title, "anchor": anchor,
                           "question": re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", question)}
    if len(bookmarks) != 7:
        raise ValueError("Seven Metal reviews expected")
    counts = re.findall(r"^([\w.]+) checked (\d+) declarations$",
                        (ROOT / "compact/v5/declarations.txt").read_text(), re.M)
    required = {"FullPair", "FullParent", "RosterTree", "RustRoster", "StandardMix",
                "StandardBlock", "StandardRoster", "StandardParts", "StandardChunk", "StandardTree"}
    if not required <= dict(counts).keys() or len(dict(counts)) != len(counts):
        raise ValueError("Check the v5 module list")
    printed = (ROOT / "compact/v5/declarations.txt").read_text().splitlines()
    anchors = {}
    for name, prefix in {"pair": "structure Compact.Pair.Public ",
                         "parent": "def Compact.Parent.profile ",
                         "roster": "structure Compact.Portable.Tree.HashLaws ",
                         "digest": "Compact.Portable.Standard.hash_laws ",
                         "seed": "Compact.Portable.Standard.statement_hash ",
                         "contracts": "structure Compact.Portable.Laws "}.items():
        index, = [n for n, line in enumerate(printed, 1) if line.startswith(prefix)]
        anchors[name] = f"L{index}"
    cases = (ROOT / "compact/v5/cases/mixed.tsv").read_text().splitlines()
    labels = [case.split("\t", 1)[0] for case in cases]
    if (len(set(labels)) != len(cases) or "valid\ttrue" not in cases or
            any(not re.fullmatch(r"[A-Za-z0-9-]+\t(false|true)", case) for case in cases)):
        raise ValueError("Check the compact decision transcript")
    return dict(updates=updates, recursion=recursive, metal=bookmarks,
                cases=len(cases), accepted=sum(case.endswith("\ttrue") for case in cases),
                modules=len(counts), declarations=sum(int(n) for _, n in counts), anchors=anchors)
