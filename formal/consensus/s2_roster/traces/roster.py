"""Check the roster source chosen at each admitted BFT decision."""

import argparse
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "fork_choice/traces"))
from replay import snapshot_rows

SPEC = HERE.parents[1] / "spec/Roster.tla"
HASH = r"[0-9a-f]{64}"
MEMBER = rf"{HASH}:(?:0|[1-9][0-9]*)"


def members(token, *, bonds=False):
    if token == "-":
        return []
    if not re.fullmatch(rf"{MEMBER}(?:,{MEMBER})*", token):
        raise ValueError("malformed roster members")
    rows = token.split(",")
    if rows != sorted(rows) or (not bonds and len({row.split(":")[0] for row in rows}) != len(rows)):
        raise ValueError("unsorted or repeated roster member")
    if any(int(row.split(":")[1]) >= 2**64 for row in rows):
        raise ValueError("voting power exceeds u64")
    return [(key, int(power)) for key, power in (row.split(":") for row in rows)]


def aggregate(bonds, banks):
    """Sum post-block balances independently of the node's stake index."""
    totals = {}
    for key, amount in members(bonds, bonds=True):
        totals[key] = totals.get(key, 0) + amount
    for key, amount in members(banks):
        if amount:
            totals[key] = totals.get(key, 0) + amount
    if any(total >= 2**64 for total in totals.values()):
        raise ValueError("aggregate exceeds u64")
    return sorted(totals.items())


def schedule(token):
    if token == "-":
        return []
    rules = []
    for item in token.split(","):
        if not re.fullmatch(rf"(?:0|[1-9][0-9]*):[1-9][0-9]*:{HASH}", item):
            raise ValueError("malformed slash-fork schedule")
        start, activation, key = item.split(":")
        if max(int(start), int(activation)) >= 2**64:
            raise ValueError("slash-fork height exceeds u64")
        rules.append((int(start), int(activation), key))
    return rules


def roster_rows(text, snapshot_text):
    if not text.startswith("BftRoster 3\n") or not text.endswith("\n"):
        raise ValueError("wrong BFT roster header or partial final row")
    snapshots = snapshot_rows(snapshot_text)
    rows = []
    blocks = {}
    run = height = 0
    run_rules = None
    for number, line in enumerate(text.splitlines(), 1):
        if line == "BftRoster 3":
            if run and height == 0:
                raise ValueError("empty BFT roster process")
            run += 1
            height = 0
            run_rules = None
            continue
        fields = line.split()
        if len(fields) == 5 and fields[0] == "Block" and re.fullmatch(HASH, fields[1]):
            _, block, block_height, bonds, banks = fields
            if not re.fullmatch(r"0|[1-9][0-9]*", block_height) or int(block_height) >= 2**32:
                raise ValueError(f"invalid PoW height at line {number}")
            inputs = (int(block_height), aggregate(bonds, banks))
            if blocks.setdefault(block, inputs) != inputs:
                raise ValueError(f"conflicting stake inputs for block at line {number}")
            continue
        if len(fields) != 9 or fields[0] != "Decision" or fields[1] != str(height):
            raise ValueError(f"invalid BFT roster row at line {number}")
        _, _, tfc, snapshot, raw, previous, selected, rules, eligible = fields
        if not re.fullmatch(HASH, tfc) or not re.fullmatch(HASH, snapshot):
            raise ValueError(f"invalid BFT hash at line {number}")
        if len(rows) >= len(snapshots):
            raise ValueError("extra roster decision")
        expected = snapshots[len(rows)]
        if (run, height, tfc, snapshot) != (expected["run"], expected["height"],
                                           expected["tfc"], expected["firstParent"]):
            raise ValueError(f"roster source differs from TFC publication at line {number}")
        if raw == "?":
            if expected["event"] != "Dropped":
                raise ValueError("missing aggregate outside a dropped BFT chain")
            source = None
        else:
            source = members(raw)
            if snapshot not in blocks:
                raise ValueError(f"no independent stake inputs for snapshot at line {number}")
        if run_rules is None:
            run_rules = schedule(rules)
        elif schedule(rules) != run_rules:
            raise ValueError("slash-fork schedule changed within one process")
        prior = members(previous)
        chosen = members(selected)
        if prior != (rows[-1]["selected"] if height else []):
            raise ValueError("roster carry-forward differs from preceding decision")
        if height and not rows[-1]["eligible"] and expected["event"] != "Dropped":
            raise ValueError("advanced a live height without a voting roster")
        snapshot_height, totals = blocks.get(snapshot, (None, None))
        rows.append(dict(run=run, height=height, tfc=tfc, snapshot=snapshot,
                         expected=totals, snapshot_height=snapshot_height,
                         rules=run_rules, eligible=members(eligible),
                         source=source, previous=prior, selected=chosen))
        height += 1
    if len(rows) != len(snapshots) or not height:
        raise ValueError("missing roster decision or empty capture")
    if any(row["source"] is None and row["selected"] != row["previous"] for row in rows):
        raise ValueError("dropped historical fallback changed the carried roster")
    return rows


