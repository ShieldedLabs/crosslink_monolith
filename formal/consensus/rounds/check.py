"""Check Tenderlink height, timer and round boundaries against the draft's numbered rules."""

import argparse
from collections import defaultdict
from pathlib import Path
import re
from tempfile import TemporaryDirectory

from observations import HERE, project, require
from checks import engine_capture, expect, scene, tla, tlc

SPEC = HERE.parent / "spec"
SOURCES = (SPEC / "Timing.tla", SPEC / "Voting.tla")
STATES = {0: 360, 1: 256, 5: 720, 6: 192, 9: 360, 10: 1440}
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
DEADLINES = ("default_timer_with_unanswered_install", "default_timer_without_a_proposal")
REOPEN = "reopened_propose_starts_round_capture_from_saved_timer"
REOPEN_PREVOTE = "reopened_prevote_starts_round_capture_from_saved_timer"
REOPEN_EXPIRY = "reopened_prevote_expires_at_saved_deadline"
REOPEN_PRECOMMIT = "reopened_precommit_expires_then_waits_for_current_quorum"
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
    """Check both deadlines with a complete body awaiting its first answer."""
    capture = engine_capture(["default_timer_with_unanswered_install"], "ROUND_TRACE")
    rows = project(capture["ROUND_TRACE"])[6]
    for i, timer in enumerate(("propose", "prevote")):
        require(any(a["cast"] and a["hold"] and expired(a, i) and not expired(a, 1-i)
                    for a in rows), f"missing isolated {timer} expiry with pending validation")
    replay(6, rows, "First validation pending")


def deadline_witness(log):
    prefix = "ROUND_AUDIT "
    return [line.split(prefix, 1)[1] for line in log.splitlines() if prefix in line]


def match_deadlines(text, witnesses):
    """Bind the selected clock and nil prevote to independent before/after reads."""
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete round capture")
    lifetimes = []
    for line in text.splitlines()[1:]:
        row = line.split()
        require(len(row) >= 15, "short round observation")
        if row[0] == "Height":
            lifetimes.append([])
        require(lifetimes, "round observation before initialization")
        lifetimes[-1].append(row)
    require(len(lifetimes) == len(witnesses) == 4, "expected four audited deadline cases")
    cases = set()
    for trace, witness in zip(lifetimes, witnesses, strict=True):
        index, limit, initial, almost, expired, asking, vote = witness.split()
        timer = int(index)
        require(timer in (0, 1) and asking in ("true", "false"), "unexpected deadline witness")
        cases.add((timer, asking))
        entries = [r for r in trace if r[0] == "Enter"]
        armed = [r for r in trace if r[0] == "Arm" and r[-1] == index]
        ticks = [(i, r) for i, r in enumerate(trace) if r[0] == "Tick"]
        prevotes = [(i, r) for i, r in enumerate(trace) if r[0] == "Prevote"]
        require(len(entries) == 1 and len(armed) == timer, "round entry or selected timer arming differs")
        start = entries[0] if timer == 0 else armed[0]
        require(start[7].split(",")[timer] == initial, "selected timer started with the wrong value")
        require(len(ticks) == 2 + (asking == "true") and len(prevotes) == 1,
                "missing or duplicate clock progress or prevote observation")
        for (_, r), prior, after, delta in zip(
            ticks[:2], (initial, almost), (almost, expired), (int(limit) - 1, 1), strict=True
        ):
            require(r[-2].split(",")[timer] == prior and r[7].split(",")[timer] == after
                    and r[-1] == str(delta), "clock observation differs from engine reads")
        at, cast = prevotes[0]
        require(trace.index(start) < ticks[0][0] < ticks[1][0] < at
                and cast[7].split(",")[timer] == expired
                and cast[9] == str(int(asking == "true")) and vote in cast[14].split(","),
                "prevote differs from the actual expired-clock observation")
        if asking == "true":
            later, r = ticks[2]
            require(at < later and r[-1] == "1" and r[-2].split(",")[timer] == expired
                    and r[7].split(",")[timer] == expired, "missing post-expiry clock progress")
    require(cases == {(0, "true"), (0, "false"), (1, "true"), (1, "false")},
            "missing isolated deadline case")


