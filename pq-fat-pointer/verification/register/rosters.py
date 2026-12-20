"""Coverage checks for the joint caller, witness and proof roster exercises.

The file recorded here describes fixture comparisons. No result authenticates
the hint contents or the proof body.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import re

from inventory.index import unique_keys
from . import examples


# Expected bitmap policy, caller fixture, raw vote, buffer size, native
# admission and combined match. The runner constructs its cases separately.
COVERAGE = {
    "empty suffix": ("fixed", "all 3", "all 3", 396, True, True),
    "preserved suffix": ("fixed", "all 3", "all 3", 402, True, True),
    "fixed bitmap": ("fixed", "all 3", "bitmap 011", 316, True, False),
    "submitted bitmap": ("submitted", "all 3", "bitmap 011", 316, True, True),
    "different order": ("fixed", "all 3", "all 3", 396, True, False),
    "different stake": ("fixed", "all 3", "all 3", 396, True, False),
    "exchanged signatures": ("fixed", "all 3", "signatures exchanged", 396, True, False),
    "other root": ("fixed", "wrong commitment", "wrong commitment", 396, True, False),
    "other vote": ("submitted", "wrong public vote", "all 3", 396, True, False),
    "missing hint byte": ("fixed", "all 3", "all 3", 395, False, False),
    "two thirds": ("submitted", "all 3", "bitmap 101", 316, False, False),
    "partial batch": ("fixed", "all 3", "layout partial count", 396, True, False),
    "signed fixture": ("fixed", "h10 full", "h10 full", 445680, True, True),
}
KEYS = ("mode", "pins", "vote", "size", "admitted", "matched")


def check(rows: list[dict], inputs: dict[tuple[str, str], list[str]], full: bool) -> list[dict]:
    expected = set(COVERAGE) if full else set(COVERAGE) - {"signed fixture"}
    if not isinstance(rows, list) or any(
            not isinstance(row, dict) or set(row) != {"name", "proof", "roster", *KEYS}
            or any(not isinstance(row[key], str) for key in ("mode", "name", "pins", "vote", "proof"))
            or not isinstance(row["roster"], (str, type(None))) for row in rows):
        raise ValueError("Malformed roster comparison")
    by_name = {row["name"]: row for row in rows}
    if len(rows) != len(expected) or by_name.keys() != expected:
        raise ValueError("Missing or repeated roster comparisons")
    for row in rows:
        label = row["name"]
        vote = inputs.get(("vote", row["vote"]))
        pins = inputs.get(("vote", row["pins"]))
        if (not vote or not pins
                or type(row["size"]) is not int or type(row["admitted"]) is not bool
                or type(row["matched"]) is not bool or tuple(row[k] for k in KEYS) != COVERAGE[label]
                or not re.fullmatch("[a-f0-9]{64}", row["proof"])
                or (row["admitted"] and not re.fullmatch("[a-f0-9]{64}", row["roster"] or ""))
                or (not row["admitted"] and row["roster"] is not None)):
            raise ValueError("Inconsistent roster record for " + label)
        if row["matched"] and (vote[6] != "accept" or (row["mode"] == "fixed" and vote[4] != pins[4])):
            raise ValueError("Matched roster contradicts its raw vote or caller pins")
    fixed, adaptive = by_name["fixed bitmap"], by_name["submitted bitmap"]
    if any(fixed[k] != adaptive[k] for k in ("proof", "roster")):
        raise ValueError("The bitmap comparison must vary only the caller policy")
    base = by_name["empty suffix"]
    if (base["roster"] != fixed["roster"] or base["roster"] != by_name["preserved suffix"]["roster"]
            or base["proof"] == by_name["preserved suffix"]["proof"]
            or fixed["proof"] != by_name["two thirds"]["proof"]):
        raise ValueError("Unexpected change to the shared member or hint bytes")
    if (inputs["vote", fixed["pins"]][4] == inputs["vote", fixed["vote"]][4]
            or inputs["vote", "wrong public vote"][4] == inputs["vote", "all 3"][4]):
        raise ValueError("The caller examples require a distinct submitted statement")
    for label in ("different order", "different stake"):
        if by_name[label]["roster"] == base["roster"] or by_name[label]["proof"] == base["proof"]:
            raise ValueError("The changed roster must have different bytes")
    for label in ("exchanged signatures", "other root", "other vote", "partial batch"):
        if by_name[label]["proof"] != base["proof"] or by_name[label]["roster"] != base["roster"]:
            raise ValueError("Expected the original three-member proof buffer")
    if full:
        sample = by_name["signed fixture"]
        actual = inputs["admission", "signed fixture"]
        if (inputs["vote", sample["vote"]][4] != actual[4] or sample["proof"] != actual[5]
                or sample["size"] != int(actual[3]) or actual[12:15] != ["53248", "81920", "310512"]
                or actual[6] != "135168"):
            raise ValueError("Expected the same 1,024-member statement and proof")
    return rows


def verify_fixture(record: dict, proof: bytes) -> None:
    """Confirm both the entire buffer and the indicated prefix on disk."""
    if (record["size"] != len(proof) or record["proof"] != hashlib.sha256(proof).hexdigest()
            or record["roster"] != hashlib.sha256(proof[:53248]).hexdigest()):
        raise ValueError("The recorded proof or member bytes differ from the archived fixture")


def read(work: Path, data: bytes, full: bool, fixture: Path) -> list[dict]:
    rows = json.loads((work / "rosters.json").read_text(), object_pairs_hook=unique_keys)
    inputs = {(row[0], row[1]): row for row in examples.parse(data)}
    check(rows, inputs, full)
    if full:
        sample = next(row for row in rows if row["name"] == "signed fixture")
        verify_fixture(sample, fixture.read_bytes())
    return rows
