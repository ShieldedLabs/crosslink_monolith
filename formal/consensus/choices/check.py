"""Check one or more Tenderlink rules on engine and Zebra choices."""

import argparse
from collections import defaultdict
from pathlib import Path
from tempfile import TemporaryDirectory

from replay import HERE, check, project, require
from checks import engine_capture, expect, scene, tlc

STATES = {2: 64, 3: 48, 4: 864, 7: 240, 8: 120, 12: 5760}
ENGINE = (
    "lone_heavy_self_insertion_decides",
    "any_round_dec_pending_exact_header_and_local_event",
    "preround_raw_zero_decides_without_signing",
    "propose_quorum_fallback_and_ordinary_resend",
    "same_id_different_header_pending_never_aliases",
    "form_b_waits_then_late_polka_updates_valid_without_second_precommit",
    "valid_answer_prevotes_the_value_at_once",
    "propose_timeout_prevotes_nil_before_the_first_answer",
    "an_unanswered_check_waits_past_two_ticks_until_rule_6",
    "no_is_reasked_then_valid_locks_and_decides",
    "earlier_no_does_not_block_a_pending_decision",
    "reproposal_checks_prior_round_against_the_lock",
    "host_veto_and_late_approval_have_distinct_effects",
)
PROPOSED = {
    "lone_heavy_self_insertion_decides": ("fresh", "-"),
    "reproposal_cannot_replace_the_certified_round_with_an_identical_body": ("reproposal", "0"),
}

# Require a relevant choice from every selected node scenario.
NODE = {
    "bft_round_decides_the_nodes_proposal": {2, 3, 7, 12},
    "bft_node_locked_on_a_value_does_not_prevote_a_fresh_one": {3},
    "bft_node_locked_on_a_value_proposes_it_again": {2, 4},
    "bft_node_locked_on_a_value_precommits_a_later_quorum": {3, 7},
    "bft_late_quorum_changes_the_next_proposal_without_a_second_precommit": {2, 4, 7, 8},
    "bft_nil_quorum_preserves_the_previous_proposal": {2, 4, 8},
    "bft_quorum_for_a_replacement_proposal": {3, 7},
    "bft_node_given_another_value_decides_what_the_rest_precommitted": {12},
    "live_bft_quorum_is_strict": {12},
}


def model(rule):
    spec = HERE.parent / "spec"
    expect(tlc(HERE / "ChoiceCases.tla", HERE / f"TL{rule}.cfg",
               spec / "Choices.tla", spec / "Voting.tla"),
           f"Rule {rule} choices", states=STATES[rule])


def replay(rule, records, label):
    require(records, f"no Rule {rule} observations from {label}")
    for i in range(0, len(records), 100):
        batch = records[i:i+100]
        expect(check(rule, batch), f"{label} Rule {rule} from {i+1}", states=len(batch))


def nodes(rules):
    data = defaultdict(list)
    for name, covers in NODE.items():
        if not rules.intersection(covers):
            continue
        captured = project(scene(name, "CHOICE_TRACE")["CHOICE_TRACE"])
        require(covers <= captured.keys(), f"{name}: missing choices {covers - captured.keys()}")
        if name == "bft_quorum_for_a_replacement_proposal":
            require(any(r["prevote"] not in (0, r["p"]["value"]) for r in captured[7]),
                    "missing proposal replacement between phases")
        for rule in rules.intersection(captured):
            data[rule].extend(captured[rule])
        print(name, sorted(captured), flush=True)
    for rule in sorted(rules):
        records = data[rule]
        if rule == 2:
            require({r["p"]["fresh"] for r in records} == {True, False}, "missing proposer path")
        if rule == 3:
            require(any(r["before"]["lock"]["value"] and r["vote"] == 0 for r in records),
                    "missing lock conflict")
        if rule == 4:
            require(any(r["before"]["lock"]["value"] != r["vote"] and r["vote"] for r in records),
                    "missing later certificate for a different value")
        if rule == 7:
            require(any(r["step"] == "Precommit" and r["before"]["lock"]["value"] for r in records),
                    "missing late quorum with a previous lock")
        if rule == 8:
            require({r["expired"] for r in records} == {True, False}, "missing nil trigger")
        replay(rule, records, "Zebra")


