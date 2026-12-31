"""Replay the same short history with individual writer observations corrupted."""

import json
import unittest

from compare_participation_modes import compare
from participation import (
    DROP_TEST, PARKED_TEST, PREFIX_TEST, REORG_TEST, RESTORE_TEST, SIGNING_TEST,
    audit_drop, audit_prefix, audit_reorg, audit_restore, contract, harness_effects, history,
)
from replay import replay

G, H, A, B, X, Y = [c * 64 for c in "012345"]
HEADER = "BftFinality 2 1 1\n"
PREFIX = HEADER + f"""Boot | {G} - - false false - false false false -
Commit {H} {G} - 1:1 | {H} {G} - false false - false false false -
Commit {B} {H} - - | {B} {G} - false false - false false false -
Decision | {B} {G} {B} true true 1:1 false false true -
Commit {A} {H} - - | {A} {G} {B} true true 1:1 false false true -
"""
STOP = f"Output Stop\nCommit {X} {A} - - | {X} {G} {B} false false - false true false {B}\n"
RESTART = "Output Stop\n" + HEADER + f"Boot | {X} {G} {B} false false - false true false {B}\n"
MINE = f"Commit {Y} {X} {H} - | {Y} {G} {B} false false - false true false {B}\n"
TRACE = PREFIX + STOP + RESTART + MINE
ERROR = f"StopWriteFailed {B}\n"
FAILED = STOP.replace("Output Stop\n", "Output Stop\n" + ERROR)


def drop_audit_fixture():
    mined = "6" * 64
    restart = RESTART.removeprefix("Output Stop\n").replace(HEADER, HEADER + "Output Stop\n")
    text = PREFIX + STOP + restart + MINE
    text += f"Commit {mined} {Y} - - | {mined} {G} {B} false false - false true false {B}\n"
    text += restart.replace(f"Boot | {X}", f"Boot | {mined}")
    v4 = []
    for line in text.splitlines():
        if " | " in line:
            event, state = line.split(" | ")
            fields = state.split()
            fields.insert(8, "false")
            v4.append(f"{event} | {' '.join(fields)} -")
        else:
            v4.append(line.replace("BftFinality 2 ", "BftFinality 4 "))

    def tip(block):
        return "EXPECT_POW_TIP", f"PoW tip: expected Some(block::Hash(\"{block}\")), actually {block} @ 2"

    def stop(stopped, record):
        database = f'Some((Height(2), block::Hash("{record}")))' if record else "None"
        return ("EXPECT_BFT_DROPPED", f"EXPECT_BFT_DROPPED: BFT dropped in memory: {stopped}; "
                f"database record: {database}")

    fin = "EXPECT_FINALIZED_TIP", f'finalized tip: expected Some(block::Hash("{G}")), actually Some((0, block::Hash("{G}")))'
    load = "LOAD_POW", "accepted: PoW ingest ok"
    decided = "LOAD_POS", "accepted: PoS force feed ok"
    mine = (
        "LOAD_POW", f"LOAD_POW from the template {mined} @ Some(5), 1 transaction(s), "
        f"parent {Y}: accepted: PoW ingest ok",
    )
    instructions = [
        ("SET_PARAMS", "params"), load, load, decided, load,
        tip(A), fin, stop("false", None), load, tip(X), stop("true", B),
        None, tip(X), stop("true", B), load, tip(Y), fin, mine, tip(mined), fin,
        None, tip(mined), stop("true", B), fin,
    ]
    records, restarts = [], []
    identity = dict(run="run", test=DROP_TEST, failed=False)
    for index, instruction in enumerate(instructions):
        if instruction is None:
            mode = "exiting" if restarts else "aborting"
            restarts.append(f"RESTART at instruction {index}: {mode}")
        else:
            kind, message = instruction
            records.append(dict(identity, type="instr", index=index, kind=kind,
                                message=message, accepted=True, should_fail=False))
    records.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=3))
    timing = "".join(json.dumps(row) + "\n" for row in records)
    return "\n".join(v4) + "\n", "\n".join(restarts) + "\n", timing, mined


