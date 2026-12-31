"""Audit roster and staking probes against independent harness responses."""

import argparse
import json
from pathlib import Path
import re
import sys

from harness_observations import ordered_observations
from participation import HASH

CONSENSUS = Path(__file__).resolve().parents[2] / "consensus"
sys.path[:0] = [str(CONSENSUS), str(CONSENSUS / "citations")]
from s2_ledger.check import check_aggregates, replay as replay_ledger
from s2_ledger.traces.ledger import Ledger
from s2_roster.traces.roster import aggregate, members, roster_rows
from citations.observations import readings


SCENES = {
    "roster": "crosslink_voting_roster_frozen_while_pow_advances",
    "staking": "crosslink_staking_actions_follow_their_branch",
    "withdrawal": "crosslink_withdrawal_waits_for_finality",
}
MODES = ("on", "off", "open-failure")
SUBMIT = re.compile(rf"LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)(?: \[ SHOULD_FAIL \])?")


def capture(family, mode, directory, log):
    timing = (directory / "timings.jsonl").read_text()
    observations, restarts = ordered_observations(timing, log, SCENES[family])
    if restarts or json.loads(timing.splitlines()[0])["run"] != f"s2-{family}-trace-{mode}":
        raise ValueError("capture mixes node lifetimes or recorder modes")
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    labels = re.findall(r"^ +P +(.+)$", output, re.M)
    if len(labels) != len(observations) or any(
            label.split(" ", 1)[0] != row["kind"] for row, label in zip(observations, labels)):
        raise ValueError("ordered outcomes differ from the instruction summary")

    warning = (r'cannot open BFT roster trace' if family == "roster"
               else r'message="cannot open trace" key="?STAKING_TRACE"?(?:\s|$)')
    if len(re.findall(warning, log)) != int(mode == "open-failure"):
        raise ValueError("missing or unexpected recorder open failure")
    return list(zip(observations, labels))


def attempts(ledger, instructions):
    """Tie each contextual attempt to its submitted block and actual verdict."""
    seen = []
    best_at = {}
    best = next(iter(ledger.paths))
    for row, label in instructions:
        if row["kind"] == "LOAD_POW":
            value = SUBMIT.fullmatch(label)
            if value is None:
                raise ValueError("missing submitted block identity")
            height, block, parent = value.groups()
            observed = ledger.blocks.get(block)
            if (observed is None or (observed.height, observed.parent) != (int(height), parent)
                    or row["accepted"] is not (block in ledger.commits)):
                raise ValueError(f"staking attempt differs from the harness verdict at {row['index']}")
            seen.append(block)
            if block in ledger.commits:
                best = ledger.commits[block]["best"][-1]
        elif row["kind"] == "EXPECT_POW_TIP":
            tip = re.search(rf", actually ({HASH}) @ \d+$", row["message"] or "")
            if tip is None or row["accepted"] is not True or tip[1] != best:
                raise ValueError("writer's selected block differs from the actual tip read")
        best_at[row["index"]] = best
    if seen != list(ledger.blocks):
        raise ValueError("staking capture has missing, duplicated or reordered attempts")
    return best_at