def round_modes(cases):
    return [
        engine_capture(cases, "ROUND_TRACE", capture_log=True, mode=mode,
                       extra={"ROUND_AUDIT": mode})
        for mode in ("on", "off", "open-failure")
    ]


def audit_deadlines():
    captures = round_modes(DEADLINES)
    witnesses = [deadline_witness(capture["log"]) for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2], "deadline effects differ across recorder modes")
    text = captures[0]["ROUND_TRACE"]
    match_deadlines(text, witnesses[0])
    lines = text.splitlines(keepends=True)
    pos = next(i for i, line in enumerate(lines) if line.startswith("Tick "))
    cast = next(i for i, line in enumerate(lines) if line.startswith("Prevote "))
    controls = (
        lines[:pos] + lines[pos + 1:],
        lines[:pos] + [lines[pos]] + lines[pos:],
        lines[:cast] + lines[cast + 1:],
        lines[:pos] + [lines[pos].rstrip() + "0\n"] + lines[pos + 1:],
    )
    for bad in controls:
        try:
            match_deadlines("".join(bad), witnesses[0])
        except ValueError:
            continue
        raise ValueError("incomplete or altered deadline capture passed")
    replay(6, project(text)[6], "P110 deadline witnesses")
    print("P110 deadline audit matched four clock cases and rejected four capture faults.")


def match_timeout_advance(text, witness):
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete round capture")
    fired, armed, near, repeated, height, new_round, proof = witness.split()
    require(fired == "false" and near == repeated == "1" and new_round == "1",
            "invalid independent timeout witness")
    records = [line.split() for line in text.splitlines()[1:]]
    selected = [row for row in records if row[0] in {"Height", "Arm", "Tick", "Enter"}]
    require([row[0] for row in selected] == ["Height", "Enter", "Arm", "Tick", "Tick", "Enter"],
            "missing, duplicated or reordered timeout observations")
    _, first, arm, tick, expiry, entered = selected
    require(first[1:3] == [height, "0"] and entered[1:3] == [height, new_round],
            "timeout entered the wrong height or round")
    initial, last, zero = (f"{height}:0:{remaining}" for remaining in (armed, near, "0"))
    require(arm[-1] == "3" and arm[-2].split(",")[3] == "-"
            and arm[7].split(",")[3] == initial, "precommit timer arm differs from actual effect")
    require(tick[7].split(",")[3] == last and tick[-2].split(",")[3] == initial
            and tick[-1] == str(int(armed) - 1) and expiry[7].split(",")[3] == zero
            and expiry[-2].split(",")[3] == last and expiry[-1] == "1",
            "clock or repeated-precommit behavior differs")
    require(entered[-1] == proof, "timeout certificate differs from retained evidence")


def audit_timeout_advance(rules):
    captures = round_modes(("precommit_quorum_in_propose_advances_once",))
    prefix = "ROUND_ADVANCE_AUDIT "
    observed = [[line.split(prefix, 1)[1] for line in capture["log"].splitlines() if prefix in line]
                for capture in captures]
    require(len(observed[0]) == 1 and observed[0] == observed[1] == observed[2],
            "timeout advance differs across recorder modes")
    text = captures[0]["ROUND_TRACE"]
    match_timeout_advance(text, observed[0][0])
    lines = text.splitlines(keepends=True)
    arm = next(i for i, line in enumerate(lines) if line.startswith("Arm "))
    entry = next(i for i, line in enumerate(lines) if " Timeout:" in line)
    for bad in (lines[:arm] + lines[arm+1:], lines[:arm] + lines[arm:arm+1] + lines[arm:],
                lines[:entry] + [lines[entry].replace("Timeout:", "Jump:")] + lines[entry+1:]):
        try:
            match_timeout_advance("".join(bad), observed[0][0])
        except ValueError:
            continue
        raise ValueError("incomplete or misleading timeout capture passed")
    data = project(text)
    for rule in sorted(rules):
        replay(rule, data[rule], "P110 timeout advance witness")
    print("P110 timeout advance matched the armed clock, round entry and retained certificate.")