def parked_audit_fixture():
    voted = "0123456789abcdef" * 4
    pending = bytes.fromhex(voted)[::-1].hex()
    trace = f"""BftFinality 4 1 1
Boot | {G} - - false false - false false false false - -
Commit {H} {G} - 1:1 | {H} - - false false - false false false false - -
Decision | {H} {H} {H} true true 1:1 false false false true - -
Commit {B} {H} - - | {B} {H} {H} true true 1:1 false false false true - -
Output Enter
Output Handoff
Output Prevote
Output Handoff
Commit {A} {H} - - | {A} {H} {H} true true 1:1 false false false true - -
Commit {X} {A} - - | {X} {H} {H} true true 1:1 false false false true - -
Need {B} | {X} {H} {H} true true 1:1 true false false true - -
Need {B} | {X} {H} {H} true true 1:1 true false false true - {pending}
Output Stop
Conflict {B} | {X} {H} {H} true true 1:1 false true false false {B} {pending}
Commit {Y} {X} - - | {Y} {H} {H} true true 1:1 false true false false {B} {pending}
"""
    log = "activation_height: 0, roster_offset: 1\n"
    log += "".join(f" P LOAD_POW ({height} - {child}, parent: {parent})\n"
                   for height, child, parent in ((1, H, G), (2, B, H), (2, A, H), (3, X, A), (4, Y, X)))
    log += "".join(f" P BFT_RECV_VOTE (precommit by finalizer {i} at 1.0 for {voted})\n" for i in range(1, 4))
    log += f'parking decided TFC {voted} at height 1: NeedsBlock {{ hash: BlockHash("{B}") }}\n'
    log += f" P EXPECT_BFT_DROPPED (true over {B})\n"

    def tip(block):
        return "EXPECT_POW_TIP", True, f"PoW tip: expected {block}, actually {block} @ 3"

    commit = "LOAD_POW", True, "accepted: PoW ingest ok"
    fin = "EXPECT_FINALIZED_TIP", True, f'finalized tip: expected {H}, actually Some((1, block::Hash("{H}")))'
    length = "EXPECT_POS_CHAIN_LENGTH", True, "PoS chain length: expected 1, actually 1"
    active = "EXPECT_BFT_DROPPED", True, "EXPECT_BFT_DROPPED: BFT dropped in memory: false; database record: None"
    stopped = ("EXPECT_BFT_DROPPED", True, "EXPECT_BFT_DROPPED: BFT dropped in memory: true; "
               f'database record: Some((Height(2), block::Hash("{B}")))')
    rejected = ("LOAD_POW", False, f"LOAD_POW via STP peer 0 (answered by-hash request for {B}): "
                "rejected: Block at height 2 is already finalized")
    alive = "EXPECT_NODE_ALIVE", True, f"node alive: re-submitting tip {X} at height 3 answered Known"
    instructions = [
        commit, commit, ("EXPECT_BFT_SENT", True, f"BFT sent: the node sent kind 0 at 1.0 for {voted}"),
        commit, commit, tip(X), fin, length,
        ("BFT_RECV_VOTE", True, "taken in"), ("BFT_RECV_VOTE", True, "taken in"),
        ("BFT_RECV_VOTE", False, "holds back its decision at height 1"),
        ("ADVANCE_TIME", False, "holds back its decision at height 1"),
        alive, active, tip(X), fin, length, rejected, stopped, alive, tip(X), fin,
        commit, tip(Y), fin, length,
    ]
    identity = dict(run="run", test=PARKED_TEST, failed=False)
    records = [dict(identity, type="instr", index=i, kind=kind, accepted=accepted,
                    should_fail=not accepted, message=message)
               for i, (kind, accepted, message) in enumerate(instructions)]
    records.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(records)))
    return trace, log, "".join(json.dumps(row) + "\n" for row in records), pending


def signing_audit_fixture():
    subject = "6" * 64
    trace = f"""BftFinality 4 1 1
Boot | {G} - - false false - false false false false - -
Commit {H} {G} - 1:1 | {H} - - false false - false false false false - -
Decision | {H} {H} {H} true true 1:1 false false false false - -
Commit {A} {H} - - | {A} {H} {H} true true 1:1 false false false true - -
Commit {X} {A} - - | {X} {H} {H} true true 1:1 false false false true - -
Output Enter
Proposal {A} {A} | {X} {H} {H} true true 1:1 false false false true - -
Output Proposal
Output Prevote
Output Handoff
Output Precommit
Output Handoff
Decision | {X} {H} {A} true true 1:1 false false false true - -
Output Enter
Output Handoff
"""
    log = "".join(f" P LOAD_POW ({height} - {child}, parent: {parent})\n"
                  for height, child, parent in ((1, H, G), (2, A, H), (3, X, A)))
    log += f"BFT_SNAPSHOT_HARNESS_PROPOSAL 1.0 {subject} {X}\n"
    log += " P EXPECT_BFT_SENT (kind 2 at 1.0 for none)\n"
    send = lambda kind, target: ("EXPECT_BFT_SENT", f"BFT sent: the node sent kind {kind} at 1.0 for {target}")
    vote = "BFT_RECV_VOTE", "taken in"
    instructions = [
        *[("LOAD_POW", "accepted: PoW ingest ok")] * 3,
        send(2, "none"), vote, vote, vote,
        send(0, subject), send(1, subject), vote, vote, vote,
        ("EXPECT_POS_CHAIN_LENGTH", "PoS chain length: expected 2, actually 2"),
    ]
    identity = dict(run="run", test=SIGNING_TEST, failed=False)
    records = [dict(identity, type="instr", index=index, kind=kind, accepted=True,
                    should_fail=False, message=message)
               for index, (kind, message) in enumerate(instructions)]
    records.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(records)))
    return trace, log, "".join(json.dumps(row) + "\n" for row in records), subject