def replay(roster_text, snapshot_text):
    return check_rows(roster_rows(roster_text, snapshot_text))


def check_rows(rows):
    known = [row for row in rows if row["source"] is not None]
    if not known:
        raise ValueError("no held snapshots to check")
    # TLC integers are bounded. The property compares powers for equality and
    # zero only, so ordered ranks preserve every distinction it uses.
    powers = sorted({0} | {power for row in known
                            for field in ("expected", "source", "previous", "selected", "eligible")
                            for _, power in row[field]})
    ranks = {power: rank for rank, power in enumerate(powers)}

    def seq(values):
        return "<<" + ", ".join(
            f'[key |-> "{key}", power |-> {ranks[power]}]' for key, power in values) + ">>"

    # Only order and equality matter for heights. Preserve both, including u64::MAX
    # (the PoW-only sentinel), without exposing TLC to oversized integers.
    heights = {h for row in known for h in (row["height"] + 1, row["snapshot_height"])}
    heights.update(h for row in known for start, end, _ in row["rules"] for h in (start, end))
    rank = {h: i for i, h in enumerate(sorted(heights))}

    def rules(schedule):
        return "{" + ", ".join(
            f'[key |-> "{key}", start |-> {rank[start]}, activation |-> {rank[end]}, '
            f'powOnly |-> {str(start == 2**64 - 1).upper()}]'
            for start, end, key in schedule) + "}"

    records = []
    for row in known:
        records.append(f'[snapshot |-> "{row["snapshot"]}", source |-> {seq(row["source"])}, '
                       f'height |-> {rank[row["height"] + 1]}, snapshotHeight |-> {rank[row["snapshot_height"]]}, '
                       f'rules |-> {rules(row["rules"])}, eligible |-> {seq(row["eligible"])}, '
                       f'expected |-> {seq(row["expected"])}, '
                       f'previous |-> {seq(row["previous"])}, selected |-> {seq(row["selected"])}]')
    with tempfile.TemporaryDirectory() as tmp:
        for path in (SPEC, HERE / "RosterReplay.tla", HERE / "S2Roster.cfg"):
            shutil.copy(path, tmp)
        data = ",\n".join(records)
        (Path(tmp) / "Replay.tla").write_text(
            f"---- MODULE Replay ----\nEXTENDS RosterReplay\nObservations == <<\n{data}\n>>\n====\n")
        result = subprocess.run(
            [shutil.which("tlc") or "tlc", "-workers", "1", "-config", "S2Roster.cfg", "Replay.tla"],
            cwd=tmp, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
        )
    print(f"Checked {len(known)} held snapshots and {len(rows) - len(known)} dropped-history fallbacks.")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("roster", type=Path, help="BFT_ROSTER_TRACE")
    parser.add_argument("snapshot", type=Path, help="BFT_SNAPSHOT_TRACE from the same node")
    args = parser.parse_args()
    try:
        result = replay(args.roster.read_text(), args.snapshot.read_text())
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))
    print(result.stdout)
    raise SystemExit(result.returncode)