def damaged_capture(text):
    """Dropping any one of the critical adjacent observations must invalidate a trace."""
    lines = text.splitlines(keepends=True)
    for event in ("Proposed", "Signed", "Decide"):
        i = next(i for i, line in enumerate(lines) if line.startswith(event + " "))
        try:
            project("".join(lines[:i] + lines[i+1:]))
        except ValueError as exc:
            require("missing or mismatched" in str(exc) or "ends before" in str(exc), str(exc))
        else:
            raise ValueError(f"undetected missing {event}")
    print("Detected all three dropped output records", flush=True)


def faults(rule, rows):
    def reject(label, row, **changes):
        expect(check(rule, [dict(row, **changes)]), label, violation=f"ObservedTL{rule}")

    if rule == 2:
        a = next(r for r in rows if not r["p"]["fresh"])
        reject("Wrong proposer", a, me=0)
        reject("Re-proposed without host approval", a, yes=False)
        reject("Forgot valid value", a, p=dict(a["p"], fresh=True))
        reject("Re-proposed another body", a, p=dict(a["p"], value=a["p"]["value"]+1))
        reject("Another seat's turn", a, order=a["order"][1:] + a["order"][:1])
        reject("Changed valid round", a, p=dict(a["p"], prior=a["round"]))
    if rule == 3:
        a = next(r for r in rows if r["vote"] and not r["expired"])
        reject("Missing policy approval", a, yes=False)
        reject("Invalid proposal", a, p=dict(a["p"], valid=False))
        reject("Unresolved validation", a, p=dict(a["p"], checking=True))
        reject("Ignored lock", a, before=dict(a["before"], lock=dict(value=a["vote"]+1, round=0)))
        reject("Premature nil", a, yes=False, vote=0)
    if rule == 4:
        a = next(r for r in rows if r["vote"] and r["before"]["lock"]["value"])
        proof = a["proof"]
        reject("Missing proof", a, proof=dict(proof, votes=[]))
        reject("Wrong round", a, proof=dict(proof, round=a["round"]))
        reject("Wrong value", a, proof=dict(proof, value=a["vote"]+1))
        reject("Repeated signer", a, proof=dict(proof, votes=proof["votes"]*2))
        old = next(r for r in rows if r["p"]["justified"] and not r["vote"] and r["p"]["valid"])
        reject("Bypassed newer lock", old, yes=True, vote=old["p"]["value"])
        wait = next(r for r in rows if not r["p"]["justified"] and r["p"]["valid"])
        reject("Premature nil without certificate", wait, expired=False)
    if rule == 7:
        a = next(r for r in rows if r["step"] == "Prevote")
        old, new = a["before"], a["after"]
        reject("No host approval", a, yes=False)
        reject("Unlocked precommit", a, after=dict(new, lock=old["lock"]))
        reject("Precommit without adoption", a, after=dict(new, valid=old["valid"]))
        reject("Lock without precommit", a, after=dict(new, pc=old["pc"]))
        reject("Missing counted votes", a, counted=[])
        reject("Wrong certificate", a, cert=dict(a["cert"], phase="C"))
        late = next(r for r in rows if r["step"] == "Precommit")
        reject("Relocked on late quorum", late, after=dict(late["after"], lock=late["after"]["valid"]))
        reject("Second precommit", late, after=dict(late["after"], pc=new["pc"]))
    if rule == 8:
        a = next(r for r in rows if r["expired"])
        reject("Missing expiry", a, expired=False, counted=[])
        q = next(r for r in rows if not r["expired"])
        reject("Lost nil quorum", q, counted=[])
        reject("Changed lock", a, after=dict(a["after"], lock=dict(value=1, round=0)))
        reject("Late nil", a, step="Precommit")
    if rule == 12:
        a = next(r for r in rows if len(r["cert"]["votes"]) >= 3)
        p, cert = a["p"], a["cert"]
        reject("Negative validity answer", a, p=dict(p, valid=False))
        reject("Wrong proposal body", a, p=dict(p, body=p["body"]+1))
        reject("Wrong proposer", a, p=dict(p, signer=0))
        reject("No quorum", a, cert=dict(cert, votes=cert["votes"][:2]))
        reject("Repeated signer", a, cert=dict(cert, votes=cert["votes"]*2))
        for field, value in (("phase", "V"), ("value", 0), ("round", p["round"]+1)):
            first, *others = cert["votes"]
            reject(f"Mixed {field}", a, cert=dict(cert, votes=[dict(first, **{field: value}), *others]))


