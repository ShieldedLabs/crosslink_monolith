#!/usr/bin/env python3
"""Interleave child WHIR profiles on a pair of pre-signed small batches."""
import argparse
import csv
import pathlib
import re
import resource
import subprocess
import sys
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("first", help="path prefix for .batch and .public files")
parser.add_argument("second", help="path prefix for .batch and .public files")
parser.add_argument("--passes", type=int, default=7)
parser.add_argument("--reference", help="optional original engine executable")
parser.add_argument("--engine", default="target/release/crosslink-engine")
args = parser.parse_args()
limit = 8 * 1024**3
soft, hard = resource.getrlimit(resource.RLIMIT_AS)
if soft == resource.RLIM_INFINITY or soft > limit:
    resource.setrlimit(resource.RLIMIT_AS, (limit, hard))


def execute(command, *params):
    run = subprocess.run([*command, *params], stderr=subprocess.PIPE, text=True)
    if run.returncode:
        sys.exit(run.stderr)
    return dict(re.findall(r"(\w+)=([0-9.]+)", run.stderr))


def trial(directory, name, command, index):
    inputs = []
    statements = []
    children = []
    for slot, path in enumerate((args.first, args.second)):
        file = directory / f"{slot}.proof"
        public = path + ".public"
        batch = path + ".batch"
        summary = execute(command, "flat", "prove", batch, file)
        if int(summary["signatures"]) > 32:
            sys.exit("Use small fixtures for the rate sweep")
        if name in ("reference", "1"):
            original = directory / f"{slot}.original"
            if original.exists() and original.read_bytes() != file.read_bytes():
                sys.exit("default child proof bytes differ")
            original.write_bytes(file.read_bytes())
        children.append(summary)
        inputs.extend([public, file])
        statements.append(public)
    root = directory / "root"
    parent = execute(command, "merge", "prove", root, *inputs)
    verified = execute(command, "merge", "verify", root, *statements)
    if verified["bytes"] != parent["bytes"]:
        sys.exit("verification size mismatch")
    return [
        index, name,
        *[c["signatures"] for c in children],
        *[round(1000 * float(c["prove_s"]), 3) for c in children],
        *[c["links_s"] for c in children],
        parent["cycles"], parent["committed"], parent["prep_ms"],
        parent["prove_ms"], parent["merge_with_check_ms"],
        parent["cold_ms"], verified["bytes"], verified["verify_ms"],
    ]


commands = [(str(i), [args.engine, "--log-inv-rate", str(i)]) for i in range(1, 5)]
if args.reference:
    commands.insert(0, ("reference", [args.reference]))
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["pass", "log_inv_rate", "n1", "n2", "flat1_ms", "flat2_ms",
                 "links1_s", "links2_s", "cycles", "committed_words", "prep_ms",
                 "prove_ms", "checked_ms", "cold_ms", "bytes", "verify_ms"])
with tempfile.TemporaryDirectory() as tmp:
    for iteration in range(1, args.passes + 1):
        for label, cmd in commands:
            writer.writerow(trial(pathlib.Path(tmp), label, cmd, iteration))
            sys.stdout.flush()
        commands = commands[1:] + commands[:1]
