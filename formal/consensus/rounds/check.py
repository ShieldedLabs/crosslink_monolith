"""Check Tenderlink height, timer and round boundaries against the draft's numbered rules."""

import argparse
from collections import defaultdict
from pathlib import Path

from observations import HERE, project, require
from checks import engine_capture, expect, scene, tla, tlc

SPEC = HERE.parent / "spec"
SOURCES = (SPEC / "Timing.tla", SPEC / "Voting.tla")
STATES = {0: 360, 1: 128, 5: 720, 6: 192, 9: 360, 10: 1440}
CASES = (
    "later_certificate_unlocks_a_conflicting_prevote",
    "replacement_and_two_decision_rounds",
    "sticky_expired_pc_requires_actual_evidence_after_recovery",
    "lone_heavy_self_insertion_decides",
    "any_round_dec_pending_exact_header_and_local_event",
    "preround_raw_zero_decides_without_signing",
    "form_b_waits_then_late_polka_updates_valid_without_second_precommit",
    "packaged_jump_weighted_max_and_self_exclusion",
    "propose_quorum_fallback_and_ordinary_resend",
    "reproposal_checks_prior_round_against_the_lock",
    "config_rotation_retires_authority_and_preserves_grid",
    "default_timer_without_a_proposal",
    "equal_two_thirds_does_not_arm_either_timer",
    "precommit_quorum_in_propose_advances_once",
)
NODE = {
    "bft_round_decides_the_nodes_proposal": {0, 1},
    "bft_engine_mid_round_takes_the_heights_the_node_stores_as_decided": {0, 1},
    "chain_prefix_import_signs_nothing_at_the_heights_it_loads": {0},
    "bft_propose_timeout_without_a_proposal": {1, 6},
    "bft_prevote_timeout_in_both_steps": {1, 5, 6},
    "bft_precommits_advance_without_a_local_prevote": {1, 9, 10},
    "bft_late_quorum_changes_the_next_proposal_without_a_second_precommit": {1, 5, 9, 10},
}


def run(rule, rows):
    return tlc(HERE / "ClockReplay.tla", HERE / f"TL{rule}Replay.cfg", *SOURCES,
               records=[tla(a) for a in rows])


def replay(rule, rows, label):
    require(rows, f"no Rule {rule} observations from {label}")
    for i in range(0, len(rows), 100):
        batch = rows[i:i+100]
        expect(run(rule, batch), f"{label} Rule {rule} from {i+1}", states=len(batch))


def expired(row, timer):
    value = row["clocks"][timer]
    return value["active"] and value["left"] == 0


def coverage(rule, rows):
    if rule == 0:
        require({1,2,4} <= {a["s"]["height"] for a in rows}, "missing startup or imported decisions")
    if rule == 1:
        entries = [a for a in rows if a["event"] == "Enter"]
        require(any(a["before"]["roles"][0] for a in entries), "no lock carried to a later round")
        require(any(a["event"] == "Tick" and a["delta"] > 0 for a in rows), "no online time")
    if rule in (5,9):
        arms = [a for a in rows if a["event"] == "Arm"]
        require({a["timer"] for a in arms} == ({2,3} if rule == 5 else {4}), "missing timer start")
        if rule == 9:
            require({"Propose", "Precommit"} <= {a["s"]["step"] for a in arms}, "missing steps")
    if rule == 6:
        for i in (0,1):
            require(any(a["cast"] and expired(a,i) for a in rows), "missing expiry")
    if rule == 10:
        require({1,2} <= {a["target"] for a in rows if a["event"] == "Enter"}, "missing round skips")


def faults(rule, rows):
    def reject(name, row, **change):
        expect(run(rule, [dict(row, **change)]), name, violation=f"ObservedTL{rule}")

    if rule == 0:
        a = rows[0]
        reject("Started without predecessor", a, source=dict(a["source"], height=a["s"]["height"]))
        reject("Wrong roster order", a, s=dict(a["s"], roster=a["s"]["roster"][::-1]))
        reject("Kept lock across heights", a, s=dict(a["s"], locked=True))
        reject("Kept signing intent", a, s=dict(a["s"], intent=True))
    if rule == 1:
        a = next(r for r in rows if r["event"] == "Enter" and r["before"]["roles"][0])
        reject("Lost lock", a, s=dict(a["s"], roles=[0,0,0]))
        reject("No entry vote", a, s=dict(a["s"], own=[]))
        reject("Stale proposal", a, s=dict(a["s"], proposal=True))
        reject("No round advance", a, s=dict(a["s"], round=a["before"]["round"]))
        reject("Missing propose timer", a, s=dict(a["s"], clocks=[dict(active=False,left=0)]*4))
        t = next(r for r in rows if r["event"] == "Tick" and r["after"] != r["before"])
        reject("Lost online time", t, after=t["before"])
    if rule in (5,9):
        for timer in ((2,3) if rule == 5 else (4,)):
            a = next(r for r in rows if r.get("timer") == timer)
            reject("No quorum", a, s=dict(a["s"], votes=[]))
            reject("Started twice", a, before=a["s"]["clocks"])
            reject("Wrong duration", a, params=[1,1,1,3,1,2])
            reject("Missed timer", a, event="Stable", s=dict(a["s"], clocks=a["before"]))
    if rule == 6:
        for i in (0,1):
            a = next(r for r in rows if r["cast"] and expired(r,i))
            reject("No prevote at expiry", a, cast=False)
            reject("Value prevote at expiry", a, vote=1)
    if rule == 10:
        a = next(r for r in rows if r["event"] == "Enter")
        s = a["s"]
        reject("Skipped two rounds", a, target=a["target"]+1)
        reject("Lost quorum", a, s=dict(s, votes=[]))
        reject("Repeated signer", a, proof=a["proof"]*2)
        reject("Empty proof", a, proof=[])
        reject("Expired timer ignored", a, event="Stable")
        clocks = [*s["clocks"][:3], dict(active=True,left=1)]
        reject("One tick early", a, s=dict(s, clocks=clocks))


