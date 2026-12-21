#!/usr/bin/env python3
"""Check the original rollout or paired trials of two v3 builds."""
import argparse
import csv
from decimal import Decimal
from pathlib import Path
from statistics import median

MEASUREMENTS = Path(__file__).resolve().parent / "measurements"
ROOT = MEASUREMENTS / "blake3"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def vectors(folder):
    lines = (folder / "full.sha256").read_text().splitlines()
    return {file: digest for digest, file in map(str.split, lines)}


def read(root, machine, workload, manifests):
    builds = tuple(manifests)
    file = root / f"{machine}-{workload}.csv"
    with file.open(newline="") as f:
        rows = list(csv.DictReader(f))
    require(len(rows) == 24, f"{file}: expected 12 complete pairs")
    groups = {build: [] for build in builds}
    flat = workload == "flat"
    for idx, row in enumerate(rows):
        trial = idx // 2 + 1
        first = idx % 2 == 0
        build = builds[0 if first == (trial % 2 == 1) else 1]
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
        if "reference" in builds:
            expected = {"10": 445680, "11": 445264, "10-11": 462498}
            require(int(row["bytes"]) == expected[vote], f"{where}: wrong proof size")
        groups[build].append(row)
    return groups


def hashes(root, prefix):
    lines = (root / f"{prefix}-host.txt").read_text().splitlines()
    pairs = (line.split() for line in lines if line.endswith(("  reference", "  blake3")))
    return {name: digest for digest, name in pairs}


def check_cycle(root, manifests):
    """Compare the original BLAKE3-only binary to the final one in the same session."""
    builds = hashes(root, "x64-cycle")
    require(builds == {"reference": hashes(ROOT, "x64")["blake3"],
                       "blake3": hashes(root, "x64")["blake3"]},
            "Cycle control must use the original BLAKE3 build and the measured build")
    for kind, field in [("flat", "prove_s"), ("merge", "prove_ms")]:
        rows = read(root, "x64-cycle", kind, manifests)
        old, new = ([Decimal(r[field]) for r in rows[b]] for b in ("reference", "blake3"))
        wins = sum(y < x for x, y in zip(old, new, strict=True))
        print("x64 cycle", kind, field, median(old), median(new),
              f"saved {100 * (1 - median(new) / median(old)):.2f}%, faster in {wins}/12 pairs",
              f"median paired reduction {paired_change(old, new):.2f}%")


def check_swapped(root, manifests):
    """A second Intel control series reverses the two executable names."""
    normal = hashes(root, "x64")
    swapped = hashes(root, "x64-swapped")
    require(len(normal) == 2 and len(set(normal.values())) == 2, "Expected two distinct builds")
    require(swapped == {"reference": normal["blake3"], "blake3": normal["reference"]},
            "Control must swap the same two executables")
    extra = {}
    for kind, key in [("flat", "prove_s"), ("merge", "prove_ms")]:
        rows = read(root, "x64-swapped", kind, manifests)
        # In this series the earlier executable has the second label.
        old, new = (median(Decimal(r[key]) for r in rows[b]) for b in ("blake3", "reference"))
        print("x64 swapped control", kind, key, "earlier", old, "candidate", new)
        extra[kind] = {"reference": rows["blake3"], "blake3": rows["reference"]}
    return extra


def paired_change(before, after):
    """Median of the changes within individual trials, in percent."""
    ratios = [y / x for x, y in zip(before, after, strict=True)]
    return 100 * (1 - median(ratios))


def check_confirmation(file, digest):
    """Check the separate 80-pair merge screen without pooling it into the suite."""
    with file.open(newline="") as f:
        rows = list(csv.DictReader(f))
    require(len(rows) == 160, f"{file}: expected 80 complete pairs")
    # The original confirmation kept the two local executable names.
    # Later captures label the binaries as in the primary series.
    names = ("reference4", "refs5") if rows[0]["build"] == "reference4" else (
        "reference", "blake3"
    )
    times = {name: [] for name in names}
    for idx, row in enumerate(rows):
        trial, order = divmod(idx, 2)
        first = trial % 4 in (0, 3)
        name = names[0 if first == (order == 0) else 1]
        where = f"{file}:{idx+2}"
        require((row["trial"], row["order"], row["build"]) == (str(trial), str(order), name),
                f"{where}: wrong pair")
        require(row["sha"] == digest, f"{where}: different parent")
        require(0 < int(row["rss"]) <= 8 * 1024**2, f"{where}: unexpected RSS")
        for key in ("prove", "wall", "external", "verify"):
            require(Decimal(row[key]) > 0, f"{where}: missing {key}")
        times[name].append(Decimal(row["prove"]))
    old, new = times.values()
    wins = sum(y < x for x, y in zip(old, new, strict=True))
    print("x64 separate merge confirmation in ms", median(old), median(new),
          f"saved {100 * (1 - median(new) / median(old)):.2f}%, faster in {wins}/80 pairs",
          f"median paired reduction {paired_change(old, new):.2f}%")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--paired", type=Path, metavar="DIR",
                        help="check two v3 builds against the same proof digests and report medians")
    parser.add_argument("--pool-swapped", action="store_true",
                        help="combine both Intel series after matching swapped executable hashes")
    args = parser.parse_args()
    root = args.paired or ROOT
    baseline = "reference" if args.paired else "mixed"
    manifests = {baseline: vectors(ROOT if args.paired else MEASUREMENTS / "arm64"),
                 "blake3": vectors(ROOT)}
    builds = tuple(manifests)
    for h in [10, 11]:
        for ext in ["public", "batch"]:
            name = f"h{h}.{ext}"
            require(manifests[baseline][name] == manifests["blake3"][name], f"different {name}")
    extra = {}
    if args.paired and any(root.glob("x64-swapped-*")):
        control = check_swapped(root, manifests)
        if args.pool_swapped:
            extra = control
    elif args.pool_swapped:
        parser.error("--pool-swapped needs --paired DIR with a second Intel series")
    if args.paired and any(root.glob("x64-cycle-*")):
        check_cycle(root, manifests)
    confirmation = root / "x64-merge-confirm.csv"
    if args.paired and confirmation.is_file():
        check_confirmation(confirmation, manifests["blake3"]["parent.proof"])
    passed = True
    sizes = {}
    for machine in ("x64", "m4"):
        for kind, cutoff in [("flat", Decimal(".95")), ("merge", Decimal(1))]:
            key = "prove_s" if kind == "flat" else "prove_ms"
            groups = read(root, machine, kind, manifests)
            if machine == "x64" and extra:
                # Pool only after verifying that the executable digests
                # are identical with the two filenames exchanged.
                for build in builds:
                    groups[build].extend(extra[kind][build])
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
            before, after = (median(times[b]) for b in builds)
            wins = sum(t < u for t, u in zip(times["blake3"], times[baseline], strict=True))
            # The original release criteria are specific to the format transition.
            status = ""
            if not args.paired:
                ok = after <= cutoff * before
                passed &= ok
                status = "PASS  " if ok else "FAIL  "
            print(f"{status}time saved {100 * (1 - after / before):.2f}%"
                  f"  strictly faster in {wins}/{len(times[baseline])} pairs")
            if args.paired:
                print(f"median paired reduction {paired_change(times[baseline], times['blake3']):.2f}%")
    if not passed:
        raise SystemExit("Qualification failed")


if __name__ == "__main__":
    main()
