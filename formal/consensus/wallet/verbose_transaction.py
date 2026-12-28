"""Replay multi-field getrawtransaction responses from the mined-height reorg fixture."""

import argparse
import json
from pathlib import Path
import re

from check import rpc_inputs
from notification import CHANNELS, HASH, REORG_CASE, expect, ordered_observations, project, require, wallet_replay

PREFIX = "CALL_RPC getrawtransaction: result "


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
        require(isinstance(reply, dict)
                and all(isinstance(reply.get(key), str) and re.fullmatch(HASH, reply[key])
                        for key in ("txid", "blockhash"))
                and all(type(reply.get(key)) is int and reply[key] >= 0 for key in ("height", "confirmations"))
                and type(reply.get("in_active_chain")) is bool, "invalid verbose transaction fields")
        result.append(dict(kind="VerboseTx", query=query, blocks=state["blocks"], during=[view],
                           txid=reply["txid"], hash=reply["blockhash"], position=reply["height"] + 1,
                           depth=reply["confirmations"], active=reply["in_active_chain"]))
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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=Path, required=True)
    args = parser.parse_args()
    audit({key: (args.capture / (key + ".txt")).read_text(encoding="utf-8")
           for key in (*CHANNELS, "log", "timing")})
