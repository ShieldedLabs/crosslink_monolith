"""P-099: check bounded epoch observations against MovingTarget's accounting.

This compares *completed, observed* verification to arrivals and gap changes.
It never estimates the unobserved Service constant or establishes availability,
coherent-prefix identity, bounded capacity, fairness or convergence guarantees.
"""

import argparse
import json
from pathlib import Path

from measure import integer, label, nonfinite, unique_object


START = {"type", "t_ns", "synthetic", "source", "build", "run_id",
         "expected_epochs", "initial_tip", "initial_verified", "initial_gap"}
EPOCH = {"type", "epoch", "t_ns", "availability"}
COMPLETE = EPOCH | {"arrivals", "verified_increment", "tip", "verified", "gap"}
END = {"type", "t_ns"}


def fields(row, required):
    if set(row) != required:
        raise ValueError(f"expected fields {', '.join(sorted(required))}")


def check(lines):
    """Check one contiguous run; censored epochs have no observed state."""
    start = None
    last_time = last_epoch = 0
    tip = verified = gap = None
    censored = False
    observations = []
    end_time = None
    for line_no, raw in enumerate(lines, 1):
        try:
            row = json.loads(raw, object_pairs_hook=unique_object, parse_constant=nonfinite)
            if not isinstance(row, dict):
                raise ValueError("record must be an object")
            kind = label(row, "type")
            if start is None:
                fields(row, START)
                if kind != "start" or type(row["synthetic"]) is not bool:
                    raise ValueError("first record must be start with synthetic boolean")
                label(row, "source")
                label(row, "build")
                label(row, "run_id")
                last_time = integer(row, "t_ns")
                horizon = integer(row, "expected_epochs")
                if horizon == 0:
                    raise ValueError("expected_epochs must be positive")
                tip = integer(row, "initial_tip")
                verified = integer(row, "initial_verified")
                gap = integer(row, "initial_gap")
                if tip < verified or gap != tip - verified:
                    raise ValueError("incoherent initial tip/verified/gap")
                start = {"synthetic": row["synthetic"], "source": row["source"],
                         "build": row["build"], "run_id": row["run_id"],
                         "initial_tip": tip, "initial_verified": verified,
                         "initial_gap": gap, "expected_epochs": horizon,
                         "start_ns": last_time}
                continue
            if end_time is not None:
                raise ValueError("record after end")
            if kind == "end":
                fields(row, END)
                end_time = integer(row, "t_ns")
                if last_epoch != start["expected_epochs"]:
                    raise ValueError("unmarked or missing epoch before end")
                if end_time != last_time:
                    raise ValueError("end must coincide with final epoch boundary")
                continue
            if kind != "epoch":
                raise ValueError("expected epoch or end")
            epoch = integer(row, "epoch")
            t_ns = integer(row, "t_ns")
            if epoch != last_epoch + 1 or epoch > start["expected_epochs"]:
                raise ValueError("epochs must be contiguous, starting at one")
            if t_ns <= last_time:
                raise ValueError("epoch timestamps must increase")
            status = label(row, "availability")
            if status not in ("available", "unavailable", "censored"):
                raise ValueError("unknown epoch availability")
            if status == "censored":
                fields(row, EPOCH)
                observations.append({"epoch": epoch, "end_ns": t_ns,
                                     "duration_ns": t_ns - last_time,
                                     "availability": status, "arrivals": None,
                                     "observed_completed_service": None,
                                     "tip_before": None if censored else tip, "tip_after": None,
                                     "verified_before": None if censored else verified,
                                     "verified_after": None,
                                     "gap_before": None if censored else gap, "gap_after": None,
                                     "service_capacity": None})
                censored = True
            else:
                fields(row, COMPLETE)
                if censored:
                    raise ValueError("complete epoch after censored state requires a new run")
                arrivals, completed = integer(row, "arrivals"), integer(row, "verified_increment")
                new_tip, new_verified, new_gap = (integer(row, key) for key in
                                                   ("tip", "verified", "gap"))
                if new_tip - tip != arrivals:
                    raise ValueError("tip increment differs from arrivals")
                if new_verified - verified != completed:
                    raise ValueError("verified-prefix increment differs from completed service")
                if new_verified > new_tip or new_gap != new_tip - new_verified:
                    raise ValueError("incoherent verified prefix or observed gap")
                if status == "unavailable" and completed != 0:
                    raise ValueError("unavailable epoch cannot have checked service")
                demand = gap + arrivals
                if completed > demand or new_gap != max(0, demand - completed):
                    raise ValueError("gap differs from moving-tip recurrence")
                observations.append({"epoch": epoch, "end_ns": t_ns,
                                     "duration_ns": t_ns - last_time,
                                     "availability": status, "arrivals": arrivals,
                                     "observed_completed_service": completed,
                                     "tip_before": tip, "tip_after": new_tip,
                                     "verified_before": verified, "verified_after": new_verified,
                                     "gap_before": gap, "gap_after": new_gap,
                                     "gap_change": new_gap - gap,
                                     "queue_drained": new_gap == 0,
                                     "service_capacity": None})
                tip, verified, gap = new_tip, new_verified, new_gap
            last_epoch, last_time = epoch, t_ns
        except (ValueError, TypeError, KeyError) as exc:
            raise ValueError(f"line {line_no}: {exc}") from exc
    if start is None or end_time is None:
        raise ValueError("missing start or end record")
    complete = [row for row in observations if row["availability"] != "censored"]
    return {**start, "end_ns": end_time, "epochs": observations,
            "summary": {"available_epochs": sum(row["availability"] == "available" for row in complete),
                        "unavailable_epochs": sum(row["availability"] == "unavailable" for row in complete),
                        "censored_epochs": len(observations) - len(complete),
                        "observed_arrivals": sum(row["arrivals"] for row in complete),
                        "observed_completed_service": sum(row["observed_completed_service"] for row in complete),
                        "last_observed_gap": gap,
                        "gap_at_end": None if censored else gap,
                        "service_capacity": None},
            "claim": "Observed recurrence only; no Service capacity, available-epoch guarantee, or convergence bound inferred"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="one local epoch JSONL file")
    args = parser.parse_args()
    try:
        with args.input.open(encoding="utf-8") as source:
            result = check(source)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
