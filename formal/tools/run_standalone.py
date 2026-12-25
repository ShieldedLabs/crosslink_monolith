"""Run explicitly selected standalone formal checks; never run the 43 registered suites.

Results stay in ignored formal/reports/ and logs in ignored target/. A successful
process exit alone is not a proof of the model's premises or Rust correspondence.
"""

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import plan_reruns
import verify


ROOT = verify.ROOT
REPORT = verify.REPORTS / "standalone.json"
LOGS = verify.ZEBRA / "target/formal-standalone-logs"


def step(name, directory, *arguments):
    return dict(name=name, cwd=directory, argv=["python3", "-B", *arguments])


# The P-108 group covers Python unit tests; Rust and replay checks run separately.
GROUPS = {
    "admission": [step("bounded admission and service", ".", "formal/consensus/admission/check.py", "--models-only"),
                  step("Rust service projection", ".", "formal/consensus/admission/selection_projection.py")],
    "rotation": [step("fixed-roster rotation", ".", "formal/consensus/rotation/check.py")],
    "recovery_progress": [step("fixed-target recovery", ".", "formal/consensus/recovery_progress/check.py")],
    "moving_target": [step("moving-target capacity", ".", "formal/consensus/moving_target/check_moving_target.py")],
    "recovery_safety": [step("recovery admission controls", ".", "formal/consensus/recovery_safety/check.py")],
    "wallet_views": [
        step("response coherence", ".", "formal/consensus/wallet_views/check.py"),
        step("readiness", ".", "formal/consensus/wallet_views/check_readiness.py"),
        step("proposed WL4 comparison", ".", "formal/consensus/wallet_views/check_proposed_wl4.py"),
        step("trace reader and public adapter tests", "formal/consensus/wallet_views",
             "-m", "unittest", "-v", "test_trace_check", "test_public_trace_adapter"),
        step("authored synthetic calls", "formal/consensus/wallet_views", "trace_check.py", "authored_calls.jsonl"),
    ],
    "performance": [step("measurement Python tests", "formal/consensus/performance",
                         "-m", "unittest", "discover", "-s", ".", "-p", "test_*.py", "-v")],
    "p108": [step("P-108 Python completeness tests", ".", "-m", "unittest", "discover",
                  "-s", "formal/consensus/p108_pilot", "-p", "test_*.py", "-v")],
}


def store(report, path=None):
    """Atomically replace an incomplete report after every step; never leave an old PASS."""
    path = REPORT if path is None else path
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=path.parent,
                                     prefix=".standalone-", delete=False) as tmp:
        tmp.write(json.dumps(report, indent=2) + "\n")
        tmp_path = Path(tmp.name)
    try:
        tmp_path.replace(path)
    finally:
        tmp_path.unlink(missing_ok=True)


def run_step(group, number, command, *, timeout=1200):
    """Keep both Python's temporary files and Java's Naturals.tla per-step."""
    LOGS.mkdir(parents=True, exist_ok=True)
    log = LOGS / f"{group}-{number:02}.log"
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="standalone-java-") as private_tmp:
        env = os.environ.copy()
        # Inherited JVM options must not override the per-check temporary directory.
        env.pop("_JAVA_OPTIONS", None)
        env.pop("JDK_JAVA_OPTIONS", None)
        env["JAVA_TOOL_OPTIONS"] = f"-Djava.io.tmpdir={private_tmp}"
        env["TMPDIR"] = private_tmp
        env["PYTHONUTF8"] = "1"
        with log.open("w", encoding="utf-8") as output:
            try:
                process = subprocess.run(command["argv"], cwd=ROOT / command["cwd"],
                                         env=env, stdin=subprocess.DEVNULL,
                                         stdout=output, stderr=subprocess.STDOUT,
                                         timeout=timeout, check=False)
                exit_code = process.returncode
            except subprocess.TimeoutExpired as error:
                output.write(f"\nTimed out after {timeout}s: {error}\n")
                exit_code = 124
            except OSError as error:
                output.write(f"\nCannot start subprocess: {error}\n")
                exit_code = 127
    ok = exit_code == 0
    argv = command["argv"]
    if ok and "-m" in argv and argv[argv.index("-m") + 1:][:1] == ["unittest"]:
        ok = verify.python_tests_passed(log.read_text(encoding="utf-8", errors="replace"))
        if not ok:
            with log.open("a", encoding="utf-8") as output:
                output.write("\nMissing successful unittest summary with an unskipped test.\n")
    return dict(group=group, name=command["name"], argv=command["argv"],
                cwd=command["cwd"], log=str(log.relative_to(ROOT)),
                exit_code=exit_code, ok=ok,
                seconds=round(time.monotonic() - started, 3))


def run(selected):
    head, digest = plan_reruns.source_identity()  # A report must name its exact clean input.
    if not selected or len(selected) != len(set(selected)) or set(selected) - GROUPS.keys():
        raise ValueError("select distinct known standalone groups")
    report = dict(kind="standalone", head=head, digest=digest, dirty=False,
                  started=datetime.now(timezone.utc).isoformat(timespec="seconds"),
                  groups=selected, checks=[], completed=False, stable=False, passed=False)
    store(report)
    first_failure = 0
    for group in selected:
        for number, command in enumerate(GROUPS[group], 1):
            print(f"{group}: {command['name']}", flush=True)
            row = run_step(group, number, command)
            report["checks"].append(row)
            code = row["exit_code"] if row["exit_code"] >= 0 else 128 - row["exit_code"]
            first_failure = first_failure or code or (0 if row["ok"] else 1)
            store(report)
            print(f"  {'PASS' if row['ok'] else 'FAIL'} ({row['exit_code']}) {row['log']}", flush=True)
    try:
        report["stable"] = plan_reruns.source_identity() == (head, digest)
    except (OSError, ValueError):
        report["stable"] = False
    report["completed"] = True
    report["passed"] = not first_failure and report["stable"]
    report["finished"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
    store(report)
    print(f"Standalone: {sum(row['ok'] for row in report['checks'])}/{len(report['checks'])} "
          f"checks, stable={report['stable']}, report={REPORT}", flush=True)
    return first_failure or (0 if report["stable"] else 1)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", action="append", choices=tuple(GROUPS),
                        help="select one group (repeat to select several, in order)")
    parser.add_argument("--all", action="store_true", help="explicitly select all eight standalone groups")
    args = parser.parse_args(argv)
    if args.all == bool(args.group):
        parser.error("select --all or one or more --group options")
    selected = list(GROUPS) if args.all else args.group
    try:
        return run(selected)
    except (OSError, ValueError) as error:
        parser.exit(2, f"Cannot run standalone checks: {error}\n")


if __name__ == "__main__":
    sys.exit(main())
