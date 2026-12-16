#!/usr/bin/env python3
"""Append action/conjunct obligations to the pinned compact detailed instance.

No original initializer, action, predicate, or byte before the module terminator
is changed. Selecting an action is proof decomposition, not a new fullStep.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

FORMAL = Path(__file__).resolve().parent
SOURCE = FORMAL / "results/detail-refinement-compact/detail_refinement_optimized.tla"
EXPECTED = "e941c7f139ca454160fadc10715750d5d9ef1f46e888d24be6d4d2d7c75e14c7"
# All unused outer choices in d::step range over nonempty fixed domains.
# Existential distribution over disjunction therefore gives these same branches.
ACTIONS = {
    "Publish": r"\E p \in correct: \E v \in values: detailRefinement_d_publish(p, v)",
    "PVReady": r"\E p \in correct: detailRefinement_d_castPV(p, FALSE)",
    "PVTimeout": r"\E p \in correct: detailRefinement_d_castPV(p, TRUE)",
    "Polka": r"\E p \in correct: detailRefinement_d_polka(p)",
    "NilPC": r"\E p \in correct: detailRefinement_d_nilPC(p)",
    "TimeoutRound": r"\E p \in correct: detailRefinement_d_timeoutRound(p)",
    "PinRow": r"\E p \in correct: detailRefinement_d_pinRow(p)",
    "Decide": r"\E p \in correct: detailRefinement_d_decide(p)",
    "Recover": r"\E p \in correct: detailRefinement_d_recover(p)",
    "Validate": r"\E p \in correct: \E s \in {0, 1, 2}: detailRefinement_d_validate(p, s)",
    "ValidatePending": r"\E p \in correct: \E s \in {0, 1, 2}: detailRefinement_d_validatePending(p, s)",
    "Certificate": r"\E p \in correct: \E r \in rounds: \E k \in {1, 2}: \E v \in values: detailRefinement_d_deliverCertificate(p, r, k, v)",
    "Vote": r"\E p \in correct: \E x \in detailRefinement_d_signed: detailRefinement_d_receiveVotes(p, <<x>>)",
    "Row": r"\E p \in correct: \E q \in correct: \E k \in {1, 2}: detailRefinement_d_receiveVotes(p, detailRefinement_d_toList(detailRefinement_d_rowVotes(detailRefinement_d_nodes[q], k)))",
    "Header": r"\E p \in correct: \E h \in detailRefinement_d_headers: \E a \in {FALSE, TRUE}: \E s \in {0, 1, 2}: detailRefinement_d_deliverHeader(p, h, a, s)",
    "Decision": r"\E p \in correct: \E h \in detailRefinement_d_headers: \E s \in {0, 1, 2}: detailRefinement_d_receiveDecision(p, h, s)",
    "Stutter": "detailRefinement_d_stutter",
    "Frame": "detailRefinement_d_arbitraryFrame",
}
POSTS = {
    "Projection": "projection",
    "Decisions": "decisions",
    "Typing": "typedAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)",
    "Structure": "structuralAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)",
    "Full": "proof",
}


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def transform(raw: bytes) -> bytes:
    if digest(raw) != EXPECTED:
        raise ValueError("unreviewed compact input")
    text = raw.decode()
    prefix, terminator, empty = text.rsplit("\n", 2)
    if empty or len(terminator) < 4 or set(terminator) != {"="}:
        raise ValueError("unexpected module terminator")
    extra = "\n\\* Additive action/conjunct decomposition; original definitions unchanged.\n"
    for name, body in ACTIONS.items():
        extra += f"\nDR{name} ==\n  /\\ capture\n  /\\ didStep' := TRUE\n  /\\ ({body})\n"
    for name, body in POSTS.items():
        extra += f"\nDR{name}Post == (IF didStep THEN ({body}) ELSE TRUE) = TRUE\n"
    # Expected-failure control: a depth-one trace must exist to refute this.
    extra += "\nDRNeverStep == didStep = FALSE\n"
    extra += "\nDRAll == " + " \\/ ".join("DR" + n for n in ACTIONS) + "\n"
    return (prefix + "\n" + extra + terminator + "\n").encode()


def write_fresh(path: Path, data: bytes) -> None:
    if path.exists() and path.read_bytes() != data:
        raise ValueError(f"refusing changed output: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=FORMAL / "results/followup-detail-decomposed")
    args = p.parse_args()
    raw = SOURCE.read_bytes()
    out = transform(raw)
    path = args.out / "detail_refinement_optimized.tla"
    receipt = {
        "source": str(SOURCE.relative_to(FORMAL)), "input_sha256": digest(raw),
        "output_sha256": digest(out), "preparer_sha256": digest(Path(__file__).read_bytes()),
        "actions": ACTIONS, "postconditions": POSTS,
        "unchanged": "Every input byte except final module terminator; additions only",
        "scope": "4 members, weights [3,3,1,1], faulty {2,3}, correct {0,1}, rounds {0,1}, nonnil values {1,2}; original arbitrary invariant initializer",
        "boundary": "Action distribution and generated-TLA compiler/elaboration correctness are explicit trust boundaries; individual passes do not imply unchecked actions/conjuncts",
    }
    write_fresh(path, out)
    write_fresh(args.out / "receipt.json", (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode())
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
