"""Check the wallet rules and replay one Zebra fork through the in-process RPC table."""

import argparse
import json
from pathlib import Path
import re
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec"
MODULES = (SPEC / "Wallet.tla", SPEC / "Finality.tla")
MODELS, TRACES = HERE / "models", HERE / "traces"
STORAGE = HERE.parents[1] / "fork_choice/traces"
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(STORAGE))
from checks import expect, scene, tla, tlc
from harness_observations import ordered_observations
from traces.wallet import wallet_rows

TEST = "wallet_views_across_reorg"


def check_rows(rows):
    return tlc(TRACES / "WalletReplay.tla", TRACES / "WalletReplay.cfg",
               *MODULES, records=list(map(tla, rows)))


def check_storage(rows):
    return tlc(STORAGE / "StorageReplay.tla", STORAGE / "L2.cfg", SPEC / "Finality.tla",
               records=list(map(tla, rows)))


def check_capture(wallet, finality, storage, *, workload=None):
    if workload is not None:
        contract(wallet, *workload)
    rows, durable = wallet_rows(wallet, finality, storage)
    expect(check_storage(durable), "L2 before notification", states=len(durable))
    expect(check_rows(rows), "Wallet RPC results", states=len(rows))
    return rows, durable


def rpc_inputs(log):
    clean = re.sub(r"\x1b\[[0-9;]*m", "", log)
    return [(method, json.loads(args)) for method, args in re.findall(
        r"^ +P +CALL_RPC \((\w+) (.+)\)$", clean, re.M
    )]


def rpc_effects(log, timing):
    rows, restarts = ordered_observations(timing, log, "crosslink_" + TEST)
    actual = [row for row in rows if row["kind"] == "CALL_RPC"]
    expected = rpc_inputs(log)
    if restarts or not expected or len(actual) != len(expected):
        raise ValueError("incomplete wallet RPC witness")
    replies = []
    for (method, args), row in zip(expected, actual, strict=True):
        prefix = f"CALL_RPC {method}: result "
        message = row["message"] or ""
        if row["accepted"] is not True or row["should_fail"] or not message.startswith(prefix):
            raise ValueError("wallet witness lacks a successful RPC response")
        reply = json.loads(message[len(prefix):])
        if method == "getblockheader":
            reply = [reply[key] for key in ("hash", "height", "confirmations")]
        replies.append((method, args, reply))
    verdicts = [(row["index"], row["kind"], row["accepted"], row["should_fail"]) for row in rows]
    return verdicts, replies


def trace_replies(wallet):
    decoder = json.JSONDecoder()
    replies = []
    for line in wallet.splitlines():
        if line.startswith("Rpc "):
            _, method, data = line.split(" ", 2)
            args, end = decoder.raw_decode(data)
            replies.append((method, args, json.loads(data[end:])))
    return replies


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def contract(wallet, log, timing=None):
    """Each successful harness request needs a response in order, including repeated reads."""
    sent = rpc_inputs(log)
    captured = trace_replies(wallet)
    if not sent or sent != [(method, args) for method, args, _ in captured]:
        raise ValueError("wallet capture differs from the RPC workload")
    if timing is not None and canonical(captured) != canonical(rpc_effects(log, timing)[1]):
        raise ValueError("wallet probes differ from actual RPC responses")


def compare_modes(on, off, failed):
    modes = ("on", "off", "open-failure")
    effects = []
    for capture, mode in zip((on, off, failed), modes, strict=True):
        timing = capture["timing"]
        if json.loads(timing.splitlines()[-1]).get("run") != f"wallet-trace-{mode}":
            raise ValueError(f"missing wallet recorder mode {mode}")
        effects.append(canonical(rpc_effects(capture["log"], timing)))
    if not effects[0] == effects[1] == effects[2]:
        raise ValueError("wallet RPC verdict or response changed with recorder mode")
    if failed["log"].count("cannot open trace") != 1 or "WALLET_TRACE" not in failed["log"]:
        raise ValueError("missing wallet recorder-open failure")
    for key in ("BFT_FINALITY_TRACE", "FIN_TRACE"):
        if not on[key] == off[key] == failed[key]:
            raise ValueError(f"wallet recorder mode changed {key} observations")
    print("P110 wallet audit matched RPC effects and writer captures across three recorder modes.")


def node():
    channels = ("WALLET_TRACE", "BFT_FINALITY_TRACE", "FIN_TRACE")
    data, off, failed = [
        scene(TEST, *channels, capture_log=True, run_id=f"wallet-trace-{mode}",
              recorder_modes={} if mode == "on" else {"WALLET_TRACE": mode})
        for mode in ("on", "off", "open-failure")
    ]
    audit_node(data, off, failed)


