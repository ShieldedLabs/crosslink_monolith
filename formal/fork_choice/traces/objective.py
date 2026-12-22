"""Pair S2 observations by exact TFC or block identity across different local markers."""

import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
CONSENSUS = HERE.parents[1] / "consensus"
sys.path.insert(0, str(CONSENSUS))
from checks import expect, scene, tla, tlc
from participation import history
from s2_ledger.traces.ledger import Ledger
from s2_roster.traces.roster import roster_rows

ROSTER = ("roster_source_early_fin", "roster_source_late_fin")
WITHDRAWAL = ("withdrawal_waits_for_finality_from_featurenet_upgrade_4_control",
              "withdrawal_uses_its_own_parent")
CHANNELS = ("BFT_FINALITY_TRACE", "BFT_ROSTER_TRACE", "BFT_SNAPSHOT_TRACE", "STAKING_TRACE")


def balances(state):
    # Compare exact amounts by equality. Decimal strings avoid TLC's integer limit.
    bonds = [(key, str(b.value), b.target, b.status, b.spent, b.created, b.index)
             for key, b in sorted(state.bonds.items())]
    banks = [(key, str(amount)) for key, amount in sorted(state.banks.items())]
    return (bonds, banks, list(map(str, state.pools)))


def block_view(ledger, key):
    b = ledger.blocks[key]
    return dict(kind="Block", input=key, fin=ledger.commits[key]["before"],
                rewards=(str(b.issue), str(b.miner), balances(b.paid)),
                actions=([(a.tx, a.accepted) for a in b.actions], balances(b.after)),
                withdrawals=[(a.tx, a.candidate, a.accepted) for a in b.actions if a.kind == "Withdraw"])


def roster_view(row, event):
    def power(field):
        return [(key, str(weight)) for key, weight in row[field]]

    if event["snapshot"] != row["snapshot"] or row["dropped"] or row["source"] is None:
        raise ValueError("missing live snapshot or mismatched decision")
    return dict(kind="Roster", input=row["tfc"], fin=event["before"], snapshot=row["snapshot"],
                stakes=power("selected"), eligible=power("eligible"), voters=power("active"))


def compare(first, second):
    def read(data):
        writer = data["BFT_FINALITY_TRACE"]
        decisions = [r for r in history(writer) if r["decided"]]
        rosters = roster_rows(data["BFT_ROSTER_TRACE"], data["BFT_SNAPSHOT_TRACE"])
        return Ledger(data["STAKING_TRACE"], writer), list(zip(rosters, decisions, strict=True))

    a, first_rosters = read(first)
    b, second_rosters = read(second)
    if a.rules != b.rules or a.sigma != b.sigma:
        raise ValueError("different network parameters")
    pairs = []
    for (x, p), (y, q) in zip(first_rosters, second_rosters, strict=True):
        if (x["tfc"], x["rules"], x["cap"]) != (y["tfc"], y["rules"], y["cap"]):
            raise ValueError("different TFC history or roster parameters")
        if p["before"] != q["before"]:
            pairs.append(dict(left=roster_view(x, p), right=roster_view(y, q)))

    # The second node also observes a competing chain. Require every block
    # admitted by the control to appear there too, even when it loses.
    for key, event in a.commits.items():
        if key not in b.commits or a.paths[key] != b.paths[key]:
            raise ValueError("missing matching admission or inconsistent ancestry")
        if event["before"] != b.commits[key]["before"]:
            pairs.append(dict(left=block_view(a, key), right=block_view(b, key)))
    if not pairs:
        raise ValueError("no different local markers at matching inputs")
    return pairs


def replay(rows):
    return tlc(HERE / "ObjectiveReplay.tla", HERE / "S2.cfg", CONSENSUS / "spec/Finality.tla",
               records=list(map(tla, rows)))


def check(directory, capture):
    def read(name):
        paths = {key: directory / f"{name}.{key}" for key in CHANNELS}
        if capture:
            traces = scene(name, *CHANNELS)
            for key, path in paths.items():
                path.write_text(traces[key], encoding="utf-8")
        return {k: p.read_text(encoding="utf-8") for k, p in paths.items()}

    if capture:
        directory.mkdir()
    rows = compare(*map(read, ROSTER)) + compare(*map(read, WITHDRAWAL))
    roster, = [r for r in rows if r["left"]["kind"] == "Roster"]
    blocks = [r for r in rows if r["left"]["kind"] == "Block"]
    withdrawal, = [r for r in blocks if r["left"]["withdrawals"]]
    if (len(blocks) != 11 or not roster["left"]["voters"]
            or not any(len(r["left"]["actions"][0]) == 2 for r in blocks)
            or not withdrawal["left"]["withdrawals"][0][1].isdecimal()
            or withdrawal["left"]["rewards"][0] == "0"):
        raise ValueError("missing off-chain roster, staking, withdrawal or issuance comparison")
    expect(replay(rows), "S2 paired TFC and PoW inputs", states=len(rows))
    for pair, field in [(roster, "voters"), (withdrawal, "rewards"), (withdrawal, "actions"),
                        (withdrawal, "withdrawals")]:
        wrong = dict(pair["right"], **{field: []})
        expect(replay([dict(pair, right=wrong)]), f"Different {field}", violation="ObservedS2")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--capture", action="store_true", help="run the four node scenarios first")
    args = parser.parse_args()
    check(args.directory, args.capture)
