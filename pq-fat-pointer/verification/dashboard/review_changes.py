"""Rehearse two changes to a named APP-03 theorem on temporary copies.

Only FlatStatement and its dependencies participate. Neither replacement
is the application's contract. A rehearsal never writes a register or a
review. It does not claim that downstream proofs survive a changed rule.
"""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from register.build import load_inventory
from register.capture import V
from register.core import Index, closure, evidence_fingerprint, semantic_fingerprint
from .inspect_lean import official
from .render import snapshot

ROOT = "FlatSpec.Admissible.signers_nonempty"
CONSTRUCTOR = "FlatSpec.Admissible.mk"
MODULES = ["FatPointer", "FlatRoster", "RosterSpec", "FlatStatement"]


def variants(text: str) -> dict[str, str]:
    # Keep the alternative proof identical in both temporary copies. The
    # explicit positivity of total stake works even at the inclusive boundary.
    old = "  have := h.quorum\n  omega\n"
    new = """  have ht : 0 < totalStake r :=
    Finset.sum_pos (fun i _ => h.positive i)
      ⟨⟨0, h.size.1⟩, Finset.mem_univ _⟩
  have := h.quorum
  omega
"""
    strict = "2 * totalStake r < 3 * signedStake r"
    inclusive = "2 * totalStake r ≤ 3 * signedStake r"
    if text.count(old) != 1 or text.count(strict) != 1 or new in text:
        raise ValueError("Review the example before editing FlatStatement")
    proof = text.replace(old, new)
    return {"proof": proof, "quorum": proof.replace(strict, inclusive)}


def compile_variant(work: Path, report: dict, text: str) -> Index:
    lean, _, env = official(report)
    project = work / "formal"
    with tempfile.TemporaryDirectory(prefix="blincs-review-") as directory:
        here = Path(directory)
        env["LEAN_PATH"] = str(here) + os.pathsep + (project / "lean.path").read_text().strip()
        (here / "FlatStatement.lean").write_text(text)
        subprocess.run([lean, "-t0", "-o", "FlatStatement.olean", "FlatStatement.lean"],
                       cwd=here, env=env, check=True)
        subprocess.run([lean.with_name("leanchecker"), "--fresh", "-v", "FlatStatement"],
                       cwd=here, env=env, check=True)
        rows = subprocess.check_output([lean, "-t0", "--run", project / "DeclarationExport.lean", *MODULES],
                                       cwd=here, env=env)
        output = here / "inventory.json"
        with output.open("xb") as stream:
            subprocess.run([sys.executable, "-B", V / "inventory/index.py", "--include-terms", "--modules",
                            *MODULES], input=rows, stdout=stream, cwd=here, env=env, check=True)
        return load_inventory(output)


def fingerprints(index: Index) -> tuple[str, str]:
    # Hold non-term inputs constant. These are single-theorem diagnostics,
    # distinct from the release fingerprints of all roots in APP-03.
    if CONSTRUCTOR not in closure(index, [ROOT]):
        raise ValueError("The selected claim no longer depends on the quorum constructor")
    return semantic_fingerprint(index, [ROOT], {}), evidence_fingerprint(index, [ROOT], {})


def compare(original: Index, edited: Index, *, proof_only: bool) -> tuple[str, str]:
    if any(original[ROOT][key] != edited[ROOT][key] for key in ("type", "sha256", "axioms")):
        raise ValueError("The immediate theorem type or its axioms changed")
    if proof_only and original[ROOT]["proofSha256"] == edited[ROOT]["proofSha256"]:
        raise ValueError("Expected a different proof term")
    if (original[CONSTRUCTOR]["sha256"] == edited[CONSTRUCTOR]["sha256"]) != proof_only:
        raise ValueError("Unexpected constructor change")
    before = fingerprints(original)
    after = fingerprints(edited)
    if (before[0] == after[0]) != proof_only or before[1] == after[1]:
        raise ValueError("The review did not distinguish the proof and the rule")
    return after


def run(work: Path) -> None:
    report, index, _, _ = snapshot(work)
    if ROOT not in report["packets"]["APP-03"]["roots"]:
        raise ValueError("This theorem is no longer named for review in APP-03")
    text = (work / "formal/FlatStatement.lean").read_text()
    print("Checked input revision", report["source"])
    affected = sorted(code for code, packet in report["packets"].items()
                      if CONSTRUCTOR in closure(index, packet["roots"]))
    print(f"{len(affected)} questions depend on the admission constructor for their meaning.")
    print(" ".join(affected))
    print("Single declaration", ROOT)
    print("Edit, meaning digest, evidence digest")
    print("Original", *fingerprints(index), flush=True)
    for name, source in variants(text).items():
        result = compare(index, compile_variant(work, report, source), proof_only=name == "proof")
        print(name, *result, flush=True)
    print("Only the quorum change affected meaning. Both edits changed proof evidence.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="Completed full replay for the current release")
    try:
        run(parser.parse_args().work.resolve())
    except (KeyError, OSError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Review comparison failed. {exc}")
