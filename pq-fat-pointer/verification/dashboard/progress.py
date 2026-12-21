"""Attach the latest design record to a byte-checked M2 audit release."""
from __future__ import annotations

import argparse
from collections import deque
import csv
import hashlib
import json
from pathlib import Path
import re
import shutil

from . import brief, checksums

HERE = Path(__file__).resolve().parent
V = HERE.parent
DECISION_REV = "030984a6e4af58c0378c66618de7de673843c15e"
STUDY_REV = "363fac5586f40de1a54e3f8c0c011609c455fbfb"
RELAY_REV = "634c9123dd647d721ba6fb524311b226ba9c5230"
ACCESS_REV = "bb8f306835d56ab703918028e5f28f6af8fca9dc"
ISSUANCE_REV = "990b277d86b17049f9dfbf7eb767eced2354c661"
PINS = {
    "protocol/issuance/README.md": "1a468c47f1675250214ad7dcc94798f245cf0ef29e23783034f54be8963ba8bf",
    "protocol/issuance/source.sha256": "e46e21d1c09188571c72d73c7242213a91450a3429c98f49c66d3be6b558cde2",
    "protocol/issuance/replay.txt": "0a4da738879679df4c1219190d09b22873a8d81ae8f5c8a4feb5fff7f4248618",
    "protocol/issuance/pairs.tsv": "e28d3ca56d2e6d8ba44aae940bd5524ba3f056788ecd45f359368c0677216b42",
    "protocol/issuance/joins.tsv": "6c5f9c98572d30a4994a2ce2d92585296fde5d3684b5c8982b8efa0fed3b1436",
    "protocol/issuance/splits.sha256": "a3bc6b250bb6b4a0409b8c033ff9cd71f1a171aceb65cf8d90d2d9d1ebbcdba8",
    "protocol/issuance/declarations.txt": "ac9c315cfad9e87cf65b5aefdac24f2d91218d323bdf8c6c0b5fa9b4d5d76cab",
    "protocol/public-access/README.md": "a6bfddf4aa0c9a62aa5aca63e2802b643cd333c7f697b5e008ddf49536a3f152",
    "protocol/public-access/source.sha256": "a82b856babc338b9a1b717676c27f100c64d40811dd97594306b3054fb8a2491",
    "protocol/public-access/replay.txt": "2cc92802831a93bb37340f09b44c4435b280df4af5a48545c6875cbf45ea95d6",
    "protocol/public-access/events.tsv": "7f0ccf5794e8f979371c5217689530cb425421490255f020dcee17d3c618792a",
    "protocol/public-access/declarations.txt": "c55e27de3712c3bc467366fd56aa060dee0f7b15fb425cc42a8f83976b856ebd",
    "protocol/relay/README.md": "39c6d1beea1be5e59a41585619160d1bfe98eecfd367c95d5f8e9b8321f04e08",
    "protocol/relay/source.sha256": "37a80de09269c5efa5d13144d11bf3a27c02cc9f16d0fa3fd44e474ceb66da05",
    "protocol/relay/replay.txt": "db527d9fc29bd4c99ce9aed40400658d5b294be105c78bde7ede6870f227d109",
    "protocol/relay/cases.txt": "e972409815d657fb16a89ebf97fa5a15f029b039875165ec8065d88abe7e3d5a",
    "protocol/FlatProtocol.lean": "28ac68fb3b0a7f4f3bc1de00050f0e2b61f933f44217c20bf30398289492e344",
    "protocol/REVIEW.md": "96a140b2ed71938ac552452b256d71d71369f0c25c83e7dc679ea5b4bc4b8ce0",
    "profiles/SUITES.md": "15d358063f3c7530fc7a0142e7c666481b375a741a968c8f7c9a8240013c1300",
    "protocol/feasibility/README.md": "a43cd8f0aa9b0cd5c332e5c71dcd0956eff40deeabcdf9c2365fa9633b24e5f3",
    "protocol/feasibility/source.sha256": "0a2de735ad90ec280f44a2f61c32bc37e26002742d187828d00584aa01fd4880",
}
# These are *review* prerequisites. The second graph comes directly from Lean.
ORDER = [
    ("Proof format", [], ["PRO-01", "SEC-05", "ENC-01"]),
    ("Vote and roster", [], ["APP-01", "APP-02", "APP-03", "SEC-06", "SEC-07"]),
    ("Signature rows", [2], ["HASH-03", "HASH-04", "HASH-08", "SIG-02"]),
    ("Transcript", [1, 2], ["PRO-01", "ENC-02", "SEC-05"]),
    ("Constraints", [3], ["APP-04", "HASH-06", "HASH-07", "SEC-09"]),
    ("Commitment checks", [4, 5], ["SEC-03", "SEC-04", "SEC-05"]),
    ("Completeness", [4, 5, 6], ["SEC-01", "THR-08"]),
    ("Soundness and extraction", [2, 5, 6], ["SEC-02", "SEC-03", "SEC-04", "THR-10", "TRUST-02"]),
    ("Verifier agreement", [1, 4, 6], ["IMP-04", "THR-05", "TRUST-01"]),
]

