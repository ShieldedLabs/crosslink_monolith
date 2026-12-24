"""Check S2 roster sources, exclusion windows, eligibility, ranking and roster stability."""

import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
MODEL = HERE / "models"
SPEC = HERE.parent / "spec/Roster.tla"
STATES = {"RosterSource": 48, "Exclusions": 24, "VotingKeys": 8, "RosterCases": 324}
FAULTS = ("Best", "Fin", "NoCarry", "MissingFallback", "ZeroOnly", "Mixed")

sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from checks import expect, scene, tlc
from participation import history
from traces.roster import aggregate, check_rows, roster_rows


def capture(name):
    data = scene(name, "BFT_ROSTER_TRACE", "BFT_SNAPSHOT_TRACE", "BFT_FINALITY_TRACE")
    raw = data["BFT_ROSTER_TRACE"]
    rows = roster_rows(raw, data["BFT_SNAPSHOT_TRACE"])
    events = history(data["BFT_FINALITY_TRACE"])
    if [r["snapshot"] for r in rows] != [e["snapshot"] for e in events if e["decided"]]:
        raise ValueError(f"{name}: inconsistent TFC history")
    expect(check_rows(rows), name, states=len(rows))
    return rows, events, raw


def reject(rows, fault):
    expect(check_rows(rows), fault, violation="ObservedS2Roster")


def node_scene(name):
    rows, events, _ = capture(f"roster_source_{name}_fin")
    last = next(r for r in reversed(events) if r["decided"])
    if (len(rows) != 4 or last["fin"] not in last["best"] or last["snapshot"] in last["best"]
            or not last["held"] or last["stopped"] or not last["aggregate"]):
        raise ValueError(f"{name}: expected a live decision on a competing branch")
    return rows, last["best"], last["fin"]


def check_pair():
    early, best, fin = node_scene("early")
    late, other_best, other_fin = node_scene("late")
    if best != other_best or fin == other_fin:
        raise ValueError("expected identical best chains with distinct local finality")
    if early != late:
        raise ValueError("the paired nodes disagree on TFC history, stake inputs or roster")
    print("Paired nodes agree on all four decisions with different local fin.")

    wrong = next(row["expected"] for row in early if row["snapshot"] == fin)
    last = early[-1]
    if (len(wrong) != 1 or wrong[0][1] <= 0 or wrong == last["expected"]
            or any(r["eligible"] != r["selected"] for r in early[:-1])
            or len(last["selected"]) != 2 or len(last["eligible"]) != 1
            or len(last["rules"]) != 1 or last["rules"][0][0] != 4
            or last["rules"][0][2] != wrong[0][0]):
        raise ValueError("expected the incumbent to be excluded for the first time at height 4")
    substituted = dict(last, source=wrong, selected=wrong, keys=[wrong[0][0]],
                       eligible=[], ranked=[], active=[])
    both = sorted(last["selected"], key=lambda m: m[1], reverse=True)
    delayed = dict(last, eligible=last["selected"], ranked=both, active=both)
    reject([*early[:-1], substituted], "Using fin's balances")
    reject([*early[:-1], delayed], "Delaying the slash fork")


def check_tied_cutoff():
    # The node fixture adds rank stakes to keep signer order stable under
    # reward rounding. Exercise equal stakes separately, not as a node trace.
    # See zebra-state's a_tie_at_the_roster_cap_seats_the_larger_identity.
    a, b, c, d, block, tfc = (digit * 64 for digit in "123456")
    stakes = f"{a}:10,{b}:10,{c}:10,{d}:10"
    order = f"{d}:10,{c}:10,{b}:10,{a}:10"
    active = f"{d}:10,{c}:10"
    raw = (f"BftRoster 4\nBlock {block} 9 {stakes} -\n"
           f"Decision 0 {tfc} {block} {stakes} - {stakes} - {order} "
           f"{a},{b},{c},{d} 2 {active} -\nLive 1 0 {active}\n")
    snapshot = f"BftSnapshot 1\nApplied 0 {tfc} {block} {block} {tfc} {block}\n"
    row, = roster_rows(raw, snapshot)
    expect(check_rows([row]), "Synthetic four-way tie at cap two", states=1)
    ranked = row["ranked"]
    flipped = [ranked[0], ranked[2], ranked[1], ranked[3]]
    reject([dict(row, ranked=flipped, active=flipped[:2], installed=[flipped[:2]])], "Wrong tie winner")


def check_frozen():
    rows, events, raw = capture("voting_roster_frozen_while_pow_advances")
    row, = rows
    ranked = row["ranked"]
    if row["cap"] != 2 or len(ranked) != 4 or len({m[1] for m in ranked}) != 4:
        raise ValueError("expected four distinct rank stakes competing for two seats")
    tip = events[-1]["best"][-1]
    lines = raw.splitlines()
    live = [i for i, line in enumerate(lines) if line.startswith("Live 1 ")]
    later = next(i for i, line in enumerate(lines) if line.startswith(f"Block {tip} "))
    if not live or not live[0] < later < live[-1]:
        raise ValueError("no live engine observations on both sides of the new bond")
    balances = aggregate(*lines[later].split()[3:])
    incumbents = set(row["keys"])
    if len(balances) != 5 or not incumbents.issubset(dict(balances)):
        raise ValueError("expected the four incumbents and one new finalizer")
    newcomer, = [m for m in balances if m[0] not in incumbents]
    if newcomer[1] <= max(power for key, power in balances if key in incumbents):
        raise ValueError("the new finalizer must outrank the frozen roster on the best chain")

    flipped = [ranked[0], ranked[2], ranked[1], ranked[3]]
    reject([dict(row, ranked=flipped, active=flipped[:2], installed=[flipped[:2]])], "Wrong stake winner")
    reject([dict(row, active=ranked, installed=[ranked])], "Ignoring the roster cap")
    reject([dict(row, installed=[*row["installed"][:-1], [newcomer, ranked[0]]])],
           "Changing the engine roster during a stall")


def check_decisions():
    rows, _, _ = capture("bft_round_decides_the_nodes_proposal")
    first, second = rows
    if not first["installed"] or not second["installed"] or not first["used"]:
        raise ValueError("expected installed voters before and after a real decision")
    reject([dict(first, used=first["used"][:-1]), second], "Different certificate voters")
    rows, _, _ = capture("roster_empty_after_slash_fork")
    empty, = rows
    if not empty["selected"] or empty["active"]:
        raise ValueError("expected the slash fork to exclude every finalizer")
    reject([dict(empty, used=[])], "Deciding without any voters")


def models():
    for module, states in STATES.items():
        config = "S2RosterBaseline" if module == "RosterSource" else module
        expect(tlc(MODEL / f"{module}.tla", MODEL / f"{config}.cfg", SPEC), module, states=states)
    for fault in FAULTS:
        expect(tlc(MODEL / "RosterSource.tla", MODEL / f"S2Roster{fault}.cfg", SPEC),
               fault, violation="S2Roster")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--node", action="store_true", help="also run and replay Zebra scenarios")
    mode.add_argument("--node-only", action="store_true", help="skip the bounded models")
    args = parser.parse_args()
    if not args.node_only:
        models()
    if args.node or args.node_only:
        check_pair()
        check_tied_cutoff()
        check_frozen()
        check_decisions()
