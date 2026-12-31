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
MAX_U64 = (1 << 64) - 1
WORKLOAD_FIELDS = ("roster_size", "arrival_milli_per_s", "outage_ns",
                   "bandwidth_bytes_per_s", "competing_milli_per_s",
                   "starting_gap_blocks")
FIELDS = {
    "start": {"type", "t_ns", "synthetic", "source", "run_id", "build", "repeat", "workload"},
    "end": {"type", "t_ns"},
    **{stage: {"type", "t_ns", "id"} for stage in STAGES + ("reorged",)},
    "block_seen": {"type", "t_ns", "id", "height"},
    **{stage: {"type", "t_ns", "id"} for stage in BLOCK_STAGES[1:] + ("block_reorged",)},
    "tip_gap": {"type", "t_ns", "node", "gap_blocks"},
    "halted": {"type", "t_ns"},
    **{stage: {"type", "t_ns"} for stage in
       ("disconnected", "reconnected", "safe_voting", "converged")},
    "resource": {"type", "t_ns", "node", *COUNTERS, *GAUGES},
    "traffic": {"type", "t_ns", "node", "direction", "class", "outcome",
                "retry", "wire_bytes", "payload_bytes"},
    "operation": {"type", "t_ns", "node", "name", "outcome", "cache", "count", "cpu_ns"},
}


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON field {key}")
        result[key] = value
    return result


def nonfinite(_value):
    raise ValueError("nonfinite JSON value")


def integer(row, key):
    value = row.get(key)
    if type(value) is not int or not 0 <= value <= MAX_U64:
        raise ValueError(f"{key} must be an unsigned 64-bit integer")
    return value


def label(row, key):
    value = row.get(key)
    if not isinstance(value, str) or not value:
        raise ValueError(f"{key} must be a nonempty string")
    return value


