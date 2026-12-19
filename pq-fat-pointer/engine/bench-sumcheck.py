#!/usr/bin/env python3
"""Benchmark small flat proofs and require identical bytes across runs and builds."""
import argparse
import csv
from pathlib import Path
import re
import resource
import statistics
import subprocess
import sys
import tempfile
import time


def trial(executable, batch, rate, jobs, resources):
    profile = [] if rate == 1 else ["--log-inv-rate", str(rate)]
    mode = "prove" if jobs == 1 else "prove-many"
    with tempfile.TemporaryDirectory() as root:
        proofs = [Path(root) / f"proof-{i}" for i in range(jobs)]
        inputs = [item for proof in proofs for item in (batch, proof)]
        command = [executable, *profile, "flat", mode, *inputs]
        if resources:
            peak = Path(root) / "peak"
            command = ["time", "-f", "%M", "-o", peak, *command]
        start = time.perf_counter_ns()
        run = subprocess.run(command, stderr=subprocess.PIPE, text=True)
        elapsed = time.perf_counter_ns() - start
        if run.returncode:
            sys.exit(run.stderr)
        records = [line for line in run.stderr.splitlines() if "hash_s=" in line]
        if len(records) != jobs:
            sys.exit(f"Expected {jobs} proof timings from {executable}")
        usage = {}
        if resources:
            usage = {"process_us": elapsed // 1000, "peak_kib": int(peak.read_text())}
        for line, proof in zip(records, proofs):
            metrics = dict(re.findall(r"(\w+)=([0-9.]+)", line))
            yield metrics | usage, proof.read_bytes()


def compare(args):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    builds = {}
    if args.reference:
        builds["reference"] = args.reference
    builds["current"] = args.engine
    fields = ["signatures", "bytes", "prep_s", "commit_s", "hash_s", "links_s",
              "open_s", "prove_s", "verify_ms"]
    if args.resources:
        fields.extend(["process_us", "peak_kib"])
    writer = csv.writer(sys.stdout, lineterminator="\n")
    extra = ["job"] if args.jobs > 1 else []
    writer.writerow(["pass", "engine", *extra, *fields, "log_inv_rate"])
    for batch in args.batches:
        expected = None
        rows = {}
        for i in range(args.passes):
            for name in (list(builds) if i % 2 == 0 else list(reversed(builds))):
                run = trial(builds[name], batch, args.log_inv_rate, args.jobs, args.resources)
                for job, (result, data) in enumerate(run, start=1):
                    if expected is None:
                        expected = data
                    if data != expected:
                        sys.exit(f"Proof differs for {batch} on pass {i + 1} ({name}, job {job})")
                    pos = [job] if extra else []
                    writer.writerow([i + 1, name, *pos, *(result[k] for k in fields), args.log_inv_rate])
                    phase = name if not extra else f"{name} {'first' if job == 1 else 'warm'}"
                    rows.setdefault(phase, []).append(result)
                sys.stdout.flush()
        for phase, samples in rows.items():
            medians = [statistics.median(float(r[k]) * 1000 for r in samples)
                       for k in ["hash_s", "prove_s"]]
            print(f"{batch} {phase} median hash={medians[0]:.2f} ms "
                  f"prove={medians[1]:.2f} ms", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", help="optional second build, interleaved in alternating order")
    parser.add_argument("--engine", default="target/release/crosslink-engine")
    parser.add_argument("--passes", type=int, default=30)
    parser.add_argument("--jobs", type=int, default=1,
                        help="proofs per process, using flat prove-many above one")
    parser.add_argument("--resources", action="store_true",
                        help="record whole-process wall time and peak RSS with GNU time")
    parser.add_argument("--log-inv-rate", type=int, default=1, choices=range(1, 5),
                        help="WHIR profile for both builds (default 1)")
    parser.add_argument("batches", nargs="+")
    args = parser.parse_args()
    if min(args.passes, args.jobs) < 1:
        parser.error("--passes and --jobs must be positive")
    compare(args)
