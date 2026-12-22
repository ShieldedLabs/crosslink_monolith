"""Check the roster source chosen at each admitted BFT decision."""

import argparse
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "fork_choice/traces"))
from replay import snapshot_rows
sys.path.insert(0, str(HERE.parents[1]))
from checks import tlc

SPEC = HERE.parents[1] / "spec/Roster.tla"
HASH = r"[0-9a-f]{64}"
MEMBER = rf"{HASH}:(?:0|[1-9][0-9]*)"


def members(token, *, bonds=False, ordered=False):
    if token == "-":
        return []
    if not re.fullmatch(rf"{MEMBER}(?:,{MEMBER})*", token):
        raise ValueError("malformed roster members")
    rows = token.split(",")
    if not ordered and rows != sorted(rows):
        raise ValueError("unordered stake aggregate")
    if not bonds and len({row.split(":")[0] for row in rows}) != len(rows):
        raise ValueError("repeated roster member")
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
    if not text.startswith("BftRoster 4\n") or not text.endswith("\n"):
        raise ValueError("wrong BFT roster header or partial final row")
    snapshots = snapshot_rows(snapshot_text)
    rows = []
    blocks = {}
    run = height = 0
    run_rules = cap = None
    for number, line in enumerate(text.splitlines(), 1):
        if line == "BftRoster 4":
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
        if len(fields) == 4 and fields[0] == "Live":
            _, voting_height, round_number, installed = fields
            if (not re.fullmatch("[1-9][0-9]*", voting_height) or int(voting_height) > height
                    or not re.fullmatch("0|[1-9][0-9]*", round_number) or int(round_number) >= 2**64):
                raise ValueError(f"invalid live roster height or round at line {number}")
            # The host can be several decisions ahead of a running Tenderlink engine.
            owner = rows[len(rows) - height + int(voting_height) - 1]
            if owner["dropped"]:
                raise ValueError("a dropped historical decision installed a live roster")
            owner["installed"].append(members(installed, ordered=True))
            continue
        if len(fields) != 13 or fields[0] != "Decision" or fields[1] != str(height):
            raise ValueError(f"invalid BFT roster row at line {number}")
        (_, _, tfc, snapshot, raw, previous, selected, rules, ranked,
         key_order, limit, active, voted) = fields
        if not re.fullmatch("[1-9][0-9]*", limit) or int(limit) >= 2**31:
            raise ValueError(f"invalid roster cap at line {number}")
        if cap is not None and int(limit) != cap:
            raise ValueError("roster cap changed within the capture")
        cap = int(limit)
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
        keys = key_order.split(",") if key_order != "-" else []
        if sorted(keys) != [key for key, _ in chosen]:
            raise ValueError("key ordering must cover every VR1 identity exactly once")
        voters = members(voted, ordered=True)
        if height == 0 and voters:
            raise ValueError("genesis has no voting roster")
        if height and expected["event"] != "Dropped":
            rows[-1]["used"] = voters
        sequence = members(ranked, ordered=True)
        snapshot_height, totals = blocks.get(snapshot, (None, None))
        rows.append(dict(run=run, height=height, tfc=tfc, snapshot=snapshot,
                         expected=totals, snapshot_height=snapshot_height,
                         rules=run_rules, eligible=sorted(sequence), ranked=sequence,
                         keys=keys, cap=cap, active=members(active, ordered=True),
                         dropped=expected["event"] == "Dropped", installed=[], used=None,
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
    def rosters(row):
        for field in ("expected", "source", "previous", "selected", "eligible", "ranked", "active"):
            yield row[field]
        yield from row["installed"]
        yield row["used"] or []

    powers = sorted({0} | {power for row in known for group in rosters(row) for _, power in group})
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
        keys = "<<" + ", ".join(f'"{key}"' for key in row["keys"]) + ">>"
        installed = "<<" + ", ".join(map(seq, row["installed"])) + ">>"
        decided = "TRUE" if row["used"] is not None else "FALSE"
        records.append(f'[snapshot |-> "{row["snapshot"]}", source |-> {seq(row["source"])}, '
                       f'height |-> {rank[row["height"] + 1]}, snapshotHeight |-> {rank[row["snapshot_height"]]}, '
                       f'keys |-> {keys}, cap |-> {row["cap"]}, ranked |-> {seq(row["ranked"])}, '
                       f'active |-> {seq(row["active"])}, installed |-> {installed}, '
                       f'decided |-> {decided}, used |-> {seq(row["used"] or [])}, '
                       f'rules |-> {rules(row["rules"])}, eligible |-> {seq(row["eligible"])}, '
                       f'expected |-> {seq(row["expected"])}, '
                       f'previous |-> {seq(row["previous"])}, selected |-> {seq(row["selected"])}]')
    return tlc(HERE / "RosterReplay.tla", HERE / "S2Roster.cfg", SPEC, records=records)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("roster", type=Path, help="BFT_ROSTER_TRACE")
    parser.add_argument("snapshot", type=Path, help="BFT_SNAPSHOT_TRACE from the same node")
    args = parser.parse_args()
    try:
        parsed = roster_rows(args.roster.read_text(), args.snapshot.read_text())
        known = sum(row["source"] is not None for row in parsed)
        print(f"{known} held snapshots and {len(parsed) - known} dropped-history fallbacks.")
        result = check_rows(parsed)
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))
    print(result.stdout)
    raise SystemExit(result.returncode)
