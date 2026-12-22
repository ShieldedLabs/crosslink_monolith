"""Small dependency and fingerprint primitives for the BLINCS review register.

The input must come from inventory/index.py and the pinned Lean exporter.
No information is recovered from a printed formula, source grep or source span.
"""
from __future__ import annotations

import hashlib
import json
import re
from typing import Iterable

Index = dict[str, dict]
STANDARD = frozenset({"propext", "Classical.choice", "Quot.sound"})
PARTS = ("typeDeps", "valueDeps")
HASH = re.compile("[0-9a-f]{64}")


def canonical(payload: object) -> bytes:
    """Unambiguous UTF-8 encoding. All records use string keys and no floats."""
    return json.dumps(payload, ensure_ascii=False, sort_keys=True, allow_nan=False,
                      separators=(",", ":")).encode("utf-8")


def digest(domain: str, payload: object) -> str:
    return hashlib.sha256(canonical(["blincs-audit-v1", domain, payload])).hexdigest()


def check_digest(value: str, name: str) -> None:
    if not isinstance(value, str) or not HASH.fullmatch(value):
        raise ValueError(f"{name} is missing a SHA-256 digest")


def closure(index: Index, roots: Iterable[str], *, proofs: bool = False) -> set[str]:
    """Include induced constructors, projections, instances and private helpers.

    The Lean exporter lists external references separately. Unresolved
    internal edges are errors, never assumed to belong to an upstream library.
    """
    todo = list(roots)
    if not todo:
        raise ValueError("No review roots")
    seen: set[str] = set()
    fields = (*PARTS, "proofDeps") if proofs else PARTS
    while todo:
        name = todo.pop()
        if name in seen:
            continue
        if name not in index or index[name]["name"] != name:
            raise ValueError(f"Missing declaration {name}")
        d = index[name]
        seen.add(name)
        for field in fields:
            for target in d[field]:
                if target in index:
                    if target in d["external"]:
                        raise ValueError(f"Ambiguous dependency {target} of {name}")
                    todo.append(target)
                elif not d["external"].get(target):
                    raise ValueError(f"Unresolved dependency {target} of {name}")
    return seen


def validate(d: dict) -> None:
    """Admitted local dependencies must be inspectable by the reviewer."""
    name = d["name"]
    check_digest(d["sha256"], name)
    if d["kind"] not in {"theorem", "def", "inductive", "ctor", "recursor"}:
        raise ValueError(f"Unreviewable {d['kind']} dependency {name}")
    if d["unsafe"] or d["partial"]:
        raise ValueError(f"Unsafe or partial dependency {name}")
    if d["kind"] == "theorem":
        check_digest(d["proofSha256"], name)
    elif d["proofSha256"] is not None:
        raise ValueError(f"Unexpected proof on {name}")
    unexpected = set(d["axioms"]) - STANDARD
    if unexpected:
        raise ValueError(f"Unapproved axioms {sorted(unexpected)} for {name}")


def terms(index: Index, roots: Iterable[str], *, proofs: bool) -> list[list]:
    """Separate a theorem statement's meaning from the evidence for it.

    All transitive axiom dependencies count in both cases. The owner of an
    external reference counts only if that edge is followed in this graph.
    """
    fields = (*PARTS, "proofDeps") if proofs else PARTS
    records = []
    for name in sorted(closure(index, roots, proofs=proofs)):
        d = index[name]
        validate(d)
        edges = sorted({dep for key in fields for dep in d[key]})
        external = {x: d["external"][x] for x in edges if x not in index}
        records.append([name, d["kind"], d["sha256"], sorted(d["axioms"]), edges, external])
        if proofs:
            records[-1].append(d["proofSha256"])
    return records


def semantic_fingerprint(index: Index, roots: list[str], assumptions: dict) -> str:
    """Commit to the exact root set, assumptions and reachable statement terms."""
    return digest("meaning", [sorted(roots), assumptions, terms(index, roots, proofs=False)])


def evidence_fingerprint(index: Index, roots: list[str], evidence: dict) -> str:
    """Revalidate after any proof edit even when the reviewed meaning is stable."""
    return digest("evidence", [sorted(roots), evidence, terms(index, roots, proofs=True)])
