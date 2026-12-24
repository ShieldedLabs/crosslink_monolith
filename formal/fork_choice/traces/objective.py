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
WITHDRAWAL = ("withdrawal_waits_for_finality_control",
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


def roster_transient(a, b, first_rosters, second_rosters):
    """Account for the two deliberately different, losing PoW siblings."""
    left, right = list(a.commits), list(b.commits)
    # The harness admits 12 shared blocks, one differently cited transient
    # sibling, then 10 shared blocks. None of the shared blocks may be lost.
    if (len(left) != 23 or len(right) != 23 or left[:12] != right[:12]
            or left[12] == right[12] or left[13:] != right[13:]
            or len(first_rosters) != 4 or len(second_rosters) != 4
            or [i for i, ((_, x), (_, y)) in enumerate(zip(first_rosters, second_rosters))
                if x["before"] != y["before"]] != [3]):
        raise ValueError("roster pair differs outside its transient sibling or final decision")
    x, y = a.commits[left[12]], b.commits[right[12]]
    parent = x["args"][1]
    path = a.paths[parent]
    if (left[12] in b.commits or right[12] in a.commits
            or y["args"][1] != parent or a.paths[left[12]][:-1] != path
            or b.paths[right[12]][:-1] != path
            or a.commits[left[13]]["args"][1] != parent
            or b.commits[right[13]]["args"][1] != parent
            or a.cited[left[12]] != first_rosters[1][0]["snapshot"]
            or b.cited[right[12]] != second_rosters[2][0]["snapshot"]
            or a.cited[left[12]] == b.cited[right[12]]
            or x["before"] != "-" or y["before"] != "-"
            or x["fin"] not in path or y["fin"] not in path
            or path.index(y["fin"]) != path.index(x["fin"]) + 1
            or any(a.commits[k]["before"] != x["fin"] or b.commits[k]["before"] != y["fin"]
                   for k in left[13:])
            or first_rosters[-1][1]["before"] != x["fin"]
            or second_rosters[-1][1]["before"] != y["fin"]):
        raise ValueError("transient siblings do not match the independent roster scenario")
    # The children have different hashes, so S2 cannot compare them as one
    # consensus input. Still check that the only observed difference is their
    # citation and resulting local fin, not their ledger outputs. Identical
    # earlier inputs must agree even before local fin differs.
    for key in left[:12]:
        if block_view(a, key) != block_view(b, key):
            raise ValueError("shared roster prefix changed ledger results")
    for index in range(3):
        x, p = first_rosters[index]
        y, q = second_rosters[index]
        if roster_view(x, p) != roster_view(y, q):
            raise ValueError("shared roster prefix changed voting results")
    first_block, second_block = block_view(a, left[12]), block_view(b, right[12])
    if any(first_block[field] != second_block[field]
           for field in ("fin", "rewards", "actions", "withdrawals")):
        raise ValueError("transient siblings changed ledger results")
    return left[12], right[12]


def compare(first, second, *, transient=False):
    def read(data):
        writer = data["BFT_FINALITY_TRACE"]
        decisions = [r for r in history(writer) if r["decided"]]
        rosters = roster_rows(data["BFT_ROSTER_TRACE"], data["BFT_SNAPSHOT_TRACE"])
        return Ledger(data["STAKING_TRACE"], writer), list(zip(rosters, decisions, strict=True))

    a, first_rosters = read(first)
    b, second_rosters = read(second)
    if a.rules != b.rules or a.sigma != b.sigma:
        raise ValueError("different network parameters")
    excluded = roster_transient(a, b, first_rosters, second_rosters) if transient else ()
    pairs = []
    for (x, p), (y, q) in zip(first_rosters, second_rosters, strict=True):
        if (x["tfc"], x["rules"], x["cap"]) != (y["tfc"], y["rules"], y["cap"]):
            raise ValueError("different TFC history or roster parameters")
        if p["before"] != q["before"]:
            pairs.append(dict(left=roster_view(x, p), right=roster_view(y, q)))

    # Compare every common admission, including losing blocks. Only the
    # independently identified transient sibling differs in identity.
    for key, event in a.commits.items():
        if key in excluded:
            continue
        if key not in b.commits or a.paths[key] != b.paths[key]:
            raise ValueError("missing matching admission or inconsistent ancestry")
        if event["before"] != b.commits[key]["before"]:
            pairs.append(dict(left=block_view(a, key), right=block_view(b, key)))
    if transient and set(b.commits) - set(a.commits) != {excluded[1]}:
        raise ValueError("unmatched admission on the second node")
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
    rows = compare(*map(read, ROSTER), transient=True) + compare(*map(read, WITHDRAWAL))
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
