"""Rebuild PoW paths from a single database's BFT_FINALITY_TRACE, including restarts."""

import argparse
from bisect import bisect_left
import json
from pathlib import Path
import re

from harness_observations import ordered_observations

HASH = r"[0-9a-f]{64}"


def locations(value):
    if value == "-":
        return []
    if not re.fullmatch(r"[0-9]+:[0-9]+(,[0-9]+:[0-9]+)*", value):
        raise ValueError("invalid bond location")
    return value.split(",")


def boolean(value):
    if value not in ("true", "false"):
        raise ValueError("invalid flag")
    return value == "true"


def history(text, *, require_decision=True):
    if not text.endswith("\n"):
        raise ValueError("truncated participation trace")
    paths, deposits, citations = {}, {}, {}
    admitted = set()
    rows = []
    config = None
    boot = False
    outputs = []
    decisions = set()
    write_error = "-"
    failure_at = 0
    needs = set()
    for n, line in enumerate(text.splitlines(), 1):
        # These events share the writer's append order. Restoration may
        # close output before the writer has even produced its Boot row.
        if line.startswith("Output "):
            output = line.removeprefix("Output ")
            if output not in ("Enter", "Proposal", "Prevote", "Precommit", "Handoff", "Stop"):
                raise ValueError(f"invalid BFT output at {n}")
            outputs.append(output)
            continue
        if line.startswith("StopWriteFailed "):
            target = line.removeprefix("StopWriteFailed ")
            if (write_error != "-" or "Stop" not in outputs or target not in paths
                    or not config or config.startswith("BftFinality 1 ")):
                raise ValueError(f"invalid stop write failure at {n}")
            write_error = target
            failure_at = len(outputs)
            continue
        if line.startswith("BftFinality "):
            if boot or not re.fullmatch(r"BftFinality [1234] [0-9]+ [0-9]+", line):
                raise ValueError(f"invalid header at {n}")
            if config and config != line:
                raise ValueError("network parameters changed")
            if line.startswith("BftFinality 4 ") and outputs:
                # Since v4 the header precedes restore. An old process can
                # exit after its last output without another writer row.
                if not rows or (write_error != "-" and len(outputs) != failure_at):
                    raise ValueError(f"output outside a live process at {n}")
                if write_error == "-":
                    rows[-1]["outputs"].extend(outputs)
                    outputs = []
            config, boot = line, True
            admitted.clear()
            limit, sigma = map(int, line.split()[2:])
            continue
        inputs, state = line.split(" | ")
        event, *args = inputs.split()
        if (not config or boot != (event == "Boot")
                or len(args) != {"Boot": 0, "Commit": 4, "Decision": 0, "Replay": 1,
                                 "Need": 1, "Conflict": 1, "Proposal": 2}.get(event)):
            raise ValueError(f"unexpected event at {n}")
        boot = False
        fields = state.split()
        if len(fields) != (12 if config.startswith(("BftFinality 3 ", "BftFinality 4 ")) else 10):
            raise ValueError(f"wrong BFT state fields at {n}")
        if len(fields) == 12:
            best, fin, snapshot, held, aggregate, bonds, queued, stopped, suspended, task, record, pending = fields
        else:
            best, fin, snapshot, held, aggregate, bonds, queued, stopped, task, record = fields
            suspended, pending = "false", "-"
        if not rows:
            if snapshot != "-" or record != "-":
                raise ValueError("start tracing before the first decision")
            paths[best], deposits[best], citations[best] = [best], [], "-"
        if event == "Commit":
            child, parent, cited, created = args
            if parent not in paths or child in admitted or not re.fullmatch(HASH, child):
                raise ValueError(f"unknown parent or repeated admission at {n}")
            admitted.add(child)
            additions = locations(created)
            if any(int(a.split(":")[0]) != len(paths[parent]) for a in additions):
                raise ValueError(f"wrong bond height at {n}")
            # A restart can lose non-finalized PoW blocks. Reacquiring an
            # identical block cannot change its path, bonds or citation.
            observed = paths[parent] + [child], deposits[parent] + additions, cited
            if child in paths and observed != (paths[child], deposits[child], citations[child]):
                raise ValueError(f"changed PoW block on replay at {n}")
            paths[child], deposits[child], citations[child] = observed
            if cited != "-" and cited not in paths[child]:
                raise ValueError(f"invalid citation at {n}")
        if (not re.fullmatch(HASH, best) or best not in paths
                or any(h != "-" and h not in paths for h in (fin, snapshot, record))
                or (pending != "-" and not re.fullmatch(HASH, pending))
                or (event in ("Need", "Conflict") and not re.fullmatch(HASH, args[0]))):
            raise ValueError(f"unknown or malformed block at {n}")
        if event == "Proposal" and any(h != "-" and not re.fullmatch(HASH, h) for h in args):
            raise ValueError(f"malformed proposal at {n}")
        previous = rows[-1] if rows else None
        # Keep the established conflict independently of the stop flag, the
        # restored snapshot and the outcome of the database write.
        prior = previous["record"] if previous else "-"
        failed = previous["failed"] if previous else "-"
        if failed != "-":
            prior = failed
            # A failed sync can leave a visible write that a crash loses.
            # Seeing it in the reopened database resolves that uncertainty.
            if event == "Boot" and record != "-":
                failed = "-"
        if event == "Need":
            needs.add(args[0])
        if write_error != "-":
            if event == "Boot":
                # The failed writer aborted before emitting a Commit/Conflict.
                # Split the two lifetimes at the error, even if the next
                # process closed its output before appending its header.
                aborted, outputs = outputs[:failure_at], outputs[failure_at:]
                if (not previous or aborted.count("Stop") != 1 or aborted[-1] != "Stop"
                        or write_error not in needs | {previous["snapshot"]}
                        or prior not in ("-", write_error)):
                    raise ValueError(f"invalid interrupted stop at {n}")
                prior = write_error
                failed = "-" if record != "-" else write_error
            elif event in ("Commit", "Conflict") and prior == "-":
                # Legacy captures continued to run after the failed write.
                failed = write_error
            else:
                raise ValueError(f"unexpected stop write failure at {n}")
            write_error = "-"
        elif event in ("Commit", "Conflict") and record != "-" and previous and previous["suspended"]:
            failed = "-"
        if event == "Proposal" and (best != previous["best"][-1] or fin != previous["fin"]):
            raise ValueError(f"proposal changed the selected tip or fin at {n}")
        if event == "Decision" and snapshot == "-":
            raise ValueError(f"missing decision snapshot at {n}")
        # A held boot may reconstruct a prefix of the recorded decisions.
        # A later replay must name the actual TFC the writer was waiting for.
        prefix = (event == "Boot" and (failed != "-" or (boolean(suspended) and pending != "-"))
                  and (snapshot == "-" or snapshot in decisions))
        if event == "Replay" and (not previous or not previous["suspended"]
                                  or previous["pending"] == "-" or previous["pending"] != args[0]
                                  or snapshot not in decisions):
            raise ValueError(f"replay without a matching stored decision at {n}")
        if previous and event not in ("Decision", "Replay") and previous["snapshot"] != snapshot and not prefix:
            raise ValueError(f"snapshot changed without a decision at {n}")
        if event == "Decision":
            decisions.add(snapshot)
        confirmed = args[0] if event == "Conflict" else "-"
        if confirmed != "-" and confirmed not in paths:
            raise ValueError(f"no observed path to conflict at {n}")
        rows.append(dict(sequence=n, event=event, args=args, snapshot=snapshot,
                         offered=args[1] if event == "Proposal" else "-",
                         boot=event == "Boot", outputs=outputs,
                         path=paths.get(snapshot, []), fin=fin, held=boolean(held),
                         aggregate=boolean(aggregate), required=deposits.get(snapshot, []),
                         bonds=locations(bonds), missing=event == "Need", queued=boolean(queued),
                         stopped=boolean(stopped), suspended=boolean(suspended),
                         wasSuspended=bool(previous and previous["suspended"]),
                         best=paths[best], confirmed=paths.get(confirmed, []),
                         limit=limit, sigma=sigma, prior=prior, failed=failed,
                         record=record, pending=pending, task=boolean(task), decided=event == "Decision",
                         before=previous["fin"] if previous else fin, commit=event == "Commit",
                         oldTip=previous["best"][-1] if previous else best, cited=citations[best]))
        outputs = []
    if boot or write_error != "-" or not rows or (require_decision and not decisions):
        raise ValueError("incomplete history or no decision")
    # Catch a late send even when no writer transition follows it.
    rows[-1]["trailing_outputs"] = outputs
    rows[-1]["outputs"].extend(outputs)
    return rows