# The original release still contains its proposed brief. Keep clarifications
# keyed by a primary question so a reordered brief cannot change the decision.
CLARIFICATIONS = {
    "SEC-07": "The aggregator may choose the bitmap, including after receiving more signatures. Verify exactly that subset. Count each in-range position once. The proof must cover the actual choice.",
    "SEC-02": "Keep strict extraction even when a relay forwards a certificate unchanged. The verifier and the relay need no original signatures. The extraction argument remains open.",
    "SEC-08": "Allow signing requests until submission. Check each selected signature against the exact vote and its own full verification key. Signing logs, key usage policies and signer intent belong to external analysis.",
    "SEC-01": "Require perfect completeness, including successful generation. Cover soundness, knowledge and statement binding for both classical and quantum adversaries over the system’s lifetime. The chain supplies the authoritative roster. Compromise and finality are outside proof verification.",
}

# Short summaries of the accepted application contract. These describe the
# decisions recorded in profiles/SUITES.md, independently of formal status.
NOTES = {
    "SEC-01": "Perfect completeness. Every valid input must produce an accepted certificate. The finite nonce search still needs a guarantee.",
    "SEC-02": "Require extraction of a valid roster and all selected signatures, including for copied certificates. A receiver needs only the public inputs and certificate.",
    "SEC-03": "Account for classical programs, their prior information, queries and repeated attempts across the system’s lifetime.",
    "SEC-04": "Cover quantum adversaries separately. They can evaluate public hashes in superposition. Proof submissions and real signing requests remain classical.",
    "SEC-05": "Bind one proof to the exact public statement, including the signer bitmap. The caller fixes the permitted configuration.",
    "SEC-06": "The chain supplies the authoritative roster. The proof covers valid signatures and quorum. Key compromise, intent and finality belong to the separate chain analysis.",
    "SEC-07": "The aggregator can choose a qualifying subset. Count each marked position exactly once under a distinct roster key.",
    "SEC-08": "Allow further signing requests until submission. Check the final bitmap. The verifier takes no signing log.",
    "SEC-09": "Bind every signature to the same canonical vote and its full verification key. Signing history is an external assumption.",
    "PRO-01": "Use a single canonical encoding. Reject proofs over 1 MiB from their length and reject unconsumed bytes.",
    "IMP-04": "Prove that independent Lean and portable Rust terminate and agree with the specification on every supported input, including malformed bytes.",
    "TRUST-01": "Use the official Lean kernel for final replay. Document Charon, Aeneas, compiler and hardware assumptions, and verify accelerated paths separately.",
    "TRUST-02": "State the adversary’s and extractor’s resources in each model, including prior information and access to public hashes.",
}


