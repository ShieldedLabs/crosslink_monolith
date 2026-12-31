"""Replay fork choice observations or a complete Feedback capture with TLC."""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent


def tlc_budget(rule, observations):
    """Allow large captures to finish without dropping observations."""
    if rule in ("B3", "B4") and observations >= 2000:
        return 600
    if rule == "L1" and observations >= 1000:
        return 300
    return 120


def sealed_rows(data):
    """Return the complete body of a capture with a counted footer."""
    if not data.endswith("\n"):
        raise ValueError("partial trace")
    rows, sep, footer = data[:-1].rpartition("\n")
    count = rows.count("\n") + 1
    if not sep or footer != f"End {count}":
        raise ValueError("missing or inconsistent trace completion")
    return rows + "\n"


def fork_capture(text):
    """Validate the completion boundary before using the existing raw row checks."""
    header, _, data = text.partition("\n")
    legacy = {"ForkChoice 4": "ForkChoice 2", "ForkChoice 5": "ForkChoice 3"}.get(header)
    return text if legacy is None else f"{legacy}\n" + sealed_rows(data)


def observations(text, allow_undefined=False):
    """Validate raw identities and rebuild paths. Leave membership entirely to TLA+."""
    text = fork_capture(text)
    if not text.endswith("\n") or not text.startswith(("FC-S001 1\n", "ForkChoice 2\n")):
        raise ValueError("wrong trace header or partial final row")
    heights, parents = {}, {}
    rows = []
    skipped = 0

    def height(token):
        if not re.fullmatch(r"0|[1-9][0-9]{0,9}", token) or int(token) > 2**32 - 1:
            raise ValueError(f"invalid height at observation {number}")
        return int(token)

    def block(key, h):
        if h < 0 or not re.fullmatch("[0-9a-f]{64}", key) or heights.setdefault(key, h) != h:
            raise ValueError(f"invalid hash or inconsistent height at observation {number}")

    def edge(child, parent):
        block(parent, heights[child] - 1)
        if parents.setdefault(child, parent) != parent:
            raise ValueError(f"conflicting parents at observation {number}")

    for number, line in enumerate(text.splitlines()[1:], 1):
        if text.startswith("ForkChoice 2\n") and number > 1:
            line, sep, inputs = line.partition(" | ")
            if not sep or len(inputs.split()) != 4:
                raise ValueError(f"missing admission inputs at observation {number}")
        fields = line.split()
        if len(fields) < 5 or fields[0] != str(number):
            raise ValueError(f"missing or malformed observation {number}")
        if fields[1] == "Initial" and number == 1:
            rest = fields[2:]
        elif fields[1] == "Commit" and number > 1 and len(fields) >= 8:
            block(fields[3], height(fields[2]))
            edge(fields[3], fields[4])
            rest = fields[5:]
        else:
            raise ValueError(f"expected Initial then Commit at observation {number}")

        tip_height, tip, *marker = rest
        block(tip, height(tip_height))
        if marker == ["-"]:
            if rows:
                raise ValueError(f"marker missing after initialization at observation {number}")
            skipped += 1
            continue
        if len(marker) < 2:
            raise ValueError(f"missing marker at observation {number}")
        h, fin, *links = marker
        floor = height(h)
        block(fin, floor)
        child = tip
        for parent in links:
            if heights[child] <= floor:
                raise ValueError(f"extra ancestry at observation {number}")
            edge(child, parent)
            child = parent

        # Stop on height alone. Never use the expected fin hash as a parent.
        path = []
        child = tip
        while heights[child] >= floor:
            path.append(child)
            if heights[child] == floor:
                break
            if child not in parents:
                raise ValueError(f"incomplete ancestry at observation {number}")
            child = parents[child]
        rows.append((number, list(reversed(path)), fin))

    if not rows and not allow_undefined:
        raise ValueError("no observations with defined fin")
    return rows, skipped