def check_roster(ledger, raw, snapshot, instructions, best_at):
    check_aggregates(ledger, raw)
    row, = roster_rows(raw, snapshot)
    boot, = [label for item, label in instructions if item["kind"] == "SET_PARAMS"]
    settings = re.fullmatch(
        r"SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
        r"finality_offset: \d+ \}, roster \d+\)", boot)
    if settings is None:
        raise ValueError("missing chain-derived roster bootstrap")
    h1 = sum(map(int, settings.groups()))
    samples = []
    for item, _ in instructions:
        if item["kind"] == "EXPECT_BFT_STEP":
            observed = re.fullmatch(
                r"BFT step: expected 1\.0 step 255, the engine is at 1\.0 \w+; installed roster (\S+)",
                item["message"] or "",
            )
            if row["dropped"] or item["accepted"] is not True or observed is None:
                raise ValueError("missing actual installed-roster evidence")
            samples.append((best_at[item["index"]], members(observed[1], ordered=True)))
    if len(samples) != 2:
        raise ValueError("expected two independent engine views")
    (before, earlier), (late, later) = samples
    path = ledger.paths[late]
    if (not 0 < h1 < len(path) or row["snapshot"] != path[h1] or before not in path[:-1]
            or not (earlier == later == row["active"]) or len(earlier) != 2 or row["cap"] != 2):
        raise ValueError("roster source or installed members differ from the independent harness")
    lines = raw.splitlines()
    cutoff, = [i for i, line in enumerate(lines) if line.startswith(f"Block {late} ")]
    observed_live = [(i, members(line.split()[3], ordered=True))
                     for i, line in enumerate(lines) if line.startswith("Live 1 0 ")]
    if (not observed_live or not observed_live[0][0] < cutoff < observed_live[-1][0]
            or any(installed != earlier for _, installed in observed_live)):
        raise ValueError("missing or inconsistent installed roster probe around the new bond")
    incumbent = set(row["keys"])
    weights = dict(aggregate(*lines[cutoff].split()[3:]))
    newcomer = weights.keys() - incumbent
    if (len(incumbent) != 4 or not incumbent <= weights.keys() or len(newcomer) != 1
            or max(weights[k] for k in newcomer) <= max(weights[k] for k in incumbent)):
        raise ValueError("the late bond did not outrank all snapshot incumbents")
    print(f"Matched {len(observed_live)} live samples with two engine views around the stronger newcomer.")


def check_staking(ledger, roster, instructions, best_at):
    check_aggregates(ledger, roster)
    reads = {"EXPECT_FINALIZER_BANK": 0, "EXPECT_BOND": 0, "EXPECT_STAKING_REPLAY_MATCHES": 0}
    earlier_replays = []
    for item, _ in instructions:
        kind = item["kind"]
        if kind not in reads:
            continue
        block = ledger.blocks.get(best_at[item["index"]])
        if block is None or block.paid is None or item["accepted"] is not True:
            raise ValueError("missing successful ledger read on a committed tip")
        if kind == "EXPECT_FINALIZER_BANK":
            bank = re.fullmatch(
                rf"finalizer {HASH} bank: expected \d+, actually (\d+); identity ({HASH})",
                item["message"] or "",
            )
            if bank is None or not int(bank[1]) or block.paid.banks.get(bank[2], 0) != int(bank[1]):
                raise ValueError("staking probe differs from the actual finalizer bank read")
        elif kind == "EXPECT_BOND":
            bond = re.fullmatch(
                rf"bond {HASH}: expected status 255 amount \*, actually no such bond; identity ({HASH})",
                item["message"] or "",
            )
            if (bond is None or bond[1] in block.paid.bonds
                    or not any(bond[1] in balance.bonds for balance in earlier_replays)):
                raise ValueError("staking probe misses the converted bond's removal by reorganization")
        elif not re.fullmatch(
            r"staking replay matches the node: \d+ bonds, \d+ banks and \d+ hot keys over \d+ blocks, pools checked",
            item["message"] or "",
        ):
            raise ValueError("missing independent staking replay")
        else:
            earlier_replays.append(block.paid)
        reads[kind] += 1
    if list(reads.values()) != [1, 1, 2] or len(ledger.blocks) - len(ledger.commits) != 6:
        raise ValueError("missing bank, bond, replay or contextual rejection coverage")
    print(f"Matched {len(ledger.blocks)} contextual attempts and {sum(reads.values())} independent ledger reads.")


