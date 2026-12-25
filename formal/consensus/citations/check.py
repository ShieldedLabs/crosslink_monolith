"""FC-S020. Cross-check admissions, citation reads and their downstream consumers."""

import argparse
import os
from pathlib import Path
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec"
DEPS = SPEC / "Citation.tla", SPEC / "Finality.tla"
sys.path[:0] = [str(HERE.parent), str(HERE.parent / "wallet")]
from checks import expect, scene, tla, tlc
from observations import readings
from replay import replay, snapshot_rows
from roots import split_pointer
from s2_ledger.traces.ledger import Ledger
from wallet.check import check_capture
import test_roots

SCENES = (
    "pointer_histories_across_reorg_and_restart",
    "wallet_views_across_reorg",
    "withdrawal_uses_its_own_parent",
    "bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back",
)
SIBLINGS, WALLET, FORK, DELAY = SCENES
INPUTS = ("CITATION_TRACE", "BFT_FINALITY_TRACE", "BFT_SNAPSHOT_TRACE")


def check(rows, label, fault=False):
    result = tlc(HERE / "CitationReplay.tla", HERE / "CitationReplay.cfg", *DEPS,
                 records=[tla(row) for row in rows])
    expect(result, label, states=len(rows), violation="ObservedCitation" if fault else None)


def staking(data, stakes, rows):
    ledger = Ledger(data["STAKING_TRACE"], data["BFT_FINALITY_TRACE"])
    if stakes != [(b.hash, b.parent, b.height, b.pointer) for b in ledger.blocks.values()]:
        raise ValueError("stake inputs name a different block or TFC")
    withdrawals = ledger.withdrawals()
    reads = [r for r in rows if r["kind"] == "Withdrawal"]
    if len(reads) != 2 or not reads[0]["result"].isalnum() or reads[1]["result"] != "-":
        raise ValueError("expected the same withdrawal on competing branches")
    for action, read in zip(withdrawals, reads, strict=True):
        answer = [] if read["result"] == "-" else [read["chain"].index(read["result"])]
        if (not action["read"] or action["parent"] != read["chain"]
                or action["candidate"] != answer or action["cited"] != read["raw"]):
            raise ValueError("use the withdrawing block's exact parent")
    path = HERE.parent / "s2_ledger/traces/WithdrawalReplay"
    result = tlc(path.with_suffix(".tla"), path.with_suffix(".cfg"),
                 SPEC / "Staking.tla", SPEC / "Slashing.tla", SPEC / "Finality.tla",
                 records=list(map(tla, withdrawals)))
    expect(result, "withdrawal candidates", states=2)


def siblings(rows, roots):
    first = [r for r in rows if r["kind"] == "Commit" and r["bound"] != "-"][:2]
    a, b = first
    if (a["block"] == b["block"] or a["bound"] == b["bound"]
            or a["bound"].rsplit(":", 1)[0] != b["bound"].rsplit(":", 1)[0]
            or roots.previous[a["block"]] != roots.previous[b["block"]]
            or roots.fin.identity != b["block"] or roots.bft.pointer != a["bound"]
            or (roots.best.tree.count, roots.fin.tree.count, roots.bft.tree.count) != (2, 1, 1)):
        raise ValueError("expected two quorums for one TFC and separate PoW and BFT histories")
    for tip, role, record in ((roots.fin, "PoW", b), (roots.bft, "BFT", a)):
        leaf = split_pointer(record["bound"])[2]
        if tip.tree.root() != test_roots.reference(role, [leaf]):
            raise ValueError("wrong root after reorganization or restart")
    check([dict(b, pointer=a["pointer"])], "substitute another quorum on the same TFC", True)
    check([dict(b, owner=a["block"])], "substitute a sibling with the same height", True)
    restarted = [i for i, row in enumerate(rows) if row["kind"] == "Boot"]
    if len(restarted) != 2 or rows[restarted[-1]]["pointer"] == "-":
        raise ValueError("missing non-null restart")
    if not any(row["kind"] == "Commit" for row in rows[restarted[-1] + 1:]):
        raise ValueError("missing post-restart PoW admission")
    check([dict(rows[restarted[-1]], pointer="-")], "erase a pointer on restart", True)