def match_proposed(trace, witness, stage, expected_prior):
    """Check the exact hashes and coordinates before the model interns IDs."""
    require(len(witness) == 1, "expected one independently observed proposal")
    actual_stage, height, round_, seat, header, body = witness[0].split()
    h, r, signer, prior, digest = header.split(":")
    require((actual_stage, h, r, signer, prior, digest)
            == (stage, height, round_, seat, expected_prior, body),
            "fixture did not observe the expected locally published proposal")
    expected = f"Proposed {height} {round_} {seat} Propose {header} {body}"
    proposed = [line for line in trace.splitlines() if line.startswith("Proposed ")]
    require(proposed == [expected], "Proposed probe differs from actual signed header or body")
    return project(trace)


def audit_proposed():
    rows = []
    for case, (stage, prior) in PROPOSED.items():
        captures = [
            engine_capture([case], "CHOICE_TRACE", capture_log=True, mode=mode,
                           extra={"CHOICE_PROPOSED_AUDIT": mode})
            for mode in ("on", "off", "open-failure")
        ]
        prefix = "CHOICE_PROPOSED "
        observed = [[line.split(prefix, 1)[1] for line in capture["log"].splitlines() if prefix in line]
                    for capture in captures]
        require(observed[0] == observed[1] == observed[2],
                "published proposal differs across recorder modes")
        trace = captures[0]["CHOICE_TRACE"]
        expected = observed[0]
        data = match_proposed(trace, expected, stage, prior)
        require(len(data.get(2, ())) == 1, "missing Rule 2 witness")
        rows.extend(data[2])
        lines = trace.splitlines(keepends=True)
        i = next(i for i, line in enumerate(lines) if line.startswith("Proposed "))
        require(lines[i - 1].startswith("Change "), "missing publication's descriptor change")

        # A consistent hash substitution preserves every equality used by
        # Rule 2 and the original projection. The real retained bytes did
        # not change, so the independent witness must reject it.
        body = expected[0].split()[-1]
        substitute = ("0" if body[0] != "0" else "1") + body[1:]
        misleading = trace.replace(body, substitute)
        require(misleading != trace and project(misleading) == data,
                "hash substitution no longer preserves the old projection")
        for bad in (
            "".join(lines[:i] + lines[i+1:]),
            "".join(lines[:i+1] + lines[i:]),
            "".join(lines[:i-1] + [lines[i], lines[i-1]] + lines[i+1:]),
            misleading,
        ):
            try:
                match_proposed(bad, expected, stage, prior)
            except ValueError:
                continue
            raise ValueError(f"accepted missing, duplicated, reordered or misleading {stage} probe")
    replay(2, rows, "P110 local proposal witnesses")
    print("Matched fresh and same-body re-proposals across three modes; rejected eight controls.")


def proof_witness(log):
    def rows(prefix):
        return [line.split(prefix, 1)[1] for line in log.splitlines() if prefix in line]
    return rows("CHOICE_PROOF_INPUT "), rows("CHOICE_PROOF_OUTCOME ")