def participation_rows(text, rule):
    rows = history(text)
    if rule == "B4" and "BftFinality 1 " in text:
        raise ValueError("B4 requires a version 2 or 3 trace with signing and handoff observations")
    evidence = "path confirmed limit prior"
    if rule == "L1":
        updates = [dict(sequence=r["sequence"], oldTip=r["oldTip"], chain=r["best"],
                        snapshot=r["cited"], sigma=r["sigma"], before=r["before"], after=r["fin"],
                        **{k: r[k] for k in evidence.split()})
                   for r in rows if r["commit"] and r["before"] != "-"]
        if not updates:
            raise ValueError("no admissions with a defined previous marker for L1")
        return updates
    if rule == "R1" and not any(r["event"] == "Proposal" and r["path"]
                                and r["snapshot"] not in r["best"] and r["args"][0] != "-" for r in rows):
        raise ValueError("no proposal request away from a decided snapshot")
    fields = {
        "R1": "best path cited sigma fin offered",
        "B2": "fin path",
        "B3": evidence + " best held aggregate required bonds missing queued",
        "B4": evidence + " best failed record pending stopped suspended wasSuspended task decided before fin boot outputs",
    }[rule].split()
    return [{k: row[k] for k in ["sequence", *fields]} for row in rows]


DROP_TEST = "crosslink_dropping_bft_at_the_reorg_depth_records_it_and_keeps_pow_running"
PARKED_TEST = "crosslink_bft_decision_whose_snapshot_was_dropped_is_parked_not_aborted"
SIGNING_TEST = "crosslink_bft_round_decides_the_nodes_proposal"
REORG_TEST = "crosslink_reorg_below_decided_snapshot"
PREFIX_TEST = "crosslink_fin_stays_on_the_decided_prefix_while_best_is_on_the_other_branch"
RESTORE_TEST = "crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back"


def drop_observations(timing, log):
    """Require the complete ordered outcomes of a single depth-stop test."""
    instructions, restarts = ordered_observations(timing, log, DROP_TEST)
    if [mode for _, mode in restarts] != ["aborting", "exiting"]:
        raise ValueError("expected aborting and clean restart in the depth-stop test")
    return instructions, restarts


def parked_observations(timing, log):
    instructions, restarts = ordered_observations(timing, log, PARKED_TEST)
    if restarts:
        raise ValueError("parked-decision test must stay in one process")
    return instructions, restarts


def signing_observations(timing, log):
    instructions, restarts = ordered_observations(timing, log, SIGNING_TEST)
    body = re.findall(rf"^BFT_SNAPSHOT_HARNESS_PROPOSAL 1\.0 ({HASH}) ({HASH})$", log, re.M)
    if restarts or len(body) != 1:
        raise ValueError("missing or duplicate delivered proposal in the one-process signing scene")
    return instructions, body[0]


def reorg_observations(timing, log):
    instructions, restarts = ordered_observations(timing, log, REORG_TEST)
    if restarts:
        raise ValueError("proposal-gating test must stay in one process")
    return instructions, restarts


def prefix_observations(timing, log):
    instructions, restarts = ordered_observations(timing, log, PREFIX_TEST)
    if restarts:
        raise ValueError("decided-prefix test must stay in one process")
    return instructions, restarts


def restore_observations(timing, log):
    instructions, restarts = ordered_observations(timing, log, RESTORE_TEST)
    if [mode for _, mode in restarts] != ["aborting"]:
        raise ValueError("expected one crash restart in the lost-snapshot scene")
    return instructions, restarts


