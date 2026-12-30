"""Run the S2 ledger models and optionally replay fresh Zebra observations."""

import argparse
from copy import deepcopy
from functools import cache
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec"
STAKING = (SPEC / "Staking.tla", SPEC / "Finality.tla", SPEC / "Slashing.tla")
sys.path.insert(0, str(HERE.parent))
from checks import expect, scene, tla, tlc
from s2_roster.traces.roster import members
from s2_ledger.traces.actions import ledger_rows, nonzero
from s2_ledger.traces.ledger import Ledger
from s2_ledger.traces.rewards import arithmetic, reward_row, unwide, wide

BOUNDARY = "withdrawal_waits_for_finality"
FORK = "withdrawal_uses_its_own_parent"
BRANCH = "staking_actions_follow_their_branch"
TERMINAL = "reject_action_on_a_bond_after_it_unbonds_or_withdraws_in_the_block"
BURN = "staking_burns_precede_actions"
TIES = "reward_rounding_with_tied_stakes"
SPLIT = "payout_splits_the_issuance_over_the_roster"
BOOTSTRAP = "voting_roster_frozen_while_pow_advances"
SCENES = (BRANCH, TERMINAL, FORK, BURN, BOUNDARY, BOUNDARY + "_control", TIES, SPLIT, BOOTSTRAP)


@cache
def capture(name):
    data = scene(name, "STAKING_TRACE", "BFT_FINALITY_TRACE", "BFT_ROSTER_TRACE")
    ledger = Ledger(data["STAKING_TRACE"], data["BFT_FINALITY_TRACE"])
    check_aggregates(ledger, data["BFT_ROSTER_TRACE"])
    return ledger


def check_aggregates(ledger, roster):
    """O5. Repeated snapshot lookups must also match the post-reward ledger."""
    if not roster.startswith("BftRoster 4\n") or not roster.endswith("\n"):
        raise ValueError("missing or incomplete roster trace")
    seen = {}
    for line in roster.splitlines():
        if not line.startswith("Block "):
            continue
        _, block, height, bonds, banks = line.split()
        if height == "0":
            continue
        if block not in ledger.commits or str(ledger.blocks[block].height) != height:
            raise ValueError("unmatched roster block")
        balance = ledger.blocks[block].paid
        active = [(b.target, b.value) for b in balance.bonds.values() if b.status == "A"]
        if sorted(members(bonds, bonds=True)) != sorted(active):
            raise ValueError("aggregate inputs differ from post-reward ledger")
        # A stake is a finalizer's bonds and bank rounded once, so the bank input, the stake
        # less its bonds' values, exceeds the bank by under a zatoshi per active bond.
        traced = nonzero(dict(members(banks)))
        for key in traced.keys() | nonzero(balance.banks).keys():
            extra = traced.get(key, 0) - balance.banks.get(key, 0)
            if not 0 <= extra <= sum(target == key for target, _ in active):
                raise ValueError("aggregate inputs differ from post-reward ledger")
        seen[block] = True
    if list(seen) != list(ledger.commits):
        raise ValueError("incomplete roster block coverage")


def replay(module, rows, label, *, fault=False):
    path = HERE / "traces" / f"{module}Replay"
    deps = (SPEC / "Rewards.tla", HERE / "traces/Wide.tla") if module == "Rewards" else STAKING
    result = tlc(path.with_suffix(".tla"), path.with_suffix(".cfg"), *deps,
                 records=list(map(tla, rows)),
                 timeout=300 if module == "Rewards" and len(rows) >= 1000 else 180)
    expect(result, label, states=len(rows), violation=f"Observed{module}" if fault else None)


def withdrawals():
    rows = capture(BOUNDARY).withdrawals()
    stalled, equal, past = rows
    u = equal["unbonded"]
    if [x["candidate"] for x in rows] != [[], [u], [u + 1]]:
        raise ValueError("missing null, equality or strict boundary observation")
    early, = capture(BOUNDARY + "_control").withdrawals()
    ledger = capture(FORK)
    side, other = ledger.withdrawals()
    a, b = [a for block in ledger.blocks.values() for a in block.actions if a.kind == "Withdraw"]
    accepted = ledger.commits[a.block]
    last = list(ledger.commits.values())[-1]
    if (a.tx != b.tx
            or ledger.blocks[b.block].pointer != ledger.blocks[a.parent].pointer
            or a.block in accepted["best"] or accepted["fin"] != "-"
            or b.parent != accepted["best"][-1] or a.block not in last["best"]
            or last["fin"] != side["cited"] or other["cited"] != "-"):
        raise ValueError("expected the same withdrawal on opposite sides of a reorg")
    replay("Withdrawal", [*rows, early, side, other], "WD5")
    for label, fault in (
        ("Null parent", dict(stalled, accepted=True)),
        ("Allow equality", dict(equal, accepted=True)),
        ("Require two more blocks", dict(past, accepted=False)),
        ("Read local fin instead of shorter branch", dict(side, candidate=[], accepted=False)),
        ("Read child or new best", dict(other, candidate=side["candidate"], accepted=True)),
        ("Skip the finality read", dict(stalled, read=False)),
    ):
        replay("Withdrawal", [fault], label, fault=True)