def check_withdrawal_deadline(ledger, reads, verdicts):
    """Join each withdrawal to its parent lookup and the actual block-verdict diagnostic."""
    rows = ledger.withdrawals()
    actions = [action for b in ledger.blocks.values() for action in b.actions if action.kind == "Withdraw"]
    if (len(rows) != 3 or len(reads) != 3
            or len({(a.tx, a.spends, a.key) for a in actions}) != 1
            or len({a.parent for a in actions}) != 3):
        raise ValueError("expected three attempts of the same withdrawal on distinct parents")
    unbonded = rows[0]["unbonded"]
    expected = ([], [unbonded], [unbonded + 1])
    for index, (action, row, lookup, candidate) in enumerate(zip(actions, rows, reads, expected, strict=True)):
        parent = ledger.blocks[action.parent].paid
        verdict = verdicts.get(action.block)
        if candidate and candidate[0] >= len(row["parent"]):
            raise ValueError("withdrawal boundary lies above its submitted parent")
        result = "-" if not candidate else row["parent"][candidate[0]]
        if (parent is None or action.key not in parent.bonds
                or parent.bonds[action.key].status != f"U{unbonded}" or row["unbonded"] != unbonded
                or not row["read"] or row["candidate"] != candidate
                or lookup["block"] != action.parent or lookup["owner"] != action.parent
                or lookup["pointer"] != lookup["bound"] or lookup["chain"] != row["parent"]
                or lookup["raw"] != row["cited"] or lookup["result"] != result):
            raise ValueError("withdrawal probe differs from the parent lookup or expected boundary")
        accepted = index == 2
        if verdict is None or verdict["accepted"] is not accepted or row["accepted"] is not accepted:
            raise ValueError("withdrawal probe differs from the actual block verdict")
        if accepted:
            if action.key in ledger.blocks[action.block].paid.bonds:
                raise ValueError("successful withdrawal retained its spent bond")
        else:
            found = "None" if not candidate else f"Some({candidate[0]})"
            reason = (f"withdrawal waits for finality: unbonded at height {unbonded}, "
                      f"the chain has finalized {found}, and must finalize {unbonded + 1} (PastUnbonding)")
            if reason not in (verdict["message"] or ""):
                raise ValueError("withdrawal refusal did not report the same missing or short candidate")
    return rows


def check_withdrawal(ledger, raw, instructions, data):
    check_aggregates(ledger, raw)
    lookups, stakes, _ = readings(data)
    if stakes != [(b.hash, b.parent, b.height, b.pointer) for b in ledger.blocks.values()]:
        raise ValueError("stake inputs name different blocks or TFCs")
    reads = [row for row in lookups if row["kind"] == "Withdrawal"]
    verdicts = {SUBMIT.fullmatch(label)[2]: row for row, label in instructions if row["kind"] == "LOAD_POW"}
    rows = check_withdrawal_deadline(ledger, reads, verdicts)
    replay_ledger("Withdrawal", rows, "Observed absent, equal and advancing parent candidates")


def audit(family, witnesses):
    captures = {mode: capture(family, mode, path, log) for mode, (path, log) in witnesses.items()}
    enabled = captures["on"]
    path, _ = witnesses["on"]
    auxiliary = (("STAKING_TRACE", "BFT_SNAPSHOT_TRACE") if family == "roster"
                 else ("BFT_ROSTER_TRACE",))
    if family == "withdrawal":
        auxiliary += ("CITATION_TRACE", "BFT_SNAPSHOT_TRACE")
    histories = {channel: (path / channel).read_text() for channel in ("BFT_FINALITY_TRACE", *auxiliary)}

    def outcomes(rows):
        fields = ("kind", "index", "should_fail", "accepted", "message")
        return [(tuple(item[key] for key in fields), label) for item, label in rows]

    for mode in MODES[1:]:
        output, _ = witnesses[mode]
        if (outcomes(captures[mode]) != outcomes(enabled)
                or any((output / channel).read_text() != content for channel, content in histories.items())):
            raise ValueError(f"harness results or companion histories differ with {family} recorder {mode}")

    ledger = Ledger((path / "STAKING_TRACE").read_text(), histories["BFT_FINALITY_TRACE"])
    best_at = attempts(ledger, enabled)
    raw = (path / "BFT_ROSTER_TRACE").read_text()
    if family == "roster":
        check_roster(ledger, raw, (path / "BFT_SNAPSHOT_TRACE").read_text(), enabled, best_at)
    elif family == "withdrawal":
        check_withdrawal(ledger, raw, enabled, dict(histories, log=witnesses["on"][1]))
    else:
        check_staking(ledger, raw, enabled, best_at)
    print(f"Matched {len(enabled)} harness outcomes and companion histories across three {family} recorder modes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("family", choices=SCENES)
    parser.add_argument("witnesses", type=Path, nargs=6, metavar="PATH",
                        help="capture directory and log for each recorder mode: on, off, open-failure")
    args = parser.parse_args()
    audit(args.family, {
        mode: (directory, log.read_text())
        for mode, directory, log in zip(MODES, args.witnesses[::2], args.witnesses[1::2])
    })
