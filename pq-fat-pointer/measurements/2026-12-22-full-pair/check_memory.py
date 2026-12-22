#!/usr/bin/env python3
"""Recompute paired figures from the retained Intel trials on disk."""
import csv
from pathlib import Path
import re
from decimal import Decimal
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
        if stem in {"memory-candidates", "memory-reuse", "memory-bank", "memory-reserve"}:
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
    if stem in {"memory-bank", "memory-reserve"}:
        change = "contiguous" if stem == "memory-bank" else "reservations"
        ids = {p["change"]: p for p in pins}
        controls = {p["change"]: p for p in csv_rows("memory-reuse", "-pins")}
        require(len(tags) == 4 and len(actual) == 192, f"{stem} record count")
        for prefix, key in [("Profile", "Confirmation profile builds"),
                            ("Regular", "Confirmation release")]:
            label = prefix + " " + change
            p, rep = ids[label], ids[label + " repeat"]
            require(p["reference_exe_sha256"] == controls[key]["reference_exe_sha256"],
                    f"reference build for {label}")
            require(p["reference_exe_sha256"] != p["candidate_exe_sha256"],
                    f"distinct builds for {label}")
            for side in ["reference", "candidate"]:
                require(p[side + "_exe_sha256"] == rep[side + "_exe_sha256"],
                        f"repeated build for {label}")
                require(p[side + "_allocator"] == rep[side + "_allocator"] ==
                        "retain:false,narenas:4", f"allocator for {label}")
        require(all(int(r["pairs"]) == 24 for r in summary), f"{stem} pair count")
    if stem == "memory-reuse":
        require(len(tags) == 8 and len(actual) == 352, "wrong reuse record count")
        base = "retain:false,narenas:4"
        ids = {row["change"]: row for row in pins}
        for delay, tag in [(0, "Return pages immediately"), (25, "Decay over 25 ms"),
                           (100, "Decay over 100 ms"), (300, "Decay over 300 ms")]:
            t = ids[tag]
            require(t["candidate_allocator"] == f"{base},dirty_decay_ms:{delay}"
                    and t["reference_exe_sha256"] == t["candidate_exe_sha256"]
                    and t["reference_exe_sha256"] == ids["Return pages immediately"]["reference_exe_sha256"],
                    f"allocator test must use the same profile executable for {tag}")
        for tag, item in ids.items():
            require(item["reference_allocator"] == base, f"control allocation {tag}")
            if tag.startswith("Decay over") or tag == "Return pages immediately":
                continue
            require(item["candidate_allocator"] == base and
                    item["reference_exe_sha256"] != item["candidate_exe_sha256"],
                    f"unchanged allocator and distinct executables for {tag}")
        for label in ("reference_exe_sha256", "candidate_exe_sha256"):
            require(ids["Consumed signer buffers"][label] == ids["Confirmation release"][label],
                    f"release confirmation digest for {label}")
            require(ids["Confirmation profile builds"][label] == ids["Repeat profile builds"][label],
                    f"profile confirmation digest for {label}")
        require(ids["Confirmation profile builds"]["reference_exe_sha256"] ==
                ids["Return pages immediately"]["reference_exe_sha256"],
                "profile builds and allocator tests must share the baseline")
    for row in pins:
        tag = row["change"]
        for side in ["reference", "candidate"]:
            require(re.fullmatch(r"[0-9a-f]{64}", row[side + "_exe_sha256"]), f"bad build {tag}")
        require(row["proof_sha256"] == (flat if tag.startswith("Flat ") and "parent" not in tag else parent),
                f"bad proof digest for {tag}")
        selected = [r for r in summary if r["change"] == tag]
        n = int(selected[0]["pairs"])
        if stem in {"memory-candidates", "memory-reuse"}:
            require(n == (32 if tag.startswith(("Confirmation", "Repeat")) else 16), f"trial count for {tag}")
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


def contiguous_results():
    """Use every pair from both windows for each compiler profile."""
    raw = csv_rows("memory-bank", "-runs")
    for profile in ("Profile", "Regular"):
        paired = {}
        for r in raw:
            if r["change"].startswith(profile + " "):
                paired.setdefault((r["change"], r["pair"]), {})[r["build"]] = r
        require(len(paired) == 48, f"pooled count {profile}")
        print(profile, "contiguous storage over 48 pairs")
        for key in ["prove_s", "prove_wall_s", "verify_s", "verify_wall_s",
                    "prove_peak_kib", "arithmetic_s"]:
            scale = Decimal(1) / 1024 if key.endswith("kib") else Decimal(1000)
            values = [(Decimal(p["reference"][key]), Decimal(p["candidate"][key]))
                      for p in paired.values()]
            left, right = (median(xs) * scale for xs in zip(*values))
            change = median(100 * (b / a - 1) for a, b in values)
            wins = sum(b < a for a, b in values)
            print(f"  {key} {left:.2f} -> {right:.2f}  {change:+.2f}%  {wins}/48 lower")


def published_medians():
    """Rebuild both published rows using every timed profile pair."""
    selected = [v for v in csv_rows("memory-candidates", "-runs")
                if v["build"] == "candidate"
                and v["change"] in {"Both with profile builds", "Confirmation profile builds"}]
    require(len(selected) == 48, "expected both profile windows")
    times = [k + "_s" for k in ("witness", "commit", "hash", "arithmetic", "linear", "opening")]
    totals = ["prove_s", "prove_wall_s", "verify_s", "verify_wall_s",
              "prove_peak_kib", "verify_peak_kib"]

    def fmt(m):
        return format(m.normalize(), "f")

    def middle(key):
        # The wall clock is sampled in nanoseconds. Drop float serialization noise.
        if key.endswith("_wall_s"):
            return median(Decimal(r[key]).quantize(Decimal("1e-9")) for r in selected)
        return median(Decimal(row[key]) for row in selected)

    remaining = [Decimal(x["prove_s"]) - sum(Decimal(x[t]) for t in times) for x in selected]
    require(min(remaining) > 0, "nonpositive untimed work")
    line = ["Intel Core i7-13700HX", str(len(selected))]
    line += [fmt(middle(k)) for k in totals] + [selected[0]["proof_bytes"], selected[0]["public_bytes"]]
    stages = [line[0] + " laptop", line[1]]
    stages += [fmt(middle(k) * 1000) for k in times] + [fmt(median(remaining) * 1000)]
    return {
        "intel-split.csv": [["hardware", "runs"] + ["median_" + k for k in totals]
                            + ["parent_bytes", "public_bytes"], line],
        "intel-split-stages.csv": [["device", "runs"] + [k[:-2] + "_median_ms" for k in times]
                                   + ["other_median_ms"], stages],
    }


def check_publication():
    for name, expected in published_medians().items():
        with (HERE / name).open(newline="") as f:
            require(list(csv.reader(f)) == expected, f"published medians differ in {name}")
    print("Checked both Intel full-parent summaries over all 48 profile runs")


if __name__ == "__main__":
    for experiment in ["screen", "combinations", "ablation", "integration", "final", "next", "candidates", "reuse", "bank", "reserve"]:
        check("memory-" + experiment)
    contiguous_results()
    check_publication()
