"""Check the wallet rules and replay one Zebra fork through the in-process RPC table."""

import argparse
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec"
MODULES = (SPEC / "Wallet.tla", SPEC / "Finality.tla")
MODELS, TRACES = HERE / "models", HERE / "traces"
STORAGE = HERE.parents[1] / "fork_choice/traces"
sys.path.insert(0, str(HERE.parent))
from checks import expect, scene, tla, tlc
from traces.wallet import wallet_rows


def check_rows(rows):
    return tlc(TRACES / "WalletReplay.tla", TRACES / "WalletReplay.cfg",
               *MODULES, records=list(map(tla, rows)))


def check_storage(rows):
    return tlc(STORAGE / "StorageReplay.tla", STORAGE / "L2.cfg", SPEC / "Finality.tla",
               records=list(map(tla, rows)))


def check_capture(wallet, finality, storage):
    rows, durable = wallet_rows(wallet, finality, storage)
    expect(check_storage(durable), "L2 before notification", states=len(durable))
    expect(check_rows(rows), "Wallet RPC results", states=len(rows))
    return rows, durable


def contract(wallet, log):
    """Each successful harness request needs a response in order, including repeated reads."""
    sent = re.findall(r" P +CALL_RPC \((\w+ \[.*?\])\)", log)
    captured = re.findall(r"^Rpc (\w+ \[.*?\]) ", wallet, re.M)
    if not sent or sent != captured:
        raise ValueError("wallet capture differs from the RPC workload")


def node():
    data = scene("wallet_views_across_reorg", "WALLET_TRACE", "BFT_FINALITY_TRACE",
                 "FIN_TRACE", capture_log=True)
    wallet = data["WALLET_TRACE"]
    contract(wallet, data["log"])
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
    mode.add_argument("--replay", type=Path, nargs=3,
                      metavar=("WALLET_TRACE", "BFT_FINALITY_TRACE", "FIN_TRACE"))
    args = parser.parse_args()
    if args.replay:
        check_capture(*(p.read_text(encoding="utf-8") for p in args.replay))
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
