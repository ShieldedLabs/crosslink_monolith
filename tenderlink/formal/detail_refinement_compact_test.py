#!/usr/bin/env python3
"""Local inverse-encoding and fail-closed tests; not a fullStep proof."""
from __future__ import annotations

import itertools
from pathlib import Path
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from detail_refinement_compact_prepare import EXPECTED, FORMAL, INPUT, NEW, OLD, transform
from detail_refinement_prepare import digest

OUTPUT_SHA = "e941c7f139ca454160fadc10715750d5d9ef1f46e888d24be6d4d2d7c75e14c7"
SLOTS = tuple(itertools.product(range(2), range(2), (1, 2)))
ENTERS = tuple(itertools.product(range(2), range(2)))
FAULTY = frozenset((p, r, k, v) for p in (2, 3) for r in range(2)
    for k, v in [(0, 0)] + list(itertools.product((1, 2), range(3))))
UNIVERSE = frozenset((p, r, k, v) for p in range(4) for r in range(2)
    for k, v in [(0, 0)] + list(itertools.product((1, 2), range(3))))


def encode(entries, choices):
    return FAULTY | frozenset((p, r, 0, 0) for p, r in entries) | frozenset(
        (*slot, v) for slot, v in zip(SLOTS, choices) if v != -1)


def decode(signed):
    assert signed <= UNIVERSE and FAULTY <= signed
    entries = frozenset((p, r) for p, r, k, v in signed if p < 2 and k == 0)
    choices = []
    for p, r, k in SLOTS:
        vs = [v for q, s, kind, v in signed if (q, s, kind) == (p, r, k)]
        assert len(vs) <= 1
        choices.append(vs[0] if vs else -1)
    return entries, tuple(choices)


def run(path, results):
    return subprocess.run([sys.executable, str(FORMAL / "detail_refinement_compact_prepare.py"),
        str(path), "--results", str(results)], text=True, capture_output=True, check=False)


def main():
    raw = INPUT.read_bytes()
    assert digest(raw) == EXPECTED
    compact = transform(raw)
    assert digest(compact) == OUTPUT_SHA
    assert (FORMAL / "results/detail-refinement-compact/detail_refinement_optimized.tla").read_bytes() == compact
    assert compact.decode().replace(NEW, OLD) == raw.decode()
    print("PASS pinned output and exact inverse text replacement; every other byte unchanged")
    assert len(UNIVERSE) == 56 and len(FAULTY) == 28 and len(SLOTS) == 8 and len(ENTERS) == 4
    # Exhaust every 8-slot choice; ENTER fields factor independently and have a
    # different kind, so enumerate all 16 ENTER subsets separately, not a sample.
    for choices in itertools.product((-1, 0, 1, 2), repeat=8):
        signed = encode(frozenset(), choices)
        assert decode(signed) == (frozenset(), choices)
    for mask in range(16):
        entries = frozenset(e for i, e in enumerate(ENTERS) if mask & (1 << i))
        choices = (2, 1, 0, -1, -1, 0, 1, 2)
        signed = encode(entries, choices)
        assert decode(signed) == (entries, choices)
        assert encode(*decode(signed)) == signed
    print("PASS all 65536 independent PV/PC maps and all 16 independent ENTER subsets round-trip")
    # The excluded cases violate existing typedAt/signOnce, not a new premise.
    invalid = [FAULTY - {next(iter(FAULTY))}, FAULTY | {(0, 0, 1, 1), (0, 0, 1, 2)},
        FAULTY | {(0, 0, 0, 1)}, FAULTY | {(0, 2, 1, 1)}]
    for signed in invalid:
        try:
            decode(signed)
        except AssertionError:
            continue
        raise AssertionError("accepted an out-of-domain/signOnce history")
    print("PASS missing faulty vote, equivocation, nonnil ENTER, and out-of-round rejection")
    with tempfile.TemporaryDirectory(prefix="detail-refinement-compact-test-", dir=FORMAL / "results") as tmp:
        root = Path(tmp)
        good = root / "good.tla"
        good.write_bytes(raw)
        output = root / "good-output"
        for attempt in range(2):
            result = run(good, output)
            assert result.returncode == 0, result.stderr
            assert good.read_bytes() == raw
            assert (output / "detail-refinement-compact/detail_refinement_optimized.tla").read_bytes() == compact
        print("PASS exact output, raw preservation, idempotent rerun")
        for name, mutated in {
            "weight": raw.replace(b"<<0, 3>>", b"<<0, 4>>", 1),
            "generator": raw.replace(OLD.encode(), b"\\E ss \\in { { } }:", 1),
            "fullStep": raw.replace(b"step == capture /\\ detailRefinement_d_fullStep",
                b"step == capture /\\ detailRefinement_d_stutter", 1),
            "proof": raw.replace(b"proof == (inv /\\ projection) /\\ decisions", b"proof == TRUE", 1),
        }.items():
            assert mutated != raw
            candidate = root / (name + ".tla")
            candidate.write_bytes(mutated)
            target = root / (name + "-output")
            result = run(candidate, target)
            assert result.returncode != 0 and not target.exists(), result.stderr
            print(f"PASS refused changed {name}")
        folded = output / "detail-refinement-compact/detail_refinement_optimized.tla"
        folded.write_text("preserve changed output\n")
        result = run(good, output)
        assert result.returncode != 0 and folded.read_text() == "preserve changed output\n"
        print("PASS changed output overwrite refused")
    print("All compact-generator tests passed; isolated fixtures removed")


if __name__ == "__main__":
    main()