def match_proofs(trace, witness):
    """Join raw verified group probes to fixture inputs and actual justification."""
    inputs, outcomes = witness
    frames = [line.split(maxsplit=1) for line in inputs]
    require([label for label, _ in frames] == ["unrelated", "matching", "matching", "repeat"],
            "missing or misordered independent proof inputs")
    outcomes = [line.split() for line in outcomes]
    require(len(outcomes) == 5 and all(len(row) == 4 for row in outcomes),
            "missing independent proposal outcomes")
    body = outcomes[0][2]
    require(outcomes == [
        ["unrelated", "false", body, "-"],
        ["below_quorum", "false", body, "-"],
        ["matching", "true", body, body],
        ["repeat", "true", body, body],
        ["wrong_round", "true", body, body],
    ], "independent install, justification or own vote outcome differs")

    lines = trace.splitlines()
    probes = [(i, line) for i, line in enumerate(lines) if line.startswith("Proof ")]
    require([line for _, line in probes] == [line for _, line in frames],
            "proof probes differ from ordered verified input groups")
    votes = [(i, line.split()[-1]) for i, line in enumerate(lines)
             if line.startswith("Signed ") and ":V:" in line.split()[-1]]
    require(len(votes) == 1 and votes[0][1] == f"4:2:V:0:{body}"
            and probes[2][0] < votes[0][0] < probes[3][0],
            "matching proof and actual prevote differ in identity or order")
    data = project(trace)
    require(len(data.get(4, ())) == 1 and data[4][0]["p"]["justified"],
            "missing justified prior-round vote")
    return data


def audit_proofs():
    captures = [
        engine_capture(["reproposal_proof_groups_and_actual_justification"], "CHOICE_TRACE",
                       capture_log=True, mode=mode, extra={"CHOICE_PROOF_AUDIT": mode})
        for mode in ("on", "off", "open-failure")
    ]
    witnesses = [proof_witness(capture["log"]) for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2],
            "proof inputs or actual proposal outcomes differ across recorder modes")
    trace = captures[0]["CHOICE_TRACE"]
    data = match_proofs(trace, witnesses[0])
    lines = trace.splitlines(keepends=True)
    unrelated, first, matching, repeat = (i for i, line in enumerate(lines) if line.startswith("Proof "))
    omitted_unrelated = "".join(lines[:unrelated] + lines[unrelated+1:])
    omitted_repeat = "".join(lines[:repeat] + lines[repeat+1:])
    require(project(omitted_unrelated) == project(omitted_repeat) == data,
            "omitting an unused proof no longer preserves the model projection")
    reordered = lines.copy()
    reordered[first], reordered[matching] = lines[matching], lines[first]
    changed = lines.copy()
    changed[unrelated] = changed[unrelated].replace(":V:3:", ":V:0:", 1)
    require(changed != lines, "proof signer control changed nothing")
    for bad in (omitted_unrelated, omitted_repeat, "".join(reordered), "".join(changed),
                "".join(lines[:matching+1] + lines[matching:])):
        try:
            match_proofs(bad, witnesses[0])
        except ValueError:
            continue
        raise ValueError("accepted missing, duplicate, reordered or substituted proof")
    replay(4, data[4], "P110 prior-round proof witness")
    print("Matched ordered proof groups and actual justification across three modes; rejected five controls.")


def refusal_witness(log):
    def rows(prefix):
        return [line.split(prefix, 1)[1] for line in log.splitlines() if prefix in line]
    return rows("CHOICE_REFUSAL "), rows("CHOICE_REFUSAL_OUTCOME ")


def match_refused_proofs(trace, witness):
    inputs, outcomes = witness
    frames = [line.split(maxsplit=1) for line in inputs]
    require([label for label, _ in frames] == ["lost", "competing", "competing", "survives"],
            "missing ordered independent refusal inputs")
    outcomes = [line.split() for line in outcomes]
    require(len(outcomes) == 3 and all(len(row) == 4 for row in outcomes),
            "missing independently observed refusal outcomes")
    value = outcomes[1][-1]
    require(value != "-" and outcomes == [
        ["lost", "false", "1", "-"],
        ["competing", "true", "1", value],
        ["survives", "true", "1", value],
    ], "local justification, refusal count or actual prevote differs")
    observed = [line for line in trace.splitlines() if line.startswith("Proof ")]
    require(observed == [line for _, line in frames],
            "proof differs from raw groups or unrefused votes at the engine boundary")
    data = project(trace)
    cases = data.get(4, [])
    require([row["p"]["justified"] for row in cases] == [False, True, True]
            and [[v["signer"] for v in row["proof"]["votes"]] for row in cases]
            == [[], [2, 3], [2, 3]]
            and all(row["vote"] == (row["p"]["value"] if row["p"]["justified"] else 0)
                    for row in cases),
            "replay supplied an ineligible or wrong prior-round proof")
    return cases