def transitions(text, rule, activation=None):
    """Rebuild both paths and cumulative work from successful admissions since genesis."""
    text = fork_capture(text)
    if not text.startswith("ForkChoice 2\n"):
        raise ValueError(f"{rule} requires a version 2 writer capture")
    # Validate the shared sequence, parent links, heights, marker and suffix evidence.
    observations(text, allow_undefined=rule in ("F2", "L3", "S1"))
    initial, *commits = text.splitlines()[1:]
    _, _, height, old, *marker = initial.split()
    if height != "0":
        raise ValueError("transition replay needs a complete trace starting at genesis")
    before = marker[1] if len(marker) > 1 else "-"
    parents, work, snapshots = {old: None}, {old: 0}, {old: "-"}
    parameters = None
    rows = []
    if rule == "S1":
        if before not in ("-", old):
            raise ValueError("unknown initial marker")
        rows.append(dict(sequence=1, fin=before, finalized=[] if before == "-" else [old]))
    if rule == "L3":
        if activation is None:
            raise ValueError("L3 needs FromChain heights h1 and h2")
        h1, h2 = activation
        if not 0 <= h1 < h2 < 2**31:
            raise ValueError("invalid activation heights")
        # Inherit the actual roster block along each parent edge, including
        # losing forks. Never infer its identity from the reported marker.
        roster = {old: old if h1 == 0 else "-"}
        rows.append(dict(sequence=1, height=0, h2=h2, atH1=roster[old], fin=before))

    def path(tip):
        chain = []
        while tip is not None:
            chain.append(tip)
            tip = parents[tip]
        return list(reversed(chain))

    for line in commits:
        prefix, _, inputs = line.partition(" | ")
        number, _, child_height, child, parent, selected_height, selected, *marker = prefix.split()
        if child in parents or parent not in parents:
            raise ValueError(f"duplicate or missing admission at observation {number}")
        parts = inputs.split()
        if len(parts) != 4 or not all(re.fullmatch("[0-9]{1,39}", n) for n in parts[:3]):
            raise ValueError(f"invalid decision inputs at observation {number}")
        added, limit, sigma = map(int, parts[:3])
        if not (0 < added < 2**128 and limit < 2**31 and sigma < 2**31):
            raise ValueError(f"invalid work, limit or sigma at observation {number}")
        if parameters is not None and parameters != (limit, sigma):
            raise ValueError("reorg limit or sigma changed during capture")
        parameters = limit, sigma
        parents[child] = parent
        work[child] = work[parent] + added
        snapshots[child] = parts[3]
        if selected not in parents:
            raise ValueError(f"unknown selected block at observation {number}")
        after = marker[1] if len(marker) > 1 else "-"
        if rule == "L3":
            if h2 - h1 <= limit:
                raise ValueError("activation gap must exceed the reorganization limit")
            roster[child] = child if int(child_height) == h1 else roster[parent]
            if snapshots[selected] != "-":
                if int(selected_height) <= h2 or snapshots[selected] == "?":
                    raise ValueError(f"unexpected or unresolved pointer at observation {number}")
                # A cited TFC can advance fin under L1. End this L3 prefix here.
                break
            rows.append(dict(sequence=int(number), height=int(selected_height), h2=h2,
                             atH1=roster[selected], fin=after))
        elif rule == "S1":
            # Walk from the actual marker. Neither the selected tip nor a height
            # comparison establishes which block at a given height is final.
            if after != "-" and after not in parents:
                raise ValueError(f"unknown marker at observation {number}")
            rows.append(dict(sequence=int(number), fin=after,
                             finalized=[] if after == "-" else path(after)))
        elif rule == "F2":
            # TLC integers are bounded. Compress each pair to ordered ranks without rounding.
            ranks = {w: i for i, w in enumerate(sorted({work[old], work[child]}))}
            rows.append(dict(sequence=int(number), old=path(old), incoming=path(child),
                             oldWork=ranks[work[old]], newWork=ranks[work[child]],
                             before=before, limit=limit, selected=selected))
        elif before != "-":
            # L1 uses the actual selected chain, even if F2 chose the wrong tip.
            chain = path(selected)
            snapshot = snapshots[selected]
            if snapshot != "-" and snapshot not in chain:
                raise ValueError(f"unresolved or off-chain snapshot at observation {number}")
            # ForkChoice 2 assumes active BFT. BftFinality captures the actual conflict evidence.
            rows.append(dict(sequence=int(number), oldTip=old, chain=chain, snapshot=snapshot,
                             sigma=sigma, before=before, after=after,
                             path=[], confirmed=[], limit=limit, prior="-"))
        old, before = selected, after
    if rule == "L3" and not any(r["height"] >= h2 for r in rows):
        raise ValueError("trace never reaches activation on the best chain")
    if not rows:
        raise ValueError(f"no checkable {rule} transitions")
    return rows


