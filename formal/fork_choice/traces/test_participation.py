"""Replay the same short history with individual writer observations corrupted."""

import unittest

from participation import contract, history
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