def nodes(rules):
    data = defaultdict(list)
    for name, checks in NODE.items():
        if not rules.intersection(checks):
            continue
        channels = ["ROUND_TRACE"]
        if 0 in rules.intersection(checks):
            channels.append("BFT_ROSTER_TRACE")
        capture = scene(name, *channels)
        records = project(capture["ROUND_TRACE"], capture.get("BFT_ROSTER_TRACE"))
        for n in sorted(rules.intersection(checks)):
            require(records.get(n), f"{name}: missing Rule {n} observations")
            data[n].extend(records[n])
    for n in sorted(rules):
        coverage(n, data[n])
        replay(n, data[n], "Zebra")


def imports():
    heights = []
    for name in ("bft_engine_jumps_to_the_decided_tip_in_one_tick",
                 "bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head"):
        capture = scene(name, "ROUND_TRACE", "BFT_ROSTER_TRACE")
        rows = project(capture["ROUND_TRACE"], capture["BFT_ROSTER_TRACE"])[0]
        require(max(a["s"]["height"] for a in rows) > 1, "no decision imported")
        heights.extend(rows)
    replay(0, heights, "Sync and catch-up")
    faults(0, heights)


def unanswered():
    """A real signed output is never an expected-failure mutation."""
    capture = engine_capture(["default_timer_with_unanswered_install"], "ROUND_TRACE")
    rows = project(capture["ROUND_TRACE"])[6]
    violations = []
    for i, timer in enumerate(("propose", "prevote")):
        due = [a for a in rows if expired(a,i)]
        require(due, f"missing {timer} expiry")
        # Stable polls can repeat. Preserve the wait and the subsequent vote.
        for item in {(a["cast"],a["vote"]):a for a in due}.values():
            result = run(6, [item])
            if result.returncode:
                if result.returncode != 12 or "Invariant ObservedTL6 is violated" not in result.stdout:
                    raise SystemExit(result.stdout)
                outcome = "signed a value" if item["cast"] else "still waiting"
                violations.append(f"{timer} timer at height {item['h']}, round {item['r']}: {outcome}")
            else:
                expect(result, f"Live engine at {timer} expiry", states=1)
    if violations:
        raise SystemExit("Rule 6 counterexample with pending host validation\n" + "\n".join(violations))


def engines(rules):
    data = project(engine_capture(CASES, "ROUND_TRACE")["ROUND_TRACE"])
    for n in sorted(rules):
        coverage(n, data[n])
        replay(n, data[n], "Engine")
        faults(n, data[n])
    if 6 in rules:
        unanswered()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rule", type=int, choices=tuple(STATES))
    parser.add_argument("--roster", type=Path, metavar="BFT_ROSTER_TRACE")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    mode.add_argument("--node-only", action="store_true")
    mode.add_argument("--imports-only", action="store_true")
    mode.add_argument("--replay", type=Path, metavar="ROUND_TRACE")
    args = parser.parse_args()
    rules = set(STATES) if args.rule is None else {args.rule}
    if args.imports_only:
        if args.rule not in (None, 0):
            parser.error("--imports-only is for Rule 0")
        imports()
        return
    if args.replay:
        hosts = args.roster.read_text(encoding="utf-8") if args.roster else None
        data = project(args.replay.read_text(encoding="utf-8"), hosts)
        for n in sorted(data if args.rule is None else rules):
            replay(n, data.get(n), args.replay.name)
        return
    if args.roster or (args.engine_only and args.rule == 0):
        parser.error("Rule 0 requires a Zebra run. --roster is for replay only.")
    if not (args.node_only or args.engine_only):
        for n in sorted(rules):
            expect(tlc(HERE / "ClockCases.tla", HERE / f"TL{n}.cfg", *SOURCES),
                   f"Rule {n}", states=STATES[n])
    if not (args.model_only or args.engine_only):
        nodes(rules)
        if 0 in rules and not args.node_only:
            imports()
    if not (args.model_only or args.node_only) and rules - {0}:
        engines(rules - {0})


if __name__ == "__main__":
    main()
