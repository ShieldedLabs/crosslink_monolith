"""Check an authenticated HTTP notification across real finality publication."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from checks import expect, scene, tla, tlc
from contract import check_admissions
from harness_observations import ordered_observations
from replay import replay, storage_rows, transitions
from status import status_rows
from traces.wallet import lookup

CASES = {
    1: "wallet_notification_via_http_tracks_finality_publication",
    2: "wallet_notification_via_http_waits_through_an_earlier_marker",
}
TRANSACTION_CASES = {
    1: "wallet_transaction_notification_via_http_tracks_finality_publication",
    2: "wallet_transaction_notification_via_http_waits_through_an_earlier_marker",
}
REORG_CASE = "wallet_transaction_notification_via_http_rechecks_height_after_reorg"
HASH = r"[0-9a-f]{64}"
CHANNELS = ("FORK_TRACE", "BLOCK_STATUS_TRACE", "FIN_TRACE", "WALLET_TRACE")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def project(capture, updates=1, transaction=False, *, with_wallet=True, reorg=False):
    log, timing = capture["log"], capture["timing"]
    manifest = re.findall(rf"^WalletNotify Candidate ({HASH})$", log, re.M)
    require(len(manifest) == 1, "missing notification identity")
    target = manifest[0]
    query = target
    if transaction:
        tx = re.findall(rf"^WalletNotify Transaction ({HASH}) ({HASH})$", log, re.M)
        require(len(tx) == 1 and tx[0][1] == target, "missing transaction notification identity")
        query = tx[0][0]
    old = None
    if reorg:
        require(transaction and updates == 2, "reorg notification requires a transaction and two markers")
        prior = re.findall(rf"^WalletNotify Reorg ({HASH})$", log, re.M)
        require(len(prior) == 1 and prior[0] != target, "missing old transaction containing block")
        old = prior[0]
    output, fork_rows, commits = check_admissions(capture["FORK_TRACE"], log)
    snapshots = re.findall(rf"LOAD_POS \({HASH}, snapshot: ({HASH}), hdrs:", output)
    require(len(snapshots) == updates and len(set(snapshots)) == updates and snapshots[-1] == target,
            "wrong intermediate or final snapshot identity")
    heights = {child: height for height, child, _ in commits}
    markers = [heights[snapshot] + ":" + snapshot for snapshot in snapshots]
    instructions, restarts = ordered_observations(timing, log, "crosslink_" + (REORG_CASE if reorg else (TRANSACTION_CASES if transaction else CASES)[updates]))
    require(not restarts, "unexpected notification restart")
    calls = [row for row in instructions if row["kind"] == "HTTP_NOTIFY"]
    phases = ["started", "pending"] + ["pending"] * (2 * updates - 1)
    http_query = "transaction " + query if transaction else query
    require(len(calls) == 2 + 2 * updates, "missing or duplicate HTTP observation")
    require([row["message"] for row in calls[:-1]]
            == [f"HTTP_NOTIFY {phase} {http_query}" for phase in phases],
            "notification did not remain pending through the earlier events")
    prefix = f"HTTP_NOTIFY finalized {http_query} "
    require((calls[-1]["message"] or "").startswith(prefix), "missing final HTTP response")
    reply = json.loads(calls[-1]["message"][len(prefix):])
    require(reply == {"jsonrpc": "2.0", "id": 1, "result": "Finalized"},
            "incorrect authenticated HTTP result")
    require(all(row["accepted"] is True and row["should_fail"] is False for row in calls),
            "HTTP harness check failed")
    decisions = [row for row in instructions if row["kind"] == "LOAD_POS"]
    require(len(decisions) == updates and all(row["accepted"] is True for row in decisions),
            "missing accepted decision")
    watches = [row for row in instructions if row["kind"] == "FIN_WATCH"]
    require(len(watches) == 1 + 2 * updates and all(row["accepted"] is True for row in watches),
            "missing finality watch observations")
    require(watches[0]["message"] == "fin watch: subscribed marker -"
            and watches[0]["index"] < calls[0]["index"], "missing initial watch subscription")
    for i, marker in enumerate(markers):
        unchanged, changed = watches[1 + 2 * i:3 + 2 * i]
        previous = "-" if i == 0 else markers[i - 1]
        require(unchanged["message"] == "fin watch: changed false, marker " + previous
                and changed["message"] == "fin watch: changed true, marker " + marker,
                "watch differs from the independently supplied snapshot")
        order = [calls[1 + 2 * i]["index"], decisions[i]["index"], unchanged["index"],
                 calls[2 + 2 * i]["index"], changed["index"], calls[3 + 2 * i]["index"]]
        require(order == sorted(set(order)), "decision, pending response and publication are out of order")
    writer = transitions(capture["FORK_TRACE"], "S1")
    changes = [row["fin"] for i, row in enumerate(writer) if i and row["fin"] != writer[i - 1]["fin"]]
    require(changes == snapshots, "writer published the wrong finality markers")
    reads = status_rows(writer, capture["BLOCK_STATUS_TRACE"])
    answers = (["NotYetFinalized"] if transaction else
               ["NotYetFinalized"] * (updates + 1) + ["Finalized"])
    block_query = old if reorg else target
    require([(row["query"], row["answer"]) for row in reads] == [(block_query, answer) for answer in answers],
            "status reads differ from the pending and final states")
    require(target in writer[-1]["finalized"], "HTTP result lacks finalized ancestry")
    durable = storage_rows(capture["FIN_TRACE"])
    expected = [("Load", "-")]
    for marker in markers:
        expected.extend((event, marker) for event in ("Synced", "Cache", "Notify"))
    require([(row["event"], row["marker"]) for row in durable] == expected,
            "missing exact synced write, cache and notification sequence")
    if not with_wallet:
        return query, calls, reads
    require(capture["WALLET_TRACE"].endswith("\n"), "incomplete wallet observation row")
    wallet = capture["WALLET_TRACE"].splitlines()
    require(wallet and wallet[0] == "Wallet 1", "missing wallet observation header")
    wallet_reads = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Block ")]
    require(len(wallet_reads) == len(answers) and all(row[1] == block_query for _, row in wallet_reads)
            and [row[-1] for _, row in wallet_reads] == answers,
            "wallet observations differ from the HTTP notification states")
    wallet_commits = [(i, row.split()) for i, row in enumerate(wallet) if row.startswith("Commit ")]
    require([(row[1], row[2]) for _, row in wallet_commits]
            == [(child, parent) for _, child, parent in commits], "wallet and writer admissions differ")
    # Each marker wakes the request for a new real status read. Intermediate markers
    # leave it pending, and the target marker permits the final response.
    if transaction:
        reads = transaction_rows(capture, query, target, snapshots, fork_rows, wallet_commits, old=old)
    else:
        for i in range(updates):
            commit = wallet_commits[-updates + i][0]
            require(wallet_reads[1 + i][0] < commit < wallet_reads[2 + i][0],
                    "HTTP status reads do not span each finality publication")
    return query, calls, reads


def transaction_rows(capture, query, target, snapshots, fork_rows, wallet_commits, *, old=None):
    """Replay actual inner Tx returns; these rows are not completed HTTP replies."""
    initial = fork_rows[0]
    require(initial[4] == "-", "transaction notification started with finality")
    parents, heights = {initial[3]: None}, {initial[3]: 0}
    locations, rows, read_lines = {}, [], []
    view = dict(best=[initial[3]], fin="-")
    commits = iter(fork_rows[1:])
    wallet = capture["WALLET_TRACE"].splitlines()
    for line_number, line in enumerate(wallet[1:], 1):
        fields = line.split()
        require(fields and fields[0] in ("Commit", "Block", "Tx"), "unexpected notification wallet row")
        if fields[0] == "Commit":
            require(len(fields) == 4, "malformed wallet transaction admission")
            _, child, parent, txids = fields
            writer = next(commits, None)
            require(writer is not None and writer[3:5] == [child, parent],
                    "wallet transaction source differs from writer admission")
            require(parent in heights and child not in heights, "invalid wallet admission parent")
            heights[child], parents[child] = int(writer[2]), parent
            require(heights[child] == heights[parent] + 1, "wallet admission height differs")
            ids = txids.split(",")
            require(len(ids) == len(set(ids)) and all(re.fullmatch(HASH, tx) for tx in ids),
                    "invalid transaction source identities")
            for tx in ids:
                locations.setdefault(tx, []).append(child)
            best, block = [], writer[6]
            while block is not None:
                best.append(block)
                block = parents[block]
            view = dict(best=list(reversed(best)), fin="-" if writer[7] == "-" else writer[8])
        elif fields[0] == "Tx":
            observed = lookup(fields, heights)
            expected_blocks = ([old] if not rows else [old, target]) if old else [target]
            require(observed["query"] == query and locations.get(query) == expected_blocks,
                    "transaction read lacks its independently named containing block")
            # WalletReplay has a reply field shared with serial RPC replay. Here
            # both fields name the same actual state-service return. The final
            # external HTTP JSON is checked separately by project().
            rows.append(dict(observed, reply=observed["answer"], notify=False,
                             blocks=locations[query].copy(), during=[dict(view)]))
            read_lines.append(line_number)
    require(next(commits, None) is None, "missing wallet transaction admission")
    require(len(rows) == len(snapshots) + 1
            and [row["answer"] for row in rows] == ["Confirmed"] * len(snapshots) + ["Final"]
            and [row["marker"] for row in rows] == ["-", *snapshots],
            "transaction reads differ from pending and final marker states")
    if old:
        require(heights[old] < heights[target]
                and heights[old] <= heights[snapshots[0]] < heights[target],
                "earlier new-branch marker does not separate the old and new mined heights")
        require(old in rows[0]["during"][0]["best"] and target not in rows[0]["during"][0]["best"]
                and all(target in row["during"][0]["best"] and old not in row["during"][0]["best"]
                        for row in rows[1:]), "transaction did not change its selected containing branch")
    for i in range(len(snapshots)):
        require(read_lines[i] < wallet_commits[-len(snapshots) + i][0] < read_lines[i + 1],
                "transaction reads do not span each finality publication")
    return rows


def wallet_replay(rows):
    spec = HERE.parent / "spec"
    return tlc(HERE / "traces/WalletReplay.tla", HERE / "traces/WalletReplay.cfg",
               spec / "Wallet.tla", spec / "Finality.tla", records=list(map(tla, rows)))


def transaction_controls(capture, updates, rows, *, reorg=False):
    changes = []
    lines = capture["WALLET_TRACE"].splitlines(keepends=True)
    index = next(i for i, line in enumerate(lines) if line.startswith("Tx "))
    fields = lines[index].split()
    for label, column, replacement in (("wrong transaction marker", 3, "0:" + "0" * 64),
                                        ("wrong transaction source", 1, "ab" * 32)):
        changed = fields.copy()
        changed[column] = replacement
        changes.append((label, lines[:index] + [" ".join(changed) + "\n"] + lines[index + 1:]))
    source = next(i for i, line in enumerate(lines)
                  if line.startswith("Commit ") and fields[1] in line.split()[3].split(","))
    changed = lines.copy()
    changed[source] = changed[source].replace(fields[1], "cd" * 32)
    changes.append(("transaction absent from its observed source block", changed))
    for label, changed in changes:
        try:
            project(dict(capture, WALLET_TRACE="".join(changed)), updates, True, reorg=reorg)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted control: " + label)
    first = rows[0]
    for label, changes in (("Wrong transaction confirmation count", dict(depth=first["depth"] + 1)),
                           ("Wrong transaction mined height", dict(position=first["position"] + 1))):
        expect(wallet_replay([dict(first, **changes)]), label, violation="ObservedWL1")
    expect(wallet_replay([dict(rows[-1], marker="-")]),
           "Transaction final return with an old marker", violation="ObservedWL2")
    if reorg:
        remapped = rows[1]
        bad = dict(capture, log=re.sub(rf"^WalletNotify Reorg {HASH}$",
                                      "WalletNotify Reorg " + remapped["marker"],
                                      capture["log"], flags=re.M))
        try:
            project(bad, updates, True, reorg=True)
        except ValueError:
            print("new-branch marker substituted for old containing block: rejected")
        else:
            raise ValueError("accepted misleading old containing branch")
        expect(wallet_replay([dict(remapped, position=rows[0]["position"])]),
               "Reorg lookup retains old mined height", violation="ObservedWL1")
        expect(wallet_replay([dict(remapped, blocks=rows[0]["blocks"])]),
               "Reorg lookup retains only old containing branch", violation="ObservedWL1")
        expect(wallet_replay([dict(remapped, answer="Final", reply="Final")]),
               "Earlier marker falsely finalizes re-mined transaction", violation="ObservedWL3")


def controls(capture, updates=1, transaction=False, *, reorg=False):
    changes = [
        ("wrong final HTTP answer", "timing", json.dumps('"result":"Finalized"')[1:-1],
         json.dumps('"result":"NotYetFinalized"')[1:-1]),
        ("false pending read", "BLOCK_STATUS_TRACE", "NotYetFinalized", "Finalized"),
        ("missing storage notification", "FIN_TRACE", "Notify", "Cache"),
        ("unterminated wallet capture", "WALLET_TRACE", capture["WALLET_TRACE"],
         capture["WALLET_TRACE"].removesuffix("\n")),
    ]
    for label, key, before, after in changes:
        require(before in capture[key], "control did not modify its input")
        bad = dict(capture)
        bad[key] = bad[key].replace(before, after)
        try:
            project(bad, updates, transaction, reorg=reorg)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted control: " + label)


def audit(capture, updates=1, transaction=False, *, reorg=False):
    query, calls, reads = project(capture, updates, transaction, reorg=reorg)
    expect(replay(capture["FORK_TRACE"], "S1", status=capture["BLOCK_STATUS_TRACE"]),
           "HTTP notification state reads", states=1 if transaction else len(reads))
    expect(replay(capture["FIN_TRACE"], "L2"), "durable publication before HTTP completion")
    if transaction:
        expect(wallet_replay(reads), "HTTP transaction state-service classifications", states=len(reads))
        transaction_controls(capture, updates, reads, reorg=reorg)
    controls(capture, updates, transaction, reorg=reorg)
    print(f"Matched {len(calls)} HTTP observations for {query} across real finality publication")



def notification_outcomes(capture, updates):
    """Actual harness outcomes remain available when wallet observation is absent."""
    query, _, _ = project(capture, updates, True, with_wallet=False)
    candidates = re.findall(rf"^WalletNotify Candidate ({HASH})$", capture["log"], re.M)
    instructions, _ = ordered_observations(capture["timing"], capture["log"],
                                          "crosslink_" + TRANSACTION_CASES[updates])
    canonical = [{key: row[key] for key in ("index", "kind", "accepted", "should_fail", "message")}
                 for row in instructions]
    return dict(query=query, target=candidates[0], instructions=canonical)


def compare_recordings(captures, updates):
    require(set(captures) == {"on", "off", "open-failure"}, "missing wallet recorder mode")
    outcomes = {mode: notification_outcomes(capture, updates) for mode, capture in captures.items()}
    require(all(outcome == outcomes["on"] for outcome in outcomes.values()),
            "wallet recorder changed actual HTTP or harness outcomes")
    for mode, capture in captures.items():
        require(("WALLET_TRACE" in capture) == (mode == "on"), "unexpected wallet recorder capture")
        warnings = [line for line in capture["log"].splitlines() if "cannot open trace" in line]
        require(len(warnings) == int(mode == "open-failure")
                and (mode != "open-failure" or "WALLET_TRACE" in warnings[0]),
                "missing or unexpected wallet recorder-open diagnostic")
        for channel in CHANNELS[:-1]:
            require(capture[channel] == captures["on"][channel],
                    f"wallet recorder changed {channel}")
    canonical = json.dumps(outcomes["on"], sort_keys=True, separators=(",", ":"))
    return dict(updates=updates, query=outcomes["on"]["query"], target=outcomes["on"]["target"],
                instructions=len(outcomes["on"]["instructions"]),
                outcomes_sha256=hashlib.sha256(canonical.encode()).hexdigest(),
                identical_http_harness_outcomes=True, identical_writer_captures=True,
                modes=["on", "off", "open-failure"], transaction_read_evidence="on only")


def recording_controls(output=None, updates=2):
    """Check the pending transaction HTTP path with the wallet recorder on/off/failing."""
    require(updates in TRANSACTION_CASES, "unsupported notification update count")
    if output is None:
        with TemporaryDirectory(prefix="wallet-notification-recording-") as temporary:
            return recording_controls(temporary, updates)
    root = Path(output).resolve()
    root.mkdir(parents=True, exist_ok=True)
    require(not any(root.iterdir()), "wallet recorder controls require a fresh directory")
    captures = {}
    for mode in ("on", "off", "open-failure"):
        capture = scene(TRANSACTION_CASES[updates], *CHANNELS, capture_log=True,
                        run_id="wallet-http-" + mode,
                        recorder_modes={} if mode == "on" else {"WALLET_TRACE": mode})
        directory = root / mode
        directory.mkdir()
        for channel, text in capture.items():
            (directory / (channel + ".txt")).write_text(text, encoding="utf-8")
        captures[mode] = capture
        if mode == "on":
            audit(capture, updates, True)
    result = compare_recordings(captures, updates)
    (root / "result.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print("Wallet recorder modes preserve identical actual pending/final HTTP outcomes and writer captures")
    return result


# One selection for each registered case and for capture/replay of the full family.
NOTIFICATION_FAMILY = {
    "block-1": (1, False, False),
    "block-2": (2, False, False),
    "transaction-1": (1, True, False),
    "transaction-2": (2, True, False),
    "transaction-reorg": (2, True, True),
}


def run_case(updates, transaction, reorg, *, source=None, output=None):
    if source:
        capture = {key: (source / (key + ".txt")).read_text(encoding="utf-8")
                   for key in (*CHANNELS, "log", "timing")}
    else:
        case = REORG_CASE if reorg else (TRANSACTION_CASES if transaction else CASES)[updates]
        capture = scene(case, *CHANNELS, capture_log=True, run_id="wallet_http")
    if output:
        output.mkdir(parents=True, exist_ok=True)
        for key, text in capture.items():
            with (output / (key + ".txt")).open("x", encoding="utf-8") as path:
                path.write(text)
    audit(capture, updates, transaction, reorg=reorg)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--updates", type=int, choices=CASES,
                        help="finality publications (default: 1; recorder controls: 2)")
    parser.add_argument("--family", choices=(*NOTIFICATION_FAMILY, "all"))
    parser.add_argument("--transaction", action="store_true")
    parser.add_argument("--recording-controls", action="store_true")
    parser.add_argument("--reorg", action="store_true")
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.family:
        if args.updates or args.transaction or args.reorg or args.recording_controls:
            parser.error("--family selects cases without the individual fixture flags")
        names = NOTIFICATION_FAMILY if args.family == "all" else (args.family,)
        for name in names:
            directory = "wallet-http-" + name
            run_case(*NOTIFICATION_FAMILY[name],
                     source=(args.capture / directory if args.capture and args.family == "all" else args.capture),
                     output=(args.output / directory if args.output and args.family == "all" else args.output))
        return
    args.updates = args.updates or (2 if args.recording_controls or args.reorg else 1)
    if args.reorg and (not args.transaction or args.updates != 2 or args.recording_controls):
        parser.error("--reorg requires --transaction, two updates, and ordinary capture mode")
    if args.recording_controls:
        if not args.transaction or args.capture:
            parser.error("--recording-controls requires --transaction and fresh captures")
        recording_controls(args.output, args.updates)
        return
    run_case(args.updates, args.transaction, args.reorg, source=args.capture, output=args.output)


if __name__ == "__main__":
    main()
