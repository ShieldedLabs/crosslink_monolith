#!/usr/bin/env python3
"""Audited fixed-instance elaboration of Quint's generated TLA, not model edits.

Replace fixed member cardinality with 4. With --finite-header-rounds also
elaborate the header-validRound interval over its audited two-round callers.
Exact source, definitions, occurrence counts, and delimiters are checked.
The generated raw TLA and the transformed TLA are both retained byte-for-byte.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def write_new_or_identical(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        if path.read_bytes() != data:
            raise SystemExit(f"refusing to overwrite changed artifact: {path}")
    else:
        path.write_bytes(data)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="exact Quint compile stdout (TLA only)")
    parser.add_argument("--results", type=Path, default=Path(__file__).parent / "results")
    parser.add_argument("--finite-header-rounds", action="store_true")
    args = parser.parse_args()
    raw = args.input.read_bytes()
    text = raw.decode("utf-8")
    start = "--------------------------- MODULE detailRefinement ---------------------------\n"
    end = "================================================================================\n"
    if not text.startswith(start) or not text.endswith(end):
        raise SystemExit("unexpected generated-module delimiters; do not strip unknown output")
    prerequisites = [
        "detailRefinement_d_WEIGHTS ==\n  SetAsFun({ <<0, 3>>, <<1, 3>>, <<2, 1>>, <<3, 1>> })",
        "detailRefinement_d_members == DOMAIN detailRefinement_d_WEIGHTS",
        "detailRefinement_d_fullStep ==\n  detailRefinement_d_step \\/ detailRefinement_d_arbitraryFrame",
        "step == capture /\\ detailRefinement_d_fullStep",
    ]
    for expected in prerequisites:
        if text.count(expected) != 1:
            raise SystemExit(f"expected exactly one frozen definition: {expected!r}")
    old = "Cardinality((detailRefinement_d_members))"
    if text.count(old) != 6:
        raise SystemExit(f"expected six cardinality sites, found {text.count(old)}")
    lines = [i for i, line in enumerate(text.splitlines(), 1) if old in line]
    transformed = text.replace(old, "4")
    replacements = [{"from": old, "to": "4", "count": 6, "raw_lines": lines}]
    suffix = ""
    if args.finite_header_rounds:
        # This hash pins both complete caller bodies: headerUniverse folds over
        # rounds={0,1}; allFaultyHeaders folds over a subset of d_rounds=0..1.
        expected_raw = "60e918a38b271be504d1ea44456af710a7aa4a5655bcdca762d62879d62fe654"
        if digest(raw) != expected_raw:
            raise SystemExit("finite-header-round audit requires the exact reviewed raw module")
        interval = "(-1 .. detailRefinement_d_r_2465 - 1)"
        bounded = "{ __detail_vr \\in { -1, 0 }: __detail_vr < detailRefinement_d_r_2465 }"
        if transformed.count(interval) != 1 or text.count("detailRefinement_d_byzantineHeaders(") != 3:
            raise SystemExit("expected one interval and exactly two audited caller sites")
        transformed = transformed.replace(interval, bounded)
        replacements.append({"from": interval, "to": bounded, "count": 1, "raw_lines": [270],
            "premise": "both callers pass r in {0,1}; [-1,r-1] = {vr in {-1,0}: vr<r}"})
        suffix = "-v2"
    folded = transformed.encode("utf-8")
    raw_path = args.results / "detail-refinement-raw" / "detailRefinement.tla"
    folded_path = args.results / ("detail-refinement-folded" + suffix) / "detailRefinement.tla"
    write_new_or_identical(raw_path, raw)
    write_new_or_identical(folded_path, folded)
    formal = Path(__file__).parent
    pins = {str(p.relative_to(formal)): digest(p.read_bytes()) for p in [
        formal / "engine.qnt", formal / "kernel.qnt", formal / "correspondence.qnt",
        formal / "detail_refinement.qnt", Path(__file__),
    ]}
    receipt = {
        "transformation": "fixed-instance finite-domain elaboration only",
        "premise": "DOMAIN [0|->3,1|->3,2|->1,3|->1] = {0,1,2,3}",
        "replacements": replacements,
        "raw_sha256": digest(raw), "folded_sha256": digest(folded),
        "source_sha256": pins,
        "boundary": "TLA translation and these mathematical identities are trusted, not a checked compiler-correctness theorem",
    }
    report = json.dumps(receipt, indent=2, sort_keys=True).encode() + b"\n"
    write_new_or_identical(args.results / ("detail-refinement-elaboration" + suffix + ".json"), report)
    print(report.decode(), end="")
    print(f"RAW {raw_path}\nFOLDED {folded_path}")


if __name__ == "__main__":
    main()