def batches(text, bft):
    """Collect maximal runs of selected extensions with an initialized, unfrozen marker."""
    from participation import history
    if not bft:
        raise ValueError("L4 requires the matching BFT history")
    text = fork_capture(text)
    steps = transitions(text, "L4")
    events = history(bft)
    commits = [r for r in events if r["commit"]]
    blocks = [line.split()[3] for line in text.splitlines()[2:]]
    if sum(r["boot"] for r in events) != 1 or blocks != [r["args"][0] for r in commits]:
        raise ValueError("L4 needs matching admissions from one writer lifetime")
    stop = next((r["sequence"] for r in events if r["stopped"] or r["record"] != "-"), None)
    runs = []
    run = None
    for step in steps:
        # ForkChoice observation 1 is genesis. BFT events have their own numbering.
        r = commits[step["sequence"] - 2]
        chain, cited = step["chain"], step["snapshot"]
        if (chain != r["best"] or cited != r["cited"] or step["sigma"] != r["sigma"]
                or step["before"] != r["before"] or step["after"] != r["fin"]
                or step["oldTip"] != r["oldTip"]):
            raise ValueError(f"writer histories disagree at observation {step['sequence']}")
        if stop is not None and r["sequence"] >= stop:
            break
        if chain[-1] != r["args"][0] or r["args"][1] != step["oldTip"]:
            run = None
            continue
        if run is None:
            if step["before"] not in chain[:-1]:
                raise ValueError("initial marker missing from the parent chain")
            run = dict(sequence=step["sequence"], sigma=step["sigma"],
                       citations=[], markers=[step["before"]])
            runs.append(run)
        if cited == chain[-1]:
            raise ValueError("a tip cannot cite itself")
        if run["citations"]:
            prev = run["citations"][-1]
            if prev != "-" and (cited == "-" or chain.index(cited) < chain.index(prev)):
                raise ValueError("snapshot citations regress within a batch")
        run["chain"] = chain
        run["citations"].append(cited)
        run["markers"].append(step["after"])
    runs = [r for r in runs if len(r["citations"]) >= 2]
    if not runs:
        raise ValueError("no consecutive active extensions for L4")
    return runs


def decision_capture(text):
    """Check the mixed sequence before projecting its PoW admissions and decision rows."""
    text = fork_capture(text)
    if not text.startswith("ForkChoice 3\n") or not text.endswith("\n"):
        raise ValueError("expected a complete version 3 fork trace")
    blocks, decisions = [], []
    state = None
    for number, line in enumerate(text.splitlines()[1:], 1):
        fields = line.split()
        if len(fields) < 2 or fields[0] != str(number):
            raise ValueError(f"missing event at observation {number}")
        if fields[1] == "Decision":
            if len(fields) != 8 or any(
                not re.fullmatch("[a-f0-9]{64}", value) and not (i in (5, 7) and value == "-")
                for i, value in enumerate(fields[2:], 2)
            ):
                raise ValueError(f"malformed decision at observation {number}")
            _, _, tfc, snapshot, best, fin, selected, marker = fields
            if (best, fin) != state:
                raise ValueError(f"decision input differs from previous observation at {number}")
            decisions.append(dict(sequence=number, tfc=tfc, snapshot=snapshot, bestBefore=best,
                                  finBefore=fin, bestAfter=selected, finAfter=marker))
            state = selected, marker
        else:
            prefix = line.split(" | ", 1)[0].split()
            index = 3 if number == 1 else 6
            if len(prefix) <= index + 1 or (prefix[index + 1] != "-" and len(prefix) <= index + 2):
                raise ValueError(f"malformed writer event at observation {number}")
            state = prefix[index], "-" if prefix[index + 1] == "-" else prefix[index + 2]
            blocks.append(f"{len(blocks) + 1} " + line.split(maxsplit=1)[1])
    if not decisions:
        raise ValueError("no new decisions observed")
    fork = "ForkChoice 2\n" + "\n".join(blocks) + "\n"
    observations(fork, allow_undefined=True)
    return fork, decisions


