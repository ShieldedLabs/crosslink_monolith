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

CASE = "wallet_notification_via_http_tracks_finality_publication"
HASH = r"[0-9a-f]{64}"
CHANNELS = ("FORK_TRACE", "BLOCK_STATUS_TRACE", "FIN_TRACE", "WALLET_TRACE")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def project(capture):
    log, timing = capture["log"], capture["timing"]
    manifest = re.findall(rf"^WalletNotify Candidate ({HASH})$", log, re.M)
    require(len(manifest) == 1, "missing notification identity")
    query = manifest[0]
    instructions, restarts = ordered_observations(timing, log, "crosslink_" + CASE)
    require(not restarts, "unexpected notification restart")
    calls = [row for row in instructions if row["kind"] == "HTTP_NOTIFY"]
    require(len(calls) == 4, "missing or duplicate HTTP observation")
    expected = [f"HTTP_NOTIFY {phase} {query}" for phase in ("started", "pending", "pending")]
    require([row["message"] for row in calls[:3]] == expected,
            "notification did not remain pending through the decision")
    prefix = f"HTTP_NOTIFY finalized {query} "
    require((calls[-1]["message"] or "").startswith(prefix), "missing final HTTP response")
    reply = json.loads(calls[-1]["message"][len(prefix):])
    require(reply == {"jsonrpc": "2.0", "id": 1, "result": "Finalized"},
            "incorrect authenticated HTTP result")
    require(all(row["accepted"] is True and row["should_fail"] is False for row in calls),
            "HTTP harness check failed")
    decisions = [row for row in instructions if row["kind"] == "LOAD_POS"]
    require(len(decisions) == 1 and decisions[0]["accepted"] is True, "missing accepted decision")
    require(calls[1]["index"] < decisions[0]["index"] < calls[2]["index"],
            "decision is outside the two pending observations")
    watches = [row for row in instructions if row["kind"] == "FIN_WATCH"]
    require(len(watches) == 3 and all(row["accepted"] is True for row in watches),
            "missing finality watch observations")
    require(watches[0]["index"] < calls[0]["index"] < watches[1]["index"]
            < calls[2]["index"] < watches[2]["index"] < calls[3]["index"],
            "HTTP and finality watch observations are out of order")
    _, _, commits = check_admissions(capture["FORK_TRACE"], log)
    writer = transitions(capture["FORK_TRACE"], "S1")
    require(writer[-2]["fin"] == "-" and writer[-1]["fin"] == query,
            "expected the final admitted block to publish the requested marker")
    reads = status_rows(writer, capture["BLOCK_STATUS_TRACE"])
    require([(row["query"], row["answer"]) for row in reads]
            == [(query, "NotYetFinalized"), (query, "NotYetFinalized"), (query, "Finalized")],
            "status reads differ from the requested pending and final states")
    require(query in reads[-1]["finalized"], "HTTP result lacks finalized ancestry")
    wallet = capture["WALLET_TRACE"].splitlines()
    require(wallet and wallet[0] == "Wallet 1", "missing wallet observation header")
    wallet_reads = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Block ")]
    require(len(wallet_reads) == 3 and all(row[1] == query for _, row in wallet_reads),
            "wallet reads name a different notification")
    require([row[-1] for _, row in wallet_reads] == ["NotYetFinalized", "NotYetFinalized", "Finalized"],
            "wallet observations differ from the HTTP notification states")
    wallet_commits = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Commit ")]
    require([(row[1], row[2]) for _, row in wallet_commits]
            == [(child, parent) for _, child, parent in commits], "wallet and writer admissions differ")
    require(wallet_reads[1][0] < wallet_commits[-1][0] < wallet_reads[2][0],
            "the HTTP status reads do not span the finality publication")
    durable = storage_rows(capture["FIN_TRACE"])
    require([row["event"] for row in durable] == ["Load", "Synced", "Cache", "Notify"]
            and durable[0]["marker"] == "-"
            and all(row["marker"].endswith(":" + query) for row in durable[1:]),
            "missing exact write, cache and notification sequence")
    return query, calls, reads


def controls(capture):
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
            project(bad)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted control: " + label)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.capture:
        capture = {key: (args.capture / (key + ".txt")).read_text()
                   for key in (*CHANNELS, "log", "timing")}
    else:
        capture = scene(CASE, *CHANNELS, capture_log=True, run_id="wallet_http")
    if args.output:
        args.output.mkdir(parents=True, exist_ok=True)
        for key, text in capture.items():
            (args.output / (key + ".txt")).write_text(text)
    query, calls, reads = project(capture)
    expect(replay(capture["FORK_TRACE"], "S1", status=capture["BLOCK_STATUS_TRACE"]),
           "HTTP notification state reads", states=len(reads))
    expect(replay(capture["FIN_TRACE"], "L2"), "durable publication before HTTP completion")
    controls(capture)
    print(f"Matched {len(calls)} HTTP observations for {query} across real finality publication")


if __name__ == "__main__":
    main()