def snapshot_reader_controls(data):
    raw = data["BFT_SNAPSHOT_TRACE"]
    restored = [row for row in snapshot_rows(raw) if row["event"] == "Restored"]
    if len(restored) < 2 or restored[-2]["firstParent"] == restored[-1]["firstParent"]:
        raise ValueError("need distinct consecutive restored snapshot identities")
    lines = raw.splitlines(keepends=True)
    at = restored[-1]["sequence"] - 1
    for value in ("-", restored[-2]["firstParent"]):
        fields = lines[at].split()
        fields[4] = value
        altered = "".join(lines[:at] + [" ".join(fields) + "\n"] + lines[at + 1:])
        try:
            readings(dict(data, BFT_SNAPSHOT_TRACE=altered))
        except ValueError as error:
            if "snapshot reader differs from the held TFC" not in str(error):
                raise
        else:
            raise ValueError("accepted a missing or stale BFT chain accessor after restart")
    print("Detected an omitted or stale BFT chain accessor at the restored tip.")


def audited_siblings(name, *channels, capture_log):
    from citations import citation_audit
    from citations.history_audit import observations, run_audit
    from citations.history_verify import REGTEST_GENESIS
    parent = Path(os.environ.get("FORMAL_EVIDENCE_DIR", HERE.parents[2] / "zebra-crosslink/target"))
    destination = Path(tempfile.mkdtemp(prefix="fc-s020-audit-", dir=parent)) / "audit"
    run_audit(name, REGTEST_GENESIS, destination, citation_channels=channels)
    on = destination / "on"
    data = {channel: (on / channel).read_text(encoding="utf-8") for channel in channels}
    readout = observations(on, "crosslink_" + name)
    citation_audit.check_citations(data["CITATION_TRACE"], readout, REGTEST_GENESIS)
    citation_audit.controls(data["CITATION_TRACE"], readout, REGTEST_GENESIS)
    data["log"] = (on / "node.log").read_text(encoding="utf-8")
    return data


def nodes(capture=scene, selected_scene=None):
    if selected_scene is not None and selected_scene not in SCENES:
        raise ValueError("unknown citation scenario: " + selected_scene)
    for name, extra in ((SIBLINGS, ()), (WALLET, ("WALLET_TRACE", "FIN_TRACE")),
                        (FORK, ("STAKING_TRACE",)), (DELAY, ())):
        if selected_scene is not None and name != selected_scene:
            continue
        options = {"run_id": "citations-wallet-rpc"} if name == WALLET else {}
        data = capture(name, *INPUTS, *extra, capture_log=True, **options)
        rows, stakes, roots = readings(data)
        check(rows, name)
        if name == SIBLINGS:
            snapshot_reader_controls(data)
            siblings(rows, roots)
            expect(replay(data["BFT_FINALITY_TRACE"], "L1"), "L1 on the winning branch")
        elif name == FORK:
            staking(data, stakes, rows)
        elif name == WALLET:
            check_capture(data["WALLET_TRACE"], data["BFT_FINALITY_TRACE"], data["FIN_TRACE"],
                          workload=(data["log"], data["timing"]))
        elif sum(r["kind"] == "Boot" for r in rows) != 2 or roots.bft.tree.count != 2:
            raise ValueError("missing re-admission and delayed BFT replay")


def controls():
    result = unittest.TextTestRunner().run(unittest.defaultTestLoader.loadTestsFromModule(test_roots))
    if not result.wasSuccessful():
        raise SystemExit(1)
    missing = dict(block="A", bound="first", owner="A", available=False, pointer="?",
                   lookup=True, chain=["G", "A"], snapshot="G", sigma=1, raw="?", result="?")
    known = dict(missing, available=True, pointer="first", raw="G", result="G")
    check([missing, known, dict(known, snapshot="?", raw="?", result="?")], "missing and recovered")
    check([dict(missing, pointer="-", raw="-", result="-")], "treat unavailable as null", True)
    check([dict(known, raw="A")], "change snapshot", True)
    check([dict(known, result="A")], "use the wrong candidate", True)
    check([dict(known, chain=["G", "B"])], "read best in place of parent", True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--model-only", action="store_true")
    modes.add_argument("--node-only", action="store_true")
    modes.add_argument("--controls-only", action="store_true")
    parser.add_argument("--scene", choices=SCENES)
    parser.add_argument("--audit", action="store_true", help="audit citation probes in the sibling restart scene")
    args = parser.parse_args()
    if args.scene and not args.node_only:
        parser.error("--scene requires --node-only")
    if args.audit and (not args.node_only or args.scene != SIBLINGS):
        parser.error("--audit requires the sibling restart scene")
    if not (args.controls_only or args.node_only):
        expect(tlc(HERE / "Reads.tla", HERE / "Reads.cfg", *DEPS), "block citations", states=80)
    if not (args.controls_only or args.model_only):
        nodes(capture=audited_siblings if args.audit else scene, selected_scene=args.scene)
    if not (args.model_only or args.node_only):
        controls()
