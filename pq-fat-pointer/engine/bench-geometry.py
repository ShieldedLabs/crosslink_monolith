#!/usr/bin/env python3
"""Compare synthetic WHIR openings, optionally with a live BLAKE3 trace."""
import argparse
import csv
import io
from pathlib import Path
import resource
import subprocess
import sys
import tempfile


def compare(args):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    limit = 8 * 1024**3
    soft, hard = resource.getrlimit(resource.RLIMIT_AS)
    if soft == resource.RLIM_INFINITY or soft > limit:
        resource.setrlimit(resource.RLIMIT_AS, (limit, hard))
    builds = [("reference", args.reference), ("current", args.engine)]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    fields = ["iteration", "commit_us", "open_us", "total_us", "verify_us", "bytes"]
    if args.with_trace:
        fields.append("trace_us")
    writer.writerow(["pass", "engine", *fields, "process_peak_kib"])
    reference = None
    with tempfile.TemporaryDirectory() as root:
        for i in range(args.passes):
            for name, exe in (builds if i % 2 == 0 else reversed(builds)):
                outputs = [Path(root) / f"{name}-{i}.whir"]
                if args.with_trace:
                    outputs.append(outputs[0].with_suffix(".trace"))
                mode = []
                if args.compare_lanes:
                    mode = ["direct" if name == "reference" else "reuse"]
                elif args.compare_workspace:
                    mode = ["reuse" if name == "reference" else "resident"]
                elif args.reuse_lanes:
                    mode = ["reuse"]
                result = subprocess.run(
                    ["time", "-f", "%M", "-o", Path(root) / "rss",
                     exe, str(args.repetitions), *outputs, *mode],
                    text=True, stdout=subprocess.PIPE, check=True,
                )
                peak = int((Path(root) / "rss").read_text())
                proof = tuple(path.read_bytes() for path in outputs)
                if reference is None:
                    reference = proof
                if reference != proof:
                    sys.exit(f"Transcript changed on pass {i + 1} ({name})")
                reader = csv.DictReader(io.StringIO(result.stdout))
                rows = list(reader)
                if reader.fieldnames != fields or len(rows) != args.repetitions:
                    sys.exit(f"Incomplete results on pass {i + 1} ({name})")
                for index, row in enumerate(rows, start=1):
                    if int(row["iteration"]) != index or int(row["bytes"]) != len(proof[0]):
                        sys.exit(f"Unexpected iteration or length on pass {i + 1} ({name})")
                    writer.writerow([i + 1, name, *(row[k] for k in fields), peak])
                sys.stdout.flush()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference")
    parser.add_argument("--engine", default="target/release/examples/whir_geometry")
    parser.add_argument("--passes", type=int, default=8)
    parser.add_argument("--repetitions", type=int, default=4)
    parser.add_argument("--with-trace", action="store_true",
                        help="run a synthetic BLAKE3 reduction while the commitment is live")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--compare-lanes", action="store_true",
                       help="compare direct and reused full-point openings on the same synthetic trace")
    modes.add_argument("--compare-workspace", action="store_true",
                       help="compare releasing and retaining BLAKE3 storage between full-point runs")
    modes.add_argument("--reuse-lanes", action="store_true",
                       help="use full-point openings with reused lanes on both builds")
    args = parser.parse_args()
    if args.compare_lanes or args.compare_workspace or args.reuse_lanes:
        args.with_trace = True
    if args.compare_lanes or args.compare_workspace:
        args.reference = args.reference or args.engine
    elif not args.reference:
        parser.error("--reference is required unless comparing modes of the same build")
    if args.compare_workspace and args.repetitions < 2:
        parser.error("workspace comparison requires at least two repetitions")
    if min(args.passes, args.repetitions) < 1:
        parser.error("passes and repetitions must be positive")
    compare(args)
