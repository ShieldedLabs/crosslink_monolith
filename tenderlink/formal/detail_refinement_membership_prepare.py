#!/usr/bin/env python3
"""Finite membership elaboration of proof helpers, never protocol action guards.

Starting from the additive decomposition, use fixed-roster membership sums for
cert, and factor independent ENTRY subsets. See the follow-up report for exact
domain equivalence and the remaining compiler/elaboration trust boundary.
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, digest, transform, write_fresh

OLD_CERT = """cert(ss_177, r_177, k_177, v_177) ==
  detailRefinement_d_quorum((detailRefinement_d_tupleSigners(ss_177, r_177, k_177,
  v_177)))"""
NEW_CERT = r"""cert(ss_177, r_177, k_177, v_177) ==
  3 * ((IF detailRefinement_d_vote(0, r_177, k_177, v_177) \in ss_177 THEN 3 ELSE 0)
     + (IF detailRefinement_d_vote(1, r_177, k_177, v_177) \in ss_177 THEN 3 ELSE 0)
     + (IF detailRefinement_d_vote(2, r_177, k_177, v_177) \in ss_177 THEN 1 ELSE 0)
     + (IF detailRefinement_d_vote(3, r_177, k_177, v_177) \in ss_177 THEN 1 ELSE 0)) > 16"""
OLD_ENTRY_CHOICE = r"""\E entries \in SUBSET (correct
                                        \X voteUniverse):"""
NEW_ENTRY_CHOICE = r"""\E __drEntry0 \in SUBSET voteUniverse:
                                      \E __drEntry1 \in SUBSET voteUniverse:"""
OLD_ENTRY_IMAGE = """entry |->
                                                      {
                                                        (x_1041[2]):
                                                          x_1041 \u005cin
                                                            {
                                                              x_1035 \u005cin entries:
                                                                x_1035[1]
                                                                  = p_1045
                                                            }
                                                      }"""
NEW_ENTRY_IMAGE = "entry |-> IF p_1045 = 0 THEN __drEntry0 ELSE __drEntry1"
REWRITES = [(OLD_CERT, NEW_CERT), (OLD_ENTRY_CHOICE, NEW_ENTRY_CHOICE), (OLD_ENTRY_IMAGE, NEW_ENTRY_IMAGE)]


def elaborate(raw: bytes) -> bytes:
    text = transform(raw).decode()
    for old, new in REWRITES:
        if text.count(old) != 1:
            raise ValueError("expected exactly one elaboration site: " + old[:60])
        text = text.replace(old, new)
    return text.encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=SOURCE.parents[1] / "followup-detail-membership")
    args = parser.parse_args()
    raw = SOURCE.read_bytes()
    out = elaborate(raw)
    receipt = {
        "input_sha256": digest(raw), "decomposed_sha256": digest(transform(raw)),
        "output_sha256": digest(out), "preparer_sha256": digest(Path(__file__).read_bytes()),
        "rewrites": [{"old": a, "new": b, "count": 1} for a, b in REWRITES],
        "unchanged": "all original operation guards, fullStep, kernelNext, project, postconditions; all other arbitraryInit choices/constraints",
        "entry_inverse": "entries = ({0} X entry0) union ({1} X entry1); recover each by its first component",
        "cert_domain": "ss subseteq voteUniverse; tupleSigners exactly {p in {0,1,2,3}: vote(p,r,k,v) in ss}; total 8, weights 3/3/1/1, strict 3*mass>16",
        "bounds": "unchanged: correct {0,1}, faulty {2,3}, rounds {0,1}, both nonnil values {1,2}",
    }
    write_fresh(args.out / "detail_refinement_optimized.tla", out)
    write_fresh(args.out / "receipt.json", (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode())
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
