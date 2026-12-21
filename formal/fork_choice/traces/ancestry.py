"""Replay both directions of ancestry from a fresh node's validation and publication log."""

from pathlib import Path
import re
import sys

HASH = r"[0-9a-f]{64}"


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


def contract(text, log):
    """Match each test instruction to its live gate verdict and any resulting publication."""
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    instructions = re.findall(
        rf"^ +P +(LOAD_POW|LOAD_POS|CHECK_POS) \((?:\d+ - )?({HASH})"
        rf"(?:, (?:parent|snapshot): ({HASH})[^)]*)?\)(?: \[ (SHOULD_FAIL|SHOULD_DEFER) \])?$",
        log, re.M)
    expected = []
    for action, child, _, flag in instructions:
        verdict = {"": "Accept", "SHOULD_FAIL": "Reject", "SHOULD_DEFER": "Defer"}[flag]
        expected.append(("Gate" if action == "LOAD_POW" else "Check", child, verdict))
        if not flag and action != "CHECK_POS":
            expected.append(("Commit" if action == "LOAD_POW" else "Decide", child, "Accept"))
    actual, gates, checks, parents = [], [], [], {}
    for _, kind, child, parent, args, verdict in events(text):
        # A pending block may be retried while the harness waits for its verdict.
        if (kind == "Gate" and verdict == "Defer" and gates
                and gates[-1] == (child, parent, args, verdict)):
            continue
        actual.append((kind, child, verdict))
        if kind == "Gate":
            gates.append((child, parent, args, verdict))
            parents[child] = parent
        if kind == "Check":
            checks.append((child, parent, args[0], verdict))
    if actual != expected or len(checks) != 8 or len(gates) < 6:
        raise ValueError("ancestry observations differ from the harness")
    blocks = [(child, parent) for action, child, parent, _ in instructions if action == "LOAD_POW"]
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
    if ([g[2][-1] for g in gates[-6:]] != [first[0], last[0], last[0], second[0], "-", sibling[0]]
            or [g[3] for g in gates[-6:]] != ["Accept"] * 3 + ["Reject", "Reject", "Defer"]):
        raise ValueError("missing pointer skip, repeat, regression, clear or unknown sibling")
    print(f"Matched {len(gates)} PoW gates, eight TFC checks and their publications.")


if __name__ == "__main__":
    contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text())