def audit_refused_proofs():
    captures = [
        engine_capture(["prior_round_proof_distinguishes_locally_refused_votes"], "CHOICE_TRACE",
                       capture_log=True, mode=mode, extra={"CHOICE_REFUSAL_AUDIT": mode})
        for mode in ("on", "off", "open-failure")
    ]
    witnesses = [refusal_witness(capture["log"]) for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2],
            "locally counted proof votes or outcomes differ across recorder modes")
    trace = captures[0]["CHOICE_TRACE"]
    replay(4, match_refused_proofs(trace, witnesses[0]), "P110 raw and unrefused proof witness")
    lines = trace.splitlines(keepends=True)
    first = next(i for i, line in enumerate(lines) if line.startswith("Proof "))
    require(lines[first].endswith(" false\n"), "first group must lose local quorum")
    invented = lines.copy()
    invented[first] = invented[first].removesuffix(" false\n") + " true\n"
    try:
        project("".join(invented))
    except ValueError as exc:
        require("misreported raw or local proof quorum" in str(exc), str(exc))
    else:
        raise ValueError("accepted invented quorum on the unrefused subset")
    try:
        match_refused_proofs("".join(lines[:first] + lines[first+1:]), witnesses[0])
    except ValueError:
        pass
    else:
        raise ValueError("accepted a missing raw group")

    # A real nil deadline used to fail correspondence: the older proof
    # format carried the verified group but could not convey local refusal.
    legacy = "Choice 1\n" + "".join(
        line.rsplit(maxsplit=3)[0] + "\n" if line.startswith("Proof ") else line
        for line in lines[1:]
    )
    expect(check(4, project(legacy)[4][:1]), "Raw verified quorum misrepresents refusal",
           violation="ObservedTL4")
    # The recorder can open while a restored engine is already proposing.
    resumed = lines[0] + "".join(lines[first:])
    resumed_cases = project(resumed)[4]
    require(resumed_cases == project(trace)[4],
            "a capture starting at Proof lost its refusal or justification observations")
    mismatched = lines.copy()
    mismatched[first] = mismatched[first].replace(" 1,6,2,1 ", " 2,12,4,2 ", 1)
    require(mismatched != lines, "roster disagreement control changed nothing")
    try:
        project("".join(mismatched))
    except ValueError as exc:
        require("proof roster differs from its context" in str(exc), str(exc))
    else:
        raise ValueError("accepted a proof with a different active roster")
    print("Matched refused and surviving quorums across three modes; reproduced the legacy replay fault.")


def reopen_observation(log, marker):
    rows = [line.split(marker, 1)[1] for line in log.splitlines() if marker in line]
    require(len(rows) == 1, f"expected one independent {marker.strip()} observation")
    return rows[0]


def match_reopened_proof(trace, witness):
    restored, proposal, prevote = witness
    _, context = restored.split(maxsplit=1)
    subject, roster, votes = proposal.split()
    value = subject.rsplit(":", 1)[1]
    lines = trace.splitlines()
    require(lines[:2] == [
        "Choice 2", f"Proof {context} {subject} V:0:{value}/{votes} {roster} {votes} true",
    ] and sum(line.startswith("Proof ") for line in lines) == 1,
            "fresh recorder must begin with the recovered proposal's single exact proof")
    require([line.split()[-1] for line in lines if line.startswith("Signed ")] == [prevote],
            "recovered proposal probe differs from the single emitted signed vote")
    rows = project(trace)[4]
    require(len(rows) == 1 and rows[0]["p"]["justified"] and rows[0]["vote"] == rows[0]["p"]["value"],
            "restored-engine capture lacks a justified proposal vote")
    return rows


