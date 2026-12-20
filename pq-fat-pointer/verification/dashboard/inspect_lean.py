"""Ask official Lean for the named statements and axioms of a review question."""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

from register.capture import FORMAL, KERNEL
from register.core import Index
from .render import snapshot


def commands(report: dict, index: Index, codes: list[str]) -> str:
    if not codes:
        raise ValueError("Select at least one question")
    lines = [
        "import Replay", "", "set_option pp.fullNames true",
        "set_option pp.funBinderTypes true", "set_option pp.deepTerms true",
        "set_option pp.maxSteps 100000", "set_option Aeneas.customDoElab false",
    ]
    # Select only public declarations recorded in the checked inventory.
    # Never evaluate text from the explanatory notes or the website.
    seen = set()
    for code in codes:
        if not re.fullmatch(r"[A-Z]+-[0-9]{2}", code) or code not in report["packets"]:
            raise ValueError("Unknown review question " + code)
        packet = report["packets"][code]
        lines.extend(["", f'run_cmd Lean.logInfo "Question {code}"'])
        for name in packet["roots"]:
            if (not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_']*(?:\.[A-Za-z_][A-Za-z0-9_']*)*", name)
                    or index[name]["private"]):
                raise ValueError("Expected a public Lean identifier")
            if name in seen:
                lines.append(f'run_cmd Lean.logInfo "Already displayed {name}"')
                continue
            seen.add(name)
            if index[name]["kind"] == "theorem":
                lines.append("#check @" + name)
            else:
                lines.append("#print " + name)
            lines.append("#print axioms " + name)
    return "\n".join(lines) + "\n"


def check_axioms(output: str, index: Index, names: set[str]) -> None:
    """Match Lean's own per-name report against the exported axiom sets."""
    rows = re.findall(r"^'(.+)' (?:depends on axioms: \[([^\]]*)\]|does not depend on any axioms)$",
                      output, re.M)
    if len(rows) != len(names) or {name for name, _ in rows} != names:
        raise ValueError("Incomplete or repeated axiom report from Lean")
    for name, axioms in rows:
        actual = set(axioms.split(", ")) if axioms else set()
        if actual != set(index[name]["axioms"]):
            raise ValueError("Unexpected axioms printed by Lean for " + name)


def official(report: dict) -> tuple[Path, str, dict[str, str]]:
    """Resolve the pinned compiler without inheriting a developer build path."""
    env = os.environ.copy()
    for key in ("LEAN_PATH", "LEAN_SRC_PATH", "LEAN_SYSROOT", "LEAN", "LEAP_HOME", "LEAN_CC", "LAKE"):
        env.pop(key, None)
    env["ELAN_TOOLCHAIN"] = (FORMAL / "lean-toolchain").read_text().strip()
    lean = subprocess.check_output(["elan", "which", "lean"], env=env, text=True).strip()
    version = subprocess.check_output([lean, "--version"], env=env, text=True).strip()
    parsed = KERNEL.fullmatch(version)
    if not parsed or list(parsed.groups()) != report["checked"]["kernel"]:
        raise ValueError("Lean does not match the official replay")
    env["LEAN_ABORT_ON_PANIC"] = "1"
    return Path(lean), version, env


def display(work: Path, report: dict, index: Index, codes: list[str]) -> None:
    source = commands(report, index, codes)
    lean, version, env = official(report)
    paths = [str(work / "joint")] + [(work / name / "lean.path").read_text().strip()
                                   for name in ("formal", "rust")]
    env["LEAN_PATH"] = os.pathsep.join(paths)
    print("Checked input revision", report["source"], flush=True)
    print(version, flush=True)
    result = subprocess.run([lean, "-t0", "--stdin"], input=source, text=True, stdout=subprocess.PIPE,
                            cwd=work / "joint", env=env)
    print(result.stdout, end="")
    result.check_returncode()
    names = {n for code in codes for n in report["packets"][code]["roots"]}
    check_axioms(result.stdout, index, names)
    print(f"Lean's axiom reports matched the register for {len(names)} named declarations.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="Directory of your completed official replay")
    parser.add_argument("questions", nargs="*", help="One or more question IDs such as APP-04")
    parser.add_argument("--all", action="store_true", help="Print each named declaration once")
    args = parser.parse_args()
    if bool(args.questions) == args.all:
        parser.error("Select question IDs or --all")
    work = args.build.resolve(strict=True)
    report, index, _, _ = snapshot(work)
    codes = sorted(report["packets"]) if args.all else args.questions
    display(work, report, index, codes)


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Unable to display the checked declarations. {exc}")