def harness_effects(timing, log, scene):
    """Comparable effects of the script with timing-dependent fields removed."""
    detailed = {
        "LOAD_POW", "LOAD_POS", "EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP",
        "EXPECT_BFT_DROPPED", "EXPECT_POW_CHAIN_LENGTH", "EXPECT_POS_CHAIN_LENGTH",
        "EXPECT_REJECTION_REASON",
    }
    if scene == "drop":
        observations, restarts = drop_observations(timing, log)
    elif scene == "parked":
        observations, restarts = parked_observations(timing, log)
        detailed.update(("BFT_RECV_PROPOSAL", "BFT_RECV_VOTE", "ADVANCE_TIME", "EXPECT_BFT_SENT",
                         "EXPECT_NODE_ALIVE"))
    elif scene == "signing":
        observations, body = signing_observations(timing, log)
        restarts = []
        detailed.update(("BFT_RECV_VOTE", "EXPECT_BFT_SENT", "EXPECT_BFT_STEP"))
    elif scene == "reorg":
        observations, restarts = reorg_observations(timing, log)
        detailed.add("EXPECT_PROPOSAL_SNAPSHOT")
    elif scene == "prefix":
        observations, restarts = prefix_observations(timing, log)
        detailed.update(("EXPECT_POW_BLOCK_FINALITY", "EXPECT_STAKING_REPLAY_MATCHES", "FIN_WATCH"))
    elif scene == "restore":
        observations, restarts = restore_observations(timing, log)
        detailed.update(("EXPECT_BFT_RESTORES", "EXPECT_NODE_ALIVE", "EXPECT_STAKING_REPLAY_MATCHES"))
    else:
        raise ValueError("unknown BFT audit scene")
    effects = [
        (r["index"], r["kind"], r.get("should_fail"), r.get("accepted"),
         r.get("message") if r["kind"] in detailed else None)
        for r in observations
    ]
    if scene == "signing":
        effects.append(("Delivered proposal body", *body))
    return restarts, effects


def matched_read(instruction, pattern, label):
    match = re.fullmatch(pattern, instruction.get("message") or "")
    if instruction.get("accepted") is not True or match is None:
        raise ValueError(f"missing successful harness {label} read")
    return match


def observed_best(instruction):
    return matched_read(instruction, rf"PoW tip: expected .+, actually ({HASH}) @ \d+", "best tip")[1]


def observed_fin(instruction):
    match = matched_read(
        instruction, rf'finalized tip: expected .+, actually (?:None|Some\(\(\d+, block::Hash\("({HASH})"\)\)\))',
        "finalized tip",
    )
    return match[1] or "-"


def observed_stop(instruction):
    state, record = matched_read(
        instruction, r"EXPECT_BFT_DROPPED: BFT dropped in memory: (true|false); database record: (.+)",
        "stop record",
    ).groups()
    if state == "false" and record == "None":
        return None
    parsed = re.fullmatch(rf'Some\(\(Height\((\d+)\), block::Hash\("({HASH})"\)\)\)', record)
    if state != "true" or not parsed:
        raise ValueError("BFT stop state and durable record disagree")
    return int(parsed[1]), parsed[2]


def audit_drop(rows, log, timing):
    """Join the depth-stop capture to completed, independently observed harness effects."""
    instructions, restarts = drop_observations(timing, log)
    if any(r["event"] not in ("Boot", "Commit", "Decision") or r["failed"] != "-" for r in rows):
        raise ValueError("unexpected writer event in depth-stop capture")
    anchor = 0
    lifetime = 0
    read_tips, read_fins, read_stops = [], [], []
    commits, boot_points, mined = [], [0], []

    def advance(event):
        nonlocal anchor
        anchor += 1
        if anchor >= len(rows) or rows[anchor]["event"] != event:
            raise ValueError(f"expected trace {event} at harness boundary")

    for instruction in instructions:
        if lifetime < len(restarts) and instruction["index"] == restarts[lifetime][0] + 1:
            advance("Boot")
            boot_points.append(anchor)
            lifetime += 1
        kind = instruction["kind"]
        message = instruction.get("message") or ""
        if kind == "LOAD_POW":
            advance("Commit")
            commits.append(anchor)
            if instruction.get("accepted") is not True:
                raise ValueError("harness PoW admission did not commit")
            if message != "accepted: PoW ingest ok":
                parsed = re.fullmatch(
                    rf"LOAD_POW from the template ({HASH}) @ Some\(\d+\), "
                    rf"\d+ transaction\(s\), parent ({HASH}): "
                    r"accepted: PoW ingest ok", message,
                )
                if not parsed or list(parsed.groups()) != rows[anchor]["args"][:2]:
                    raise ValueError("mined block differs from the harness admission")
                mined.append(anchor)
        elif kind == "LOAD_POS" and instruction.get("accepted") is True:
            if message != "accepted: PoS force feed ok":
                raise ValueError("missing successful harness decision admission")
            advance("Decision")
        elif kind == "EXPECT_POW_TIP":
            if observed_best(instruction) != rows[anchor]["best"][-1]:
                raise ValueError("best tip differs from the harness read")
            read_tips.append(anchor)
        elif kind == "EXPECT_FINALIZED_TIP":
            if observed_fin(instruction) != rows[anchor]["fin"]:
                raise ValueError("finalized tip differs from the harness read")
            read_fins.append(anchor)
        elif kind == "EXPECT_BFT_DROPPED":
            record = observed_stop(instruction)
            stopped = record is not None
            if stopped != rows[anchor]["stopped"] or (record[1] if record else "-") != rows[anchor]["record"]:
                raise ValueError("stop record differs from the harness read")
            read_stops.append((anchor, stopped))

    if anchor != len(rows) - 1 or lifetime != len(restarts):
        raise ValueError("trace has unmatched ledger events or restarts")
    if (len(commits) < 4 or len(mined) != 1 or len(boot_points) != 3
            or boot_points[1] != commits[-3] + 1
            or commits[-2:] != [boot_points[1] + 1, boot_points[1] + 2]
            or mined != [commits[-1]] or boot_points[-1] != mined[0] + 1):
        raise ValueError("missing depth commit, citation, mining or restart boundary")
    pre, depth, common, mine = commits[-4:]
    first_restart, last_restart = boot_points[1:]
    if (read_tips != [pre, depth, first_restart, common, mine, last_restart]
            or read_fins != [pre, common, mine, last_restart]
            or read_stops != [(pre, False), (depth, True),
                              (first_restart, True), (last_restart, True)]):
        raise ValueError("incomplete or misplaced depth-stop harness reads")

    # Work can finish before the first Stop. The later lifetimes restore the
    # stop before other output, and each Stop must occur in its exact interval.
    stop_rows = [rows[i] for i in (depth, first_restart, last_restart)]
    stop_sequences = [r["sequence"] for r in stop_rows]
    stops = [r["sequence"] for r in rows for output in r["outputs"] if output == "Stop"]
    if (not stop_rows[0]["outputs"] or stop_rows[0]["outputs"][-1] != "Stop"
            or any(r["outputs"] != ["Stop"] for r in stop_rows[1:])
            or stops != stop_sequences
            or any(r["outputs"] for r in rows if r["sequence"] > stop_sequences[0]
                   and r["sequence"] not in stop_sequences)):
        raise ValueError("missing, duplicate, reordered or late output at depth stop")