def match_height_installation(text, witness):
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete round capture")
    expected = [line.split() for line in witness]
    require([f[0] for f in expected] == ["first", "next", "restored"],
            "missing independent height or recovery evidence")
    first, installed, restored = [f[1:] for f in expected]
    require(first[:3] == ["4", "0", "1,1,1,1"] and installed[:3] == ["5", "-", "1,1,1"]
            and installed == restored and first[3] != installed[3],
            "fixture did not remove the local seat and reopen the installed configuration")
    rows = [row.split() for row in text.splitlines()[1:] if row.startswith("Height ")]
    require(len(rows) == 2 and all(len(row) == 23 for row in rows),
            "missing, duplicate or malformed height observation")
    for row, actual in zip(rows, (first, installed), strict=True):
        require([row[i] for i in (1, 3, 5, 16, 17)] == actual and row[15] == row[1],
                "height probe differs from actual roster, seat or configuration")


def audit_height_installation():
    captures = round_modes(("config_rotation_retires_authority_and_preserves_grid",))
    prefix = "ROUND_HEIGHT_AUDIT "
    witnesses = [[line.split(prefix, 1)[1] for line in capture["log"].splitlines() if prefix in line]
                 for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2], "installed height differs across recorder modes")
    text = captures[0]["ROUND_TRACE"]
    match_height_installation(text, witnesses[0])
    lines = text.splitlines(keepends=True)
    last = max(i for i, row in enumerate(lines) if row.startswith("Height "))
    fields = lines[last].split()
    fields[3] = "0"
    for bad in (lines[:last] + lines[last+1:], lines[:last] + lines[last:last+1] + lines[last:],
                lines[:last] + [" ".join(fields) + "\n"] + lines[last+1:]):
        try:
            match_height_installation("".join(bad), witnesses[0])
        except ValueError:
            continue
        raise ValueError("incomplete or misleading height capture passed")
    print("P110 height audit matched both installations and the reopened configuration.")


def match_reopened_rows(text, events):
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete reopened round trace")
    rows = [line.split() for line in text.splitlines()[1:]]
    require([row[0] for row in rows if row] == events
            and [len(row) for row in rows] == [17 if event == "Tick" else 15 for event in events],
            "missing, repeated or misleading recovery or tick observation")
    return rows


def match_reopened_state(row, state, table):
    require(row[1:6] + [row[7], row[14]] == state
            and row[6] == "30,5,10,3,1,2"
            and row[8:14] == [table, "0", "false", "-:-", "-:-", "-"],
            "round probe differs from the reopened or ticked state")


def match_reopened_timer(text, digest, witness, before, after_clocks, table):
    expected = [line.split() for line in witness]
    require([len(part) for part in expected] == [9, 8, 8]
            and [part[0] for part in expected] == ["opened", "restored", "ticked"],
            "missing checkpoint or clock witness")
    opened, restored, ticked = expected
    after = [*before[:5], after_clocks, before[-1]]
    require(opened[1:] == [digest, *before] and restored[1:] == before and ticked[1:] == after,
            "wrong image, recovered phase, stored votes or elapsed clock")
    rows = match_reopened_rows(text, ["Stable", "Stable", "Tick", "Stable"])
    for row, state in zip(rows, (before, before, after, after), strict=True):
        match_reopened_state(row, state, table)
    require(rows[2][-2:] == [before[5], "1"], "tick differs from the observed prior timer or online interval")
    data = project(text)
    require(len(data[1]) == 1, "expected a single elapsed transition")
    return data[1]


