#!/usr/bin/env python3
"""Pointwise, finite-domain forms of proof signOnce and history projection.

Used with the complete constructive initializer and the WHOLE original proof.
Protocol operations/guards and kernelNext are not changed. The original forms
are retained as DRReferenceStructure/DRReferenceProject for differential checks.
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, digest, write_fresh
from detail_refinement_constructive_prepare import prepare, SIGNONCE_END


def pointwise(raw: bytes) -> bytes:
    text = prepare(raw).decode()
    start = text.index("structuralAt(ns_742, ss_742, hs_742) ==\n")
    end = text.index("\n(*", start)
    old = text[start:end].rstrip()
    annotation = text[text.rfind("(*", 0, start):start]
    rest = old.split(SIGNONCE_END, 1)[1]
    first = r"""structuralAt(ns_742, ss_742, hs_742) ==
  (\A p \in correct: \A r \in rounds: \A k \in {1, 2}:
    \A v \in values: \A w \in values:
      (detailRefinement_d_vote(p, r, k, v) \in ss_742 /\
       detailRefinement_d_vote(p, r, k, w) \in ss_742) => v = w)
    /\ (\A p_739 \in correct:"""
    new = first + rest
    assert text.count(old) == 1
    text = text.replace(old, new)
    pstart = text.index("project(ns_1196, ss_1196) ==\n")
    pend = text.index("\n(*", pstart)
    pold = text[pstart:pend].rstrip()
    pannotation = text[text.rfind("(*", 0, pstart):pstart]
    suffix = pold[pold.index("    round |->"): ]
    pnew = r"""project(ns_1196, ss_1196) ==
    [pv |-> {t \in (members \X rounds \X values):
                detailRefinement_d_vote(t[1], t[2], 1, t[3]) \in ss_1196},
      pc |-> {t \in (members \X rounds \X values):
                detailRefinement_d_vote(t[1], t[2], 2, t[3]) \in ss_1196},
""" + suffix
    text = text.replace(pold, pnew)
    # Keep reference definitions at the same position to avoid forward references.
    text = text.replace(pnew, pnew + "\n\n" + pannotation + pold.replace("project(", "DRReferenceProject(", 1))
    text = text.replace(new, new + "\n\n" + annotation + old.replace("structuralAt(", "DRReferenceStructure(", 1))
    return text.encode()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=SOURCE.parents[1] / "followup-detail-pointwise")
    args = p.parse_args()
    raw = SOURCE.read_bytes()
    output = pointwise(raw)
    receipt = {
        "input_sha256": digest(raw), "constructive_sha256": digest(prepare(raw)),
        "output_sha256": digest(output), "preparer_sha256": digest(Path(__file__).read_bytes()),
        "signOnce_equivalence": "On typed histories, every correct PV/PC record value is in {0,1,2}; image cardinality <=1 iff every two present values agree.",
        "project_equivalence": "On histories subseteq voteUniverse, filter/map by kind equals fixed member X round X value tuples whose exact record is present; record fields uniquely identify votes.",
        "whole_proof_boundary": "Used only with the entire inv AND projection AND decisions postcondition: if post typing is false both full proofs fail; otherwise rewritten helpers are equal. Prestate generator still has the same candidate-admissible domain.",
        "unchanged": "Every original protocol operation and guard, kernelNext, every structural conjunct after signOnce, node maps in project, initializer non-tautological constraints",
        "bounds": "Four members, correct0/1, faulty2/3, weights3/3/1/1, rounds0/1, nonnil1/2, nil0, absent-1; no further reduction",
    }
    write_fresh(args.out / "detail_refinement_optimized.tla", output)
    write_fresh(args.out / "receipt.json", (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode())
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