def with_pending(text):
    """A v3 capture that pauses output after the uncertain stop and restart."""
    warned = False
    restarted = False
    lines = []
    for line in text.splitlines():
        if line == "Output Stop":
            if warned:
                continue
            warned = True
        if line.startswith("BftFinality 2 "):
            restarted |= warned
            line = line.replace("BftFinality 2 ", "BftFinality 3 ")
        if " | " in line:
            event, state = line.split(" | ")
            fields = state.split()
            if restarted:
                fields[7:9] = ["false", "true", "false"]
            else:
                fields.insert(8, "false")
            fields.append(B if warned else "-")
            line = event + " | " + " ".join(fields)
        lines.append(line)
    return "\n".join(lines) + "\n"


class Common(unittest.TestCase):
    def test_restore_audit_requires_exact_request_and_restored_decision(self):
        last = "6" * 64
        restored = "01" + "02" * 31
        pending = "02" * 31 + "01"
        edges = [(19, H, G), (20, A, H), (21, B, A), (22, X, B), (23, Y, X), (24, last, Y)]
        imported = [(A, B), (B, X), (restored, Y)]
        pow_ok = "LOAD_POW", "accepted: PoW ingest ok"
        pos_ok = "LOAD_POS", "accepted: PoS force feed ok"

        def tip(length, tfc):
            return ("EXPECT_POS_CHAIN_LENGTH",
                    f"PoS chain length: expected {length}, actually {length}; tip expected {tfc}, actually {tfc}")

        def restores(held):
            return ("EXPECT_BFT_RESTORES",
                    f"BFT restores: expected 1, held any; the node has restored 1 time(s), held {held}")

        def staking(prefix):
            receipt = dict(snapshot=prefix[-1], prefix=prefix, finalized_db_tip=[1, H], stakes=[[A, 9]], bonds=[
                dict(key=X, txid=Y, target=A, amount=7, status=0, location=[1, 1]),
            ])
            return "EXPECT_STAKING_REPLAY_MATCHES", "best-tip staking reads " + json.dumps(receipt)

        retained_path, recovered_path = [G, H, A, B], [G, H, A, B, X]
        before = [*[pow_ok] * len(edges), *[pos_ok] * len(imported), tip(4, restored)]
        after = [
            tip(3, B), restores("true"), staking(retained_path),
            ("LOAD_POW", f"LOAD_POW via STP peer 0 (answered by-hash request for {X}): accepted: PoW ingest ok"),
            staking(recovered_path), pow_ok, pow_ok, tip(4, restored), restores("false"),
            ("EXPECT_BFT_DROPPED", "EXPECT_BFT_DROPPED: BFT dropped in memory: false; database record: None"),
            ("EXPECT_NODE_ALIVE", f"node alive: re-submitting tip {last} at height 24 answered Known"),
        ]
        identity = dict(run="run", test=RESTORE_TEST, failed=False)
        boundary = len(before)
        events = list(enumerate(before)) + list(enumerate(after, boundary + 1))
        records = [dict(identity, type="instr", index=i, kind=kind, accepted=True,
                        should_fail=False, message=message) for i, (kind, message) in events]
        records.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(after)))
        timing = "".join(json.dumps(r) + "\n" for r in records)

        def pow_load(height, child, parent):
            return f" P LOAD_POW ({height} - {child}, parent: {parent})\n"

        log = "activation_height: 9, roster_offset: 10\n" + "".join(pow_load(*edge) for edge in edges)
        log += "".join(f" P LOAD_POS ({tfc}, snapshot: {G}, hdrs: [{first} .. {last}])\n"
                       for tfc, first in imported)
        log += f"RESTART at instruction {boundary}: aborting\n P RESTART (abort, losing non-finalized blocks from 22)\n"
        log += f" P LOAD_POW ({X} via STP peer 0)\n" + "".join(pow_load(*edge) for edge in edges[-2:])
        rows = []

        def row(event, **kwargs):
            defaults = dict(sequence=len(rows), event=event, boot=event == "Boot", commit=event == "Commit",
                            decided=event == "Decision", stopped=False, failed="-", snapshot="-",
                            pending="-", suspended=False, queued=False, task=False, outputs=[])
            rows.append(dict(defaults, **kwargs))

        row("Boot")
        for _, child, parent in edges:
            row("Commit", args=[child, parent])
        for snapshot in (H, A, B, X):
            row("Decision", snapshot=snapshot)
        h21 = len(rows)
        inventory = dict(held=True, aggregate=True, required=["1:1"], bonds=["1:1"])
        row("Boot", snapshot=B, pending=pending, suspended=True, best=retained_path, **inventory)
        need = len(rows)
        row("Need", args=[X], queued=True, snapshot=B, pending=pending, suspended=True)
        row("Commit", args=[X, B], snapshot=B, pending=pending, suspended=True)
        replay = len(rows)
        row("Replay", args=[pending], snapshot=X, best=recovered_path, **inventory)
        for _, child, parent in edges[-2:]:
            row("Commit", args=[child, parent], snapshot=X, best=[child])
        audit_restore(rows, log, timing)
        for bad in (
            timing.replace(f"answered by-hash request for {X}", f"answered by-hash request for {Y}"),
            timing.replace(f"actually {B}", f"actually {X}"),
            timing.replace("restored 1 time(s), held true", "restored 1 time(s), held false"),
            timing.rsplit("\n", 2)[0] + "\n",
        ):
            with self.assertRaises(ValueError):
                audit_restore(rows, log, bad)
        for index, args in ((need, [Y]), (replay, [B])):
            with self.assertRaises(ValueError):
                audit_restore(rows[:index] + [dict(rows[index], args=args)] + rows[index + 1:], log, timing)
        observations = [i for i, r in enumerate(records) if r.get("kind") == "EXPECT_STAKING_REPLAY_MATCHES"]
        first_read, second_read = (records[i]["message"] for i in observations)
        for fault in (dict(snapshot=B), dict(prefix=[G, H, B, X]), dict(finalized_db_tip=[4, X]),
                      dict(finalized_db_tip=[1, B]), dict(stakes=[]), dict(bonds=[]),
                      dict(stakes=[[A, 6]])):
            receipt = json.loads(second_read.removeprefix("best-tip staking reads "))
            changed = "best-tip staking reads " + json.dumps(dict(receipt, **fault))
            with self.assertRaises(ValueError):
                audit_restore(rows, log, timing.replace(json.dumps(second_read), json.dumps(changed)))
        for broken in (timing.replace(json.dumps(second_read), json.dumps(first_read)),
                       timing.replace('"kind": "EXPECT_STAKING_REPLAY_MATCHES"', '"kind": "SET_PARAMS"', 1)):
            with self.assertRaises(ValueError):
                audit_restore(rows, log, broken)
        for index in h21, replay:
            with self.assertRaises(ValueError):
                audit_restore(rows[:index] + [dict(rows[index], bonds=[])] + rows[index + 1:], log, timing)

    def test_prefix_audit_requires_independent_off_best_common_marker(self):
        identity = dict(run="run", test=PREFIX_TEST, failed=False)
        rows = [dict(event="Boot", outputs=[], stopped=False, suspended=False)]
        instructions = []

        def record(kind, message, accepted=True, should_fail=False):
            instructions.append(dict(identity, type="instr", index=len(instructions), kind=kind,
                                     message=message, accepted=accepted, should_fail=should_fail))

        def commit(best, fin):
            record("LOAD_POW", "accepted: PoW ingest ok")
            rows.append(dict(rows[0], event="Commit", best=[best], fin=fin))

        def read_cycle(best, fin, eligibility=None):
            if eligibility:
                record("EXPECT_POW_BLOCK_FINALITY", f"PoW block finality at hash={B}, height=None: "
                       f"expected Some({eligibility}), actually Some({eligibility})")
            record("EXPECT_POW_TIP", f"PoW tip: expected {best}, actually {best} @ 3")
            actual = "None" if fin == "-" else f'Some((1, block::Hash("{fin}")))'
            record("EXPECT_FINALIZED_TIP", f"finalized tip: expected {fin}, actually {actual}")
            record("EXPECT_POS_CHAIN_LENGTH", "PoS chain length: expected 4, actually 4")

        commit(H, "-")
        commit(A, "-")
        commit(A, "-")
        for _ in range(4):
            record("LOAD_POS", "accepted: PoS force feed ok")
            rows.append(dict(rows[0], event="Decision", decided=True, snapshot=B, best=[A], fin="-"))
        read_cycle(A, "-", "CantBeFinalized")
        commit(X, H)
        read_cycle(X, H, "CantBeFinalized")
        commit(Y, B)
        read_cycle(Y, B, "Finalized")
        rows[-1].update(held=True, aggregate=True, bonds=["1:1"])
        observed = dict(snapshot=B, prefix=[G, H, B],
                        bonds=[dict(key=X, txid=Y, target=A, amount=7, status=0, location=[1, 1])],
                        stakes=[[A, 9]])
        inventory_kind = "EXPECT_STAKING_REPLAY_MATCHES"
        record(inventory_kind, f"staking snapshot {H} is not the finalized DB tip {B}",
               accepted=False, should_fail=True)
        inventory = len(instructions)
        record(inventory_kind, "finalized staking inventory " + json.dumps(observed))
        record("LOAD_POW", "pending: obsolete branch", accepted=False)
        read_cycle(Y, B)
        instructions.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(instructions)))

        def timing(records):
            return "".join(json.dumps(row) + "\n" for row in records)

        parents = {H: G, A: H, B: H, X: A, Y: B}
        audit_prefix(rows, "", timing(instructions), parents)
        common = next(i for i, r in enumerate(instructions)
                      if r.get("kind") == "EXPECT_FINALIZED_TIP" and f'block::Hash("{H}")' in r["message"])
        for wrong in (A, Y):
            changed = instructions[:common] + [dict(
                instructions[common], message=instructions[common]["message"].replace(H, wrong),
            )] + instructions[common + 1:]
            changed_rows = rows[:-2] + [dict(rows[-2], fin=wrong)] + rows[-1:]
            with self.assertRaises(ValueError):
                audit_prefix(changed_rows, "", timing(changed), parents)
        for incorrect in (timing(instructions).replace("pending: obsolete branch", "rejected: obsolete branch"),
                          timing(instructions).replace("actually Some(CantBeFinalized)", "actually Some(Finalized)", 1),
                          timing(instructions[:-1])):
            with self.assertRaises(ValueError):
                audit_prefix(rows, "", incorrect, parents)
        for fault in (dict(snapshot=A), dict(prefix=[G, A, B]), dict(bonds=[]), dict(stakes=[]),
                      dict(bonds=observed["bonds"] * 2), dict(stakes=[[A, 6]])):
            changed = instructions[:inventory] + [dict(
                instructions[inventory], message="finalized staking inventory " + json.dumps(dict(observed, **fault)),
            )] + instructions[inventory + 1:]
            with self.assertRaises(ValueError):
                audit_prefix(rows, "", timing(changed), parents)
        for failure in (dict(bonds=[]), dict(held=False), dict(aggregate=False)):
            with self.assertRaises(ValueError):
                audit_prefix(rows[:-1] + [dict(rows[-1], **failure)], "", timing(instructions), parents)

    def test_reorg_audit_checks_live_replies_and_bracketing_state(self):
        returned = "6" * 64
        log = " P SET_PARAMS (1 Supplied, roster 4)\n"
        identity = dict(run="run", test=REORG_TEST, failed=False)
        rows, instructions = [dict(event="Boot", outputs=[])], []

        def record(kind, message, event=None, **state):
            instructions.append(dict(identity, type="instr", index=len(instructions), kind=kind,
                                     message=message, accepted=True, should_fail=False))
            if event:
                rows.append(dict(event=event, outputs=[], **state))

        def proposal(best, fin, candidate, reply):
            def read_pair():
                record("EXPECT_POW_TIP", f"PoW tip: expected {best}, actually {best} @ 3")
                actual = "None" if fin == "-" else f'Some((1, block::Hash("{fin}")))'
                record("EXPECT_FINALIZED_TIP", f"finalized tip: expected {fin}, actually {actual}")

            read_pair()
            actual = "None" if reply == "-" else f'Some(block::Hash("{reply}"))'
            record("EXPECT_PROPOSAL_SNAPSHOT", f"expected proposal {actual}, got {actual}",
                   "Proposal", best=[best], fin=fin, sigma=1, args=[candidate, reply], offered=reply)
            read_pair()
            record("EXPECT_POS_CHAIN_LENGTH", "PoS chain length: expected 4, actually 4")

        record("SET_PARAMS", "parameters agreed")
        for _ in range(3):
            record("LOAD_POW", "accepted: PoW ingest ok", "Commit")
        record("LOAD_POS", "accepted: PoS force feed ok", "Decision")
        proposal(X, "-", A, A)
        record("LOAD_POW", "accepted: PoW ingest ok", "Commit")
        record("LOAD_POW", "accepted: PoW ingest ok", "Commit")
        record("EXPECT_BFT_DROPPED", "EXPECT_BFT_DROPPED: BFT dropped in memory: false; database record: None")
        proposal(Y, H, B, "-")
        record("LOAD_POW", "accepted: PoW ingest ok", "Commit")
        proposal(returned, A, X, X)
        instructions.append(dict(identity, type="test", passed=True, failed_count=0, instr_count=len(instructions)))
        timing = "".join(json.dumps(row) + "\n" for row in instructions)
        parents = {H: G, A: H, X: A, B: H, Y: B, returned: X}
        audit_reorg(rows, log, timing, parents)

        first = next(i for i, row in enumerate(rows) if row["event"] == "Proposal")
        for incorrect in (
            timing.replace("got None", f'got Some(block::Hash(\\"{B}\\"))'),
            timing.replace(f"actually {X} @ 3", f"actually {Y} @ 3", 1),
            timing.replace("actually None", f'actually Some((1, block::Hash(\\"{H}\\")))', 1),
            timing.replace("actually 4", "actually 5", 1),
            "\n".join(timing.splitlines()[:-1]) + "\n",
        ):
            with self.assertRaises(ValueError):
                audit_reorg(rows, log, incorrect, parents)
        for incorrect in (
            rows[:first] + rows[first + 1:],
            rows[:first] + [dict(rows[first], args=[Y, A])] + rows[first + 1:],
        ):
            with self.assertRaises(ValueError):
                audit_reorg(incorrect, log, timing, parents)

    def test_signing_audit_checks_delivered_votes_and_writer_order(self):
        trace, log, timing, subject = signing_audit_fixture()
        contract(trace, log, "signing", timing)
        for bad_trace, bad_log, bad_timing in (
            (trace.replace("Output Prevote\n", "", 1), log, timing),
            (trace.replace("Output Prevote\n", "Output Prevote\nOutput Prevote\n", 1), log, timing),
            (trace.replace("Output Prevote\nOutput Handoff\n", "Output Prevote\n", 1), log, timing),
            (trace.replace("Output Precommit\nOutput Handoff\n", "Output Precommit\n", 1), log, timing),
            (trace + "Output Precommit\n", log, timing),
            (trace, log.replace(f"1.0 {subject} {X}", f"1.0 {subject} {A}"), timing),
            (trace, log, timing.replace(f"kind 1 at 1.0 for {subject}", f"kind 1 at 1.0 for {Y}")),
            (trace, log, timing.replace("actually 2", "actually 1", 1)),
        ):
            with self.assertRaises(ValueError):
                contract(bad_trace, bad_log, "signing", bad_timing)

    def test_parked_audit_checks_real_effect_witnesses(self):
        trace, log, timing, pending = parked_audit_fixture()
        contract(trace, log, "parked", timing)
        for bad_trace, bad_log, bad_timing in (
            (trace.replace(pending, A, 1), log, timing),
            (trace.replace("Output Stop\n", ""), log, timing),
            (trace.replace("Output Stop\n", "Output Stop\nOutput Stop\n"), log, timing),
            (trace, log.replace("parking decided TFC", "not parked"), timing),
            (trace, log, timing.replace(f"answered by-hash request for {B}", f"answered by-hash request for {A}")),
            (trace, log, timing.replace(f"actually {X} @ 3", f"actually {A} @ 3", 1)),
            (trace, log, timing.replace("actually 1", "actually 2", 1)),
        ):
            with self.assertRaises(ValueError):
                contract(bad_trace, bad_log, "parked", bad_timing)

    def test_depth_stop_recorder_modes_require_matching_effects(self):
        _, log, timing, _ = drop_audit_fixture()
        witnesses = {
            mode: (
                timing.replace('"run": "run"', f'"run": "b4-depth-stop-trace-{mode}"'),
                log,
            )
            for mode in ("on", "off", "open-failure")
        }
        failed_timing, clean_log = witnesses["open-failure"]
        witnesses["open-failure"] = failed_timing, clean_log + "cannot start BFT finality trace\n" * 3
        compare(witnesses)
        off_timing, off_log = witnesses["off"]
        for faulty in (
            {mode: capture for mode, capture in witnesses.items() if mode != "off"},
            dict(witnesses, off=witnesses["on"]),
            dict(witnesses, off=(off_timing.replace(f"actually {X} @ 2", f"actually {H} @ 2", 1), off_log)),
            dict(witnesses, **{"open-failure": (failed_timing, clean_log)}),
        ):
            with self.subTest(faulty=faulty), self.assertRaises(ValueError):
                compare(faulty)

    def test_depth_stop_audit_checks_ordered_harness_reads(self):
        text, log, timing, mined = drop_audit_fixture()
        audit_drop(history(text), log, timing)
        self.assertEqual(
            harness_effects(timing, log, "drop"),
            harness_effects(timing.replace('"accepted": true', '"us": 15, "accepted": true'), log, "drop"),
        )
        header = "BftFinality 4 1 1\n"
        for fault in (
            text.replace("Output Stop\n", "", 1),
            text.replace("Output Stop\n", "Output Stop\nOutput Stop\n", 1),
            text.replace(header + "Output Stop\n", "Output Stop\n" + header, 1),
            text + "Output Handoff\n",
            text.replace(f"Boot | {X} {G}", f"Boot | {H} {G}"),
            text.replace(f"Boot | {mined} {G}", f"Boot | {mined} {H}"),
            text.replace(f"false true false false {B}", f"false true false false {H}", 1),
            text + f"Need {X} | {mined} {G} {B} false false - false true false false {B} -\n",
        ):
            with self.subTest(trace=fault), self.assertRaises(ValueError):
                audit_drop(history(fault), log, timing)

        records = timing.splitlines(keepends=True)
        for fault in (
            "".join(records[:-1]),
            "".join(records[:6] + records[7:]),
            "".join(records[:6] + records[5:]),
            "".join(records[:5] + records[5:7][::-1] + records[7:]),
            timing.replace('"kind": "EXPECT_POW_TIP"', '"kind": "EXPECT_NODE_ALIVE"', 1),
            timing.replace(f"actually {X} @ 2", f"actually {H} @ 2", 1),
            timing.replace(f"template {mined}", f"template {X}"),
            timing.replace(f"parent {Y}:", f"parent {X}:"),
        ):
            with self.subTest(timing=fault), self.assertRaises(ValueError):
                audit_drop(history(text), log, fault)

    def test_reacquired_block_and_exact_delayed_replay(self):
        data = with_pending(PREFIX) + f"""BftFinality 3 1 1
Boot | {H} {G} - false false - false false true false - {X}
Commit {B} {H} - - | {B} {G} - false false - false false true false - {X}
Replay {X} | {B} {G} {B} true true 1:1 false false false false - -
"""
        self.assertEqual(history(data)[-1]["event"], "Replay")
        new = data.replace("BftFinality 3", "BftFinality 4")
        header = "BftFinality 4 1 1\n"
        before, after = new.rsplit(header, 1)
        late = "Output Handoff\n"
        for trace, offset in ((before + late + header + after, -4),
                              (before + header + late + after, -3)):
            events = history(trace)
            self.assertEqual(events[offset]["outputs"], ["Handoff"])
            self.assertEqual(sum(len(e["outputs"]) for e in events), 1)
        for fault in (data.replace(f"Replay {X}", f"Replay {Y}"),
                      data.replace(f"Replay {X}", f"Need {X}"),
                      data.replace(f"Commit {B} {H} - -", f"Commit {B} {H} {H} -", 1),
                      data.replace(f"Commit {B} {H} - -", f"Commit {B} {H} - 2:1", 1),
                      data.replace(f"Commit {B} {H} - -", f"Commit {B} {G} - -", 1),
                      PREFIX + PREFIX.splitlines()[3] + "\n"):
            with self.subTest(trace=fault), self.assertRaises(ValueError):
                history(fault)

    def test_invalid_captures(self):
        for text in ("", TRACE[:-1], TRACE + HEADER, TRACE.replace(STOP, ""),
                     TRACE.replace(f"Commit {B} {H}", f"Commit {B} {X}"),
                     TRACE.replace("1:1", "2:1"), TRACE.replace("true", "yes")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                history(text)

    def test_rejected_decisions_are_not_publications(self):
        log = f" P LOAD_POW (1 - {H}, parent: {G})\n P LOAD_POW (2 - {B}, parent: {H})\n"
        log += f" P LOAD_POW (2 - {A}, parent: {H})\n"
        text = PREFIX.split("Decision")[0]
        for child, parent in ((H, G), (B, H), (B, H), (B, H)):
            log += f" P LOAD_POS ({X}, snapshot: {A}, hdrs: [{child} .. {X}])\n"
            text += f"Decision | {B} {H} {parent} true true 1:1 false false true -\n"
        text += f"Commit {A} {H} - - | {A} {H} {H} true true 1:1 false false true -\n"
        rejected = f" P LOAD_POS ({Y}, snapshot: {H}, hdrs: [{A} .. {X}])"
        contract(text, log + rejected + " [ SHOULD_FAIL ]\n", "fork")
        with self.assertRaises(ValueError):
            contract(text, log + rejected + "\n", "fork")
        with self.assertRaises(ValueError):
            contract(text, log.replace(f"parent: {G}", f"parent: {X}"), "fork")
        mined = text + f"Commit {Y} {A} - - | {Y} {H} {H} true true 1:1 false false true -\n"
        for slot in ("", ", into slot 1"):
            contract(mined, log + f" P LOAD_POW (from the node's template{slot})\n", "fork")
        with self.assertRaises(ValueError):
            contract(mined, log, "fork")


class Replay(unittest.TestCase):
    def check(self, text, valid=False):
        rule = type(self).__name__
        result = replay(text, rule)
        self.assertEqual(result.returncode, 0 if valid else 12, result.stdout)
        if not valid:
            self.assertIn(f"Invariant Observed{rule} is violated", result.stdout)


class R1(Replay):
    def test_off_branch(self):
        probe = f"Proposal {A} - | {A} {G} {B} true true 1:1 false false true -\n"
        text = PREFIX + probe
        self.check(text, True)
        self.check(text.replace(f"Proposal {A} -", f"Proposal {A} {A}"))
        self.check(text.replace(f"| {A} {G}", f"| {A} {A}"))
        self.check(text.replace(f"Commit {A} {H} -", f"Commit {A} {H} {A}"))
        for invalid in (PREFIX, text.replace(f"Proposal {A}", "Proposal -"),
                        text.replace(f"Proposal {A}", "Proposal garbage"),
                        text.replace(f"Proposal {A} - | {A}", f"Proposal {A} - | {B}")):
            with self.assertRaises(ValueError):
                replay(invalid, "R1")


class B2(Replay):
    def test_prefix_across_restart(self):
        self.check(TRACE, True)
        self.check(TRACE.replace(f"| {A} {G}", f"| {A} {A}"))
        self.check(TRACE.replace(f"Boot | {X} {G}", f"Boot | {X} {X}"))


class B3(Replay):
    def test_branch_and_queue(self):
        self.check(TRACE, True)
        self.check(TRACE.replace("true true 1:1", "true true -"))
        self.check(TRACE.replace("true true 1:1", "true false 1:1"))
        need = f"Need {X} | {A} {G} {B} true true 1:1 true false true -\n"
        self.check(PREFIX + need, True)
        self.check(PREFIX + need.replace("1:1 true", "1:1 false"))

    def test_false_stop_cannot_excuse_lost_bonds(self):
        self.check(PREFIX.replace(f"| {A} {G} {B} true true 1:1 false false",
                                  f"| {A} {G} {B} true true - false true"))


class L1(Replay):
    def test_active_marker_obeys_l1(self):
        self.check(PREFIX.replace(f"Commit {A} {H} -", f"Commit {A} {H} {H}"))

    def test_stop_is_derived_at_the_boundary_and_after_restart(self):
        # An earlier decision is cited on the very admission that triggers B4.
        cited = STOP.replace(f"Commit {X} {A} -", f"Commit {X} {A} {H}")
        self.check(PREFIX + cited + RESTART + MINE, True)
        self.check(PREFIX + cited.replace(f"| {X} {G}", f"| {X} {H}"))
        self.check(TRACE.replace(MINE, MINE.replace(f"| {Y} {G}", f"| {Y} {H}")))

    def test_false_stop_does_not_excuse_a_frozen_marker(self):
        step = PREFIX.replace(f"Commit {A} {H} -", f"Commit {A} {H} {H}")
        self.check(step.replace("false false true -", "false true false -"))


class B4(Replay):
    def test_abort_before_depth_commit(self):
        # The old tip and decision both survived. The next depth commit
        # must record the stop before anything can leave the node.
        v3 = with_pending(PREFIX)
        header = v3.splitlines()[0] + "\n"
        boot = header + f"Boot | {A} {G} {B} true true 1:1 false false true false - -\n"
        retry = f"Output Stop\nCommit {X} {A} {H} - | {X} {G} {B} false false - false true false false {B} -\n"
        aborted = v3 + "Output Stop\n" + ERROR
        self.check(aborted + boot + retry, True)
        self.check(aborted + boot + "Output Prevote\n" + retry)
        self.check(aborted + "Output Handoff\n" + boot + retry)
        self.check(aborted + boot.replace("true false - -", "false true - -") + retry)
        self.check(aborted + boot.replace("true false - -", "true true - -") + retry)
        self.check(aborted + boot + retry.replace(f"| {X} {G}", f"| {X} {H}"))
        self.check(aborted + boot + retry.replace("Output Stop\n", ""))
        with self.assertRaises(ValueError):
            history(aborted.replace(ERROR, "Output Prevote\n" + ERROR) + boot)

    def test_failed_write_cannot_reopen_participation(self):
        # An error can arrive after the marker reached disk.
        self.check(PREFIX + FAILED + RESTART + MINE, True)
        # Before the write, the marker is absent. The host restores a shorter
        # prefix but the database still contains both signed decisions.
        common = f"Decision | {B} {G} {H} true true 1:1 false false true -\n"
        prefix = PREFIX.replace("Decision |", common + "Decision |")
        drop = FAILED.removesuffix(B + "\n") + "-\n"
        boot = "Output Stop\n" + HEADER + f"Boot | {X} {G} {H} true true 1:1 false true false -\n"
        mine = f"Commit {Y} {X} {H} - | {Y} {G} {H} true true 1:1 false true false -\n"
        trace = prefix + drop + boot + boot + mine
        self.check(trace)
        self.check(with_pending(trace), True)
        # A failed sync may lose a locally visible marker on restart.
        self.check(prefix + FAILED + boot + mine)
        self.check(with_pending(prefix + FAILED + boot + mine), True)
        # A marker confirmed on restart cannot disappear on the next one.
        self.check(PREFIX + FAILED + RESTART + RESTART.removesuffix(B + "\n") + "-\n")
        self.check(prefix + drop.replace(ERROR, "") + boot.replace(f"{G} {H}", f"{G} {B}"))
        self.check(trace.replace(ERROR, f"StopWriteFailed {A}\n"))
        self.check(trace.replace(boot, boot.replace("true false -", "false true -")))
        self.check(trace.replace(boot, boot.replace("true false -", "true true -")))
        self.check(trace.replace(mine, mine.replace(f"| {Y} {G}", f"| {Y} {H}")))
        for output in ("Proposal", "Prevote", "Handoff"):
            self.check(with_pending(trace) + f"Output {output}\n")
        for invalid in (prefix + ERROR, prefix + "Output Stop\n" + ERROR,
                        trace.replace(ERROR, ERROR * 2), trace.replace(ERROR, "StopWriteFailed -\n"),
                        trace.replace(boot, boot.replace(f"{G} {H}", f"{G} {A}"))):
            with self.assertRaises(ValueError):
                history(invalid)

    def test_outputs_before_during_and_after_stop(self):
        work = "Output Prevote\nOutput Handoff\n"
        self.check(PREFIX + work + STOP + RESTART + MINE, True)
        self.check(TRACE.replace("Output Stop\n", "", 1))
        self.check(TRACE.replace("Output Stop\n", "Output Stop\nOutput Precommit\n", 1))
        self.check(TRACE.replace(RESTART, work + RESTART))
        self.check(TRACE + "Output Handoff\n")
        with self.assertRaisesRegex(ValueError, "version 2"):
            replay(TRACE.replace("BftFinality 2", "BftFinality 1"), "B4")
        with self.assertRaises(ValueError):
            history(TRACE + "Output Unknown\n")

    def test_missing_block_alone_does_not_stop_bft(self):
        need = f"Need {X} | {A} {G} {B} true true 1:1 true false true -\n"
        self.check(PREFIX + need, True)
        self.check(PREFIX + need.replace("true false true -", "true true false -"))

    def test_boundary_restart_and_freeze(self):
        self.check(TRACE, True)
        self.check(TRACE.replace(STOP, STOP.replace("true false", "true true")))
        self.check(TRACE.replace(RESTART, RESTART.replace("true false", "false false")))
        self.check(TRACE.replace(MINE, MINE.replace(f"| {Y} {G}", f"| {Y} {H}")))