def actions():
    branch = capture(BRANCH)
    attempts = [a for b in branch.blocks.values() for a in b.actions]
    if not any(r.tx == s.tx and r.parent != s.parent and not r.accepted and s.accepted
               for r in attempts for s in attempts if r.kind == "Redelegate"):
        raise ValueError("expected opposite results on the same redelegate across branches")
    rows, burns = [], []
    for name in SCENES:
        checks, activations = ledger_rows(capture(name))
        if name == BURN:
            check_conversion(capture(name), checks)
        rows.extend(checks)
        burns.extend(activations)
    check_burns(burns)
    if {r["action"]["kind"] for r in rows} != {"Create", "ConvertFinalizerReward", "Redelegate", "Unbond", "Withdraw"}:
        raise ValueError("missing action kind")
    replay("Actions", rows, "S2 contextual staking")

    def fault(label, kind, condition):
        r = next(r for r in rows if r["action"]["kind"] == kind and condition(r))
        replay("Actions", [dict(r, accepted=not r["accepted"])], label, fault=True)

    fault("Fresh bond unbonds", "Unbond", lambda r: r["height"] == r["bond"]["created"])
    unsigned = deepcopy(next(r for r in rows
                             if r["action"]["kind"] == "ConvertFinalizerReward" and r["accepted"]))
    unsigned["action"]["conversionSigned"] = False
    replay("Actions", [unsigned], "Ignore conversion signature", fault=True)
    fault("Ignore conversion predecessor", "ConvertFinalizerReward",
          lambda r: r["action"]["conversionNames"] != r["action"]["conversionExpected"])
    fault("Conversion overdraw", "ConvertFinalizerReward", lambda r: r["action"]["amount"] > r["bank"])
    fault("Ignore previous redelegate", "Redelegate", lambda r: r["action"]["spends"] != r["bond"]["tx"])
    fault("Ignore source", "Redelegate", lambda r: r["action"]["source"] != r["bond"]["target"]
          and r["action"]["spends"] == r["bond"]["tx"])
    fault("Double withdrawal", "Withdraw", lambda r: r["bond"]["state"] == "Missing")
    fault("Charge a new delay after redelegate", "Unbond", lambda r: r["accepted"])


def check_conversion(ledger, checks):
    """Retry one signed conversion on the two sides of the commission credit."""
    early, later = (a for b in ledger.blocks.values() for a in b.actions if a.kind == "ConvertFinalizerReward")
    if ((early.height, early.target) not in ledger.rules.burns or early.tx != later.tx
            or early.target != later.target or later.height != early.height + 1
            or ledger.blocks[later.parent].parent != early.parent):
        raise ValueError("missing conversion retry across slash activation")
    before, after = (r for r in checks if r["action"]["kind"] == "ConvertFinalizerReward")
    if before["bank"] or not 0 < after["action"]["amount"] <= after["bank"]:
        raise ValueError("expected empty finalizer rewards followed by a sufficient credit")
    replay("Actions", [dict(before, accepted=True)], "Spend before commission", fault=True)
    replay("Actions", [dict(after, accepted=False)], "Forbid a later credit", fault=True)


def check_burns(rows):
    replay("Burn", rows, "Slash activation before actions")
    if len(rows) != 3 or rows[0] != rows[1] or rows[0] != rows[2]:
        raise ValueError("expected two rejected attempts and a commit with the same burns")
    r = rows[0]
    if sorted(b["after"] for b in r["bonds"]) != ["-", "-", "-", "-", "A"]:
        raise ValueError("missing either burn or boundary control")
    for label, condition in (
        ("Burn the left boundary", lambda b: b["after"] == "A"),
        ("Spare an unbonding bond", lambda b: b["before"].startswith("U")),
        ("Miss a same-block visit", lambda b: not any(h["delegated"] for h in b["history"])),
    ):
        b, = [b for b in r["bonds"] if condition(b)]
        changed = dict(b, after="-" if b["after"] == "A" else b["before"])
        replay("Burn", [dict(r, bonds=[changed])], label, fault=True)
    bank, = [f for f in r["banks"] if f["targeted"] and f["before"]]
    replay("Burn", [dict(r, banks=[dict(bank, after=bank["before"])])], "Keep finalizer rewards", fault=True)
    replay("Burn", [dict(r, after=[0, 0, 0])], "Move burned balances out of pools", fault=True)


