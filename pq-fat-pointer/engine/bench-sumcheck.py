#!/usr/bin/env python3
"""Alternate two engine builds on small batches and require identical proof bytes."""
import argparse
import csv
from pathlib import Path
import re
import resource
import statistics
import subprocess
import sys
import tempfile


def trial(executable, batch, proof, rate):
    profile = [] if rate == 1 else ["--log-inv-rate", str(rate)]
    run = subprocess.run(
        [executable, *profile, "flat", "prove", batch, proof], stderr=subprocess.PIPE, text=True
    )
    if run.returncode:
        sys.exit(run.stderr)
    return dict(re.findall(r"(\w+)=([0-9.]+)", run.stderr))


def compare(args):
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    builds = {"reference": args.reference, "current": args.engine}
    fields = ["signatures", "bytes", "prep_s", "commit_s", "hash_s", "links_s",
              "open_s", "prove_s", "verify_ms"]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["pass", "engine", *fields, "log_inv_rate"])
    with tempfile.TemporaryDirectory() as root:
        proof = Path(root) / "proof"
        for batch in args.batches:
            expected = None
            rows = {name: [] for name in builds}
            for i in range(args.passes):
                for name in (list(builds) if i % 2 == 0 else list(reversed(builds))):
                    result = trial(builds[name], batch, proof, args.log_inv_rate)
                    data = proof.read_bytes()
                    if expected is None:
                        expected = data
                    if data != expected:
                        sys.exit(f"Proof differs for {batch} on pass {i + 1} ({name})")
                    writer.writerow([i + 1, name, *(result[k] for k in fields), args.log_inv_rate])
                    rows[name].append(result)
            for name, samples in rows.items():
                medians = [statistics.median(float(r[k]) * 1000 for r in samples)
                           for k in ["hash_s", "prove_s"]]
                print(f"{batch} {name} median hash={medians[0]:.2f} ms "
                      f"prove={medians[1]:.2f} ms", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True)
    parser.add_argument("--engine", default="target/release/crosslink-engine")
    parser.add_argument("--passes", type=int, default=30)
    parser.add_argument("--log-inv-rate", type=int, default=1, choices=range(1, 5),
                        help="WHIR profile for both builds (default 1)")
    parser.add_argument("batches", nargs="+")
    args = parser.parse_args()
    if args.passes < 1:
        parser.error("--passes must be positive")
    compare(args)