def audit_parked(rows, log, timing):
    """Join the park and conflict to the real vote, block request and state reads."""
    instructions, _ = parked_observations(timing, log)
    needs = [index for index, row in enumerate(rows) if row["event"] == "Need"]
    if (len(needs) < 2 or needs[0] == 0 or needs != list(range(needs[0], len(rows) - 2))
            or [row["event"] for row in rows[-2:]] != ["Conflict", "Commit"]
            or any(row["event"] not in ("Boot", "Commit", "Decision") for row in rows[:needs[0]])
            or rows[needs[0] - 1]["event"] != "Commit"
            or any(row["failed"] != "-" for row in rows)):
        raise ValueError("missing or misplaced park, conflict or later PoW commit")
    before = rows[needs[0] - 1]
    conflict, after = rows[-2:]
    snapshot = conflict["args"][0]

    prevotes = [r for r in instructions if r["kind"] == "EXPECT_BFT_SENT"]
    if len(prevotes) != 1:
        raise ValueError("expected one independent prevote observation")
    voted = matched_read(
        prevotes[0], rf"BFT sent: the node sent kind 0 at 1\.0 for ({HASH})", "prevote",
    )[1]
    votes = re.findall(
        rf"^ +P +BFT_RECV_VOTE \(precommit by finalizer (\d+) at 1\.0 for ({HASH})\)"
        r"(?: \[ SHOULD_FAIL \])?$", log, re.M,
    )
    parking = re.findall(
        rf'parking decided TFC ({HASH}) at height 1: NeedsBlock \{{ hash: BlockHash\(\\?"({HASH})\\?"\) \}}',
        log,
    )
    if (len(votes) != 3 or len({seat for seat, _ in votes}) != 3
            or any(subject != voted for _, subject in votes) or parking != [(voted, snapshot)]):
        raise ValueError("prevote, synthetic quorum and parked decision disagree")
    # The v4 writer renders a pending TFC through the reversed-display PoW
    # hash wrapper. The vote observation uses the stored-order TFC bytes.
    pending = bytes.fromhex(voted)[::-1].hex()
    for index in needs:
        row = rows[index]
        if (row["args"] != [snapshot] or not row["queued"] or not row["task"]
                or row["stopped"] or row["record"] != "-"
                or row["pending"] != ("-" if index == needs[0] else pending)):
            raise ValueError("missing or substituted pending decision or snapshot request")
    if (before["stopped"] or before["pending"] != "-"
            or conflict["queued"] or not conflict["stopped"] or conflict["task"]
            or not after["stopped"] or after["task"] or after["args"][1] != before["best"][-1]
            or any(row["record"] != snapshot or row["pending"] != pending for row in (conflict, after))
            or any(row[key] != before[key] for row in rows[needs[0]:-1]
                   for key in ("best", "fin", "snapshot"))
            or any(after[key] != before[key] for key in ("fin", "snapshot"))):
        raise ValueError("park or stop changed the selected ledger or lost its cause")

    outputs = [output for row in rows[:needs[0]] for output in row["outputs"]]
    if (outputs.count("Prevote") != 1 or "Handoff" not in outputs[outputs.index("Prevote") + 1:]
            or "Stop" in outputs
            or any(output != "Handoff" for index in needs for output in rows[index]["outputs"])
            or conflict["outputs"] != ["Stop"] or after["outputs"]):
        raise ValueError("missing prevote handoff or missing, reordered or late B4 stop output")

    admissions = [r for r in instructions if r["kind"] == "LOAD_POW"]
    quorum = [r for r in instructions if r["kind"] == "BFT_RECV_VOTE"]
    if ([r["accepted"] for r in quorum] != [True, True, False]
            or "holds back its decision at height 1" not in (quorum[-1]["message"] or "")
            or len(admissions) < 3
            or any(r["accepted"] is not True or r["message"] != "accepted: PoW ingest ok"
                   for r in admissions[:-2] + admissions[-1:])):
        raise ValueError("harness did not park on quorum after the depth commit")
    fetch = admissions[-2]
    denied = re.fullmatch(
        rf"LOAD_POW via STP peer \d+ \(answered by-hash request for ({HASH})\): "
        r"rejected: Block at height (\d+) is already finalized", fetch["message"] or "",
    )
    if fetch["accepted"] is not False or not denied or denied[1] != snapshot:
        raise ValueError("missing observed request and rejection for the conflicting snapshot")

    boundaries = [admissions[-3]["index"], quorum[-1]["index"], fetch["index"], admissions[-1]["index"]]
    if not prevotes[0]["index"] < boundaries[0] or boundaries != sorted(set(boundaries)):
        raise ValueError("parked-decision harness boundaries are out of order")
    stalls = [r for r in instructions if r["kind"] == "ADVANCE_TIME" and r["accepted"] is False]
    if (len(stalls) != 1 or not boundaries[1] < stalls[0]["index"] < boundaries[2]
            or "holds back its decision at height 1" not in (stalls[0]["message"] or "")):
        raise ValueError("harness did not observe the parked decision still waiting")

    def observed(kind, read):
        return [(bisect_left(boundaries, r["index"]) - 1, read(r))
                for r in instructions if r["kind"] == kind]

    states = [before, rows[needs[-1]], conflict, after]
    applied = observed("EXPECT_POS_CHAIN_LENGTH", lambda r: int(matched_read(
        r, r"PoS chain length: expected 1, actually (\d+)", "applied TFC count",
    )[1]))
    responding = observed("EXPECT_NODE_ALIVE", lambda r: matched_read(
        r, rf"node alive: re-submitting tip ({HASH}) at height \d+ answered Known", "live node",
    )[1])
    if (observed("EXPECT_POW_TIP", observed_best) != [(i, row["best"][-1]) for i, row in enumerate(states)]
            or observed("EXPECT_FINALIZED_TIP", observed_fin) != [(i, row["fin"]) for i, row in enumerate(states)]
            or observed("EXPECT_BFT_DROPPED", observed_stop)
            != [(1, None), (2, (int(denied[2]), snapshot))]
            or responding != [(1, before["best"][-1]), (2, conflict["best"][-1])]
            or applied != [(0, 1), (1, 1), (3, 1)]):
        raise ValueError("incomplete or differing parked-decision harness reads")


