"""Check verbose getrawtransaction responses against the shared Wallet model.

The regtest notification fixture samples settled views around a mined-height
change. The RPC service test switches between two populated state services
during the call and then samples the replacement view again. Both modes check
the containing hash, mined height, depth, transaction identity and active flag.
"""

import argparse
import json
from pathlib import Path
import re
import subprocess

from check import rpc_inputs
from checks import ROOT, cargo
from verify import rust_tests_passed
from notification import CHANNELS, HASH, REORG_CASE, expect, ordered_observations, project, require, wallet_replay

PREFIX = "CALL_RPC getrawtransaction: result "
SWITCH_TEST = "methods::tests::raw_rpc::verbose_transaction_keeps_one_view_when_state_switches_during_call"


def verbose_observation(query, occurrences, views, reply):
    require(isinstance(reply, dict)
            and all(isinstance(reply.get(key), str) and re.fullmatch(HASH, reply[key])
                    for key in ("txid", "blockhash"))
            and all(type(reply.get(key)) is int and reply[key] >= 0 for key in ("height", "confirmations"))
            and type(reply.get("in_active_chain")) is bool, "invalid verbose transaction fields")
    # Wallet.Position starts at one for genesis, while the public height starts at zero.
    return dict(kind="VerboseTx", query=query, blocks=occurrences, during=views,
                txid=reply["txid"], hash=reply["blockhash"], position=reply["height"] + 1,
                depth=reply["confirmations"], active=reply["in_active_chain"])


def project_responses(capture):
    query, _, reads = project(capture, 2, True, reorg=True)
    inputs = rpc_inputs(capture["log"])
    require(inputs == [("getrawtransaction", [query, 1])] * 3, "wrong verbose transaction request")
    instructions, _ = ordered_observations(capture["timing"], capture["log"], "crosslink_" + REORG_CASE)
    indices = [i for i, instruction in enumerate(instructions) if instruction["kind"] == "CALL_RPC"]
    require(len(indices) == len(reads) == 3, "missing verbose transaction response or state read")
    result = []
    for index, state in zip(indices, reads, strict=True):
        require(index > 0, "verbose transaction request lacks a selected tip")
        tip, response = instructions[index-1:index+1]
        view, = state["during"]
        tip_hash = view["best"][-1]
        tip_height = len(view["best"]) - 1
        require(tip["kind"] == "EXPECT_POW_TIP" and tip["accepted"] is True
                and tip["should_fail"] is False
                and tip["message"] == f'PoW tip: expected Some(block::Hash("{tip_hash}")), actually {tip_hash} @ {tip_height}',
                "response lacks the independently selected chain tip")
        message = response["message"] or ""
        require(response["accepted"] is True and response["should_fail"] is False
                and message.startswith(PREFIX), "missing successful verbose transaction result")
        reply = json.loads(message[len(PREFIX):])
        result.append(verbose_observation(query, state["blocks"], [view], reply))
    return result


def audit(capture):
    rows = project_responses(capture)
    expect(wallet_replay(rows), "verbose transaction responses on selected branches", states=3)
    records = [json.loads(line) for line in capture["timing"].splitlines()]
    calls = [row for row in records if row.get("kind") == "CALL_RPC"]
    old, current = (json.loads(calls[i]["message"][len(PREFIX):]) for i in (0, 2))
    require(old["height"] != current["height"] and old["blockhash"] != current["blockhash"]
            and old["confirmations"] != current["confirmations"], "control requires distinguishable branch results")
    for field in ("height", "blockhash", "confirmations"):
        calls[-1]["message"] = PREFIX + json.dumps(dict(current, **{field: old[field]}))
        timing = "".join(json.dumps(row) + "\n" for row in records)
        mixed = project_responses(dict(capture, timing=timing))
        expect(wallet_replay(mixed), f"mixed verbose transaction {field}", violation="ObservedWL1")
    print("Matched three verbose transaction responses and rejected three mixed-branch controls")


def audit_switch(log):
    require(rust_tests_passed(log, {SWITCH_TEST}, allow_selection=True),
            "missing successful in-flight RPC test")
    manifests = re.findall(r"^WalletSwitch Inputs (.+)$", log, re.M)
    replies = [json.loads(data) for data in re.findall(r"^WalletSwitch Reply (.+)$", log, re.M)]
    require(len(manifests) == 1 and len(replies) == 2, "incomplete view-switch witness")
    fixture = json.loads(manifests[0])
    old, new = fixture["old"], fixture["new"]
    query, blocks = fixture["query"], fixture["occurrences"]
    require(isinstance(old, list) and isinstance(new, list)
            and len(old) == 3 and len(new) == 4 and old[:2] == new[:2]
            and len(set(old + new)) == 5 and blocks == [old[2], new[2]]
            and all(isinstance(value, str) and re.fullmatch(HASH, value) for value in [query, *old, *new]),
            "wrong old and replacement transaction views")
    old_view, new_view = {"best": old}, {"best": new}
    rows = [verbose_observation(query, blocks, views, reply)
            for views, reply in zip(([old_view, new_view], [new_view]), replies, strict=True)]
    expect(wallet_replay(rows), "verbose transaction response during a view switch", states=2)
    mixed = dict(replies[0], blockhash=blocks[1], confirmations=1)
    fault = verbose_observation(query, blocks, [old_view, new_view], mixed)
    expect(wallet_replay([fault]), "new containing hash with old confirmation depth", violation="ObservedWL1")
    print("Matched both RPC responses across one in-flight view switch and rejected the mixed result")


def run_switch(output):
    output.mkdir(parents=True, exist_ok=True)
    log = output / "rpc-switch.log"
    command = cargo("test", "-p", "zebra-rpc", "--lib", "--", SWITCH_TEST, "--exact", "--nocapture")
    with log.open("x", encoding="utf-8") as stream:
        process = subprocess.run(command, cwd=ROOT / "zebra-crosslink", stdout=stream,
                                 stderr=subprocess.STDOUT, timeout=1800)
    require(process.returncode == 0, f"in-flight RPC test failed; see {log}")
    audit_switch(log.read_text(encoding="utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--capture", type=Path, help="replay the recorded notification/reorg node fixture")
    selection.add_argument("--switch-output", type=Path, help="exercise two state services and retain the RPC witness")
    selection.add_argument("--switch-log", type=Path, help="replay an existing view-switch witness")
    args = parser.parse_args()
    if args.switch_log:
        audit_switch(args.switch_log.read_text(encoding="utf-8"))
    elif args.switch_output:
        run_switch(args.switch_output)
    else:
        audit({key: (args.capture / (key + ".txt")).read_text(encoding="utf-8")
               for key in (*CHANNELS, "log", "timing")})
