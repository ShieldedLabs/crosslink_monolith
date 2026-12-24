"""Summarize explicitly bounded, monotonic performance observations.

Input is JSON Lines. See README.md for the event contract. No clock or runtime
data is inferred from the local machine running this program.
"""

import argparse
import json
from collections import Counter
from pathlib import Path


STAGES = ("submitted", "notified", "included", "finalized")
PAIRS = (("submitted", "notified"), ("submitted", "included"),
         ("included", "finalized"))
COUNTERS = ("cpu_ns", "rx_bytes", "tx_bytes")
GAUGES = ("rss_bytes",)


def integer(row, key):
    value = row.get(key)
    if type(value) is not int or value < 0:
        raise ValueError(f"{key} must be a nonnegative integer")
    return value


def label(row, key):
    value = row.get(key)
    if not isinstance(value, str) or not value:
        raise ValueError(f"{key} must be a nonempty string")
    return value


def distribution(values):
    values = sorted(values)
    if not values:
        return {"count": 0, "min_ns": None, "median_ns": None,
                "p95_ns": None, "max_ns": None}
    # Nearest rank. For even N the median is the upper middle observation.
    return {"count": len(values), "min_ns": values[0],
            "median_ns": values[len(values) // 2],
            "p95_ns": values[(95 * len(values) + 99) // 100 - 1],
            "max_ns": values[-1]}


def summarize(lines):
    work, resources, milestones = {}, {}, {}
    counts = Counter()
    backlog = {"awaiting_inclusion": 0, "awaiting_finality": 0}
    peaks = {"awaiting_inclusion": 0, "awaiting_finality": 0}
    first = last = previous = None
    metadata = None

    for line_no, raw in enumerate(lines, 1):
        try:
            row = json.loads(raw)
            if not isinstance(row, dict):
                raise ValueError("record must be an object")
            kind = label(row, "type")
            t = integer(row, "t_ns")
            if previous is not None and t < previous:
                raise ValueError("timestamps decreased")
            if last is not None:
                raise ValueError("record after end")
            if metadata is None:
                if kind != "start" or type(row.get("synthetic")) is not bool:
                    raise ValueError("first record must be start with synthetic boolean")
                metadata = {"synthetic": row["synthetic"], "source": label(row, "source")}
                first = t
            elif kind == "start":
                raise ValueError("duplicate start")
            elif kind == "end":
                if t <= first:
                    raise ValueError("empty observation window")
                last = t
            elif kind in STAGES:
                ident = label(row, "id")
                if kind == "submitted":
                    if ident in work:
                        raise ValueError("duplicate work id")
                    work[ident] = {kind: t}
                    backlog["awaiting_inclusion"] += 1
                else:
                    if ident not in work:
                        raise ValueError("unknown work id")
                    item = work[ident]
                    if kind in item:
                        raise ValueError("duplicate stage")
                    if kind == "included" and "finalized" in item:
                        raise ValueError("inclusion after finality")
                    if kind == "finalized" and "included" not in item:
                        raise ValueError("finality before inclusion")
                    item[kind] = t
                    if kind == "included":
                        backlog["awaiting_inclusion"] -= 1
                        backlog["awaiting_finality"] += 1
                    elif kind == "finalized":
                        backlog["awaiting_finality"] -= 1
                counts[kind] += 1
            elif kind in ("reconnected", "safe_voting", "converged"):
                if kind in milestones:
                    raise ValueError("duplicate recovery milestone")
                # Catch-up may finish before signing state is safe to use.
                # Neither milestone proves the other.
                prerequisite = {"safe_voting": "reconnected", "converged": "reconnected"}.get(kind)
                if prerequisite and prerequisite not in milestones:
                    raise ValueError(f"{kind} before {prerequisite}")
                milestones[kind] = t
            elif kind == "resource":
                node = label(row, "node")
                sample = {key: integer(row, key) for key in COUNTERS + GAUGES}
                history = resources.setdefault(node, [])
                if history and any(sample[key] < history[-1][1][key] for key in COUNTERS):
                    raise ValueError("resource counter decreased")
                history.append((t, sample))
            else:
                raise ValueError(f"unknown event type {kind}")
            previous = t
            for key in peaks:
                peaks[key] = max(peaks[key], backlog[key])
        except (ValueError, TypeError) as exc:
            raise ValueError(f"line {line_no}: {exc}") from exc

    if last is None:
        raise ValueError("missing end record")
    duration = last - first
    stages = {}
    for begin, finish in PAIRS:
        observed = [item[finish] - item[begin] for item in work.values()
                    if begin in item and finish in item]
        censored = [last - item[begin] for item in work.values()
                    if begin in item and finish not in item]
        stages[f"{begin}_to_{finish}"] = {
            "observed": distribution(observed),
            "outstanding_count": len(censored),
            "outstanding_age_ns": distribution(censored),
        }
    backlog["peak"] = peaks
    resource_summary = {}
    for node, history in sorted(resources.items()):
        start_t, start = history[0]
        end_t, end = history[-1]
        resource_summary[node] = {
            "samples": len(history), "sample_span_ns": end_t - start_t,
            **{f"{key}_delta": end[key] - start[key] for key in COUNTERS},
            "rss_bytes_peak": max(sample["rss_bytes"] for _, sample in history),
        }
    recovery = {key: milestones.get(key) for key in
                ("reconnected", "safe_voting", "converged")}
    recovery["reconnect_to_safe_voting_ns"] = (
        milestones["safe_voting"] - milestones["reconnected"]
        if "safe_voting" in milestones else None)
    recovery["reconnect_to_convergence_ns"] = (
        milestones["converged"] - milestones["reconnected"]
        if "converged" in milestones else None)
    recovery["safe_voting_outstanding_age_ns"] = (
        last - milestones["reconnected"]
        if "reconnected" in milestones and "safe_voting" not in milestones else None)
    recovery["convergence_outstanding_age_ns"] = (
        last - milestones["reconnected"]
        if "reconnected" in milestones and "converged" not in milestones else None)
    return {**metadata, "window": {"start_ns": first, "end_ns": last,
                                    "duration_ns": duration},
            "events": dict(sorted(counts.items())),
            "throughput_per_s": {key: counts[key] * 1_000_000_000 / duration
                                 for key in STAGES},
            "stages": stages, "backlog_at_end": backlog,
            "recovery": recovery, "resources": resource_summary}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="local JSONL observation file")
    args = parser.parse_args()
    try:
        with args.input.open(encoding="utf-8") as source:
            report = summarize(source)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
