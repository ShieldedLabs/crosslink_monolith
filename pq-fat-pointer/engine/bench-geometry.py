#!/usr/bin/env python3
"""Compare two builds on identical synthetic WHIR openings, including warm calls."""
import argparse
import csv
import io
from pathlib import Path
import resource
import subprocess
import sys
import tempfile


def compare(args):
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    builds = [("reference", args.reference), ("current", args.engine)]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["pass", "engine", "iteration", "commit_us", "open_us", "total_us",
                     "verify_us", "bytes", "process_peak_kib"])
    reference = None
    with tempfile.TemporaryDirectory() as root:
        for i in range(args.passes):
            for name, exe in (builds if i % 2 == 0 else reversed(builds)):
                path = Path(root) / f"{name}-{i}.whir"
                result = subprocess.run(
                    ["time", "-f", "%M", "-o", Path(root) / "rss",
                     exe, str(args.repetitions), path],
                    text=True, stdout=subprocess.PIPE, check=True,
                )
                peak = int((Path(root) / "rss").read_text())
                proof = path.read_bytes()
                if reference is None:
                    reference = proof
                if reference != proof:
                    sys.exit(f"Transcript changed on pass {i + 1} ({name})")
                rows = list(csv.DictReader(io.StringIO(result.stdout)))
                if len(rows) != args.repetitions:
                    sys.exit(f"Incomplete results on pass {i + 1} ({name})")
                for row in rows:
                    writer.writerow([i + 1, name, *row.values(), peak])
                sys.stdout.flush()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True)
    parser.add_argument("--engine", default="target/release/examples/whir_geometry")
    parser.add_argument("--passes", type=int, default=8)
    parser.add_argument("--repetitions", type=int, default=4)
    args = parser.parse_args()
    if min(args.passes, args.repetitions) < 1:
        parser.error("passes and repetitions must be positive")
    compare(args)