def capture_reopened_timer(case):
    """Prepare one checkpoint and restart independently in each recorder mode."""
    def witness(log, marker):
        return [line.split(marker, 1)[1] for line in log.splitlines() if marker in line]

    with TemporaryDirectory(prefix="round-reopen-") as path:
        image = Path(path) / "checkpoint"
        shared = {"ROUND_REOPEN_IMAGE": str(image)}
        prepare = engine_capture([case], capture_log=True, mode="off",
                                 extra=shared | {"ROUND_REOPEN_MODE": "prepare"})
        digests = witness(prepare["log"], "ROUND_REOPEN_IMAGE ")
        saved = image.read_bytes()
        require(saved and len(digests) == 1 and len(digests[0]) == 64,
                "missing saved checkpoint")
        captures = [
            engine_capture([case], "ROUND_TRACE", capture_log=True, mode=mode,
                           extra=shared | {"ROUND_REOPEN_MODE": mode})
            for mode in ("on", "off", "open-failure")
        ]
        require(image.read_bytes() == saved, "restarts modified the prepared checkpoint")
    observed = [witness(capture["log"], "ROUND_REOPEN ") for capture in captures]
    require(observed[0] == observed[1] == observed[2], "reopened phase or clock effects differ across recorder modes")
    return captures[0]["ROUND_TRACE"], digests[0], observed[0]


def audit_reopened_timer():
    trace, digest, observed = capture_reopened_timer(REOPEN)
    before = "4 2 0 Propose 1,2,3,1 4:2:35,-,-,- 4:2:E:0:-".split()
    args = digest, observed, before, "4:2:34,-,-,-", "-"
    replay(1, match_reopened_timer(trace, *args), "P110 reopened Propose timer")
    header, first, stable, tick, after = trace.splitlines(keepends=True)
    controls = (
        [header, stable, tick, after],
        [header, first, first, stable, tick, after],
        [header, first.replace("Stable ", "Height ", 1), stable, tick, after],
        [header, first.replace("4:2:35", "4:2:36", 1), stable, tick, after],
        [header, first, stable, tick.replace("4:2:35", "4:2:36", 1), after],
        [header, first, stable, after],
        [header, first, stable, tick, tick, after],
    )
    for bad in controls:
        try:
            match_reopened_timer("".join(bad), *args)
        except ValueError:
            continue
        raise ValueError("accepted a missing, repeated or false reopened round observation")
    print("Matched the saved Propose timer and first tick across three modes; rejected seven controls.")


def audit_reopened_prevote_timer():
    trace, digest, observed = capture_reopened_timer(REOPEN_PREVOTE)
    before = "4 0 0 Prevote 1,2,3,1 4:0:0,-,4:0:4,- 4:0:E:0:-,4:0:V:0:-".split()
    args = digest, observed, before, "4:0:0,-,4:0:3,-", "4:0:V:0:-"
    replay(1, match_reopened_timer(trace, *args), "P110 reopened Prevote timer")
    header, first, stable, tick, after = trace.splitlines(keepends=True)
    controls = (
        ("omitted initial sample", [header, stable, tick, after]),
        ("duplicated initial sample", [header, first, first, stable, tick, after]),
        ("reordered tick and final sample", [header, first, stable, after, tick]),
        ("wrong timer owner", [header, first.replace(",4:0:4,", ",4:1:4,", 1), stable, tick, after]),
        ("wrong elapsed interval", [header, first, stable, tick.removesuffix(" 1\n") + " 2\n", after]),
        ("missing own Prevote", [header, first.replace(",4:0:V:0:-", "", 1), stable, tick, after]),
        ("missing restored table row", [header, first.replace(" 4:0:V:0:- ", " - ", 1), stable, tick, after]),
    )
    for name, bad in controls:
        try:
            match_reopened_timer("".join(bad), *args)
        except ValueError:
            continue
        raise ValueError(f"accepted reopened Prevote observation with {name}")
    print("Matched the saved Prevote timer and first tick across three modes; rejected seven controls.")