def reward_rows(ledger):
    return [reward_row(ledger.blocks[k], ledger.rules) for k in ledger.commits]


def rewards():
    # A withdrawal with exactly the same ancestry and transactions was
    # admitted both as best and on a side branch with a different fin.
    early, fork = capture(BOUNDARY + "_control"), capture(FORK)
    k = list(early.commits)[-1]
    if (k not in fork.commits or early.commits[k]["before"] == fork.commits[k]["before"]
            or early.blocks[k] != fork.blocks[k] or early.commits[k]["best"] == fork.commits[k]["best"]):
        raise ValueError("expected identical ledger results with different best and fin")
    rows = [row for name in SCENES for row in reward_rows(capture(name))]
    replay("Rewards", rows, f"Every committed block ({len(rows)} payouts)")

    def fault(label, row):
        replay("Rewards", [row], label, fault=True)

    boot = reward_rows(capture(BOOTSTRAP))
    last_unpaid = next(r for r in reversed(boot) if not r["live"])
    fault("Issue before activation", dict(last_unpaid, issued=wide(1)))
    paid = reward_rows(capture(BRANCH))[-1]
    fault("Skip payment while finality stalls", dict(paid, issued=wide(0), miner=paid["subsidy"]))
    tie = reward_rows(capture(TIES))[-1]
    stakes = {unwide(x["old"]) for x in tie["bonds"]}
    if len(tie["bonds"]) != 7 or tie["cap"] != 4 or len(stakes) != 1 or not min(stakes):
        raise ValueError("missing seven tied bonds across the rewards cutoff")

    def changed(row, path, delta):
        row = deepcopy(row)
        *parents, last = path
        target = row
        for key in parents:
            target = target[key]
        target[last] = wide(unwide(target[last]) + delta)
        return row

    # Each fault breaks one rule the share pool keeps.
    entered = sum(map(unwide, tie["before"])) + unwide(tie["issued"])
    fault("Hold a zatoshi more than entered", changed(tie, ("after", 0), entered + 1 - sum(map(unwide, tie["after"]))))
    gain = unwide(tie["bonds"][0]["new"]) - unwide(tie["bonds"][0]["old"])
    fault("Pay one tied bond the other's reward",
          changed(changed(tie, ("bonds", 0, "new"), -gain), ("bonds", 1, "new"), gain))
    idle = next(i for i, f in enumerate(tie["banks"]) if f["old"] == f["new"])
    fault("Pay commission to a finalizer outside the rewards roster", changed(tie, ("banks", idle, "new"), 1))
    fault("Wrong commission split", changed(changed(tie, ("finalizerPool",), 1), ("bondPool",), -1))
    crowded = reward_rows(capture(SPLIT))[-1]
    if len(crowded["banks"]) <= crowded["cap"]:
        raise ValueError("no finalizer below the roster cutoff")
    fault("Missing finalizer rewards pool balance", dict(crowded, after=[*crowded["after"][:2], wide(0)]))


def models():
    for name, states in (("Withdrawal", 1080), ("Actions", 3840), ("SlashWindow", 18108)):
        path = HERE / "models" / name
        expect(tlc(path.with_suffix(".tla"), path.with_suffix(".cfg"), *STAKING), name, states=states)
    path = HERE / "models/Distribution"
    expect(tlc(path.with_suffix(".tla"), path.with_suffix(".cfg"), SPEC / "Rewards.tla"),
           "S2 distribution", states=14400)
    trace = HERE / "traces"
    expect(tlc(trace / "Arithmetic.tla", trace / "Arithmetic.cfg", trace / "Wide.tla",
               records=list(map(tla, arithmetic()))), "Wide arithmetic", states=100)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--node", action="store_true", help="also run and replay Zebra scenarios")
    mode.add_argument("--node-only", action="store_true", help="skip the bounded models")
    mode.add_argument("--replay", nargs=2, type=Path, metavar=("STAKING_TRACE", "BFT_FINALITY_TRACE"),
                      help="check ledger effects, actions and burns from a complete capture")
    args = parser.parse_args()
    if args.replay:
        ledger = Ledger(*(path.read_text(encoding="utf-8") for path in args.replay))
        checks, burns = ledger_rows(ledger)
        if burns:
            replay("Burn", burns, "Observed burns")
        if checks:
            replay("Actions", checks, "Observed actions")
        replay("Rewards", reward_rows(ledger), "Observed issuance")
        return
    if not args.node_only:
        models()
    if args.node or args.node_only:
        withdrawals()
        actions()
        rewards()


if __name__ == "__main__":
    main()
