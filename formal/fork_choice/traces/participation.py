"""Rebuild PoW paths from a single database's BFT_FINALITY_TRACE, including restarts."""

from pathlib import Path
import re
import sys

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
    rows = []
    config = None
    boot = False
    outputs = []
    for n, line in enumerate(text.splitlines(), 1):
        # These events share the writer's append order. Restoration may
        # close output before the writer has even produced its Boot row.
        if line.startswith("Output "):
            output = line.removeprefix("Output ")
            if output not in ("Enter", "Proposal", "Prevote", "Precommit", "Handoff", "Stop"):
                raise ValueError(f"invalid BFT output at {n}")
            outputs.append(output)
            continue
        if line.startswith("BftFinality "):
            if boot or not re.fullmatch(r"BftFinality [12] [0-9]+ [0-9]+", line):
                raise ValueError(f"invalid header at {n}")
            if config and config != line:
                raise ValueError("network parameters changed")
            config, boot = line, True
            limit, sigma = map(int, line.split()[2:])
            continue
        inputs, state = line.split(" | ")
        event, *args = inputs.split()
        if (not config or boot != (event == "Boot")
                or len(args) != {"Boot": 0, "Commit": 4, "Decision": 0,
                                 "Need": 1, "Conflict": 1, "Proposal": 2}.get(event)):
            raise ValueError(f"unexpected event at {n}")
        boot = False
        best, fin, snapshot, held, aggregate, bonds, queued, stopped, task, record = state.split()
        if not rows:
            if snapshot != "-" or record != "-":
                raise ValueError("start tracing before the first decision")
            paths[best], deposits[best], citations[best] = [best], [], "-"
        if event == "Commit":
            child, parent, cited, created = args
            if parent not in paths or child in paths or not re.fullmatch(HASH, child):
                raise ValueError(f"unknown parent or repeated admission at {n}")
            paths[child] = paths[parent] + [child]
            additions = locations(created)
            if any(int(a.split(":")[0]) != len(paths[parent]) for a in additions):
                raise ValueError(f"wrong bond height at {n}")
            deposits[child] = deposits[parent] + additions
            citations[child] = cited
            if cited != "-" and cited not in paths[child]:
                raise ValueError(f"invalid citation at {n}")
        if (not re.fullmatch(HASH, best) or best not in paths
                or any(h != "-" and h not in paths for h in (fin, snapshot, record))
                or (event in ("Need", "Conflict") and not re.fullmatch(HASH, args[0]))):
            raise ValueError(f"unknown or malformed block at {n}")
        if event == "Proposal" and any(h != "-" and not re.fullmatch(HASH, h) for h in args):
            raise ValueError(f"malformed proposal at {n}")
        previous = rows[-1] if rows else None
        if event == "Proposal" and (best != previous["best"][-1] or fin != previous["fin"]):
            raise ValueError(f"proposal changed the selected tip or fin at {n}")
        if event == "Decision" and snapshot == "-":
            raise ValueError(f"missing decision snapshot at {n}")
        if previous and event != "Decision" and previous["snapshot"] != snapshot:
            raise ValueError(f"snapshot changed without a decision at {n}")
        confirmed = args[0] if event == "Conflict" else "-"
        if confirmed != "-" and confirmed not in paths:
            raise ValueError(f"no observed path to conflict at {n}")
        rows.append(dict(sequence=n, event=event, args=args, snapshot=snapshot,
                         offered=args[1] if event == "Proposal" else "-",
                         boot=event == "Boot", outputs=outputs,
                         path=paths.get(snapshot, []), fin=fin, held=boolean(held),
                         aggregate=boolean(aggregate), required=deposits.get(snapshot, []),
                         bonds=locations(bonds), missing=event == "Need", queued=boolean(queued),
                         stopped=boolean(stopped), best=paths[best], confirmed=paths.get(confirmed, []),
                         limit=limit, sigma=sigma, prior=previous["record"] if previous else "-",
                         record=record, task=boolean(task), decided=event == "Decision",
                         before=previous["fin"] if previous else fin, commit=event == "Commit",
                         oldTip=previous["best"][-1] if previous else best, cited=citations[best]))
        outputs = []
    if boot or not rows or (require_decision and not any(r["path"] for r in rows)):
        raise ValueError("incomplete history or no decision")
    # Catch a late send even when no writer transition follows it.
    rows[-1]["outputs"].extend(outputs)
    return rows


def participation_rows(text, rule):
    rows = history(text)
    if rule == "B4" and "BftFinality 1 " in text:
        raise ValueError("B4 requires a version 2 trace with signing and handoff observations")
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
        "B4": evidence + " best record stopped task decided before fin boot outputs",
    }[rule].split()
    return [{k: row[k] for k in ["sequence", *fields]} for row in rows]


def contract(text, log, scene):
    rows = history(text)
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    edges = re.findall(rf"^ +P +LOAD_POW \(\d+ - ({HASH}), parent: ({HASH})\)$", log, re.M)
    commits = [tuple(r["args"][:2]) for r in rows if r["commit"]]
    mined = log.count("LOAD_POW (from the node's template)")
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
        roster = re.search(r"roster_height: (\d+)", log)
        blocks = dict(re.findall(rf"^ +P +LOAD_POW \((\d+) - ({HASH}),", log, re.M))
        if (not roster or decisions != [blocks.get(roster[1])]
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
    print(f"Matched admissions={len(commits)}, decisions={len(decisions)}, starts={len(boots)}.")


if __name__ == "__main__":
    contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text(), sys.argv[3])
