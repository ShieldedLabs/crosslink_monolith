"""Rebuild the flat M2 review release from its trusted Git checkout.

The public site is never used as an input. This command always generates
both full signed examples and replays all the proofs with stock Lean.
It cannot authenticate a checkout, a reviewer or a security assumption.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

from register import anchors
from register.capture import REGISTER, REVISION, V, sha
from . import checksums, inspect_lean, offline, render, worksheets


def parse_record(text: str) -> dict:
    """One small, machine-readable record in the human release report."""
    records = re.findall(r"^```toml\n(.*?)^```$", text, re.MULTILINE | re.DOTALL)
    if len(records) != 1:
        raise ValueError("Expected one release record in RESULTS.md")
    record = tomllib.loads(records[0])
    hashes = {"register", "examples", "inventory", "offline", "checksums"}
    revisions = {"source", "review"}
    if record.keys() != hashes | revisions:
        raise ValueError("Unexpected or missing release fields")
    for key, value in record.items():
        pattern = REVISION if key in revisions else re.compile("[0-9a-f]{64}")
        if not isinstance(value, str) or not pattern.fullmatch(value):
            raise ValueError("Invalid release value for " + key)
    return record


def confirm_sources(record: dict, report: dict, revision: str, register: str) -> None:
    if not revision or revision != record["review"]:
        raise ValueError("Review material differs from the release")
    checked = report["checked"]
    for key, value in {"source": report["source"], "register": register,
                       "examples": checked["examplesDigest"], "inventory": checked["inventory"]}.items():
        if record[key] != value:
            raise ValueError("Release differs from committed " + key)


def preflight(record: dict) -> None:
    revision = worksheets.review_pin()
    if revision != record["review"]:
        raise ValueError("Use a clean checkout of the reviewed revision and its release report")
    report, digest = anchors.release(revision)
    confirm_sources(record, report, revision, digest)
    if sha(REGISTER / "register.json") != digest:
        raise ValueError("The local register differs from its committed copy")


def verify_files(out: Path, record: dict) -> None:
    checksums.verify(out, record["checksums"])
    for key, path in {"register": out / "register.json", "examples": out / "examples.tsv",
                      "offline": offline.path(out, record["review"])}.items():
        if sha(path) != record[key]:
            raise ValueError("Release differs from generated " + key)


def reproduce(work: Path, expected: str | None) -> None:
    for name in ("LEAN_PATH", "LEAN_SRC_PATH", "LEAN_SYSROOT", "LEAN", "LEAN_CC", "LAKE", "LEAP_HOME"):
        os.environ.pop(name, None)
    record = parse_record((V / "RESULTS.md").read_text())
    if expected is not None and expected != record["checksums"]:
        raise ValueError("Supplied release digest differs from RESULTS.md")
    preflight(record)
    work.mkdir(parents=True, exist_ok=False)
    replay, out = work / "replay", work / "verification"
    print("Rebuilding flat review", record["review"], "in", work, flush=True)
    subprocess.run([sys.executable, "-B", "-m", "unittest", "dashboard.test_render"], cwd=V, check=True)
    subprocess.run([V / "check.sh", "--full", "--work-dir", replay], cwd=V, check=True)
    report, index, _, _ = render.snapshot(replay)
    print("Inspecting all named declarations with the official compiler.", flush=True)
    with (work / "declarations.txt").open("x") as log, contextlib.redirect_stdout(log):
        inspect_lean.display(replay, report, index, sorted(report["packets"]))
    print("Building and checking the register, manual and offline worksheets.", flush=True)
    render.build(replay, out)
    verify_files(out, record)
    preflight(record)
    result = {"matched": record, "questions": len(report["packets"]),
              "declarations": len(index), "recursion": "excluded"}
    (work / "matched.json").write_text(json.dumps(result, sort_keys=True, indent=2) + "\n")
    print("Reproduced the complete flat review release.", record["checksums"])
    print("This check records no human decision and establishes no compact proof security claim.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="A new directory for the replay and public files")
    parser.add_argument("--expect", help="Independently trusted SHA-256 of checksums.txt")
    args = parser.parse_args()
    if args.expect is not None and not re.fullmatch("[0-9a-f]{64}", args.expect):
        parser.error("--expect requires a 64-digit lowercase SHA-256 digest")
    reproduce(args.work.resolve(), args.expect)


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Release reproduction failed. {exc}")
