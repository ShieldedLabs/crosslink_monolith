"""Replay both directions of ancestry from a fresh node's validation and publication log."""

import argparse
import json
from pathlib import Path
import re

from harness_observations import ordered_observations

HASH = r"[0-9a-f]{64}"
TEST = "crosslink_bidirectional_ancestry"
VERDICTS = {"LOAD_POW", "LOAD_POS", "CHECK_POS"}


def events(text):
    if not text.startswith("Ancestry 1\n") or not text.endswith("\n"):
        raise ValueError("expected a complete Ancestry 1 capture")
    for number, line in enumerate(text.splitlines()[1:], 2):
        kind, child, parent, *args = line.split()
        verdict = args.pop() if kind in ("Gate", "Check") and args else "Accept"
        # A missing parent header yields a reversible gate answer.
        if kind == "Gate" and verdict == "Defer" and args[:1] == ["?"]:
            args[0] = None
        if (kind not in ("Gate", "Commit", "Check", "Decide")
                or len(args) != (2 if kind == "Gate" else 1)
                or verdict not in ("Accept", "Reject", "Defer")
                or not re.fullmatch(HASH, child)
                or any(h not in ("-", None) and not re.fullmatch(HASH, h) for h in [parent, *args])):
            raise ValueError(f"malformed ancestry observation {number}")
        yield number, kind, child, parent, args, verdict


def ancestry_rows(text, rule):
    # Keep the source chain and its targets separately. A successful check
    # is evidence, but only publication makes an object available as a parent.
    blocks, citations = {}, {}
    tfcs, snapshots = {"-": []}, {"-": []}
    allowed = set()
    rows = []
    for n, kind, child, parent, args, verdict in events(text):
        if verdict != "Accept":
            continue
        pow_edge = kind in ("Gate", "Commit")
        target = args[-1]
        if pow_edge:
            if not blocks and parent != "-":
                blocks[parent], citations[parent] = [parent], ["-"]
            paths, refs, targets = blocks, citations, tfcs
        else:
            paths, refs, targets = tfcs, snapshots, blocks
        if parent not in paths or child == parent:
            raise ValueError(f"missing or invalid source parent at {n}")
        if kind == "Gate" and args[0] != citations[parent][-1]:
            raise ValueError(f"parent pointer differs from committed header at {n}")
        history = refs[parent] + [target]
        edge = (pow_edge, child, parent, target)
        if kind in ("Gate", "Check"):
            allowed.add(edge)
        else:
            if edge not in allowed or child in paths:
                raise ValueError(f"unmatched or repeated publication at {n}")
            paths[child] = paths[parent] + [child]
            refs[child] = history
        if pow_edge == (rule == "C1"):
            # An accepted unknown target has no witness path. TLC must fail it.
            rows.append(dict(sequence=n, refs=history, path=targets.get(target, [])))
    # A cleared citation is itself a violation. Require a non-null predecessor
    # without requiring a non-null child, or that counterexample is lost.
    if not any(len(r["refs"]) >= 2 and r["refs"][-2] != "-" for r in rows):
        raise ValueError(f"no consecutive references for {rule}")
    return rows


def instruction_summary(log):
    return re.findall(
        rf"^ +P +(LOAD_POW|LOAD_POS|CHECK_POS) \((?:\d+ - )?({HASH})"
        rf"(?:, (?:parent|snapshot): ({HASH})[^)]*)?\)(?: \[ (SHOULD_FAIL|SHOULD_DEFER) \])?$",
        re.sub(r"\x1b\[[0-9;]*m", "", log), re.M)


def decided_prefix(submitted, read):
    """Check exact retained decisions against the pre-admission inputs."""
    inputs = [row.get("audit_input") for _, row in submitted]
    if len(inputs) != 4 or any(not isinstance(item, dict) for item in inputs):
        raise ValueError("missing independent decided inputs")
    expected = []
    for index, ((block, _), item) in enumerate(zip(submitted, inputs, strict=True)):
        if (item.get("hash") != block or item.get("height") != index
                or any(not isinstance(item.get(key), str) for key in ("predecessor", "root"))):
            raise ValueError("decided input differs from the instruction")
        expected.append({key: item[key] for key in ("hash", "height", "predecessor", "root")})
    evidence = read.get("audit_input")
    if (not isinstance(evidence, dict) or evidence.get("decided") != expected
            or read["index"] <= submitted[-1][1]["index"]):
        raise ValueError("retained decisions differ from the submitted certificates")
    return expected


