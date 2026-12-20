#!/usr/bin/env python3
"""Recheck the recorded 12-pair rollout decision. No prover or CI access needed."""
import csv
from decimal import Decimal
from pathlib import Path
from statistics import median

MEASUREMENTS = Path(__file__).resolve().parent / "measurements"
ROOT = MEASUREMENTS / "blake3"
BUILDS = ("mixed", "blake3")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def vectors(folder):
    lines = (folder / "full.sha256").read_text().splitlines()
    return {file: digest for digest, file in map(str.split, lines)}


def read(machine, workload, manifests):
    file = ROOT / f"{machine}-{workload}.csv"
    with file.open(newline="") as f:
        rows = list(csv.DictReader(f))
    require(len(rows) == 24, f"{file}: expected 12 complete pairs")
    groups = {build: [] for build in BUILDS}
    flat = workload == "flat"
    for idx, row in enumerate(rows):
        trial = idx // 2 + 1
        first = idx % 2 == 0
        build = BUILDS[0 if first == (trial % 2 == 1) else 1]
        vote = ("10", "11", "11", "10")[(trial - 1) % 4] if flat else "10-11"
        proof = f"h{vote}.proof" if flat else "parent.proof"
        where = f"{file}:{idx+2}"
        require((row["trial"], row["order"], row["build"], row["heights"]) ==
                (str(trial), str(idx % 2 + 1), build, vote), f"{where}: wrong pair")
        if flat:
            require((row["signatures"], row["calls"], row["words"]) ==
                    ("1024", "574464", "113246208"), f"{where}: incomplete vote")
        else:
            require((row["children"], row["mu"]) == ("2", "27"), f"{where}: wrong children")
        require(row["sha256"] == manifests[build][proof], f"{where}: different proof")
        require(0 < int(row["peak_kib"]) <= 8 * 1024**2, f"{where}: unexpected RSS")
        for key in ["prove_s" if flat else "prove_ms", "process_us", "verify_ms",
                    "separate_verify_ms", "verify_process_us", "bytes"]:
            require(Decimal(row[key]) > 0, f"{where}: missing {key}")
        groups[build].append(row)
    return groups


def main():
    manifests = {"mixed": vectors(MEASUREMENTS / "arm64"), "blake3": vectors(ROOT)}
    for h in [10, 11]:
        for ext in ["public", "batch"]:
            name = f"h{h}.{ext}"
            require(manifests["mixed"][name] == manifests["blake3"][name], f"different {name}")
    passed = True
    sizes = {}
    for machine in ["x64", "m4"]:
        for kind, cutoff in [("flat", Decimal(".95")), ("merge", Decimal(1))]:
            key = "prove_s" if kind == "flat" else "prove_ms"
            groups = read(machine, kind, manifests)
            times = {}
            for build, rows in groups.items():
                for r in rows:
                    digest, size = r["sha256"], int(r["bytes"])
                    require(sizes.setdefault(digest, size) == size, "inconsistent proof size")
                times[build] = [Decimal(r[key]) for r in rows]
                print(machine, kind, build, key, median(times[build]),
                      "wall_ms", median(int(r["process_us"]) for r in rows) / 1000,
                      "verify_ms", median(Decimal(r["separate_verify_ms"]) for r in rows),
                      "bytes", int(median(int(r["bytes"]) for r in rows)),
                      "peak_KiB", max(int(r["peak_kib"]) for r in rows))
            before, after = (median(times[b]) for b in BUILDS)
            wins = sum(t < u for t, u in zip(times["blake3"], times["mixed"], strict=True))
            ok = after <= cutoff * before
            passed &= ok
            print(f"{'PASS' if ok else 'FAIL'}  time saved {100 * (1 - after / before):.2f}%"
                  f"  strictly faster in {wins}/12 pairs")
    if not passed:
        raise SystemExit("Qualification failed")


if __name__ == "__main__":
    main()
