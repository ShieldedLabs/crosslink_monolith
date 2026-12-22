#!/usr/bin/env python3
"""Alternate compact_v5 builds on the pinned 1,024-signer workload, verifying every proof."""
import argparse
import json
import os
from pathlib import Path
import re
import resource
import statistics
import subprocess
import sys
import time

ROOT = Path.cwd()
sys.path.insert(0, str(ROOT / "verification/recursion/full"))
import bench


def run(path, kind, command):
    start_pressure = bench.pressure()
    with (path / (kind + ".log")).open("xb") as log:
        start = time.perf_counter_ns()
        p = subprocess.Popen(command, cwd=path, stdout=log, stderr=subprocess.STDOUT)
        _, status, usage = os.wait4(p.pid, 0)
        elapsed = (time.perf_counter_ns() - start) * 1e-9
        p.returncode = os.waitstatus_to_exitcode(status)
    bench.require(p.returncode == 0, f"{kind} failed in {path}")
    output = Path(log.name).read_text()
    if kind == "prove":
        pattern = r"^flat seats=1024 signers=1024 bytes=(\d+) prove_s=([0-9.]+)$"
        scale = 1
    else:
        pattern = r"^verified bytes=(\d+) verify_ms=([0-9.]+)$"
        scale = 1e-3
    field = re.search(pattern, output, re.M)
    bench.require(field and int(field[1]) == (path / "proof.v5").stat().st_size, "Wrong proof size")
    rss = int(usage.ru_maxrss) // (1024 if bench.DARWIN else 1)
    bench.require(0 < rss <= bench.LIMIT // 1024, "RSS outside memory budget")
    result = dict(seconds=float(field[2]) * scale, wall_s=elapsed, peak_kib=rss,
                  faults=usage.ru_minflt, user_s=usage.ru_utime, system_s=usage.ru_stime,
                  proof_bytes=int(field[1]))
    for name, seconds in re.findall(r"^stage=(\w+) wall_s=([0-9.]+)", output, re.M):
        result["stage_" + name] = float(seconds)
    if start_pressure is not None:
        result["system_cpu_pressure_us"] = bench.pressure() - start_pressure
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for item in ("candidate", "reference", "cases", "output"):
        parser.add_argument(item, type=Path)
    parser.add_argument("--reference-first", action="store_true",
                        help="replay the initial experiment with the reference reader first")
    parser.add_argument("--runs", type=int, default=16)
    parser.add_argument("--threads", type=int, default=12)
    args = parser.parse_args()
    bench.require(args.runs > 0 and args.threads > 0, "Expected positive counts")
    cases = args.cases.resolve(strict=True)
    baseline, candidate = (p.resolve(strict=True) for p in (args.reference, args.candidate))
    bench.require(baseline != candidate, "Two builds required")
    pins = bench.pins(ROOT / "verification/compact/v5/cases/certificates.sha256")
    for f in ("h10.witness", "h10.public", "h10.v5", "h11.public"):
        bench.require(bench.digest(cases / f) == pins[f], f"Input disagrees with pin for {f}")
    public = (cases / "h10.public").read_bytes()
    bench.require(len(public) == 238 and public[76:206] == b"\x00\x04" + b"\xff" * 128, "Wrong input")
    args.output.mkdir()
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    if not bench.DARWIN:
        resource.setrlimit(resource.RLIMIT_AS, (bench.LIMIT, bench.LIMIT))
        os.environ.setdefault("_RJEM_MALLOC_CONF", "retain:false,narenas:4")
    os.environ.update(CROSSLINK_NO_GPU="1", CROSSLINK_STAGE_RUSAGE="1", CROSSLINK_LOW_MEMORY="0",
                      CROSSLINK_POOL_THREADS=str(args.threads), RAYON_NUM_THREADS=str(args.threads))
    builds = [("reference", baseline), ("candidate", candidate)]
    host = dict(cpu=bench.cpu(), threads=args.threads, address_limit=None if bench.DARWIN else bench.LIMIT,
                allocator=os.environ.get("_RJEM_MALLOC_CONF"), proof_sha256=pins["h10.v5"],
                builds={k: bench.digest(p) for k, p in builds})
    (args.output / "host.json").write_text(json.dumps(host, indent=2) + "\n")
    trials = {name: [] for name, _ in builds}
    for i in range(args.runs):
        for name, binary in builds[::(-1)**i]:
            path = args.output / str(i+1) / name
            path.mkdir(parents=True)
            stats = {"prove": run(path, "prove", [binary, "prove", cases / "h10.witness", "st", "proof.v5"])}
            bench.require((path / "st").read_bytes() == public, "Wrong public statement")
            bench.require(bench.digest(path / "proof.v5") == pins["h10.v5"], "Wrong proof")
            readers = [("verify", binary)]
            if binary != baseline:
                # Alternate which verifier reads the newly written file first.
                readers.insert(0 if args.reference_first else i % 2, ("reference_verify", baseline))
            for key, reader in readers:
                stats[key] = run(path, key, [reader, "verify", "st", "proof.v5"])
                if i == 0:
                    bad = subprocess.run([reader, "verify", cases / "h11.public", "proof.v5"],
                                         cwd=path, capture_output=True, text=True)
                    bench.require(bad.returncode != 0 and "invalid proof" in bad.stderr, "Wrong-vote check")
            (path / "trial.json").write_text(json.dumps(stats, indent=2) + "\n")
            trials[name].append(stats)
            print(i+1, name, stats["prove"]["seconds"], stats["verify"]["seconds"],
                  stats["prove"]["peak_kib"], flush=True)

    def medians(items):
        return {k: {f: statistics.median(t[k][f] for t in items) for f in items[0][k]} for k in items[0]}
    diffs = [100*(a["prove"]["seconds"]/b["prove"]["seconds"] - 1)
             for a, b in zip(trials["candidate"], trials["reference"], strict=True)]
    result = dict(runs=args.runs, below_one=sum(t["prove"]["seconds"] < 1 for t in trials["candidate"]),
                  wins=sum(d < 0 for d in diffs), paired_change_percent=statistics.median(diffs),
                  reference=medians(trials["reference"]), median=medians(trials["candidate"]))
    (args.output / "summary.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