def audit_reopened_proof():
    case = "reopened_propose_starts_choice_capture_with_a_proof"
    with TemporaryDirectory(prefix="choice-reopen-") as path:
        image = Path(path) / "checkpoint"
        prepare = engine_capture([case], capture_log=True, mode="off",
                                 extra={"CHOICE_REOPEN_MODE": "prepare", "CHOICE_REOPEN_IMAGE": str(image)})
        require(image.stat().st_size > 0, "missing exported checkpoint")
        digest = reopen_observation(prepare["log"], "CHOICE_REOPEN_IMAGE ")
        captures = [
            engine_capture([case], "CHOICE_TRACE", capture_log=True, mode=mode,
                           extra={"CHOICE_REOPEN_MODE": mode, "CHOICE_REOPEN_IMAGE": str(image)})
            for mode in ("on", "off", "open-failure")
        ]
    markers = ["CHOICE_REOPEN_RESTORED ", "CHOICE_REOPEN_PROOF ", "CHOICE_REOPEN_PREVOTE "]
    witnesses = [tuple(reopen_observation(capture["log"], key) for key in markers)
                 for capture in captures]
    require(witnesses[0] == witnesses[1] == witnesses[2]
            and witnesses[0][0] == f"{digest} 4 2 0 Propose",
            "reopened checkpoint or actual outcome differs across recorder modes")
    trace = captures[0]["CHOICE_TRACE"]
    replay(4, match_reopened_proof(trace, witnesses[0]), "P110 fresh capture on reopened Propose")

    lines = trace.splitlines(keepends=True)
    missing = "".join(lines[:1] + lines[2:])
    expect(check(4, project(missing)[4]), "Omitted first proof after reopening", violation="ObservedTL4")
    for damaged in (missing, "".join(lines[:2] + lines[1:]),
                    "".join(line for line in lines if not line.startswith("Signed "))):
        try:
            match_reopened_proof(damaged, witnesses[0])
        except ValueError:
            continue
        raise ValueError("accepted missing proof or missing signed vote after reopening")
    print("Matched the first proof and actual vote after process reopen across three modes.")


def change_lifetimes(trace):
    require(trace.startswith(("Choice 1\n", "Choice 2\n")) and trace.endswith("\n"),
            "incomplete choice capture")
    lifetimes = []
    for raw in trace.splitlines()[1:]:
        row = raw.split()
        require(len(row) >= 5, "short choice record")
        if row[0] == "Change":
            require(len(row) == 27, "short descriptor change")
            if row[4] == "PreRound":
                lifetimes.append([])
        require(lifetimes, "choice capture starts after round entry")
        lifetimes[-1].append(row)
    require(len(lifetimes) == 2, "expected two independent fixture lifetimes")
    return lifetimes


def match_late_changes(trace, witness):
    """Join the selected late pass to actual retained lock and valid roles."""
    observations = [line.split() for line in witness]
    require(len(observations) == 4 and all(len(row) == 11 for row in observations)
            and [row[:2] for row in observations]
            == [["veto", "before"], ["veto", "after"], ["approval", "before"], ["approval", "after"]],
            "missing or reordered independent role snapshots")
    veto_before, veto_after, before, after = [row[2:] for row in observations]
    require(veto_before == veto_after == before and before[:6] == after[:6]
            and before[5:8] == ["-:-", "-", "-"] and before[8] == after[8] == "4:0:C:1:-"
            and after[6] == "0" and after[7] != "-",
            "fixture lacks stable veto and late valid-value adoption")

    def valid(token):
        return "-" if token == "-" else token.rsplit("/", 1)[0]

    for i, lifetime in enumerate(change_lifetimes(trace)):
        promotions = [j for j, row in enumerate(lifetime) if row[0] == "Change"
                      and row[4] == "Prevote" and row[19] == "Precommit"]
        require(len(promotions) == 1, "missing or duplicate nil precommit phase promotion")
        late = lifetime[promotions[0]+1:]
        changes = [row for row in late if row[0] == "Change"]
        require(len(changes) == i, "veto or late approval has the wrong number of changes")
        require(not any(row[0] == "Signed" for row in late), "unexpected second signature")
        if i:
            row = changes[0]
            old = row[1:5] + [row[6], row[11], row[12], valid(row[13]), row[16]]
            new = [row[1], row[18], row[3], row[19], row[6], row[20], row[21], valid(row[22]), row[25]]
            require(old == before and new == after,
                    "Change differs from independent lock, valid proposal or precommit intent observations")
    data = project(trace)
    require(len(data.get(7, ())) == 1 and data[7][0]["step"] == "Precommit",
            "missing single late-adoption transition")
    return data


