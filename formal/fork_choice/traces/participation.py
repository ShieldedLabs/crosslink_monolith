"""Rebuild PoW paths from a single database's BFT_FINALITY_TRACE, including restarts."""

import argparse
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


def drop_observations(timing, log):
    """Require the complete ordered outcomes of a single depth-stop test."""
    instructions, restarts = ordered_observations(timing, log, DROP_TEST)
    if [mode for _, mode in restarts] != ["aborting", "exiting"]:
        raise ValueError("expected aborting and clean restart in the depth-stop test")
    return instructions, restarts


def harness_effects(timing, log, scene):
    """Comparable effects of the script with timing-dependent fields removed."""
    if scene != "drop":
        raise ValueError("independent harness audit currently covers the depth-stop scene")
    observations, restarts = drop_observations(timing, log)
    detailed = {
        "LOAD_POW", "LOAD_POS", "EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP",
        "EXPECT_BFT_DROPPED", "EXPECT_POW_CHAIN_LENGTH", "EXPECT_POS_CHAIN_LENGTH",
        "EXPECT_REJECTION_REASON",
    }
    return restarts, [
        (r["index"], r["kind"], r.get("should_fail"), r.get("accepted"),
         r.get("message") if r["kind"] in detailed else None)
        for r in observations
    ]


def matched_read(instruction, pattern, label):
    match = re.fullmatch(pattern, instruction.get("message") or "")
    if instruction.get("accepted") is not True or match is None:
        raise ValueError(f"missing successful harness {label} read")
    return match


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
            parsed = matched_read(instruction, rf"PoW tip: expected .+, actually ({HASH}) @ \d+", "best tip")
            if parsed[1] != rows[anchor]["best"][-1]:
                raise ValueError("best tip differs from the harness read")
            read_tips.append(anchor)
        elif kind == "EXPECT_FINALIZED_TIP":
            parsed = matched_read(
                instruction, rf'finalized tip: expected .+, actually Some\(\(\d+, block::Hash\("({HASH})"\)\)\)',
                "finalized tip",
            )
            if parsed[1] != rows[anchor]["fin"]:
                raise ValueError("finalized tip differs from the harness read")
            read_fins.append(anchor)
        elif kind == "EXPECT_BFT_DROPPED":
            parsed = matched_read(
                instruction, r"EXPECT_BFT_DROPPED: BFT dropped in memory: (true|false); database record: (.+)",
                "stop record",
            )
            stopped = parsed[1] == "true"
            record = re.fullmatch(rf'Some\(\(Height\(\d+\), block::Hash\("({HASH})"\)\)\)', parsed[2])
            if (stopped != rows[anchor]["stopped"]
                    or (record[1] if record else "-") != rows[anchor]["record"]
                    or (record is not None) != stopped or (not stopped and parsed[2] != "None")):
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


def contract(text, log, scene, timing=None):
    rows = history(text)
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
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
    elif scene != "fork" or rows[-1]["fin"] != decisions[-1]:
        raise ValueError("missing switch to the decided branch")
    if not any(r["required"] for r in rows):
        raise ValueError("no bond created on the snapshot path")
    if timing is not None:
        if scene != "drop" or not text.startswith("BftFinality 4 "):
            raise ValueError("independent harness audit requires a version 4 depth-stop trace")
        audit_drop(rows, log, timing)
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
