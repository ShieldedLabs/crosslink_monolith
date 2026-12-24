"""Compare explicitly tagged, bounded local JSONL runs without confidence claims.

All inputs are local files. No external data is fetched or generated.
"""

import argparse
import hashlib
import json
import statistics
from pathlib import Path

from measure import summarize


STAGE_NAMES = ("submitted_to_notified", "submitted_to_included",
               "included_to_finalized", "block_seen_to_block_decided",
               "block_seen_to_block_fin", "block_decided_to_block_fin")
METRIC_NAMES = ("submitted_per_s", "finalized_per_s", "block_fin_per_s",
                "peak_blocks_awaiting_fin", "rx_wire_bytes", "tx_wire_bytes",
                "disconnect_to_reconnect_ns", "disconnect_outstanding_age_ns",
                "reconnect_to_safe_voting_ns", "reconnect_to_convergence_ns",
                "safe_voting_outstanding_age_ns", "convergence_outstanding_age_ns")


def variation(values):
    """Descriptive across-run spread; not an uncertainty or confidence bound."""
    if not values:
        return {"runs": 0, "min": None, "max": None, "mean": None,
                "sample_stddev": None}
    return {"runs": len(values), "min": min(values), "max": max(values),
            "mean": statistics.mean(values),
            "sample_stddev": statistics.stdev(values) if len(values) > 1 else None}


def run_metrics(report):
    recovery = report["recovery"]
    return {
        "submitted_per_s": report["throughput_per_s"]["submitted"],
        "finalized_per_s": report["throughput_per_s"]["finalized"],
        "block_fin_per_s": report["throughput_per_s"]["block_fin"],
        "peak_blocks_awaiting_fin": report["backlog_at_end"]["peak"]["blocks_awaiting_fin"],
        "rx_wire_bytes": report["traffic_totals"]["rx"]["wire_bytes"],
        "tx_wire_bytes": report["traffic_totals"]["tx"]["wire_bytes"],
        "disconnect_to_reconnect_ns": recovery["disconnect_to_reconnect_ns"],
        "disconnect_outstanding_age_ns": recovery["disconnect_outstanding_age_ns"],
        "reconnect_to_safe_voting_ns": recovery["reconnect_to_safe_voting_ns"],
        "reconnect_to_convergence_ns": recovery["reconnect_to_convergence_ns"],
        "safe_voting_outstanding_age_ns": recovery["safe_voting_outstanding_age_ns"],
        "convergence_outstanding_age_ns": recovery["convergence_outstanding_age_ns"],
    }


def compare_files(paths):
    runs = []
    ids = set()
    for path in paths:
        path = Path(path)
        raw = path.read_bytes()
        try:
            report = summarize(raw.decode("utf-8").splitlines())
        except (UnicodeError, ValueError) as exc:
            raise ValueError(f"{path}: {exc}") from exc
        if report["run"] is None:
            raise ValueError(f"{path}: run metadata required for comparison")
        if report["run"]["run_id"] in ids:
            raise ValueError(f"{path}: duplicate run_id {report['run']['run_id']}")
        ids.add(report["run"]["run_id"])
        stages = {name: report["stages" if name in report["stages"] else "block_stages"][name]
                  for name in STAGE_NAMES}
        runs.append({"input_sha256": hashlib.sha256(raw).hexdigest(),
                     "synthetic": report["synthetic"], "source": report["source"],
                     "run": report["run"], "window": report["window"],
                     "metrics": run_metrics(report), "stages": stages,
                     "reconnected": report["recovery"]["reconnected"] is not None})
    if not runs:
        raise ValueError("at least one run is required")
    if len({row["synthetic"] for row in runs}) != 1:
        raise ValueError("cannot mix synthetic fixtures and local observations")
    grouped = {}
    for row in runs:
        run = row["run"]
        key = (run["build"], json.dumps(run["workload"], sort_keys=True))
        group = grouped.setdefault(key, [])
        if run["repeat"] in {prior["run"]["repeat"] for prior in group}:
            raise ValueError(f"duplicate repeat {run['repeat']} for build/workload")
        group.append(row)
    groups = []
    for (build, workload), members in sorted(grouped.items()):
        members.sort(key=lambda row: row["run"]["repeat"])
        metrics = {name: variation([row["metrics"][name] for row in members
                                    if row["metrics"][name] is not None])
                   for name in METRIC_NAMES}
        stages = {}
        for name in STAGE_NAMES:
            rows = [row["stages"][name] for row in members]
            stages[name] = {
                "run_median_ns": variation([stage["observed"]["median_ns"] for stage in rows
                                            if stage["observed"]["count"]]),
                "observed_total": sum(stage["observed"]["count"] for stage in rows),
                "outstanding_total": sum(stage["outstanding_count"] for stage in rows),
                "terminated_total": sum(stage["terminated_count"] for stage in rows),
            }
        groups.append({"build": build, "workload": json.loads(workload),
                       "run_ids": [row["run"]["run_id"] for row in members],
                       "repeats": [row["run"]["repeat"] for row in members],
                       "no_reconnection_runs": sum(not row["reconnected"] for row in members),
                       "metrics": metrics, "stages": stages})
    synthetic = runs[0]["synthetic"]
    return {"synthetic": synthetic,
            "evidence": ("synthetic ingestion fixtures only; not Crosslink performance"
                         if synthetic else "unverified local observations; not production evidence"),
            "uncertainty": "Descriptive across-run variation only; no confidence interval or bound",
            "groups": groups, "runs": runs}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path, nargs="+", help="explicit local JSONL run files")
    args = parser.parse_args()
    try:
        result = compare_files(args.inputs)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