def run_metadata(row):
    keys = ("run_id", "build", "repeat", "workload")
    if not any(key in row for key in keys):
        return None  # legacy ingestion example; not eligible for run comparisons
    workload = row.get("workload")
    if not isinstance(workload, dict) or set(workload) != set(WORKLOAD_FIELDS):
        raise ValueError("workload must have exactly the documented numeric fields")
    values = {key: integer(workload, key) for key in WORKLOAD_FIELDS}
    if values["roster_size"] == 0 or values["bandwidth_bytes_per_s"] == 0:
        raise ValueError("roster and bandwidth must be positive")
    return {"run_id": label(row, "run_id"), "build": label(row, "build"),
            "repeat": integer(row, "repeat"), "workload": values}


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
    traffic, operations = {}, {}
    counts = Counter()
    backlog = {"awaiting_inclusion": 0, "awaiting_finality": 0,
               "blocks_awaiting_decision": 0, "blocks_awaiting_fin": 0}
    peaks = dict(backlog)
    halt = None
    first = last = previous = None
    metadata = None

    for line_no, raw in enumerate(lines, 1):
        try:
            row = json.loads(raw, object_pairs_hook=unique_object, parse_constant=nonfinite)
            if not isinstance(row, dict):
                raise ValueError("record must be an object")
            kind = label(row, "type")
            if kind not in FIELDS:
                raise ValueError(f"unknown event type {kind}")
            unexpected = row.keys() - FIELDS[kind]
            if unexpected:
                raise ValueError(f"unexpected fields in {kind}: {', '.join(sorted(unexpected))}")
            t = integer(row, "t_ns")
            if previous is not None and t < previous:
                raise ValueError("timestamps decreased")
            if last is not None:
                raise ValueError("record after end")
            if metadata is None:
                if kind != "start" or type(row.get("synthetic")) is not bool:
                    raise ValueError("first record must be start with synthetic boolean")
                metadata = {"synthetic": row["synthetic"], "source": label(row, "source"),
                            "run": run_metadata(row)}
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
                counts[kind] += 1
            elif kind in ("disconnected", "reconnected", "safe_voting", "converged"):
                if kind in milestones:
                    raise ValueError("duplicate recovery milestone")
                if kind == "disconnected" and "reconnected" in milestones:
                    raise ValueError("disconnect after reconnect")
                # Catch-up may finish before signing state is safe to use.
                # Neither milestone proves the other.
                # Disconnection is optional when the outage lies before start.
                prerequisite = {"safe_voting": "reconnected", "converged": "reconnected"}.get(kind)
                if prerequisite and prerequisite not in milestones:
                    raise ValueError(f"{kind} before {prerequisite}")
                milestones[kind] = t
                counts[kind] += 1
            elif kind == "resource":
                node = label(row, "node")
                sample = {key: integer(row, key) for key in COUNTERS + GAUGES}
                history = resources.setdefault(node, [])
                if history and any(sample[key] < history[-1][1][key] for key in COUNTERS):
                    raise ValueError("resource counter decreased")
                history.append((t, sample))
                counts[kind] += 1
            elif kind == "traffic":
                node = label(row, "node")
                direction = label(row, "direction")
                outcome = label(row, "outcome")
                if direction not in ("rx", "tx") or (direction == "tx") != (outcome == "sent"):
                    raise ValueError("traffic direction/outcome must be tx/sent or rx/accepted|rejected|duplicate")
                if direction == "rx" and outcome not in ("accepted", "rejected", "duplicate"):
                    raise ValueError("unknown traffic outcome")
                retry = row.get("retry")
                if type(retry) is not bool:
                    raise ValueError("retry must be boolean")
                wire, payload = integer(row, "wire_bytes"), integer(row, "payload_bytes")
                if payload > wire:
                    raise ValueError("payload exceeds wire bytes")
                key = (node, direction, label(row, "class"), outcome, retry)
                entry = traffic.setdefault(key, {"messages": 0, "wire_bytes": 0,
                                                 "payload_bytes": 0})
                entry["messages"] += 1
                entry["wire_bytes"] += wire
                entry["payload_bytes"] += payload
                counts[kind] += 1
            elif kind == "operation":
                node, name = label(row, "node"), label(row, "name")
                outcome, cache = label(row, "outcome"), label(row, "cache")
                if outcome not in ("accepted", "rejected", "duplicate"):
                    raise ValueError("unknown operation outcome")
                if cache not in ("hit", "miss", "bypass"):
                    raise ValueError("unknown cache outcome")
                count = integer(row, "count")
                if count == 0:
                    raise ValueError("operation count must be positive")
                cpu = integer(row, "cpu_ns")
                key = (node, name, outcome, cache)
                entry = operations.setdefault(key, {"count": 0, "cpu_ns": 0})
                entry["count"] += count
                entry["cpu_ns"] += cpu
                counts[kind] += 1
            else:
                raise ValueError(f"unhandled event type {kind}")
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
        span = end_t - start_t
        resource_summary[node] = {
            "samples": len(history), "sample_span_ns": span,
            "window_coverage_fraction": span / duration,
            **{f"{key}_delta": end[key] - start[key] for key in COUNTERS},
            **{f"{key}_per_s_sample_span": (end[key] - start[key]) * 1_000_000_000 / span
               if span else None for key in COUNTERS},
            "rss_bytes_peak": max(sample["rss_bytes"] for _, sample in history),
        }
    traffic_summary = [dict(node=node, direction=direction, message_class=message_class,
                            outcome=outcome, retry=retry, **totals)
                       for (node, direction, message_class, outcome, retry), totals
                       in sorted(traffic.items())]
    operations_summary = [dict(node=node, name=name, outcome=outcome, cache=cache,
                               **totals)
                          for (node, name, outcome, cache), totals
                          in sorted(operations.items())]
    def traffic_sums(rows):
        return {direction: {"messages": sum(row["messages"] for row in rows
                                             if row["direction"] == direction),
                            "wire_bytes": sum(row["wire_bytes"] for row in rows
                                              if row["direction"] == direction)}
                for direction in ("rx", "tx")}

    traffic_totals = traffic_sums(traffic_summary)
    traffic_by_node = {node: traffic_sums([row for row in traffic_summary
                                          if row["node"] == node])
                       for node in sorted({row["node"] for row in traffic_summary})}
    traffic_by_class = {message_class: traffic_sums([row for row in traffic_summary
                                                     if row["message_class"] == message_class])
                        for message_class in sorted({row["message_class"] for row in traffic_summary})}
    recovery = {key: milestones.get(key) for key in
                ("disconnected", "reconnected", "safe_voting", "converged")}
    recovery["disconnect_to_reconnect_ns"] = (
        milestones["reconnected"] - milestones["disconnected"]
        if "disconnected" in milestones and "reconnected" in milestones else None)
    recovery["disconnect_outstanding_age_ns"] = (
        last - milestones["disconnected"]
        if "disconnected" in milestones and "reconnected" not in milestones else None)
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
            "halted_at_ns": halt, "recovery": recovery, "resources": resource_summary,
            "traffic": traffic_summary, "traffic_totals": traffic_totals,
            "traffic_by_node": traffic_by_node, "traffic_by_class": traffic_by_class,
            "operations": operations_summary}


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
