#!/usr/bin/env python3
"""Pinned elaboration of the proof-only didStep wrapper's generated TLA."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from detail_refinement_prepare import digest, write_new_or_identical


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--results", type=Path, default=Path(__file__).parent / "results")
    args = parser.parse_args()
    raw = args.input.read_bytes()
    expected = "8f8d8fc3e36c73e75be8cab4482b0261c6477f983236ef83b5356865a089a1a2"
    if digest(raw) != expected:
        raise SystemExit("refusing unreviewed raw didStep module")
    text = raw.decode()
    prerequisites = [
        "detailRefinement_d_WEIGHTS ==\n  SetAsFun({ <<0, 3>>, <<1, 3>>, <<2, 1>>, <<3, 1>> })",
        "detailRefinement_d_members == DOMAIN detailRefinement_d_WEIGHTS",
        "optimizedInit == arbitraryInit /\\ didStep = FALSE",
        "optimizedStep == step /\\ didStep' := TRUE",
        "optimizedProof == (IF didStep THEN proof ELSE TRUE) = TRUE",
        "step == capture /\\ detailRefinement_d_fullStep",
        "detailRefinement_d_fullStep ==\n  detailRefinement_d_step \\/ detailRefinement_d_arbitraryFrame",
    ]
    for definition in prerequisites:
        if text.count(definition) != 1:
            raise SystemExit(f"missing/duplicate audited definition: {definition}")
    cardinality = "Cardinality((detailRefinement_d_members))"
    interval = "(-1 .. detailRefinement_d_r_2488 - 1)"
    bounded = "{ __detail_vr \\in { -1, 0 }: __detail_vr < detailRefinement_d_r_2488 }"
    if text.count(cardinality) != 4 or text.count(interval) != 1:
        raise SystemExit("expected four cardinalities and one header interval")
    if text.count("detailRefinement_d_byzantineHeaders(") != 3:
        raise SystemExit("expected helper definition plus exactly two audited callers")
    folded = text.replace(cardinality, "4").replace(interval, bounded).encode()
    write_new_or_identical(args.results / "detail-refinement-optimized-raw/detail_refinement_optimized.tla", raw)
    write_new_or_identical(args.results / "detail-refinement-optimized-folded/detail_refinement_optimized.tla", folded)
    formal = Path(__file__).parent
    receipt = {
        "raw_sha256": digest(raw), "folded_sha256": digest(folded),
        "source_sha256": {name: digest((formal / name).read_bytes()) for name in [
            "engine.qnt", "kernel.qnt", "correspondence.qnt", "detail_refinement.qnt",
            "detail_refinement_optimized.qnt", "detail_refinement_prepare.py", Path(__file__).name]},
        "replacements": [
            {"from": cardinality, "to": "4", "count": 4, "raw_lines": [417, 1471, 1636, 1642]},
            {"from": interval, "to": bounded, "count": 1, "raw_lines": [393]}],
        "premises": ["four fixed distinct member keys", "both header helper callers pass only r in {0,1}"],
        "monitor": "init sets didStep=false; EVERY original fullStep sets didStep=true; postcondition is then EXACTLY proof",
        "boundary": "fixed-instance TLA translation/elaboration and relational kernel transcription remain explicit trust boundaries",
    }
    data = json.dumps(receipt, indent=2, sort_keys=True).encode() + b"\n"
    write_new_or_identical(args.results / "detail-refinement-optimized-elaboration.json", data)
    print(data.decode(), end="")


if __name__ == "__main__":
    main()
