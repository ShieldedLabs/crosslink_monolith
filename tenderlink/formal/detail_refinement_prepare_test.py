#!/usr/bin/env python3
"""Local fail-closed tests for the fixed-instance TLA elaboration only."""
from __future__ import annotations

import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile

FORMAL = Path(__file__).resolve().parent
PREPARE = FORMAL / "detail_refinement_prepare.py"
RAW = FORMAL / "results/detail-refinement-raw/detailRefinement.tla"
EXPECTED = "239a03883290f232e0b43e908fbd43dbc4dbfee442307ea4d83c70e19f645a97"


def run(path: Path, results: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, str(PREPARE), str(path),
        "--finite-header-rounds", "--results", str(results)],
        text=True, capture_output=True, check=False)


def main() -> None:
    source = RAW.read_text()
    # Fixtures and subprocess outputs stay inside this dedicated worktree.
    with tempfile.TemporaryDirectory(prefix="detail-refinement-test-", dir=FORMAL / "results") as tmp:
        root = Path(tmp)
        good = root / "good.tla"
        good.write_text(source)
        output = root / "good-output"
        for attempt in range(2):
            result = run(good, output)
            assert result.returncode == 0, result.stderr
            folded = output / "detail-refinement-folded-v2/detailRefinement.tla"
            assert hashlib.sha256(folded.read_bytes()).hexdigest() == EXPECTED
            assert (output / "detail-refinement-raw/detailRefinement.tla").read_text() == source
        print("PASS exact output digest, raw preservation, identical rerun")
        mutations = {
            "weight": source.replace("<<0, 3>>", "<<0, 4>>", 1),
            "site-count": source.replace("Cardinality((detailRefinement_d_members))", "4", 1),
            "fullStep": source.replace("step == capture /\\ detailRefinement_d_fullStep",
                "step == capture /\\ detailRefinement_d_stutter", 1),
            "interval": source.replace("(-1 .. detailRefinement_d_r_2465 - 1)", "(-1 .. 0)", 1),
            "unreviewed-extra-guard": source.replace(
                "step == capture /\\ detailRefinement_d_fullStep",
                "step == capture /\\ detailRefinement_d_fullStep /\\ TRUE", 1),
        }
        for name, mutated in mutations.items():
            assert mutated != source
            candidate = root / (name + ".tla")
            candidate.write_text(mutated)
            target = root / (name + "-output")
            result = run(candidate, target)
            assert result.returncode != 0, name
            assert not target.exists(), name
            print(f"PASS refused {name}: {result.stderr.strip()}")
        folded.write_text("do not overwrite this changed artifact\n")
        result = run(good, output)
        assert result.returncode != 0 and "refusing to overwrite" in result.stderr
        assert folded.read_text() == "do not overwrite this changed artifact\n"
        print("PASS changed artifact preserved and overwrite refused")
    print("All elaboration self-tests passed; temporary fixtures removed")


if __name__ == "__main__":
    main()
