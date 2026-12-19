#!/usr/bin/env python3
"""Alternate two builds on identical child proofs and compare every certificate."""

import argparse
import csv
from hashlib import sha256
from pathlib import Path
import re
import resource
import statistics
import subprocess
import sys
import tempfile
import time


def execute(command):
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode:
        sys.exit(result.stderr or result.stdout or f"Failed to run {command}")
    return dict(re.findall(r"(\w+)=([0-9.]+)", result.stderr))


def compare(args):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    builds = [("reference", args.reference), ("current", args.engine)]
    times = {name: [] for name, _ in builds}
    fields = ["children", "mu", "cycles", "committed", "setup_ms", "prep_ms", "vm_ms",
              "prove_ms", "merge_with_check_ms", "cold_ms", "bytes"]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["pass", "engine", "log_inv_rate", *fields, "verify_ms",
                     "process_us", "peak_kib", "minor_faults"])
    expected = None
    with tempfile.TemporaryDirectory() as root:
        cert = Path(root) / "parent"
        usage = Path(root) / "usage"
        for i in range(args.passes):
            for name, exe in builds:
                command = [exe, "--log-inv-rate", str(args.log_inv_rate), "merge"]
                start = time.perf_counter_ns()
                result = execute(["time", "-f", "%M %R", "-o", usage, *command,
                                  "prove", cert, *args.inputs])
                elapsed = (time.perf_counter_ns() - start) // 1000
                data = cert.read_bytes()
                if expected is None:
                    expected = data
                if data != expected or len(data) != int(result["bytes"]):
                    sys.exit(f"Certificate mismatch on pass {i + 1} ({name})")
                verified = execute([*command, "verify", cert, *args.inputs[::2]])
                if verified["bytes"] != result["bytes"]:
                    sys.exit("Wrong certificate size in independent verification")
                peak, faults = map(int, usage.read_text().split())
                writer.writerow([i + 1, name, args.log_inv_rate, *(result[k] for k in fields),
                                 verified["verify_ms"], elapsed, peak, faults])
                sys.stdout.flush()
                times[name].append(float(result["prove_ms"]))
                cert.unlink()
            builds.reverse()
    a, b = times["reference"], times["current"]
    wins = sum(y < x for x, y in zip(a, b))
    print(f"Median prove_ms {statistics.median(a):.3f} -> {statistics.median(b):.3f}, "
          f"faster on {wins}/{args.passes} pairs, sha256={sha256(expected).hexdigest()}",
          file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, help="original engine executable")
    parser.add_argument("--engine", default="target/release/crosslink-engine")
    parser.add_argument("--log-inv-rate", type=int, default=1, choices=range(1, 5))
    parser.add_argument("--passes", type=int, default=32)
    parser.add_argument("inputs", nargs="+", help="alternating PUBLIC PROOF pairs")
    args = parser.parse_args()
    if args.passes < 1:
        parser.error("--passes must be positive")
    if len(args.inputs) % 2 or not 4 <= len(args.inputs) <= 16:
        parser.error("supply two to eight PUBLIC PROOF pairs")
    compare(args)