def audit_late_changes():
    captures = [
        engine_capture(["host_veto_and_late_approval_have_distinct_effects"], "CHOICE_TRACE",
                       capture_log=True, mode=mode, extra={"CHOICE_CHANGE_AUDIT": mode})
        for mode in ("on", "off", "open-failure")
    ]
    prefix = "CHOICE_CHANGE "
    witness = [[line.split(prefix, 1)[1] for line in capture["log"].splitlines() if prefix in line]
               for capture in captures]
    require(witness[0] == witness[1] == witness[2], "late role observations differ across recorder modes")
    trace = captures[0]["CHOICE_TRACE"]
    data = match_late_changes(trace, witness[0])
    lines = trace.splitlines(keepends=True)
    changes = [(i, line.split()) for i, line in enumerate(lines) if line.startswith("Change ")]
    second = [i for i, row in changes if row[4] == "PreRound"][1]
    adoption, fields = next((i, row) for i, row in changes if row[4] == row[19] == "Precommit")
    body = fields[6].rsplit(":", 2)[1]
    misleading = trace.replace(body, ("0" if body[0] != "0" else "1") + body[1:])
    require(misleading != trace and project(misleading) == data,
            "role hash substitution no longer preserves the old projection")
    wrong_lock = fields.copy()
    wrong_lock[20] = f"{fields[18]}:{body}"
    for bad in (
        "".join(lines[:adoption] + lines[adoption+1:]),
        "".join(lines[:adoption+1] + lines[adoption:]),
        "".join(lines[:second] + [lines[adoption]] + lines[second:]),
        "".join(lines[:adoption] + [" ".join(wrong_lock) + "\n"] + lines[adoption+1:]),
        misleading,
    ):
        try:
            match_late_changes(bad, witness[0])
        except ValueError:
            continue
        raise ValueError("accepted missing, duplicate or misleading late descriptor change")
    replay(7, data[7], "P110 late-approval descriptor witness")
    print("Matched veto and late-adoption descriptor roles across three modes; rejected five controls.")


def replacement_witness(log):
    return [line[start:].split() for line in log.splitlines()
            if (start := line.find("CHOICE_SLOT_")) >= 0]


def replacement_promotions(lifetime):
    return [row for row in lifetime if row[0] == "Change" and row[2] == "1"
            and row[4] == "Prevote" and row[19] == "Precommit"]