def snapshot_rows(text):
    """Read each process's contiguous BFT heights, preserving missing reader values."""
    if not text.startswith("BftSnapshot 1\n") or not text.endswith("\n"):
        raise ValueError("expected a complete BFT snapshot capture")
    rows = []
    run = 0
    height = 0
    for number, line in enumerate(text.splitlines(), 1):
        if line == "BftSnapshot 1":
            if run and not height:
                raise ValueError("no snapshot evidence before restart")
            run += 1
            height = 0
            continue
        fields = line.split()
        if (len(fields) != 7 or fields[0] not in ("Applied", "Restored", "Dropped")
                or fields[1] != str(height) or any(
                    not re.fullmatch("[a-f0-9]{64}", field) and not (i >= 4 and field == "-")
                    for i, field in enumerate(fields[2:], 2))):
            raise ValueError(f"invalid BFT snapshot or height gap at line {number}")
        event, _, tfc, parent, chain, tip, published = fields
        rows.append(dict(sequence=number, run=run, event=event, height=height, tfc=tfc,
                         firstParent=parent, chainSnapshot=chain, publishedTFC=tip,
                         publishedSnapshot=published))
        height += 1
    if not height:
        raise ValueError("no snapshot observations")
    return rows


def storage_rows(text):
    """One append-only capture, with a fresh sequence at each startup."""
    if not text.endswith("\n"):
        raise ValueError("empty trace or partial final row")
    rows = []
    for line, raw in enumerate(text.splitlines(), 1):
        match = re.fullmatch(
            r"([1-9][0-9]*) (Load|Written|Synced|Failed|Cache|Notify) (-|(?:0|[1-9][0-9]{0,9}):[0-9a-f]{64})",
            raw,
        )
        if not match:
            raise ValueError(f"malformed storage row {line}")
        number, event, marker = match.groups()
        if event == "Load":
            expected = 1
        elif not rows or marker == "-":
            raise ValueError(f"missing startup or block identity at row {line}")
        if marker != "-" and int(marker.split(":")[0]) >= 2**32:
            raise ValueError(f"invalid height at row {line}")
        if int(number) != expected:
            raise ValueError(f"sequence gap at row {line}")
        rows.append(dict(sequence=line, event=event, marker=marker))
        expected += 1
    if not any(r["event"] in {"Cache", "Notify", "Load"} for r in rows[1:]):
        raise ValueError("no report or restart to check")
    return rows


def literal(value):
    if isinstance(value, list):
        return "<<" + ", ".join(map(literal, value)) + ">>"
    if isinstance(value, bool):
        return "TRUE" if value else "FALSE"
    if isinstance(value, int):
        return str(value)
    if not re.fullmatch(r"-|(?:[0-9]+:)?[0-9a-f]{64}|Load|Written|Synced|Failed|Cache|Notify"
                        r"|Enter|Proposal|Prevote|Precommit|Handoff|Stop"
                        r"|Finalized|NotYetFinalized|CantBeFinalized|Applied|Restored|Dropped|[0-9]+:[0-9]+", value):
        raise ValueError("invalid block identity")
    return f'"{value}"'


