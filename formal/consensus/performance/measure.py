"""Summarize explicitly bounded, monotonic performance observations.

Input is JSON Lines. See README.md for the event contract. No clock or runtime
data is inferred from the local machine running this program.
"""

import argparse
import json
from collections import Counter
from pathlib import Path


STAGES = ("submitted", "notified", "included", "finalized")
PAIRS = (("submitted", "notified"), ("submitted", "included"))
BLOCK_STAGES = ("block_seen", "block_decided", "block_fin")
BLOCK_PAIRS = (("block_seen", "block_decided"), ("block_seen", "block_fin"),
               ("block_decided", "block_fin"))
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


def paired(items, begin, finish, end, terminated=()):
    """Do not turn right-censored or explicitly terminated work into successes."""
    if isinstance(terminated, str):
        terminated = (terminated,)
    observed = [item[finish] - item[begin] for item in items
                if begin in item and finish in item]
    outstanding = [end - item[begin] for item in items
                   if begin in item and finish not in item
                   and not any(stage in item for stage in terminated)]
    stopped = [min(item[stage] for stage in terminated if stage in item) - item[begin]
               for item in items if begin in item and finish not in item
               and any(stage in item for stage in terminated)]
    return {"observed": distribution(observed),
            "outstanding_count": len(outstanding),
            "outstanding_age_ns": distribution(outstanding),
            "terminated_count": len(stopped),
            "terminated_age_ns": distribution(stopped)}


def summarize(lines):
    work, attempts, blocks, resources, milestones, gaps = {}, [], {}, {}, {}, {}
    counts = Counter()
    backlog = {"awaiting_inclusion": 0, "awaiting_finality": 0,
               "blocks_awaiting_decision": 0, "blocks_awaiting_fin": 0}
    peaks = dict(backlog)
    halt = None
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
                    if kind != "included" and kind in item:
                        raise ValueError("duplicate stage")
                    if kind == "included":
                        if "current_included" in item or "finalized" in item:
                            raise ValueError("inclusion without reorg or after finality")
                        item.setdefault("included", t)  # first inclusion of this work
                        attempt = {"included": t}
                        attempts.append(attempt)
                        item["current_included"] = attempt
                        backlog["awaiting_inclusion"] -= 1
                        backlog["awaiting_finality"] += 1
                    elif kind == "finalized":
                        if "current_included" not in item:
                            raise ValueError("finality before inclusion")
                        item["current_included"]["finalized"] = t
                        backlog["awaiting_finality"] -= 1
                    if kind != "included":
                        item[kind] = t
                counts[kind] += 1
            elif kind == "reorged":
                ident = label(row, "id")
                if ident not in work or "current_included" not in work[ident]:
                    raise ValueError("reorg without inclusion")
                item = work[ident]
                if "finalized" in item:
                    raise ValueError("reorg after finality")
                item.pop("current_included")["reorged"] = t
                backlog["awaiting_finality"] -= 1
                backlog["awaiting_inclusion"] += 1
                counts[kind] += 1
            elif kind in BLOCK_STAGES or kind == "block_reorged":
                ident = label(row, "id")
                if kind == "block_seen":
                    if ident in blocks:
                        raise ValueError("duplicate block id")
                    blocks[ident] = {kind: t, "height": integer(row, "height")}
                    backlog["blocks_awaiting_decision"] += 1
                    backlog["blocks_awaiting_fin"] += 1
                else:
                    if ident not in blocks:
                        raise ValueError("unknown block id")
                    block = blocks[ident]
                    if kind in block or "block_reorged" in block:
                        raise ValueError("duplicate or reorged block stage")
                    if kind == "block_decided":
                        if "block_fin" in block:
                            raise ValueError("decision after fin")
                        backlog["blocks_awaiting_decision"] -= 1
                    elif kind == "block_fin":
                        backlog["blocks_awaiting_fin"] -= 1
                        if "block_decided" not in block:
                            backlog["blocks_awaiting_decision"] -= 1
                    else:
                        if "block_fin" in block:
                            raise ValueError("block reorg after fin")
                        backlog["blocks_awaiting_fin"] -= 1
                        if "block_decided" not in block:
                            backlog["blocks_awaiting_decision"] -= 1
                    block[kind] = t
                counts[kind] += 1
            elif kind == "halted":
                if halt is not None:
                    raise ValueError("duplicate halt")
                halt = t
                counts[kind] += 1
            elif kind == "tip_gap":
                node = label(row, "node")
                gaps.setdefault(node, []).append((t, integer(row, "gap_blocks")))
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
    stages = {f"{begin}_to_{finish}": paired(work.values(), begin, finish, last)
              for begin, finish in PAIRS}
    stages["included_to_finalized"] = paired(
        attempts, "included", "finalized", last, "reorged")
    block_stages = {f"{begin}_to_{finish}": paired(
        blocks.values(), begin, finish, last,
        ("block_reorged", "block_fin") if finish == "block_decided" else "block_reorged")
        for begin, finish in BLOCK_PAIRS}
    backlog_ages = {
        "awaiting_inclusion": [last - item["submitted"] for item in work.values()
                               if "current_included" not in item and "finalized" not in item],
        "awaiting_finality": [last - item["current_included"]["included"]
                              for item in work.values() if "current_included" in item
                              and "finalized" not in item],
        "blocks_awaiting_decision": [last - block["block_seen"]
                                     for block in blocks.values() if "block_decided" not in block
                                     and "block_fin" not in block and "block_reorged" not in block],
        "blocks_awaiting_fin": [last - block["block_seen"] for block in blocks.values()
                                if "block_fin" not in block and "block_reorged" not in block],
    }
    backlog["age_at_end_ns"] = {key: distribution(values)
                                 for key, values in backlog_ages.items()}
    backlog["peak"] = peaks
    gap_summary = {node: {"samples": len(samples), "last_blocks": samples[-1][1],
                          "peak_blocks": max(gap for _, gap in samples)}
                   for node, samples in sorted(gaps.items())}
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
                                 for key in STAGES + BLOCK_STAGES},
            "stages": stages, "block_stages": block_stages,
            "backlog_at_end": backlog, "tip_gap": gap_summary,
            "halted_at_ns": halt, "recovery": recovery, "resources": resource_summary}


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
