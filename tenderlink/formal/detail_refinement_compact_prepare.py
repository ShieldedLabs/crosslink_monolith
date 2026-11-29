#!/usr/bin/env python3
"""Re-encode only signed-history choice in the pinned didStep TLA instance.

Every invAt state has all faulty votes and at most one value for each correct
(signer, round, PV/PC) slot. This changes the generator, not invAt or fullStep.
See DETAIL_REFINEMENT.md for the inverse-construction completeness argument.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from detail_refinement_prepare import digest, write_new_or_identical

FORMAL = Path(__file__).resolve().parent
INPUT = FORMAL / "results/detail-refinement-optimized-folded/detail_refinement_optimized.tla"
EXPECTED = "c3c6369f06fcbeca8a8bcc8cf39595949a797d38a12da652085d3e20bcf8b8a3"
OLD = r"\E ss \in SUBSET voteUniverse:"
NEW = r"""\E __drEnter \in SUBSET (correct \X rounds):
                                          \E __drChoices \in [(correct \X rounds \X {1, 2}) -> rowValues]:
                                            LET (* @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int })); *)
                                            ss == detailRefinement_d_allFaultyVotes
                                              \union {detailRefinement_d_vote(e[1], e[2], 0, 0): e \in __drEnter}
                                              \union {detailRefinement_d_vote(t[1], t[2], t[3], __drChoices[t]):
                                                t \in {u \in (correct \X rounds \X {1, 2}): __drChoices[u] # -1}}
                                            IN"""


def transform(raw: bytes) -> bytes:
    if digest(raw) != EXPECTED:
        raise SystemExit("refusing unreviewed folded didStep module")
    text = raw.decode()
    if text.count(OLD) != 1 or "__drEnter" in text or "__drChoices" in text:
        raise SystemExit("expected exactly one unmodified signed-history choice")
    start = text.index("arbitraryInit ==")
    end = text.index("detailRefinement_d_receiveVotes(", start)
    if OLD not in text[start:end]:
        raise SystemExit("signed-history choice is not in the initializer")
    return text.replace(OLD, NEW).encode()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", nargs="?", type=Path, default=INPUT)
    parser.add_argument("--results", type=Path, default=FORMAL / "results")
    args = parser.parse_args()
    raw = args.input.read_bytes()
    compact = transform(raw)
    output = args.results / "detail-refinement-compact/detail_refinement_optimized.tla"
    # Validate existing artifacts before any writes.
    receipt_path = args.results / "detail-refinement-compact-elaboration.json"
    receipt = {
        "input_sha256": digest(raw),
        "output_sha256": digest(compact),
        "preparer_sha256": digest(Path(__file__).read_bytes()),
        "replacements": [{"from": OLD, "to": NEW, "count": 1, "input_line": 1531}],
        "unchanged": "every byte outside this one arbitraryInit binder; all invAt/fullStep/proof definitions",
        "domain": "fixed allFaultyVotes (28 records), arbitrary correct ENTER subset (4 cells), correct PV/PC map (8 slots, each -1/0/1/2)",
        "inverse": "extract correct ENTER pairs; each correct PV/PC slot is absent or its unique signed value by structuralAt signOnce; typedAt fixes the remaining faulty records and excludes all other records",
        "boundary": "generator equivalence is an explicit mathematical inverse argument, not a mechanically certified compiler transformation",
    }
    data = json.dumps(receipt, indent=2, sort_keys=True).encode() + b"\n"
    for path, expected in [(output, compact), (receipt_path, data)]:
        if path.exists() and path.read_bytes() != expected:
            raise SystemExit(f"refusing to overwrite changed artifact: {path}")
    write_new_or_identical(output, compact)
    write_new_or_identical(receipt_path, data)
    print(data.decode(), end="")


if __name__ == "__main__":
    main()