def replay(text, rule="F1", process_only=False, activation=None, bft=None, peer=None, status=None):
    if (status is not None) != (rule == "S1"):
        raise ValueError("--status is required for S1 only")
    if (peer is not None) != (rule in ("C2", "C3")):
        raise ValueError("--peer is required for C2 and C3 only")
    if bft is not None and rule != "L4":
        raise ValueError("--bft applies only to L4")
    if process_only and rule != "L2":
        raise ValueError("--process-only applies only to L2")
    if activation is not None and rule != "L3":
        raise ValueError("activation parameters apply only to L3")
    if rule == "Feedback":
        from feedback import feedback_rows
        rows = feedback_rows(text)
        module, config = "FeedbackReplay", "Feedback.cfg"
    elif rule in ("B2", "B3", "B4", "R1") or (rule == "L1" and text.startswith(("BftFinality ", "Output "))):
        from participation import participation_rows
        rows = participation_rows(text, rule)
        module = "TransitionReplay" if rule == "L1" else "ParticipationReplay"
        config = rule + ".cfg"
    elif rule == "S1":
        from status import status_rows
        rows = status_rows(transitions(text, rule), status)
        module, config = "StatusReplay", "S1.cfg"
    elif rule == "C2":
        from agreement import holdings_rows
        rows = holdings_rows(text, peer)
        module, config = "HoldingsReplay", "C2.cfg"
    elif rule == "C3":
        from agreement import agreement_rows
        rows = agreement_rows(text, peer)
        module, config = "AgreementReplay", "C3.cfg"
    elif rule in ("C1", "C4"):
        from ancestry import ancestry_rows
        rows = ancestry_rows(text, rule)
        module, config = "AncestryReplay", rule + ".cfg"
    elif rule == "L4":
        rows = batches(text, bft)
        module, config = "TransitionReplay", "L4.cfg"
    elif rule == "B1":
        rows = snapshot_rows(text)
        module, config = "SnapshotReplay", "B1.cfg"
    elif rule == "Decision":
        _, rows = decision_capture(text)
        module, config = "DecisionReplay", "Decision.cfg"
    elif rule == "L3":
        rows = transitions(text, rule, activation)
        module, config = "ActivationReplay", "L3.cfg"
    elif rule == "L2":
        rows = storage_rows(text)
        module, config = "StorageReplay", "L2Process.cfg" if process_only else "L2.cfg"
        print("Process exit only." if process_only else "Requiring durable writes before publication.")
    elif rule == "F1":
        states, skipped = observations(text)
        rows = [dict(sequence=n, chain=path, fin=fin) for n, path, fin in states]
        print(f"Skipped {skipped} observations before fin was defined.")
        module, config = "WriterReplay", "WriterReplay.cfg"
    else:
        rows = transitions(text, rule)
        module, config = "TransitionReplay", rule + ".cfg"
    print(f"Checking {len(rows)} {rule} observations.")
    records = ["[" + ", ".join(f"{k} |-> {literal(v)}" for k, v in row.items()) + "]"
               for row in rows]
    with tempfile.TemporaryDirectory() as tmp:
        if rule == "Decision":
            spec = HERE.parent / "spec" / "DecisionIndependence.tla"
        else:
            spec = HERE.parents[1] / "consensus/spec/Finality.tla"
        if rule == "Feedback":
            shutil.copy(HERE.parent / "spec" / "DecisionIndependence.tla", tmp)
        for path in [spec, HERE / (module + ".tla"), HERE / config]:
            shutil.copy(path, tmp)
        data = ",\n".join(records)
        (Path(tmp) / "Replay.tla").write_text(
            f"---- MODULE Replay ----\nEXTENDS {module}\n"
            f"Observations == <<\n{data}\n>>\n====\n"
        )
        # TLC extracts its standard modules into the JVM temp directory.
        # Keep concurrent replay processes from deleting each other's files.
        env = os.environ.copy()
        env["JAVA_TOOL_OPTIONS"] = env.get("JAVA_TOOL_OPTIONS", "") + f' -Djava.io.tmpdir="{tmp}"'
        result = subprocess.run(
            [shutil.which("tlc") or "tlc", "-workers", "1", "-config", config, "Replay.tla"],
            cwd=tmp, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            timeout=tlc_budget(rule, len(rows)),
        )
    if rule == "C3" and result.returncode and "Assumption" in result.stdout:
        print("PoW Prefix Agreement failed. This trace pair cannot establish C3.")
    elif rule == "C2" and result.returncode and "Assumption" in result.stdout:
        print("C2 requires matching L1 inputs and different held snapshots.")
    elif rule not in ("C2", "C3") and result.returncode and f"Invariant Observed{rule} is violated" in result.stdout:
        matches = re.findall(r"row = (\d+)", result.stdout)
        if matches:
            record = rows[int(matches[-1]) - 1]
            print(f"{rule} violation at observation {record['sequence']}: {record}")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--rule", choices=("F1", "F2", "L1", "L2", "L3", "L4", "Decision", "B1", "B2", "B3", "B4", "R1", "C1", "C2", "C3", "C4", "S1", "Feedback"), default="F1")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--status", type=Path, help="S1 BLOCK_STATUS_TRACE from the same node")
    source.add_argument("--peer", type=Path, help="C2 or C3 second node's BFT_FINALITY_TRACE")
    source.add_argument("--bft", type=Path, help="L4 BFT_FINALITY_TRACE from the same run")
    source.add_argument("--heights", nargs=2, type=int, metavar=("H1", "H2"),
                        help="L3 roster and activation heights for a FromChain network")
    source.add_argument("--activation-log", type=Path, help="L3 bootstrap scenario log")
    parser.add_argument("--process-only", action="store_true",
                        help="L2 diagnostic only: assume the operating system survives")
    args = parser.parse_args()
    try:
        text = args.trace if args.rule == "Feedback" else args.trace.read_text()
        if args.activation_log:
            from contract import activation_contract
            args.heights = activation_contract(text, args.activation_log.read_text())
        result = replay(text, args.rule, args.process_only, args.heights,
                        args.bft.read_text() if args.bft else None,
                        args.peer.read_text() if args.peer else None,
                        args.status.read_text() if args.status else None)
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))
    print(result.stdout)
    raise SystemExit(result.returncode)