def match_replacement_roles(trace, witness):
    require([row[:2] for row in witness] == [
        ["CHOICE_SLOT_WRITE", "before"], ["CHOICE_SLOT_WRITE", "after"],
        ["CHOICE_SLOT_ROLES", "before"], ["CHOICE_SLOT_ROLES", "after"],
        ["CHOICE_SLOT_OUTCOME", "true"], ["CHOICE_SLOT_OUTCOME", "false"],
    ] and list(map(len, witness)) == [6, 6, 10, 10, 4, 4],
            "missing or unordered physical slot and descriptor snapshots")
    before_write, after_write, before, after, adopt, decline = [row[2:] for row in witness]
    current, evicted, retained, valid = before_write
    require(current != retained and after_write == [current, adopt[0], retained, valid]
            and evicted == decline[0] and adopt[0] != evicted
            and decline[1] == valid and adopt[1] == adopt[0] + ":Valid"
            and before[2:4] == after[2:4] == [current, adopt[1]],
            "fixture did not reuse only the unreferenced slot")

    adopted, declined = map(replacement_promotions, change_lifetimes(trace))
    require(len(adopted) == 1 and not declined,
            "expected one round-1 adoption and none without quorum")
    row = adopted[0]
    old = [row[2], row[4], current, row[6], row[11], row[12], row[13].rsplit("/", 1)[0], row[16]]
    new = [row[18], row[19], current, row[6], row[20], row[21], row[22].rsplit("/", 1)[0], row[25]]
    require(old == before and new == after
            and [row[14], row[17], row[23], row[26]] == ["-"] * 4
            and row[15] == row[24] == f"{row[1]}:{row[2]}:V:{row[3]}:-"
            and old[6].split("/", 1)[0] == valid and new[6].split("/", 1)[0] == adopt[1],
            "Change differs from the storage-boundary roles")
    data = project(trace)
    require(len(data.get(7, ())) == 3 and sum(r["round"] == 1 for r in data[7]) == 1,
            "missing replacement proof or initial lock")
    return data


def audit_replacement():
    captures = [
        engine_capture(["later_lock_reuses_only_the_unreferenced_physical_slot"], "CHOICE_TRACE",
                       capture_log=True, mode=mode, extra={"CHOICE_REPLACEMENT_AUDIT": mode})
        for mode in ("on", "off", "open-failure")
    ]
    witness = [replacement_witness(capture["log"]) for capture in captures]
    require(witness[0] == witness[1] == witness[2], "physical observations differ across recorder modes")
    trace = captures[0]["CHOICE_TRACE"]
    data = match_replacement_roles(trace, witness[0])
    adopted = replacement_promotions(change_lifetimes(trace)[0])[0]
    original = " ".join(adopted) + "\n"
    stale = adopted.copy()
    stale[6] = witness[0][0][3] + ":Valid"
    false_prior = adopted.copy()
    false_prior[11:14] = ["-:-", "-", "-"]
    for bad in ("", original * 2, " ".join(stale) + "\n", " ".join(false_prior) + "\n"):
        try:
            match_replacement_roles(trace.replace(original, bad, 1), witness[0])
        except ValueError:
            continue
        raise ValueError("accepted missing or incorrect replacement adoption")
    replay(7, data[7], "P110 physical replacement descriptor witness")
    print("Matched physical reuse and lock adoption across three modes; rejected four controls.")


def engine(rules):
    text = engine_capture(ENGINE, "CHOICE_TRACE")["CHOICE_TRACE"]
    records = project(text)
    damaged_capture(text)
    if 2 in rules:
        audit_proposed()
    if 4 in rules:
        audit_proofs()
        audit_refused_proofs()
        audit_reopened_proof()
    if 7 in rules:
        audit_late_changes()
        audit_replacement()
    for rule in sorted(rules):
        rows = records[rule]
        replay(rule, rows, "Engine")
        faults(rule, rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rule", type=int, choices=tuple(STATES))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    mode.add_argument("--node-only", action="store_true")
    mode.add_argument("--node", action="store_true", help="include Zebra scenarios")
    mode.add_argument("--replay", type=Path, nargs="+", metavar="CHOICE_TRACE")
    args = parser.parse_args()
    rules = {args.rule} if args.rule else set(STATES)
    if args.replay:
        for path in args.replay:
            data = project(path.read_text(encoding="utf-8"))
            for rule in sorted(rules if args.rule else data):
                replay(rule, data.get(rule), path.name)
        return
    if not args.engine_only and not args.node_only:
        for rule in sorted(rules):
            model(rule)
    if not args.model_only and not args.node_only:
        engine(rules)
    if args.node or args.node_only:
        nodes(rules)


if __name__ == "__main__":
    main()