def harness_effects(log, timing):
    rows, restarts = ordered_observations(timing, log, TEST)
    if restarts:
        raise ValueError("ancestry scene must complete in one lifetime")
    instructions = instruction_summary(log)
    outcomes = [row for row in rows if row["kind"] in VERDICTS]
    if len(instructions) != len(outcomes):
        raise ValueError("instruction summary and outcome counts differ")
    submitted = []
    for (kind, child, _, flag), row in zip(instructions, outcomes, strict=True):
        if (row["kind"] != kind or row["accepted"] is not (not flag)
                or row["should_fail"] is not (flag == "SHOULD_FAIL")):
            raise ValueError("ancestry outcome disagrees with the completed harness instruction")
        if flag == "SHOULD_DEFER" and not (row["message"] or "").startswith("pending: "):
            raise ValueError("deferral requires an actual pending outcome")
        if kind == "LOAD_POS" and row["accepted"]:
            submitted.append((child, row))
    chain_lengths = [row for row in rows if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    if (len(chain_lengths) != 1 or chain_lengths[0]["accepted"] is not True
            or chain_lengths[0]["message"] != "PoS chain length: expected 4, actually 4"):
        raise ValueError("missing independent check of four retained certificates")
    held = decided_prefix(submitted, chain_lengths[0])
    return held, [(row["index"], row["kind"], row["accepted"], row["should_fail"],
                   row["message"] if row["kind"] in VERDICTS | {"EXPECT_POS_CHAIN_LENGTH"} else None)
                  for row in rows]


def contract(text, log, timing=None):
    """Match each instruction to a gate or proven earlier outcome and its publication."""
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    instructions = instruction_summary(log)
    if timing is not None:
        harness_effects(log, timing)
    expected = []
    for action, child, _, flag in instructions:
        verdict = {"": "Accept", "SHOULD_FAIL": "Reject", "SHOULD_DEFER": "Defer"}[flag]
        expected.append(("Gate" if action == "LOAD_POW" else "Check", child, verdict))
        if not flag and action != "CHECK_POS":
            expected.append(("Commit" if action == "LOAD_POW" else "Decide", child, "Accept"))
    actual, gates, checks, parents = [], [], [], {}
    previous = None
    for _, kind, child, parent, args, verdict in events(text):
        # A pending block may be retried while the harness waits for its verdict.
        current = (kind, child, parent, args, verdict)
        if kind == "Gate" and verdict == "Defer" and previous == current:
            continue
        if kind in {"Commit", "Decide"}:
            check_kind = "Gate" if kind == "Commit" else "Check"
            if (previous is None or previous[:3] != (check_kind, child, parent)
                    or previous[3][-1] != args[0] or previous[4] != "Accept"):
                raise ValueError("publication differs from the preceding accepted verdict")
        previous = current
        actual.append((kind, child, verdict))
        if kind == "Gate":
            gates.append((child, parent, args, verdict))
            parents[child] = parent
        if kind == "Check":
            checks.append((child, parent, args[0], verdict))
    # The commitment check runs before the ancestry gate. Invalid pointer
    # histories are rejected there: a regressed citation, a cleared one, and
    # one naming the unknown sibling, whose leaf cannot extend its parent's
    # history whichever TFC arrives. A citation of an undecided TFC is held
    # pending there. None of these emits a Gate row. Require explicit, ordered
    # commitment rejections for this exact negative suffix before accounting
    # for it. The pending outcome is independently checked by the passing
    # harness instruction (P), not claimed as an observed gate verdict.
    early_rejects = re.findall(
        rf"^ts=[^\n]+ level=WARN event=block\.rejected "
        rf"target=zebra_state::new_network height=(\d+) hash=({HASH}) "
        r"phase=commitment reason=InvalidBlockCommitment\(InvalidPointerHistory\)$",
        log, re.M)
    pre_gate = bool(early_rejects)
    if pre_gate:
        negative = instructions[-4:]
        rejected = re.findall(
            rf"^ +P +LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\) \[ SHOULD_FAIL \]$",
            log, re.M)
        pending = re.findall(
            rf"^ +P +LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\) \[ SHOULD_DEFER \]$",
            log, re.M)
        if ([(action, flag) for action, _, _, flag in negative]
                != [("LOAD_POW", "SHOULD_FAIL")] * 3 + [("LOAD_POW", "SHOULD_DEFER")]
                or early_rejects != [(height, child) for height, child, _ in rejected]
                or [child for _, child, _ in rejected] != [child for _, child, _, _ in negative[:3]]
                or len(pending) != 1 or pending[0][1:] != negative[-1][1:3]
                or any(height != pending[0][0] for height, _ in early_rejects)
                or len({child for _, child, _, _ in negative}) != 4
                or any(child in parents for _, child, _, _ in negative)
                or not gates or any(parent != gates[-1][0] for _, _, parent, _ in negative)
                or "Test done, shutting down" not in log):
            raise ValueError("missing independent pre-gate rejection or pending evidence")
    observed_expected = expected[:-4] if pre_gate else expected
    if actual != observed_expected or len(checks) != 8 or len(gates) < 6:
        raise ValueError("ancestry observations differ from the harness")
    blocks = [(child, parent) for action, child, parent, _ in
              (instructions[:-4] if pre_gate else instructions) if action == "LOAD_POW"]
    decisions = [(child, snap) for action, child, snap, _ in instructions if action == "LOAD_POS"]
    if (blocks != [(c, p) for c, p, _, _ in gates]
            or decisions != [(checks[i][0], checks[i][2]) for i in (0, 1, 2, 7)]):
        raise ValueError("wrong PoW parents or decided snapshots")
    genesis, first, second, repeat, earlier, other, sibling, last = checks
    if ([r[1] for r in checks] != ["-", genesis[0], first[0]] + [second[0]] * 5
            or [r[3] for r in checks] != ["Accept"] * 3 + ["Reject"] * 3 + ["Accept"] * 2
            or genesis[2] != first[2] or repeat[2] != second[2]
            or parents.get(second[2]) != earlier[2] or parents.get(last[2]) != second[2]
            or parents.get(sibling[2]) != last[2] or parents.get(other[2]) == second[2]
            or parents.get(parents.get(other[2])) != earlier[2]):
        raise ValueError("missing genesis exception, repeat, regression or competing branch")
    final_gates = gates[-3:] if pre_gate else gates[-6:]
    if ([g[2][-1] for g in final_gates]
            != ([first[0], last[0], last[0]] if pre_gate else
                [first[0], last[0], last[0], second[0], "-", sibling[0]])
            or [g[3] for g in final_gates]
            != (["Accept"] * 3 if pre_gate else ["Accept"] * 3 + ["Reject", "Reject", "Defer"])):
        raise ValueError("missing pointer skip, repeat, regression, clear or unknown sibling")
    if pre_gate:
        print(f"Matched {len(gates)} PoW gates, eight TFC checks and their publications; "
              "three pre-gate commitment rejections and one harness-checked pending block "
              "have no Gate observations.")
    else:
        print(f"Matched {len(gates)} PoW gates, eight TFC checks and their publications.")


def compare_modes(on, off, failure):
    runs = []
    for (log, timing), mode in zip((on, off, failure), ("on", "off", "open-failure"), strict=True):
        rows = timing.splitlines()
        if not rows or json.loads(rows[-1]).get("run") != f"ancestry-trace-{mode}":
            raise ValueError(f"missing evidence for recorder mode {mode}")
        runs.append((instruction_summary(log), harness_effects(log, timing)))
    if not runs[0] == runs[1] == runs[2]:
        raise ValueError("ancestry inputs or node outcomes differ across recorder modes")
    if failure[0].count("cannot open ancestry trace") != 1:
        raise ValueError("expected a recorder-open failure")
    print("Matched ancestry instructions, outcomes and exact retained certificates across recorder modes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--compare-modes", action="store_true")
    args = parser.parse_args()
    expected = (6,) if args.compare_modes else (2, 3)
    if len(args.inputs) not in expected:
        parser.error(
            "expected TRACE LOG [TIMING] or --compare-modes "
            "ON_LOG ON_TIMING OFF_LOG OFF_TIMING FAIL_LOG FAIL_TIMING"
        )
    contents = [path.read_text() for path in args.inputs]
    if args.compare_modes:
        compare_modes(contents[:2], contents[2:4], contents[4:])
    else:
        contract(*contents)
