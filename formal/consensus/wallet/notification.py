"""Check an authenticated HTTP notification across real finality publication."""

import argparse
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from checks import expect, scene
from contract import check_admissions
from harness_observations import ordered_observations
from replay import replay, storage_rows, transitions
from status import status_rows

CASES = {
    1: "wallet_notification_via_http_tracks_finality_publication",
    2: "wallet_notification_via_http_waits_through_an_earlier_marker",
}
HASH = r"[0-9a-f]{64}"
CHANNELS = ("FORK_TRACE", "BLOCK_STATUS_TRACE", "FIN_TRACE", "WALLET_TRACE")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def project(capture, updates=1):
    log, timing = capture["log"], capture["timing"]
    manifest = re.findall(rf"^WalletNotify Candidate ({HASH})$", log, re.M)
    require(len(manifest) == 1, "missing notification identity")
    query = manifest[0]
    output, _, commits = check_admissions(capture["FORK_TRACE"], log)
    snapshots = re.findall(rf"LOAD_POS \({HASH}, snapshot: ({HASH}), hdrs:", output)
    require(len(snapshots) == updates and len(set(snapshots)) == updates and snapshots[-1] == query,
            "wrong intermediate or final snapshot identity")
    heights = {child: height for height, child, _ in commits}
    markers = [heights[snapshot] + ":" + snapshot for snapshot in snapshots]
    instructions, restarts = ordered_observations(timing, log, "crosslink_" + CASES[updates])
    require(not restarts, "unexpected notification restart")
    calls = [row for row in instructions if row["kind"] == "HTTP_NOTIFY"]
    phases = ["started", "pending"] + ["pending"] * (2 * updates - 1)
    require(len(calls) == 2 + 2 * updates, "missing or duplicate HTTP observation")
    require([row["message"] for row in calls[:-1]]
            == [f"HTTP_NOTIFY {phase} {query}" for phase in phases],
            "notification did not remain pending through the earlier events")
    prefix = f"HTTP_NOTIFY finalized {query} "
    require((calls[-1]["message"] or "").startswith(prefix), "missing final HTTP response")
    reply = json.loads(calls[-1]["message"][len(prefix):])
    require(reply == {"jsonrpc": "2.0", "id": 1, "result": "Finalized"},
            "incorrect authenticated HTTP result")
    require(all(row["accepted"] is True and row["should_fail"] is False for row in calls),
            "HTTP harness check failed")
    decisions = [row for row in instructions if row["kind"] == "LOAD_POS"]
    require(len(decisions) == updates and all(row["accepted"] is True for row in decisions),
            "missing accepted decision")
    watches = [row for row in instructions if row["kind"] == "FIN_WATCH"]
    require(len(watches) == 1 + 2 * updates and all(row["accepted"] is True for row in watches),
            "missing finality watch observations")
    require(watches[0]["message"] == "fin watch: subscribed marker -"
            and watches[0]["index"] < calls[0]["index"], "missing initial watch subscription")
    for i, marker in enumerate(markers):
        unchanged, changed = watches[1 + 2 * i:3 + 2 * i]
        previous = "-" if i == 0 else markers[i - 1]
        require(unchanged["message"] == "fin watch: changed false, marker " + previous
                and changed["message"] == "fin watch: changed true, marker " + marker,
                "watch differs from the independently supplied snapshot")
        order = [calls[1 + 2 * i]["index"], decisions[i]["index"], unchanged["index"],
                 calls[2 + 2 * i]["index"], changed["index"], calls[3 + 2 * i]["index"]]
        require(order == sorted(set(order)), "decision, pending response and publication are out of order")
    writer = transitions(capture["FORK_TRACE"], "S1")
    changes = [row["fin"] for i, row in enumerate(writer) if i and row["fin"] != writer[i - 1]["fin"]]
    require(changes == snapshots, "writer published the wrong finality markers")
    reads = status_rows(writer, capture["BLOCK_STATUS_TRACE"])
    answers = ["NotYetFinalized"] * (updates + 1) + ["Finalized"]
    require([(row["query"], row["answer"]) for row in reads] == [(query, answer) for answer in answers],
            "status reads differ from the pending and final states")
    require(query in reads[-1]["finalized"], "HTTP result lacks finalized ancestry")
    wallet = capture["WALLET_TRACE"].splitlines()
    require(wallet and wallet[0] == "Wallet 1", "missing wallet observation header")
    wallet_reads = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Block ")]
    require(len(wallet_reads) == len(answers) and all(row[1] == query for _, row in wallet_reads)
            and [row[-1] for _, row in wallet_reads] == answers,
            "wallet observations differ from the HTTP notification states")
    wallet_commits = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Commit ")]
    require([(row[1], row[2]) for _, row in wallet_commits]
            == [(child, parent) for _, child, parent in commits], "wallet and writer admissions differ")
    # Each marker wakes the request for a new real status read. Intermediate markers
    # leave it pending, and the target marker permits the final response.
    for i in range(updates):
        commit = wallet_commits[-updates + i][0]
        require(wallet_reads[1 + i][0] < commit < wallet_reads[2 + i][0],
                "HTTP status reads do not span each finality publication")
    durable = storage_rows(capture["FIN_TRACE"])
    expected = [("Load", "-")]
    for marker in markers:
        expected.extend((event, marker) for event in ("Synced", "Cache", "Notify"))
    require([(row["event"], row["marker"]) for row in durable] == expected,
            "missing exact synced write, cache and notification sequence")
    return query, calls, reads


def controls(capture, updates=1):
    changes = [
        ("wrong final HTTP answer", "timing", json.dumps('"result":"Finalized"')[1:-1],
         json.dumps('"result":"NotYetFinalized"')[1:-1]),
        ("false pending read", "BLOCK_STATUS_TRACE", "NotYetFinalized", "Finalized"),
        ("missing storage notification", "FIN_TRACE", "Notify", "Cache"),
    ]
    for label, key, before, after in changes:
        require(before in capture[key], "control did not modify its input")
        bad = dict(capture)
        bad[key] = bad[key].replace(before, after)
        try:
            project(bad, updates)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted control: " + label)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--updates", type=int, choices=CASES, default=1)
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.capture:
        capture = {key: (args.capture / (key + ".txt")).read_text()
                   for key in (*CHANNELS, "log", "timing")}
    else:
        capture = scene(CASES[args.updates], *CHANNELS, capture_log=True, run_id="wallet_http")
    if args.output:
        args.output.mkdir(parents=True, exist_ok=True)
        for key, text in capture.items():
            (args.output / (key + ".txt")).write_text(text)
    query, calls, reads = project(capture, args.updates)
    expect(replay(capture["FORK_TRACE"], "S1", status=capture["BLOCK_STATUS_TRACE"]),
           "HTTP notification state reads", states=len(reads))
    expect(replay(capture["FIN_TRACE"], "L2"), "durable publication before HTTP completion")
    controls(capture, args.updates)
    print(f"Matched {len(calls)} HTTP observations for {query} across real finality publication")


if __name__ == "__main__":
    main()
