#!/usr/bin/env python3
"""Append exact disjunction groups to amortize initializer checking.

Never replaces an action or changes a guard. Every branch is one of the 18
already inventoried wrappers. Default keeps original postcondition helpers;
--pointwise selects the explicitly equivalent finite-domain helper encoding.
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, digest, write_fresh, ACTIONS
from detail_refinement_constructive_prepare import prepare
from detail_refinement_pointwise_prepare import pointwise

GROUPS = {
    "Local": ["Publish", "TimeoutRound", "PinRow", "Decide", "Recover", "Validate", "ValidatePending", "Stutter"],
    "Voting": ["PVReady", "PVTimeout", "Polka", "NilPC"],
    "Delivery": ["Certificate", "Vote", "Row", "Header", "Decision", "Frame"],
}


def group(source: bytes) -> bytes:
    prefix, terminal, empty = source.decode().rsplit("\n", 2)
    if empty or set(terminal) != {"="} or len(terminal) < 4:
        raise ValueError("unexpected module terminator")
    branches = [a for actions in GROUPS.values() for a in actions]
    if set(branches) != set(ACTIONS) or len(branches) != len(ACTIONS):
        raise ValueError("groups must partition the 18 original alternatives")
    extra = "\n\\* Exact branch-disjunction groups, not added guards.\n"
    for name, actions in GROUPS.items():
        extra += "DR" + name + " == " + " \\/ ".join("DR" + a for a in actions) + "\n"
    return (prefix + "\n" + extra + terminal + "\n").encode()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--pointwise", action="store_true")
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    source = (pointwise if args.pointwise else prepare)(SOURCE.read_bytes())
    output = group(source)
    receipt = {"input_sha256": digest(source), "output_sha256": digest(output),
               "preparer_sha256": digest(Path(__file__).read_bytes()), "groups": GROUPS,
               "pointwise": args.pointwise, "change": "add exact branch disjunctions only"}
    write_fresh(args.out / "detail_refinement_optimized.tla", output)
    write_fresh(args.out / "receipt.json", (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode())
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