def match_reopened_prevote_expiry(text, digest, witness):
    roster = ["4", "0", "0", "Prevote", "1,2,3,1"]
    prevote, precommit = "4:0:V:0:-", "4:0:C:0:-"
    saved_votes = f"4:0:E:0:-,{prevote}"
    before = [*roster, "4:0:0,-,4:0:4,-", saved_votes]
    near = [*roster, "4:0:0,-,4:0:1,-", saved_votes]
    zero = [*roster, "4:0:0,-,4:0:0,-", saved_votes]
    after = [*zero[:3], "Precommit", zero[4], zero[5], f"{saved_votes},{precommit}"]
    require(len(witness) == 5 and [line.split() for line in witness[:4]] == [
        ["opened", digest, *before],
        ["restored", *before],
        ["before_expiry", *near],
        ["expired", *after],
    ], "wrong checkpoint, countdown or stored vote in the independent expiry witness")
    require(re.fullmatch(rf"signed {precommit}:[0-9a-f]{{64}}", witness[4]),
            "missing signature digest for the independently observed nil precommit")

    rows = match_reopened_rows(text, ["Stable", "Stable", "Tick", "Stable", "Stable", "Tick", "Stable"])
    for row, state in zip(rows[:-1], (before, before, near, near, near, zero), strict=True):
        match_reopened_state(row, state, prevote)
    match_reopened_state(rows[-1], after, f"{prevote},{precommit}")
    require(rows[2][-2:] == [before[5], "3"] and rows[5][-2:] == [near[5], "1"],
            "expiry Tick differs from the observed prior timer or online interval")
    return project(text)[1]


def audit_reopened_prevote_expiry():
    trace, digest, observed = capture_reopened_timer(REOPEN_EXPIRY)
    replay(1, match_reopened_prevote_expiry(trace, digest, observed), "P110 reopened Prevote expiry")
    lines = trace.splitlines(keepends=True)
    controls = (
        ("omitted expiry", lines[:6] + lines[7:]),
        ("early expiry", lines[:3] + [lines[3].replace("4:0:1", "4:0:0", 1)] + lines[4:]),
        ("missing expiry precommit", lines[:-1] + [lines[-1].replace(",4:0:C:0:-", "")]),
    )
    for name, bad in controls:
        try:
            match_reopened_prevote_expiry("".join(bad), digest, observed)
        except ValueError:
            continue
        raise ValueError(f"accepted reopened Prevote expiry with {name}")
    print("Matched the recovered Prevote timer expiry and nil precommit across three modes; rejected three controls.")



def match_reopened_precommit_expiry(text, digest, witness):
    require(len(witness) == 8, "missing recovered Precommit witness")
    named = [line.split() for line in witness]
    require([row[0] for row in named] == ["opened", "restored", "before_expiry", "expired", "insufficient", "advanced", "timeout", "enter"],
            "reordered recovered Precommit witness")
    own = "4:0:E:0:-,4:0:V:0:-,4:0:C:0:-"
    before = ["4", "0", "0", "Precommit", "1,2,3,1", "4:0:0,-,4:0:4,4:0:9", own]
    near = [*before[:5], "4:0:0,-,4:0:0,4:0:1", own]
    zero = [*before[:5], "4:0:0,-,4:0:0,4:0:0", own]
    advanced = ["4", "1", "0", "Propose", "1,2,3,1", "4:1:33,-,-,-", "4:1:E:0:-"]
    proof = "Timeout:0/4:0:C:0:-,4:0:C:1:-,4:0:C:2:-"
    require(named[0][1:] == [digest, *before] and named[1][1:] == before
            and named[2][1:] == near and named[3][1:] == zero
            and named[4][1:] == zero and named[5][1:] == [*advanced[:-1], "4:1:E:0:-,4:0:V:0:-,4:0:C:0:-"]
            and named[6][1:] == [proof]
            and re.fullmatch(r"4:1:E:0:-:[0-9a-f]{64}", named[7][1]),
            "recovered countdown, stored vote or timeout proof differs from the independent fixture")
    rows = [line.split() for line in text.splitlines()[1:]]
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete recovered Precommit capture")
    require([row[0] for row in rows] == [
        "Stable", "Stable", "Tick", "Stable", "Tick", "Stable", "Stable", "Tick", "Stable",
        "Tick", "Stable", "Stable", "Enter", "Stable", "Stable", "Stable", "Stable", "Stable", "Stable"],
        "missing, repeated or reordered recovered Precommit observation")
    ticks = [row for row in rows if row[0] == "Tick"]
    require(len(ticks) == 4 and [row[-1] for row in ticks] == ["4", "4", "1", "0"], "missing or altered recovered Precommit ticks")
    middle = "4:0:0,-,4:0:0,4:0:5"
    require([row[-2] for row in ticks] == [before[5], middle, near[5], zero[5]]
            and [row[7] for row in ticks] == [middle, near[5], zero[5], zero[5]], "recovered Precommit countdown changed")
    match_reopened_state(rows[0], before, "4:0:V:0:-,4:0:C:0:-")
    match_reopened_state(rows[-1], advanced, "-")
    entries = [row for row in rows if row[0] == "Enter"]
    require(len(entries) == 1 and entries[0][1:3] == ["4", "1"] and entries[0][-1] == proof,
            "missing, repeated or misleading recovered timeout entry")
    data = project(text)
    require(len(data[1]) == 5 and len([row for row in data[10] if row["event"] == "Enter"]) == 1,
            "recovered timer replay has unexpected transitions")
    return data