def graph(packets: dict, data: dict) -> dict:
    """Collapse each path at the next question's primary declaration.

    All direct local type, definition and proof references participate.
    Traversal through another primary is a transitive link in the diagram.
    """
    pos = {item[0]: i for i, item in enumerate(data["names"])}
    primary = {pos[p["roots"][0]]: key for key, p in packets.items()}
    if len(pos) != len(data["names"]) or len(pos) != len(data["edges"]):
        raise ValueError("Invalid Lean declaration index")
    if len(primary) != len(packets):
        raise ValueError("Two questions use the same primary declaration")
    links = {}
    for start, code in primary.items():
        seen, todo = {start}, deque([start])
        parents = set()
        while todo:
            for group in data["edges"][todo.popleft()]:
                for i in group:
                    if type(i) is not int or not 0 <= i < len(data["names"]):
                        raise ValueError("Invalid Lean dependency")
                    if i in seen:
                        continue
                    seen.add(i)
                    if i in primary:
                        parents.add(primary[i])
                    else:
                        todo.append(i)
        links[code] = sorted(parents)
    remaining = set(links)
    while remaining:
        layer = {k for k in remaining if remaining.isdisjoint(links[k])}
        if not layer:
            raise ValueError("Cycle among primary declarations")
        remaining -= layer
    return links


LINK = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")


def lean_links(text: str) -> list[list[str]]:
    """Resolve the local source references from the design text."""
    links = []
    for label, target in LINK.findall(text):
        name, _, lines = target.partition("#")
        if not re.fullmatch(r"(?:\.\./\.\./formal/)?[A-Za-z0-9]+\.lean", name):
            raise ValueError("Expected local Lean reference " + name)
        path = (V / "protocol" / name).resolve()
        n = len(path.read_text().splitlines())
        if lines:
            bounds = re.fullmatch(r"L(\d+)(?:-L(\d+))?", lines)
            if not bounds or not 1 <= int(bounds[1]) <= int(bounds[2] or bounds[1]) <= n:
                raise ValueError("Check the line reference " + target)
        links.append([label, str(path.relative_to(V.parent)) + ("#" + lines if lines else "")])
    return links


def coverage(path: Path) -> dict[str, int]:
    """The diagram groups the h10 fixture into eight blocks in roster order."""
    with path.open() as f:
        rows = [r for r in csv.DictReader(f, delimiter="\t") if r["fixture"] == "h10"]
    if len(rows) != 1:
        raise ValueError("Missing or duplicate h10 coverage example")
    row = rows[0]
    sizes = {key: int(row[key]) for key in ("a", "b", "overlap", "union")}
    n = sizes["union"]
    if (n != 1024 or n != int(row["seats"]) or sizes["a"] != sizes["b"]
            or sizes["a"] * 8 != n * 7 or sizes["a"] + sizes["b"] - sizes["overlap"] != n):
        raise ValueError("Inconsistent coverage example")
    return sizes


def records(report: dict, data: dict) -> dict:
    for path, digest in PINS.items():
        if hashlib.sha256((V / path).read_bytes()).hexdigest() != digest:
            raise ValueError("Update the decision record and its pinned source for " + path)
    packets = report["packets"]
    if data["decisions"] != brief.decisions(report):
        raise ValueError("The original M2 brief and release must agree")
    agreed = []
    for decision in data["decisions"]:
        matched = set(decision["codes"]) & CLARIFICATIONS.keys()
        if len(matched) > 1:
            raise ValueError("Conflicting design summaries")
        agreed.append(CLARIFICATIONS[matched.pop()] if matched else decision["recommendation"])
    text = (V / "protocol/REVIEW.md").read_text()
    suites = (V / "profiles/SUITES.md").read_text()
    if ("M2 design accepted on 2026-12-20" not in suites
            or "M3-01 through M3-09 are agreed design requirements as of 2026-12-21" not in text
            or not NOTES.keys() <= packets.keys() or len(data["decisions"]) != 8):
        raise ValueError("Check the design decision records")
    rules = {}
    rows = [(i, row) for i, row in enumerate(text.splitlines(), 1) if row.startswith("| M3-")]
    for number, ((line, row), (title, parents, related)) in enumerate(zip(rows, ORDER, strict=True), 1):
        code, decision, evidence, remaining = (s.strip() for s in row.strip("|").split(" | "))
        ids = [f"M3-{n:02}" for n in parents]
        if (code != f"M3-{number:02}" or not decision.startswith("**Agreed.** ")
                or not set(ids) <= rules.keys() or not set(related) <= packets.keys()):
            raise ValueError("Inconsistent protocol decision " + code)
        rules[code] = {
            "title": title, "parents": ids, "related": related, "line": line,
            "decision": decision.removeprefix("**Agreed.** "),
            "evidence": LINK.sub(r"\1", evidence),
            "remaining": LINK.sub(r"\1", remaining),
            "sources": {"evidence": lean_links(evidence), "remaining": lean_links(remaining)},
        }
    return {"revision": DECISION_REV, "study": STUDY_REV, "relay": RELAY_REV,
            "access": ACCESS_REV, "issuance": ISSUANCE_REV,
            "coverage": coverage(V / "protocol/issuance/joins.tsv"), "agreed": agreed,
            "protocol": rules, "notes": NOTES,
            "requirements": graph(packets, data)}


