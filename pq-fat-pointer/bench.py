#!/usr/bin/env python3
"""Run a file-based proof tree and measure the real elapsed time on this host."""

import argparse
import concurrent.futures as futures
import os
from pathlib import Path
import resource
import subprocess
import tempfile
import time

BINARY = Path(__file__).resolve().parent / "target/release/pq-fat-pointer"


def power(value):
    n = int(value)
    if n < 1 or n > 1024 or n & (n - 1):
        raise argparse.ArgumentTypeError("expected a power of two from 1 through 1024")
    return n


def run_tree(opts, directory):
    width = opts.width
    limit = 1 << (opts.seats - 1).bit_length()
    if width > limit or opts.fan_in < 2 or opts.jobs < 1:
        raise ValueError("invalid tree dimensions")
    env = os.environ.copy()
    env.setdefault("RAYON_NUM_THREADS", str(max(1, (os.cpu_count() or 1) // opts.jobs)))

    def run(cmd):
        subprocess.run([BINARY, *cmd], env=env, check=True)

    def path(offset, span):
        return directory / f"{offset}-{span}.proof"

    def leaf(offset):
        run(["leaf", opts.batch, str(offset), str(width), path(offset, width)])

    def merge(offset):
        children = [path(i, width) for i in range(offset, offset + span, width)]
        run(["merge", path(offset, span), *children])

    with futures.ThreadPoolExecutor(max_workers=opts.jobs) as pool:
        start = time.monotonic()
        list(pool.map(leaf, range(0, limit, width)))
        print(f"leaves_s={time.monotonic()-start:.4f}", flush=True)
        while width < limit:
            span = min(width * opts.fan_in, limit)
            before = time.monotonic()
            list(pool.map(merge, range(0, limit, span)))
            print(f"span={span} merge_level_s={time.monotonic()-before:.4f}", flush=True)
            width = span
        proof = path(0, limit)
        elapsed = time.monotonic() - start
        run(["verify", opts.public, proof])
        # Linux reports KiB. ru_maxrss is a per-process high-water mark.
        peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        print(f"proving_wall_s={elapsed:.4f} deadline_met={elapsed <= 5} "
              f"receipt_bytes={proof.stat().st_size} max_child_rss_kib={peak}")
        if opts.out:
            opts.out.write_bytes(proof.read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("batch", type=Path)
    parser.add_argument("public", type=Path)
    parser.add_argument("seats", type=int, choices=range(1, 1025), metavar="SEATS")
    parser.add_argument("--width", type=power, default=1)
    parser.add_argument("--fan-in", type=power, default=2)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        run_tree(args, Path(tmp))