def audit_reopened_precommit_expiry():
    trace, digest, observed = capture_reopened_timer(REOPEN_PRECOMMIT)
    data = match_reopened_precommit_expiry(trace, digest, observed)
    replay(1, data[1], "recovered Precommit elapsed time and entry")
    replay(10, data[10], "recovered Precommit waits for quorum")
    lines = trace.splitlines(keepends=True)
    expiry = [i for i, line in enumerate(lines) if line.startswith("Tick ")][-2]
    entry = next(i for i, line in enumerate(lines) if line.startswith("Enter "))
    controls = (
        ("omitted expiry tick", lines[:expiry] + lines[expiry+1:]),
        ("premature expiry", [line.replace("4:0:1", "4:0:0", 1) if i == expiry else line for i, line in enumerate(lines)]),
        ("wrong timeout proof", [line.replace("4:0:C:2:-", "4:0:C:3:-") if i == entry else line for i, line in enumerate(lines)]),
    )
    for label, changed in controls:
        try:
            match_reopened_precommit_expiry("".join(changed), digest, observed)
        except ValueError:
            print(label + ": detected")
        else:
            raise ValueError("accepted " + label)
    print("Recovered Precommit countdown and quorum entry match across three recorder modes.")


def match_threshold(text, witnesses):
    """Bind the finite exact-2/3 schedule to direct table, timer and own-vote reads.

    Repeated Stable rows remain counted. This checks local effects, not delivery,
    durability, arbitrary weights or other interleavings.
    """
    require(text.startswith("Round 1\n") and text.endswith("\n"), "incomplete threshold capture")
    observed = [line.split() for line in witnesses]
    labels = ["initial", *(f"{kind}{i}" for kind in ("Prevote", "Precommit") for i in range(3)),
              "elapsed10", "elapsed20"]
    require(len(observed) == 9 and all(len(row) == 7 for row in observed)
            and [row[0] for row in observed] == labels, "threshold witness schedule differs")
    votes = []
    for i, row in enumerate(observed):
        if 1 <= i <= 6:
            votes.append(f"4:0:{'V' if i <= 3 else 'C'}:{(i-1)%3}:-")
        remaining = 30 if i < 7 else 20 if i == 7 else 10
        require(row[1:] == ["4", "0", "Propose", f"4:0:{remaining},-,-,-",
                            ",".join(votes) or "-", "4:0:E:3:-"],
                "independent threshold table or timer differs")
    # Supplied votes weigh 1+1+2 = 4 of 6 in each phase. No local V/C is added.
    def state(row):
        _, height, rnd, step, timers, table, own = row
        return [height, rnd, "3", step, "1,1,2,2", "30,5,10,3,1,2", timers,
                table, "0", "false", "-:-", "-:-", "-", own]

    initial = state(observed[0])
    before = [*initial]
    before[3], before[6], before[13] = "PreRound", "-,-,-,-", "-"
    rows = [line.split() for line in text.splitlines()[1:]]
    require(len(rows) == 23 and len(rows[0]) == 23, "threshold record count differs")
    first = rows[0]
    require(first[:16] == ["Height", *before, "4"]
            and re.fullmatch(r"[a-f0-9]{64}", first[16])
            and first[17:] == [first[16], "0", "0", "false", "false", "false"],
            "threshold initialization differs")
    expected = [first, ["Enter", *initial, *before, "-"], ["Stable", *initial]]
    for row in observed[1:7]:
        expected.extend([["Stable", *state(row)]] * 2)
    for prior, after in zip(observed[6:8], observed[7:9], strict=True):
        old, new = state(prior), state(after)
        expected.extend([["Stable", *old], ["Tick", *new, old[6], "10"],
                         ["Stable", *new], ["Tick", *new, new[6], "0"]])
    require(rows == expected, "threshold capture differs from independent table/timer effects")
    return project(text)