def check_reverse(out: Path, packets: dict, expected: dict) -> None:
    """Walk reverse references from the term chunks, without names.json."""
    used_by = {}
    for path in sorted((out / "terms").glob("*.json")):
        for term in json.loads(path.read_bytes()):
            if term["name"] in used_by:
                raise ValueError("Duplicate Lean term " + term["name"])
            used_by[term["name"]] = term["usedBy"]
    roots = {p["roots"][0]: key for key, p in packets.items()}
    found = {key: set() for key in packets}
    for name, code in roots.items():
        pending, seen = [name], {name}
        while pending:
            for target in used_by[pending.pop()]:
                if target in seen:
                    continue
                seen.add(target)
                if target in roots:
                    found[roots[target]].add(code)
                else:
                    pending.append(target)
    if {code: sorted(row) for code, row in found.items()} != expected:
        raise ValueError("Dependency graph does not match the reverse term references")


def attach(out: Path) -> None:
    report = json.loads((out / "register.json").read_bytes())
    data = json.loads((out / "names.json").read_bytes())
    progress = records(report, data)
    check_reverse(out, report["packets"], progress["requirements"])
    raw = json.dumps(progress, ensure_ascii=False, separators=(",", ":")).encode()
    page = out / "index.html"
    text = page.read_text()
    if "progress-sha256" in text:
        raise ValueError("Expected an unsealed progress file")
    (out / "progress.json").write_bytes(raw)
    page.write_text(text.replace("</head>", '  <meta name="progress-sha256" content="' +
                                 hashlib.sha256(raw).hexdigest() + '">\n</head>'))


def refresh(base: Path, out: Path) -> None:
    """Keep the historical audit, worksheets, names, terms and manual intact."""
    from . import reproduce
    from .render import seal_page
    from .validate import check_page
    record = reproduce.parse_record((V / "RESULTS.md").read_text())
    reproduce.verify_files(base, record)
    if (V / "register/register.json").read_bytes() != (base / "register.json").read_bytes():
        raise ValueError("The local register has changed since the M2 release")
    if out.resolve().is_relative_to(base.resolve()):
        raise ValueError("Write into a new directory outside the release")
    shutil.copytree(base, out)
    shutil.copyfile(base / checksums.FILE, out / "m2-checksums.txt")
    for file in ("index.html", "review.css", "review.js", "graph.js"):
        shutil.copyfile(HERE / file, out / file)
    seal_page(out, record["review"])
    attach(out)
    check_page(out)
    # Check every unchanged artifact, including the register, worksheets,
    # term chunks and downloadable copy, against the authenticated input.
    for path in base.rglob("*"):
        rel = path.relative_to(base)
        if path.is_file() and str(rel) not in {"index.html", "review.css", "review.js", checksums.FILE}:
            if path.read_bytes() != (out / rel).read_bytes():
                raise ValueError("Changed audit artifact " + str(rel))
    (out / checksums.FILE).write_bytes(checksums.catalogue(out))
    print("Review browser SHA-256", checksums.verify(out))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path, help="Original M2 verification directory")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    refresh(args.base, args.out)
