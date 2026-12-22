#!/usr/bin/env python3
"""Recompute paired figures from the retained Intel trials on disk."""
import csv
from pathlib import Path
import re
from math import isfinite
from statistics import median

HERE = Path(__file__).resolve().parent
V = HERE.parents[1] / "verification"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def csv_rows(stem, suffix=""):
    with (HERE / (stem + suffix + ".csv")).open(newline="") as f:
        return list(csv.DictReader(f))


def pin(path, name):
    return next(s.split()[0] for s in path.read_text().splitlines() if s.endswith("  " + name))


def check_new_run(row, tag, index, side):
    """The two readers alternated independently of the prover's run order."""
    require(int(row["order"]) == 1 + ((side == "candidate") ^ (index % 2 == 0)),
            f"prover order {tag} {index}")
    require(int(row["reader_order"]) == (1 + index % 2 if side == "candidate" else 1),
            f"reader order {tag} {index}")
    require((int(row["proof_bytes"]), int(row["public_bytes"])) == (309580, 476),
            f"certificate size {tag} {index}")
    require(int(row["pressure_us"]) >= 0, f"CPU pressure {tag} {index}")
    times = [float(row[k + "_s"]) for k in
             ["witness", "commit", "hash", "arithmetic", "linear", "opening"]]
    require(all(isfinite(t) and t > 0 for t in times), f"stage time {tag} {index}")
    controls = [row["control_verify_" + key] for key in ["s", "wall_s", "peak_kib"]]
    if side == "reference":
        require(controls == ["", "", ""], f"unexpected control {tag}")
    else:
        require(all(isfinite(float(t)) and float(t) > 0 for t in controls)
                and int(controls[2]) <= 8 * 1024**2, f"missing control {tag} {index}")


def check(stem):
    actual = {}
    for row in csv_rows(stem, "-runs"):
        trial = (row["change"], int(row["pair"]), row["build"])
        require(trial not in actual, f"repeated {trial}")
        if stem == 'memory-candidates':
            check_new_run(row, *trial)
        actual[trial] = row
    pins = csv_rows(stem, "-pins")
    summary = csv_rows(stem)
    parent = pin(V / "recursion/full/parents.sha256", "h10-h11.full")
    flat = pin(V / "compact/v5/cases/certificates.sha256", "h10.v5")
    tags = {r["change"] for r in pins}
    require(len(tags) == len(pins) and tags == {r["change"] for r in summary}, "missing digests")
    require(len(summary) == 6 * len(tags), "summary length")
    used = set()
    if stem == "memory-candidates":
        require(len(tags) == 6 and len(actual) == 256, "wrong candidate record count")
        ids = {row["change"]: row for row in pins}
        for original, repeat in [("Both changes", "Confirmation release"),
                                 ("Both with profile builds", "Confirmation profile builds")]:
            for key in ["reference_exe_sha256", "candidate_exe_sha256"]:
                require(ids[original][key] == ids[repeat][key], f"confirmation binary for {key}")
            require(ids[original]["candidate_exe_sha256"] != ids[original]["reference_exe_sha256"],
                    f"identical executable for {original}")
    for row in pins:
        tag = row["change"]
        for side in ["reference", "candidate"]:
            require(re.fullmatch(r"[0-9a-f]{64}", row[side + "_exe_sha256"]), f"bad build {tag}")
        require(row["proof_sha256"] == (flat if tag.startswith("Flat ") and "parent" not in tag else parent),
                f"bad proof digest for {tag}")
        selected = [r for r in summary if r["change"] == tag]
        n = int(selected[0]["pairs"])
        if stem == "memory-candidates":
            require(n == (32 if tag.startswith("Confirmation") else 16), f"trial count for {tag}")
        require(n > 0 and all(int(r["pairs"]) == n for r in selected), "pair count")
        for phase in ["prove", "verify"]:
            for metric in ["seconds", "wall_s", "peak_kib"]:
                entry, = (r for r in selected if r["process"] == phase and r["metric"] == metric)
                key = phase + "_" + ("s" if metric == "seconds" else metric)

                def get(i, side):
                    trial = tag, i, side
                    used.add(trial)
                    value = float(actual[trial][key])
                    require(0 < value and (metric != "peak_kib" or value <= 8 * 1024**2), f"invalid {trial}")
                    return value

                pairs = [(get(i, "reference"), get(i, "candidate")) for i in range(1, n + 1)]
                ref, candidate = zip(*pairs)
                for side, values in [("reference", ref), ("candidate", candidate)]:
                    require(abs(median(values) - float(entry[side + "_median"])) < 1e-8, f"median {tag}")
                delta = median(100 * (b / a - 1) for a, b in pairs)
                require(abs(delta - float(entry["median_paired_change_pct"])) <= 0.00005001,
                        f"paired change {tag}")
                require(sum(b < a for a, b in pairs) == int(entry["pairs_lower"]), f"wins {tag}")
                require(sum(b == a for a, b in pairs) == int(entry["pairs_equal"]), f"ties {tag}")
    require(used == set(actual), "unexpected extra trial")
    print(f"{stem} checked {len(tags)} comparisons and {len(actual)} observations")


if __name__ == "__main__":
    for experiment in ["screen", "combinations", "ablation", "integration", "final", "next", "candidates"]:
        check("memory-" + experiment)