def audit_signing(rows, log, timing, parents):
    """Match the local round to consensus packets delivered to synthetic peers."""
    instructions, (tfc, first_header) = signing_observations(timing, log)
    snapshot = parents.get(first_header)
    decisions = [index for index, row in enumerate(rows) if row["decided"]]
    proposals = [index for index, row in enumerate(rows) if row["event"] == "Proposal"]
    if (snapshot is None or len(decisions) != 2 or len(proposals) != 1
            or not decisions[0] < proposals[0] < decisions[1] == len(rows) - 1
            or rows[proposals[0]]["offered"] != snapshot or rows[-1]["snapshot"] != snapshot
            or any(row["stopped"] or row["suspended"] or row["failed"] != "-" for row in rows)):
        raise ValueError("outbound proposal, host response and decided snapshot do not agree")

    sends = [r for r in instructions if r["kind"] == "EXPECT_BFT_SENT"]
    sent = [matched_read(
        r, rf"BFT sent: the node sent kind (\d+) at 1\.0 for ({HASH}|none)", "live signing send",
    ).groups() for r in sends]
    received = [r for r in instructions if r["kind"] == "BFT_RECV_VOTE"]
    applied = [r for r in instructions if r["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    if (sent != [("2", "none"), ("0", tfc), ("1", tfc)]
            or len(received) != 6 or any(r["accepted"] is not True for r in received)
            or len(applied) != 1
            or applied[0]["accepted"] is not True
            or applied[0]["message"] != "PoS chain length: expected 2, actually 2"
            or not (sends[0]["index"] < received[0]["index"] < received[2]["index"]
                    < sends[1]["index"] < sends[2]["index"] < received[3]["index"] < received[-1]["index"]
                    < applied[0]["index"])):
        raise ValueError("missing or out-of-order delivered votes and applied decision")

    tail = rows[-1]["trailing_outputs"]
    before_apply = rows[-1]["outputs"][:-len(tail)] if tail else rows[-1]["outputs"]
    early = [output for row in rows[decisions[0] + 1:proposals[0] + 1] for output in row["outputs"]]
    later = [output for row in rows[proposals[0] + 1:-1] for output in row["outputs"]] + before_apply
    if ([kind for kind in early if kind != "Handoff"] != ["Enter"]
            or [kind for kind in later if kind != "Handoff"]
            not in (["Proposal", "Prevote", "Precommit"], ["Proposal", "Prevote", "Precommit", "Enter"])
            or any(kind not in ("Enter", "Handoff") for kind in tail)):
        raise ValueError("missing, repeated or misplaced signature probe in the live round")
    prevote, precommit = later.index("Prevote"), later.index("Precommit")
    if "Handoff" not in later[prevote + 1:precommit] or "Handoff" not in later[precommit + 1:]:
        raise ValueError("missing handoff probe after a delivered vote phase")


def audit_reorg(rows, log, timing, parents):
    """Join each R1 proposal to the actual host reply and independent bracket reads."""
    instructions, _ = reorg_observations(timing, log)
    params = re.findall(r"^ +P +SET_PARAMS \((\d+) Supplied, roster \d+\)$", log, re.M)
    if (len(params) != 1 or not 0 < int(params[0]) <= len(parents)
            or instructions[0]["kind"] != "SET_PARAMS" or not instructions[0]["accepted"]):
        raise ValueError("missing accepted proposal-gating parameters")
    sigma = int(params[0])
    anchors = 0
    proposals, tips, fins, applied, stops = {}, {}, {}, {}, {}
    admissions = {
        "LOAD_POW": ("Commit", "accepted: PoW ingest ok"),
        "LOAD_POS": ("Decision", "accepted: PoS force feed ok"),
    }
    for entry in instructions:
        kind, index = entry["kind"], entry["index"]
        if kind in admissions or kind == "EXPECT_PROPOSAL_SNAPSHOT":
            event = admissions[kind][0] if kind in admissions else "Proposal"
            anchors += 1
            if anchors >= len(rows) or rows[anchors]["event"] != event:
                raise ValueError(f"trace event does not match harness instruction {index}")
            if kind in admissions:
                if entry["accepted"] is not True or entry["message"] != admissions[kind][1]:
                    raise ValueError(f"harness admission has no confirmed effect at instruction {index}")
            else:
                offered = matched_read(
                    entry, rf'expected proposal .+, got (?:None|Some\(block::Hash\("({HASH})"\)\))',
                    "proposal reply",
                )[1] or "-"
                if offered != rows[anchors]["offered"]:
                    raise ValueError("trace proposal differs from the actual host reply")
                proposals[index] = rows[anchors]
        elif kind == "EXPECT_POW_TIP":
            tips[index] = observed_best(entry)
        elif kind == "EXPECT_FINALIZED_TIP":
            fins[index] = observed_fin(entry)
        elif kind == "EXPECT_POS_CHAIN_LENGTH":
            applied[index] = int(matched_read(
                entry, r"PoS chain length: expected 4, actually (\d+)", "applied TFC count",
            )[1])
        elif kind == "EXPECT_BFT_DROPPED":
            stops[index] = observed_stop(entry)

    if (len(proposals) != 3 or anchors != len(rows) - 1 or any(row["outputs"] for row in rows)
            or stops != {list(proposals)[1] - 3: None}
            or applied != {index + 3: 4 for index in proposals}
            or set(fins) != {index + offset for index in proposals for offset in (-1, 2)}
            or set(tips) != {index + offset for index in proposals for offset in (-2, 1)}):
        raise ValueError("incomplete or reordered proposal-gating observations")
    for index, row in proposals.items():
        best, fin = tips[index - 2], fins[index - 1]
        if (tips[index + 1] != best or fins[index + 2] != fin
                or row["best"][-1] != best or row["fin"] != fin):
            raise ValueError("proposal trace or host changed the independently read best tip or fin")
        candidate = best
        for _ in range(sigma):
            candidate = parents.get(candidate)
        if candidate is None or row["sigma"] != sigma or row["args"][0] != candidate:
            raise ValueError("candidate differs from the independently reconstructed PoW ancestry")


def observed_staking_reads(entry, label, *, active_only=False):
    """Read the accepted, hash-pinned bond records and nonempty stake aggregate."""
    text = matched_read(entry, rf"{re.escape(label)} (\{{.*\}})", label)[1]
    witness = json.loads(text)
    bonds, stakes = witness.get("bonds"), witness.get("stakes")
    if not isinstance(bonds, list) or not bonds or not isinstance(stakes, list) or not stakes:
        raise ValueError("empty or malformed staking inventory")
    keys, locations, weights = set(), set(), {}
    for bond in bonds:
        if (not isinstance(bond, dict)
                or any(not isinstance(bond.get(field), str) or not re.fullmatch(HASH, bond[field])
                       for field in ("key", "txid", "target"))
                or type(bond.get("amount")) is not int or bond["amount"] <= 0
                or type(bond.get("status")) is not int or bond["status"] not in ((0,) if active_only else (0, 1))
                or not isinstance(bond.get("location"), list) or len(bond["location"]) != 2
                or any(type(i) is not int or i < 0 for i in bond["location"])):
            raise ValueError(f"malformed bond in {label}")
        location = tuple(bond["location"])
        if bond["key"] in keys or location in locations:
            raise ValueError(f"duplicated bond in {label}")
        keys.add(bond["key"])
        locations.add(location)
        if bond["status"] == 0:
            weights[bond["target"]] = weights.get(bond["target"], 0) + bond["amount"]
    aggregate = {}
    for stake in stakes:
        if (not isinstance(stake, list) or len(stake) != 2 or not isinstance(stake[0], str)
                or not re.fullmatch(HASH, stake[0]) or type(stake[1]) is not int or stake[1] <= 0
                or stake[0] in aggregate):
            raise ValueError(f"malformed or duplicated stake in {label}")
        aggregate[stake[0]] = stake[1]
    if any(aggregate.get(key, 0) < amount for key, amount in weights.items()):
        raise ValueError(f"aggregate in {label} omits active bond weight")
    return witness.get("snapshot"), witness.get("prefix"), locations, witness.get("finalized_db_tip")


def admitted_path(tip, parents):
    path = {}
    while tip is not None:
        if tip in path:
            raise ValueError("cycle in the independently admitted PoW path")
        path[tip] = None
        tip = parents.get(tip)
    return list(reversed(path))


def audit_prefix(rows, log, timing, parents):
    """Check a nonempty common fin while the selected chain excludes the snapshot."""
    instructions, _ = prefix_observations(timing, log)
    final_decision = max(i for i, row in enumerate(rows) if row["event"] == "Decision")
    # The outer contract has already bound each published snapshot to the
    # parent of the first header in its admitted TFC.
    snapshot = rows[final_decision]["snapshot"]

    decided_path = admitted_path(snapshot, parents)
    anchor = 0
    samples, eligibility, deferred, inventory = [], [], [], []
    for entry in instructions:
        kind, index = entry["kind"], entry["index"]
        if kind in ("LOAD_POW", "LOAD_POS"):
            if kind == "LOAD_POW" and entry["accepted"] is False:
                if not (entry["message"] or "").startswith("pending: "):
                    raise ValueError("obsolete-branch delivery lacked a pending verdict")
                deferred.append((index, anchor))
                continue
            observed = ("Commit", "accepted: PoW ingest ok") if kind == "LOAD_POW" else (
                "Decision", "accepted: PoS force feed ok",
            )
            anchor += 1
            if (anchor >= len(rows) or rows[anchor]["event"] != observed[0]
                    or entry["accepted"] is not True or entry["message"] != observed[1]):
                raise ValueError(f"trace admission differs from harness instruction {index}")
        elif kind == "EXPECT_POW_TIP":
            samples.append((index, anchor, "best", observed_best(entry)))
        elif kind == "EXPECT_FINALIZED_TIP":
            samples.append((index, anchor, "fin", observed_fin(entry)))
        elif kind == "EXPECT_POS_CHAIN_LENGTH":
            count = matched_read(entry, r"PoS chain length: expected 4, actually (\d+)", "applied chain count")[1]
            samples.append((index, anchor, "count", count))
        elif kind == "EXPECT_POW_BLOCK_FINALITY":
            observed = matched_read(
                entry, rf"PoW block finality at hash=({HASH}), height=[^:]+: expected .+, actually "
                r"Some\((CantBeFinalized|Finalized)\)", "snapshot eligibility",
            )
            eligibility.append((index, anchor, *observed.groups()))
        elif kind == "EXPECT_STAKING_REPLAY_MATCHES":
            inventory.append((index, anchor, entry))

    last = len(rows) - 1
    if (anchor != last or len(samples) != 12 or len(deferred) != 1
            or any(row["outputs"] or row["stopped"] or row["suspended"] for row in rows)
            or [(n, kind) for _, n, kind, _ in samples]
            != [(n, kind) for n in (final_decision, final_decision + 1, last, last)
                for kind in ("best", "fin", "count")]
            or not samples[8][0] < deferred[0][0] < samples[9][0]
            or deferred[0][1] != last):
        raise ValueError("missing or reordered decided-prefix observations")
    for start in range(0, len(samples), 3):
        index, n, _, best = samples[start]
        _, _, _, fin = samples[start + 1]
        if (samples[start + 1][0] != index + 1 or samples[start + 2][0] != index + 2
                or samples[start + 2][3] != "4"
                or rows[n]["best"][-1] != best or rows[n]["fin"] != fin
                or (fin != "-" and (fin not in decided_path or fin not in admitted_path(best, parents)))):
            raise ValueError("trace, selected chain or fin differs from the independent prefix reads")
    choices = [admitted_path(samples[i][3], parents) for i in (0, 3, 6, 9)]
    fins = [samples[i][3] for i in (1, 4, 7, 10)]
    if ([snapshot in path for path in choices] != [False, False, True, True]
            or fins[0] != "-" or fins[1] in ("-", snapshot) or fins[2:] != [snapshot, snapshot]
            or samples[6][3] != samples[9][3]
            or eligibility != [
                (samples[0][0] - 1, final_decision, snapshot, "CantBeFinalized"),
                (samples[3][0] - 1, final_decision + 1, snapshot, "CantBeFinalized"),
                (samples[6][0] - 1, last, snapshot, "Finalized"),
            ]):
        raise ValueError("missing off-best common marker, finalization or unchanged post-deferral state")

    if (len(inventory) != 2
            or [item[:2] for item in inventory] != [(samples[8][0] + i, last) for i in (1, 2)]):
        raise ValueError("missing finalized staking witnesses at the successful finalization boundary")
    stale, current = (item[2] for item in inventory)
    if (stale["should_fail"] is not True or stale["accepted"] is not False
            or stale["message"] != f"staking snapshot {fins[1]} is not the finalized DB tip {snapshot}"
            or current["should_fail"] is not False):
        raise ValueError("missing rejection of the stale finalized staking snapshot")
    observed_snapshot, prefix, observed_bonds, _ = observed_staking_reads(current, "finalized staking inventory")
    if (observed_snapshot != snapshot or prefix != decided_path
            or any(height >= len(prefix) for height, _ in observed_bonds)
            or not rows[last]["held"] or not rows[last]["aggregate"]
            or sorted(f"{height}:{index}" for height, index in observed_bonds) != sorted(rows[last]["bonds"])):
        raise ValueError("finalized staking inventory differs from the admitted prefix or writer observation")


def audit_restore(rows, log, timing):
    """Bind the lost snapshot request and replayed TFC to independent harness effects."""
    instructions, [(restart, _)] = restore_observations(timing, log)
    lives = re.split(r"^ +P +RESTART \(abort, losing non-finalized blocks from 22\)$", log, flags=re.M)
    boots = [i for i, row in enumerate(rows) if row["boot"]]
    if len(lives) != 2 or len(boots) != 2 or boots[0] != 0:
        raise ValueError("missing crash and reopened history")
    first, later = rows[:boots[1]], rows[boots[1]:]
    edges = rf"^ +P +LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)$"
    initial = re.findall(edges, lives[0], re.M)
    parents = {child: parent for _, child, parent in initial}
    front = {int(height): child for height, child, _ in initial}
    reacquired = re.findall(edges, lives[1], re.M)
    fetch = re.findall(rf"^ +P +LOAD_POW \(({HASH}) via STP peer 0\)$", lives[1], re.M)
    imported = re.findall(
        rf"^ +P +LOAD_POS \(({HASH}), snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)$",
        lives[0], re.M,
    )
    params = re.findall(r"activation_height: (\d+), roster_offset: (\d+)", lives[0])
    if (not initial or len(imported) != 3 or len(params) != 1 or len(fetch) != 1
            or any(header not in parents for _, header in imported) or fetch[0] not in parents):
        raise ValueError("missing bootstrap, admitted inputs or exact delivered snapshot identity")

    missing = fetch[0]
    kept_id, kept_header = imported[-2]
    restored_id, restored_header = imported[-1]
    kept = parents[kept_header]
    if parents[restored_header] != missing or front.get(21) != kept or front.get(22) != missing:
        raise ValueError("fetched block is not the stored decision's snapshot")
    pending = bytes.fromhex(restored_id)[::-1].hex()
    genesis = front.get(sum(map(int, params[0])))
    if ([r["snapshot"] for r in first if r["decided"]] != [genesis] + [parents[h] for _, h in imported]
            or [tuple(r["args"][:2]) for r in first if r["commit"]] != [(c, p) for _, c, p in initial]
            or [tuple(r["args"][:2]) for r in later if r["commit"]]
            != [(missing, parents[missing]), *((c, p) for _, c, p in reacquired)]):
        raise ValueError("admissions, bootstrap or restored block path differs from the harness")

    boot = later[0]
    needs = [r for r in later if r["event"] == "Need"]
    replays = [r for r in later if r["event"] == "Replay"]
    restored_at = next(i for i, r in enumerate(later) if r["commit"])
    if (not needs or len(replays) != 1 or not boot["suspended"] or boot["task"]
            or boot["pending"] != pending or boot["snapshot"] != kept
            or any(r["event"] != "Need" for r in later[1:restored_at])
            or len(needs) != restored_at - 1
            or any(r["args"] != [missing] or not r["queued"] or r["pending"] != pending
                   or r["snapshot"] != kept or not r["suspended"] or r["task"] for r in needs)
            or replays[0]["sequence"] <= later[restored_at]["sequence"]
            or replays[0]["args"] != [pending] or replays[0]["snapshot"] != missing
            or later[-1]["snapshot"] != missing or later[-1]["pending"] != "-" or later[-1]["suspended"]
            or any(r["event"] not in ("Boot", "Need", "Commit", "Replay") for r in later)
            or any(r["stopped"] or r["failed"] != "-" for r in rows)):
        raise ValueError("missing queued hash, held chain prefix or exact delayed replay")
    replay_at = later.index(replays[0])
    if any(r["outputs"] for r in later[:replay_at]):
        raise ValueError("recorded output while the retained decision still needs its snapshot")

    power = [r for r in instructions if r["kind"] == "LOAD_POW"]
    before = [r for r in power if r["index"] < restart]
    received = [r for r in power if r["index"] > restart]
    loaded = [r for r in instructions if r["kind"] == "LOAD_POS"]
    if (len(before) != len(initial) or len(loaded) != len(imported)
            or any(r["accepted"] is not True or r["message"] != "accepted: PoW ingest ok" for r in before)
            or any(r["accepted"] is not True or r["message"] != "accepted: PoS force feed ok"
                   or r["index"] >= restart for r in loaded)):
        raise ValueError("missing independent admissions before the crash")

    applied = []
    restores = []
    for r in instructions:
        if r["kind"] == "EXPECT_POS_CHAIN_LENGTH":
            length, tfc = matched_read(
                r, rf"PoS chain length: expected \d+, actually (\d+); tip expected {HASH}, actually ({HASH})",
                "applied TFC tip",
            ).groups()
            applied.append((r["index"], int(length), tfc))
        elif r["kind"] == "EXPECT_BFT_RESTORES":
            count, held = matched_read(
                r, r"BFT restores: expected \d+, held any; the node has restored (\d+) time\(s\), held (true|false)",
                "restore status",
            ).groups()
            restores.append((r["index"], int(count), boolean(held)))
    if (len(applied) != 3 or not received
            or [(length, tip) for _, length, tip in applied] != [(4, restored_id), (3, kept_id), (4, restored_id)]
            or not applied[0][0] < restart < applied[1][0] < received[0]["index"] <= received[-1]["index"] < applied[2][0]
            or len(received) != len(reacquired) + 1
            or received[0]["accepted"] is not True
            or received[0]["message"]
            != f"LOAD_POW via STP peer 0 (answered by-hash request for {missing}): accepted: PoW ingest ok"
            or any(r["accepted"] is not True or r["message"] != "accepted: PoW ingest ok" for r in received[1:])):
        raise ValueError("independent by-hash delivery or exact applied TFC witnesses are missing")
    dropped = [r for r in instructions if r["kind"] == "EXPECT_BFT_DROPPED"]
    alive = [r for r in instructions if r["kind"] == "EXPECT_NODE_ALIVE"]
    if ([(count, held) for _, count, held in restores] != [(1, True), (1, False)]
            or not applied[1][0] < restores[0][0] < received[0]["index"]
            or not applied[2][0] < restores[1][0]
            or len(dropped) != 1 or observed_stop(dropped[0]) is not None
            or len(alive) != 1 or not restores[1][0] < dropped[0]["index"] < alive[0]["index"]
            or matched_read(alive[0], rf"node alive: re-submitting tip ({HASH}) at height \d+ answered Known",
                            "live PoW tip")[1] != later[-1]["best"][-1]):
        raise ValueError("independent restore, release and live node status are missing")

    staking = [r for r in instructions if r["kind"] == "EXPECT_STAKING_REPLAY_MATCHES"]
    if (len(staking) != 2 or len(received) < 2 or any(r["should_fail"] for r in staking)
            or not restores[0][0] < staking[0]["index"] < received[0]["index"]
            or not received[0]["index"] < staking[1]["index"] < received[1]["index"]):
        raise ValueError("missing or reordered best-tip staking reads at h21 and h22")
    for entry, expected_snapshot, row in zip(staking, (kept, missing), (boot, replays[0])):
        snapshot, prefix, locations, floor = observed_staking_reads(entry, "best-tip staking reads", active_only=True)
        known_bonds = {f"{height}:{index}" for height, index in locations}
        if (snapshot != expected_snapshot or prefix != admitted_path(snapshot, parents)
                or prefix != row["best"] or not row["held"] or not row["aggregate"]
                or not isinstance(floor, list) or len(floor) != 2
                or type(floor[0]) is not int or not 0 <= floor[0] < len(prefix) - 1 or prefix[floor[0]] != floor[1]
                or known_bonds != set(row["required"]) or not known_bonds.issubset(row["bonds"])):
            raise ValueError("best-tip staking reads differ from the admitted snapshot or writer observation")


def contract(text, log, scene, timing=None):
    rows = history(text)
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    if scene == "restore":
        if timing is None or not text.startswith("BftFinality 4 "):
            raise ValueError("lost-snapshot audit requires v4 capture and independent harness evidence")
        audit_restore(rows, log, timing)
        print(f"Matched the retained prefix and exact replay across {len(rows)} restore observations.")
        return
    edges = re.findall(rf"^ +P +LOAD_POW \(\d+ - ({HASH}), parent: ({HASH})\)$", log, re.M)
    commits = [tuple(r["args"][:2]) for r in rows if r["commit"]]
    mined = len(re.findall(r"^ +P +LOAD_POW \(from the node's template(?:, into slot \d+)?\)$", log, re.M))
    if not edges or commits[:len(edges)] != edges or len(commits) != len(edges) + mined:
        raise ValueError("admission order differs from the harness")
    parents = dict(edges)
    first = re.findall(rf"^ +P +LOAD_POS \({HASH}, snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)$", log, re.M)
    decisions = [r["snapshot"] for r in rows if r["decided"]]
    boots = [r for r in rows if r["event"] == "Boot"]
    if len(boots) != 1 + log.count("RESTART at instruction "):
        raise ValueError("restart missing from history")
    if scene == "signing":
        outputs = [event for r in rows for event in r["outputs"]]
        signatures = [event for event in outputs if event != "Handoff"]
        if ("EXPECT_BFT_SENT (kind 2 at 1.0" not in log or len(decisions) != 2
                or signatures[:4] != ["Enter", "Proposal", "Prevote", "Precommit"]
                or "Handoff" not in outputs[outputs.index("Precommit") + 1:]):
            raise ValueError("missing the live finalizer's signatures or transport handoff")
    elif scene == "parked":
        needs = [r["args"][0] for r in rows if r["missing"] and r["task"]]
        conflicts = [r["args"][0] for r in rows if r["event"] == "Conflict"]
        roster = re.search(r"activation_height: (\d+), roster_offset: (\d+)", log)
        blocks = dict(re.findall(rf"^ +P +LOAD_POW \((\d+) - ({HASH}),", log, re.M))
        if (not roster or decisions != [blocks.get(str(int(roster[1]) + int(roster[2])))]
                or not needs or not conflicts or set(needs) != set(conflicts)
                or f"EXPECT_BFT_DROPPED (true over {conflicts[0]})" not in log
                or not rows[-1]["commit"]):
            raise ValueError("missing parked decision, conflicting block or subsequent mining")
    elif len(first) != 4 or decisions != [parents.get(child) for child in first]:
        raise ValueError("decision snapshots differ from the harness")
    elif scene == "reorg":
        probes = [r for r in rows if r["event"] == "Proposal"]
        expected = re.findall(rf"^ +P +EXPECT_PROPOSAL_SNAPSHOT \(({HASH}|-)\)$", log, re.M)
        if len(probes) != 3 or expected != [r["offered"] for r in probes]:
            raise ValueError("proposal replies differ from the harness")
        last = decisions[-1]
        switches = [(r["snapshot"] in r["best"], r["cited"]) for prev, r in zip(rows, rows[1:])
                    if r["commit"] and r["snapshot"] == last
                    and (last in prev["best"]) != (last in r["best"])]
        if switches != [(False, "-"), (True, "-")]:
            raise ValueError("missing uncited switches away from and back to the decision")
        for probe, away in zip(probes, (False, True, False)):
            best = probe["best"]
            n = len(best) - probe["sigma"]
            if (probe["snapshot"] != last or probe["stopped"] or not probe["held"]
                    or (last not in best) != away or n <= len(probe["path"])
                    or probe["args"] != [best[n - 1], "-" if away else best[n - 1]]):
                raise ValueError("expected a higher candidate before, during and after the fork")
        if (probes[1]["cited"] != decisions[-2] or probes[1]["fin"] != decisions[-2]
                or probes[2]["fin"] != last):
            raise ValueError("missing common citation or finality on return")
    elif scene == "drop":
        last = decisions[-1]
        if (len(boots) != 3 or mined != 1 or log.count(f"EXPECT_BFT_DROPPED (true over {last})") != 3
                or not any(r["prior"] == last and r["commit"] and r["cited"] == decisions[-2]
                           and r["before"] == decisions[-3] for r in rows)):
            raise ValueError("missing restart or a citation that challenges the freeze")
    elif scene not in ("fork", "prefix") or rows[-1]["fin"] != decisions[-1]:
        raise ValueError("missing switch to the decided branch")
    if not any(r["required"] for r in rows):
        raise ValueError("no bond created on the snapshot path")
    if timing is not None:
        audits = {"drop": audit_drop, "parked": audit_parked}
        with_parents = {"signing": audit_signing, "reorg": audit_reorg, "prefix": audit_prefix}
        if scene not in audits.keys() | with_parents.keys() or not text.startswith("BftFinality 4 "):
            raise ValueError("independent harness audit requires a version 4 trace")
        if scene in with_parents:
            with_parents[scene](rows, log, timing, parents)
        else:
            audits[scene](rows, log, timing)
    print(f"Matched admissions={len(commits)}, decisions={len(decisions)}, starts={len(boots)}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("scene")
    parser.add_argument("--harness", type=Path)
    args = parser.parse_args()
    contract(args.trace.read_text(), args.log.read_text(), args.scene,
             args.harness.read_text() if args.harness else None)