def audit_threshold():
    captures = round_modes(["equal_two_thirds_does_not_arm_either_timer"])
    prefix = "ROUND_THRESHOLD_AUDIT "
    witnesses = [[line.split(prefix, 1)[1] for line in capture["log"].splitlines() if prefix in line]
                 for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2], "threshold effects differ across recorder modes")
    text = captures[0]["ROUND_TRACE"]
    data = match_threshold(text, witnesses[0])
    lines = text.splitlines(keepends=True)
    pos = next(i for i, row in enumerate(lines) if "4:0:V:0:-,4:0:V:1:-,4:0:V:2:- " in row)
    swapped = lines.copy()
    swapped[pos-1], swapped[pos] = swapped[pos], swapped[pos-1]
    controls = {
        "missing threshold state": lines[:pos] + lines[pos+1:],
        "duplicated threshold state": lines[:pos] + [lines[pos]] + lines[pos:],
        "reordered threshold state": swapped,
        "wrong threshold signer": [row.replace("4:0:V:2:-", "4:0:V:3:-") for row in lines],
        "invented quorum timer": [row.replace("4:0:30,-,-,-", "4:0:30,4:0:5,-,-") if i == pos else row
                                 for i, row in enumerate(lines)],
    }
    for label, changed in controls.items():
        try:
            match_threshold("".join(changed), witnesses[0])
        except ValueError:
            print(label + ": detected")
        else:
            raise ValueError("accepted " + label)
    for label, changed in {
        "missing threshold witness": witnesses[0][:-1],
        "duplicated threshold witness": witnesses[0] + [witnesses[0][-1]],
        "wrong witness signer": [row.replace("4:0:C:2:-", "4:0:C:3:-") for row in witnesses[0]],
    }.items():
        try:
            match_threshold(text, changed)
        except ValueError:
            print(label + ": detected")
        else:
            raise ValueError("accepted " + label)
    for rule in (5, 9):
        replay(rule, data[rule], "P110 exact two-thirds independent witnesses")
    print("Exact two-thirds table and timer effects match across three recorder modes.")


def engines(rules):
    data = project(engine_capture(CASES, "ROUND_TRACE")["ROUND_TRACE"])
    for n in sorted(rules):
        coverage(n, data[n])
        replay(n, data[n], "Engine")
        faults(n, data[n])
    if 6 in rules:
        unanswered()
        audit_deadlines()
    if rules & {9, 10}:
        audit_timeout_advance(rules & {9, 10})
    if rules & {5, 9}:
        audit_threshold()
    if 10 in rules:
        audit_reopened_precommit_expiry()
    if 1 in rules:
        audit_height_installation()
        audit_reopened_timer()
        audit_reopened_prevote_timer()
        audit_reopened_prevote_expiry()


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