def audit_node(data, off, failed):
    wallet = data["WALLET_TRACE"]
    contract(wallet, data["log"], data["timing"])
    compare_modes(data, off, failed)
    lines = wallet.splitlines(keepends=True)
    first = next(index for index, line in enumerate(lines) if line.startswith("Rpc "))
    # Removing a complete ordinary lookup leaves parseable state and RPC rows.
    # Only the independent workload proves that the missing lookup happened.
    absent_tx = next(index for index, line in enumerate(lines)
                     if line.startswith(f"Tx {'ab' * 32} "))
    if not lines[absent_tx + 1].startswith("Rpc get_tfl_tx_finality_from_hash "):
        raise ValueError("missing the ordinary unknown-transaction lookup")
    omitted = lines[:absent_tx] + lines[absent_tx + 2:]
    truncated = wallet_rows("".join(omitted), data["BFT_FINALITY_TRACE"], data["FIN_TRACE"])[0]
    if len(truncated) != len(trace_replies(wallet)) - 1:
        raise ValueError("complete-lookup omission did not leave a parseable partial trace")
    wrong_result = re.sub(r' "[0-9a-f]{64}"\n$', ' "' + "0" * 64 + '"\n', lines[first])
    if wrong_result == lines[first]:
        raise ValueError("the first RPC is no longer a best hash")
    faults = (
        lines[:first] + lines[first + 1:],
        lines[:first] + lines[first:first + 1] + lines[first:],
        lines[:first] + [wrong_result] + lines[first + 1:],
        omitted,
    )
    for bad in faults:
        try:
            contract("".join(bad), data["log"], data["timing"])
        except ValueError:
            continue
        raise ValueError("a missing, repeated or misleading RPC probe passed workload comparison")
    rows, durable = check_capture(wallet, data["BFT_FINALITY_TRACE"], data["FIN_TRACE"])
    txs = [r for r in rows if r["kind"] == "Tx" and not r["notify"]]
    blocks = [r for r in rows if r["kind"] == "Block"]
    lost = [r for r in txs if r["query"] == txs[0]["query"]]
    shared = [r for r in txs if len(r["blocks"]) == 2]
    left = next(r for r in blocks if r["query"] in lost[-1]["blocks"] and r["position"])
    right = next(r for r in blocks if r["query"] == r["marker"])
    if ([r["reply"] for r in lost] != ["NoBlock", "Confirmed", "NoBlock"]
            or [r["reply"] for r in shared] != ["Confirmed", "Final"]
            or shared[0]["position"] == shared[1]["position"]
            or left["position"] != right["position"] or left["query"] == right["query"]
            or not any(r["reply"] == "OffBest" and r["query"] == left["query"] for r in blocks)
            or {r["kind"] for r in rows if r.get("notify")} != {"Block", "Tx"}):
        raise ValueError("missing the same-height reorg, shared transaction or notification")

    def reject(label, r, invariant="ObservedWL1", **changes):
        expect(check_rows([dict(r, **changes)]), label, violation=invariant)

    reject("Old inclusion with the new marker", lost[1], "ObservedWL2", marker=right["marker"])
    reject("New tip with old marker", right, "ObservedWL2", marker="-")
    reject("Confirmed is final", left, "ObservedWL3", reply="Final", answer="Final")
    reject("Mempool is mined", lost[0], reply="Confirmed")
    reject("RPC drops finality", right, reply="Confirmed")
    reject("Wrong branch's transaction height", shared[1], position=shared[0]["position"])
    reject("Wrong transaction confirmation count", shared[0], depth=0)
    header = next(r for r in rows if r["kind"] == "Header" and r["depth"] > 1)
    reject("Tip has zero confirmations", header, depth=header["depth"] - 1)
    tip = next(r for r in rows if r["kind"] == "FinalTip" and r["hash"] != "-")
    reject("Same-height sibling as final tip", tip, hash=left["query"])
    expect(check_storage([dict(r, event="Written") if r["event"] == "Synced" else r
                          for r in durable]), "Unsynced report", violation="ObservedL2")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--node", action="store_true", help="also run and mutate a live node trace")
    mode.add_argument("--loopback", type=Path, metavar="ZEBRAD",
                      help="check ordinary authenticated HTTP on an isolated Regtest with this binary")
    mode.add_argument("--replay", type=Path, nargs=3,
                      metavar=("WALLET_TRACE", "BFT_FINALITY_TRACE", "FIN_TRACE"))
    parser.add_argument("--workload", type=Path, nargs=2, metavar=("HARNESS_LOG", "TIMING_JSONL"),
                        help="require the actual ordered RPC workload and replies during replay")
    args = parser.parse_args()
    if args.workload and not args.replay:
        parser.error("--workload requires --replay")
    if args.loopback:
        from loopback import audit_loopback
        with TemporaryDirectory(prefix="wallet-loopback-") as directory:
            audit_loopback(args.loopback, Path(directory))
        return
    if args.replay:
        workload = tuple(p.read_text(encoding="utf-8") for p in args.workload) if args.workload else None
        check_capture(*(p.read_text(encoding="utf-8") for p in args.replay), workload=workload)
        if workload is None:
            print("Checked captured rows. A paired harness log and timing file are required for workload completeness.")
        return
    for name, states in (("WalletCases", 2100), ("WalletReads", 240)):
        expect(tlc(MODELS / f"{name}.tla", MODELS / f"{name}.cfg", *MODULES), name, states=states)
    for name, violation in (("SplitView", "Coherent"), ("FalseFinal", "NoFalseFinal")):
        expect(tlc(MODELS / "WalletReads.tla", MODELS / f"{name}.cfg", *MODULES),
               name, violation=violation)
    if args.node:
        node()


if __name__ == "__main__":
    main()
