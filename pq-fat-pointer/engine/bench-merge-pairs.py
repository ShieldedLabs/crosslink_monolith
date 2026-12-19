#!/usr/bin/env python3
"""Compare two builds or fresh and resident merges. Verify every parent separately."""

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
    return result.stderr


def metrics(text):
    return dict(re.findall(r"(\w+)=([0-9.]+)", text))


def trial(command, root, jobs):
    certs = [root / f"parent-{i}" for i in range(len(jobs))]
    usage = root / "usage"
    if len(jobs) == 1:
        args = ["prove", certs[0], *jobs[0]]
    else:
        args = ["prove-many", str(len(jobs[0]) // 2)]
        for cert, inputs in zip(certs, jobs):
            args.extend([cert, *inputs])
    start = time.perf_counter_ns()
    log = execute(["time", "-f", "%M %R", "-o", usage, *command, *args])
    elapsed = (time.perf_counter_ns() - start) // 1000
    peak, faults = map(int, usage.read_text().split())
    cold = metrics(log)["cold_ms"]
    records = log.split("program=")[1:]
    if len(records) != len(jobs):
        sys.exit(f"Expected {len(jobs)} merge timings")
    for i, (record, cert, inputs) in enumerate(zip(records, certs, jobs)):
        result = metrics(record)
        if len(jobs) > 1 and int(result["job"]) != i + 1:
            sys.exit("Out-of-order merge timings")
        result["cold_ms"] = cold
        result.setdefault("job_ms", cold)
        data = cert.read_bytes()
        verified = metrics(execute([*command, "verify", cert, *inputs[::2]]))
        if verified["bytes"] != result["bytes"] or len(data) != int(result["bytes"]):
            sys.exit("Wrong certificate size in independent verification")
        cert.unlink()
        yield data, result, [verified["verify_ms"], elapsed, peak, faults]


def compare(args):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    if args.resident:
        builds = [("fresh", args.engine), ("resident", args.engine)]
    else:
        builds = [("reference", args.reference), ("current", args.engine)]
    times = {name: [] for name, _ in builds}
    fields = ["children", "mu", "cycles", "committed", "setup_ms", "prep_ms", "vm_ms",
              "prove_ms", "merge_with_check_ms", "cold_ms", "bytes"]
    extra = ["job", "process_jobs", "job_ms"] if args.resident else []
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["pass", "engine", *extra, "log_inv_rate", *fields, "verify_ms",
                     "process_us", "peak_kib", "minor_faults"])
    # Rotate the ordered inputs so a resident process cannot reuse a certificate.
    jobs = []
    for j in range(args.resident or 1):
        k = 2 * j % len(args.inputs)
        jobs.append(args.inputs[k:] + args.inputs[:k])
    expected = {}
    with tempfile.TemporaryDirectory() as root:
        for i in range(args.passes):
            for name, exe in builds:
                command = [exe, "--log-inv-rate", str(args.log_inv_rate), "merge"]
                groups = [jobs] if name == "resident" else [[job] for job in jobs]
                j, total_us = 0, 0
                for group in groups:
                    for data, result, stats in trial(command, Path(root), group):
                        if data != expected.setdefault(tuple(jobs[j]), data):
                            sys.exit(f"Certificate mismatch on pass {i + 1} ({name}, job {j + 1})")
                        j += 1
                        pos = [j, len(group), result["job_ms"]] if extra else []
                        writer.writerow([i + 1, name, *pos, args.log_inv_rate,
                                         *(result[k] for k in fields), *stats])
                        sys.stdout.flush()
                    total_us += stats[1]
                elapsed = total_us / (1000 * j)
                times[name].append(elapsed if args.resident else float(result["prove_ms"]))
            builds.reverse()
    a, b = times.values()
    wins = sum(y < x for x, y in zip(a, b))
    metric = "amortized process_ms" if args.resident else "prove_ms"
    digests = ", ".join(sha256(data).hexdigest() for data in expected.values())
    print(f"Median {metric} {statistics.median(a):.3f} -> {statistics.median(b):.3f}, "
          f"faster on {wins}/{args.passes} pairs, sha256={digests}", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--reference", help="original engine executable")
    mode.add_argument("--resident", type=int, help="compare N fresh processes with one N-job process")
    parser.add_argument("--engine", default="target/release/crosslink-engine")
    parser.add_argument("--log-inv-rate", type=int, default=1, choices=range(1, 5))
    parser.add_argument("--passes", type=int, default=32)
    parser.add_argument("inputs", nargs="+", help="alternating PUBLIC PROOF pairs")
    args = parser.parse_args()
    if args.passes < 1:
        parser.error("--passes must be positive")
    if args.resident is not None and args.resident < 2:
        parser.error("--resident needs at least two jobs")
    if len(args.inputs) % 2 or not 4 <= len(args.inputs) <= 16:
        parser.error("supply two to eight PUBLIC PROOF pairs")
    compare(args)
