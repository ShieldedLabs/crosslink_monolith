"""Generate deterministic TOY JSONL input matrices for parser/comparison tests.

The timing and byte formulas below are arbitrary arithmetic. This is not a
Crosslink simulator, benchmark, model of service or empirical rate estimate.
Never substitute generated numbers for observations from an instrumented node.
"""

import argparse
import itertools
import json
from pathlib import Path


SECOND = 1_000_000_000
END = 25 * SECOND
BUILD = "synthetic-fixture-algebra-v1"


def workloads(smoke=False):
    axes = ((3, 7), (1000, 4000), (SECOND, 5 * SECOND), (200, 800),
            (500, 2500), (2, 8))
    values = [(3, 1000, SECOND, 800, 500, 2),
              (7, 4000, 5 * SECOND, 200, 2500, 8)] if smoke else itertools.product(*axes)
    for roster, arrival, outage, bandwidth, competing, gap in values:
        yield {"roster_size": roster, "arrival_milli_per_s": arrival,
               "outage_ns": outage, "bandwidth_bytes_per_s": bandwidth,
               "competing_milli_per_s": competing, "starting_gap_blocks": gap}


def fixture(workload, repeat):
    """Return deterministic, synthetic-only bytes for one bounded toy run."""
    roster = workload["roster_size"]
    arrival = workload["arrival_milli_per_s"] // 1000
    outage = workload["outage_ns"]
    bandwidth = workload["bandwidth_bytes_per_s"]
    competing = workload["competing_milli_per_s"]
    gap = workload["starting_gap_blocks"]
    tag = (f"toy-r{roster}-a{arrival}-o{outage // SECOND}-b{bandwidth}"
           f"-c{competing}-g{gap}-rep{repeat}")
    rows = []

    def add(kind, t, **fields):
        rows.append({"type": kind, "t_ns": t, **fields})

    add("start", 0, synthetic=True, source="arbitrary toy arithmetic; no node or trace",
        run_id=tag, build=BUILD, repeat=repeat, workload=workload)
    for node in range(roster):
        add("resource", 0, node=f"toy-v{node}", cpu_ns=0, rx_bytes=0,
            tx_bytes=0, rss_bytes=1000 + node)
    for i in range(arrival):
        add("submitted", SECOND + i * (SECOND // 2), id=f"toy-tx{i}")
    add("block_seen", 2 * SECOND, id="toy-block-0", height=10)
    add("notified", 2 * SECOND + SECOND // 2, id="toy-tx0")
    add("included", 3 * SECOND, id="toy-tx0")
    add("block_decided", 4 * SECOND, id="toy-block-0")
    add("block_fin", 6 * SECOND, id="toy-block-0")
    add("finalized", 7 * SECOND, id="toy-tx0")
    if arrival > 1:
        add("block_seen", 5 * SECOND, id="toy-block-1", height=11)
        add("block_decided", 8 * SECOND, id="toy-block-1")
        add("included", 5 * SECOND, id="toy-tx1")
        if repeat % 2:
            add("reorged", 6 * SECOND, id="toy-tx1")
            add("included", 8 * SECOND, id="toy-tx1")
    add("disconnected", 10 * SECOND)
    reconnect = 10 * SECOND + outage
    add("reconnected", reconnect)
    add("tip_gap", reconnect, node="toy-v0", gap_blocks=gap)
    safe = reconnect + 2 * SECOND + roster * (SECOND // 5) + (
        competing // 500) * (SECOND // 10) + repeat * (SECOND // 5)
    # Toy counterexample: a caught-up node can still lack safe signing state.
    suppress_safe = repeat % 2 and roster == 7 and bandwidth == 200 and outage == 5 * SECOND
    if safe < END and not suppress_safe:
        add("safe_voting", safe)
    converge = reconnect + 4 * SECOND + gap * (
        SECOND if bandwidth == 200 else 3 * SECOND // 10) + arrival * (SECOND // 5) + repeat * (SECOND // 4)
    if converge < END:
        add("converged", converge)
        add("tip_gap", converge, node="toy-v0", gap_blocks=0)
    else:
        add("tip_gap", END - SECOND, node="toy-v0", gap_blocks=max(1, gap // 2))
    if arrival > 1 and competing > 500 and repeat % 2:
        add("halted", 22 * SECOND)  # deliberately arbitrary, not a node safety outcome

    for node in range(roster):
        name = f"toy-v{node}"
        for other in range(roster):
            if node == other:
                continue
            add("traffic", 4 * SECOND, node=name, direction="tx", **{"class": "toy-vote"},
                outcome="sent", retry=False, wire_bytes=96, payload_bytes=80)
            add("traffic", 4 * SECOND, node=f"toy-v{other}", direction="rx",
                **{"class": "toy-vote"}, outcome="accepted", retry=False,
                wire_bytes=96, payload_bytes=80)
        add("traffic", reconnect + SECOND, node=name, direction="rx",
            **{"class": "toy-catchup"}, outcome="accepted", retry=False,
            wire_bytes=bandwidth // 2, payload_bytes=bandwidth // 2 - 16)
        if competing > 500:
            add("traffic", 6 * SECOND, node=name, direction="rx",
                **{"class": "toy-proposal"}, outcome="rejected", retry=False,
                wire_bytes=64, payload_bytes=48)
        if repeat % 2:
            add("traffic", 5 * SECOND, node=name, direction="rx",
                **{"class": "toy-vote"}, outcome="duplicate", retry=True,
                wire_bytes=96, payload_bytes=80)
        add("operation", 7 * SECOND, node=name, name="toy-decode", outcome="accepted",
            cache="miss", count=arrival, cpu_ns=arrival * 10)
        add("operation", 7 * SECOND, node=name, name="toy-decode", outcome="duplicate",
            cache="hit", count=1, cpu_ns=2)
        if competing > 500:
            add("operation", 7 * SECOND, node=name, name="toy-verify", outcome="rejected",
                cache="bypass", count=1, cpu_ns=4)

    # Resource counters and individual wire records describe the same toy bytes.
    for node in range(roster):
        name = f"toy-v{node}"
        rx = sum(row["wire_bytes"] for row in rows if row["type"] == "traffic"
                 and row["node"] == name and row["direction"] == "rx")
        tx = sum(row["wire_bytes"] for row in rows if row["type"] == "traffic"
                 and row["node"] == name and row["direction"] == "tx")
        add("resource", END - SECOND, node=name,
            cpu_ns=1000 + arrival * 100 + roster * 10 + repeat * 3,
            rx_bytes=rx, tx_bytes=tx, rss_bytes=1100 + node + arrival)
    add("end", END)
    rows.sort(key=lambda row: row["t_ns"])  # stable sort retains equal-time order
    return ("\n".join(json.dumps(row, sort_keys=True, separators=(",", ":")) for row in rows)
            + "\n").encode("utf-8")


def generate(directory, repeats=2, smoke=False):
    """Write only new files, refusing a nonempty directory or existing paths."""
    if not 1 <= repeats <= 10:
        raise ValueError("repeats must be between 1 and 10")
    directory = Path(directory)
    if directory.exists() and (not directory.is_dir() or any(directory.iterdir())):
        raise ValueError("output directory must be absent or empty")
    directory.mkdir(parents=True, exist_ok=True)
    paths = []
    for workload in workloads(smoke):
        for repeat in range(repeats):
            data = fixture(workload, repeat)
            first = json.loads(data.splitlines()[0])
            path = directory / (first["run_id"] + ".jsonl")
            with path.open("xb") as output:
                output.write(data)
            paths.append(path)
    return paths


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, required=True,
                        help="new or empty local directory for synthetic-only JSONL")
    parser.add_argument("--repeats", type=int, default=2)
    parser.add_argument("--smoke", action="store_true", help="two toy extremes instead of full matrix")
    args = parser.parse_args()
    try:
        paths = generate(args.out_dir, args.repeats, args.smoke)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(f"wrote {len(paths)} synthetic toy input files to {args.out_dir}")


if __name__ == "__main__":
    main()
