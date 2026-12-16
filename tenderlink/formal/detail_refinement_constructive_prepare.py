#!/usr/bin/env python3
"""Discharge redundant typing/signOnce constraints by the complete generator.

The compact generator already constructs typed histories with signOnce. The
fixed ENTRY factorization constructs typed ENTRY sets. Keep ALL other structural
constraints, every original action, and the entire postcondition unchanged.
This is a semantics-equivalent initializer elaboration, not a reachability filter.
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, digest, write_fresh
from detail_refinement_membership_prepare import elaborate

OLD_INIT_CONSTRAINT = "invAt((ns), ss, hs)"
NEW_INIT_CONSTRAINT = "DRStructuralCore((ns), ss, hs)"
SIGNONCE_END = "    /\\ (\\A p_739 \\in correct:"


def prepare(raw: bytes) -> bytes:
    text = elaborate(raw).decode()
    start = text.index("structuralAt(ns_742, ss_742, hs_742) ==\n")
    end = text.index("\n(*", start)
    structural = text[start:end].rstrip()
    if structural.count(SIGNONCE_END) != 1:
        raise ValueError("unexpected structural conjunction boundary")
    core = "DRStructuralCore(ns_742, ss_742, hs_742) ==\n  " + structural.split(SIGNONCE_END, 1)[1]
    core = core.replace("==\n  ", "==\n  (\\A p_739 \\in correct:", 1)
    if text.count(OLD_INIT_CONSTRAINT) != 1:
        raise ValueError("unexpected initializer constraint site")
    # The core definition needs the same parameter type annotation as structuralAt.
    annotation_start = text.rfind("(*", 0, start)
    annotation = text[annotation_start:start]
    init_start = text.rfind("(*", 0, text.index("arbitraryInit =="))
    text = text[:init_start] + annotation + core + "\n\n" + text[init_start:]
    return text.replace(OLD_INIT_CONSTRAINT, NEW_INIT_CONSTRAINT).encode()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=SOURCE.parents[1] / "followup-detail-constructive")
    args = p.parse_args()
    raw = SOURCE.read_bytes()
    out = prepare(raw)
    receipt = {
        "input_sha256": digest(raw), "membership_sha256": digest(elaborate(raw)),
        "output_sha256": digest(out), "preparer_sha256": digest(Path(__file__).read_bytes()),
        "change": "Replace initializer invAt(ns,ss,hs) with its complete structural conjunct except signOnce; append exact remainder as DRStructuralCore",
        "typing_discharge": "All scalar/header/row/ENTRY choices have exactly typedAt domains. ss fixes all faulty records plus typed correct ENTER and correct PV/PC slot choices. hs ranges over headerUniverse; allFaultyHeaders is empty because leaders 0 and 1 are correct.",
        "signOnce_discharge": "Each correct (signer,round,PV/PC) slot has one independent -1/0/1/2 choice; -1 is omitted. Correct ENTER and faulty records are disjoint from these slots.",
        "inverse": "Same original candidate-state column extraction and compact signed-history inverse. No candidate-admissible state is lost or added.",
        "unchanged": "Original typedAt, structuralAt, invAt, inv, proof and all operation definitions/postconditions; every nonredundant initializer structural constraint",
        "boundary": "Construction-domain tautologies are justified mathematically and with finite factor tests, not a compiler-certified whole-state equivalence theorem.",
    }
    write_fresh(args.out / "detail_refinement_optimized.tla", out)
    write_fresh(args.out / "receipt.json", (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode())
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
