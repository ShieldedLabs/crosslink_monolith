"""Check one typed TFC snapshot recovery scene against independent expectations."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import unittest
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, cargo, expect, scene, tla, tlc
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from harness_observations import ordered_observations

HASH = r"[0-9a-f]{64}"
CASE = "tfc_snapshot_context_controls_validation"
SCHEDULE = (("intrinsic", False), ("contextual", False), ("valid", False),
            ("intrinsic", True), ("contextual", True), ("valid", True))


def require(condition, message):
    if not condition:
        raise ValueError(message)


def verdict(role, known):
    if role == "intrinsic":
        return "Reject"
    if not known:
        return "Defer"
    return "Accept" if role == "valid" else "Reject"


def harness(log):
    candidates = re.findall(rf"^P121 Candidate (valid|intrinsic|contextual) ({HASH}) ({HASH})$", log, re.M)
    require(len(candidates) == 3 and {r for r, _, _ in candidates} == {"valid", "intrinsic", "contextual"},
            "missing or duplicate candidate manifest")
    require(len({h for _, h, _ in candidates}) == 3, "candidate identities must differ")
    require(len({s for _, _, s in candidates}) == 1, "candidates must share one snapshot")
    return {r: (h, s) for r, h, s in candidates}


def feedback_events(feedback):
    require(feedback.endswith("\n"), "incomplete feedback capture")
    lines = feedback.splitlines()
    require(len(lines) >= 3, "empty feedback capture")
    require(re.fullmatch(r"Feedback 1 [A-Za-z0-9_]+", lines[0]), "wrong feedback header")
    events = []
    for ordinal, line in enumerate(lines[1:], 1):
        fields = line.split()
        require(len(fields) >= 2 and fields[0] == str(ordinal), "feedback order")
        events.append(fields[1:])
    require(events[-1] == ["End"], "missing completion marker")
    require(all(len(a) == 9 for a in events if a[0] == "Objective"), "malformed objective observation")
    return events


def project(feedback, log, timing):
    candidates = harness(log)
    events = feedback_events(feedback)
    subjects = {h for h, _ in candidates.values()}
    objective = [a[1:] for a in events if a[0] == "Objective" and a[1] in subjects]
    require(len(objective) == len(SCHEDULE), "missing or duplicated candidate observation")
    instructions, restarts = ordered_observations(timing, log, "crosslink_" + CASE)
    require(not restarts, "unexpected restart in snapshot scene")
    observed = [row for row in instructions if row["kind"] == "CHECK_POS"]
    require(len(observed) == len(SCHEDULE), "missing independent harness verdicts")
    snapshot = candidates["valid"][1]
    delivered = [row for row in instructions if row["message"] and
                 f"answered by-hash request for {snapshot}" in row["message"]]
    require(len(delivered) == 1 and delivered[0]["accepted"] is True
            and delivered[0]["kind"] == "LOAD_POW",
            "missing independent accepted snapshot delivery")
    require(observed[2]["index"] < delivered[0]["index"] < observed[3]["index"],
            "snapshot arrived outside the missing/known context boundary")
    rows = []
    for (role, known), row, outcome in zip(SCHEDULE, objective, observed):
        message = outcome["message"] or ""
        match = re.fullmatch(r"CHECK_POS: (accepted|pending|rejected)(?:: (.*))?", message)
        require(match is not None, "missing independent CHECK_POS outcome")
        actual, reason = match.groups()
        value, snapshot = candidates[role]
        require(len(row) == 8, "objective row shape")
        require(row[:2] == [value, snapshot], "wrong candidate or snapshot")
        require(row[2:4] == row[4:6], "validation changed the selected-chain view")
        expected = verdict(role, known)
        require(outcome["accepted"] is (expected == "Accept"), "inconsistent harness acceptance flag")
        require(outcome["should_fail"] is (expected == "Reject"), "wrong fixture expectation flags")
        require(actual == {"Accept": "accepted", "Reject": "rejected", "Defer": "pending"}[expected],
                "harness verdict disagrees with the independent schedule")
        if expected == "Defer":
            require(snapshot in (reason or ""), "harness missing exact requested snapshot")
        require(row[6:] == (["Pass", "None"] if expected == "Accept" else
                            ["Fail", "NeedsBlock:" + snapshot] if expected == "Defer" else
                            ["Fail", "None"]), "probe disagrees with independent harness verdict")
        rows.append(dict(intrinsic=role != "intrinsic", known=known,
                         contextual=role == "valid", verdict=expected,
                         request=expected == "Defer"))
    return rows


def replay(rows):
    return tlc(HERE / "ValidationReplay.tla", HERE / "ValidationReplay.cfg", HERE / "Validation.tla",
               records=[tla(row) for row in rows])


def controls(feedback, log, timing, rows):
    subjects = {h for h, _ in harness(log).values()}
    lines = feedback.splitlines(keepends=True)
    chosen = next(i for i, line in enumerate(lines) if " Objective " in line and line.split()[2] in subjects)
    # Preserve ordinals to check completeness through candidate coverage itself.
    missing = lines[:chosen] + lines[chosen+1:]
    for i in range(chosen, len(missing)):
        missing[i] = str(i) + " " + missing[i].split(" ", 1)[1]
    misleading = lines.copy()
    misleading[chosen] = misleading[chosen].replace(" Fail None", " Pass None")
    for label, changed in (("missing observation", missing), ("misleading verdict", misleading)):
        try:
            project("".join(changed), log, timing)
        except ValueError:
            print(f"{label}: detected")
        else:
            raise ValueError(f"accepted {label}")
    for label, change in (("accept intrinsic invalid", dict(verdict="Accept")),
                          ("request intrinsically invalid snapshot", dict(request=True))):
        bad = [dict(rows[0], **change)]
        expect(replay(bad), label, violation="ObservedValidation")
    deferred = next(row for row in rows if row["request"])
    expect(replay([dict(deferred, verdict="Reject")]), "reject missing context", violation="ObservedValidation")



def host_boundary():
    case = "new_network::bft::tests::raw_proposal_validation_checks_bytes_before_requesting_snapshot_context"
    result = subprocess.run(
        cargo("test", "-p", "zebra-state", "--lib", case, "--", "--exact", "--nocapture"),
        cwd=ROOT / "zebra-crosslink", text=True, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, timeout=1800,
    )
    if result.returncode or f"test {case} ... ok" not in result.stdout:
        raise SystemExit(result.stdout)
    print("Raw host validation and missing-snapshot queue assertions passed")



def validation_order():
    module, config = HERE / "ValidationOrder.tla", HERE / "ValidationOrder.cfg"
    expect(tlc(module, config, HERE / "Validation.tla"), "supplied parent-context order", states=16)
    # A context-first abstract evaluator defers before checking an immutable
    # intrinsic failure. Require that exact invariant failure, without runtime inputs.
    with TemporaryDirectory(prefix="p121-order-control-") as directory:
        control = Path(directory) / "OrderControl.tla"
        control.write_text(
            "---- MODULE OrderControl ----\nEXTENDS ValidationOrder\n"
            'ContextFirst(intrinsic, parentKnown, known, contextual) ==\n'
            '    IF ~parentKnown THEN "Defer" ELSE Verdict(intrinsic, known, contextual)\n'
            "ControlInit ==\n"
            "    \\E intrinsic, parentKnown, known, contextual \\in BOOLEAN :\n"
            "        state = [intrinsic |-> intrinsic, parentKnown |-> parentKnown,\n"
            "                 known |-> known, contextual |-> contextual,\n"
            "                 verdict |-> ContextFirst(intrinsic, parentKnown, known, contextual)]\n"
            "====\n"
        )
        control_config = Path(directory) / "OrderControl.cfg"
        control_config.write_text("INIT ControlInit\nNEXT Next\nINVARIANT IntrinsicFinal\n")
        expect(tlc(control, control_config, module, HERE / "Validation.tla"),
               "context-first abstract order control", violation="IntrinsicFinal")


def parent_context(case="tfc_intrinsic_refusal_precedes_missing_parent_certificate"):
    os.environ.setdefault("BFT_FEEDBACK_NODE", "p121_parent")
    capture = scene(case, "BFT_FEEDBACK_TRACE", capture_log=True, run_id="p121-parent")
    manifest = re.findall(rf"^P121 ParentCandidate (intrinsic|valid) ({HASH})$", capture["log"], re.M)
    candidates = dict(manifest)
    require(len(manifest) == 2 and set(candidates) == {"intrinsic", "valid"}
            and len(set(candidates.values())) == 2, "missing or duplicate parent-context candidates")
    events = feedback_events(capture["BFT_FEEDBACK_TRACE"])
    observed = [event[1:] for event in events if event[0] == "Objective"
                and event[1] in candidates.values()]
    expected = [("intrinsic", "Fail", "None"),
                ("valid", "Fail", "CertificateUnproven"),
                ("valid", "Pass", "None"),
                ("intrinsic", "Fail", "None")]
    require(len(observed) == len(expected), "missing or duplicate parent-context verdict")
    for row, (role, status, reason) in zip(observed, expected):
        require(len(row) == 8 and row[0] == candidates[role], "wrong parent-context candidate")
        require(row[2:4] == row[4:6], "parent-context validation changed chain views")
        require(row[6:] == [status, reason], "wrong parent-context verdict")
    instructions, restarts = ordered_observations(
        capture["timing"], capture["log"], "crosslink_" + case)
    checks = [row for row in instructions if row["kind"] == "CHECK_POS"]
    require(not restarts and len(checks) == 4, "incomplete parent-context harness")
    for row, (_, status, reason) in zip(checks, expected):
        verdict = "accepted" if status == "Pass" else "pending" if reason != "None" else "rejected"
        require((row["message"] or "").startswith("CHECK_POS: " + verdict),
                "independent harness verdict disagrees")
    # Only the third input supplies the alternate parent's full signatures.
    # Premises come from the fixture schedule, and verdicts come from the probe.
    rows = []
    for index, (row, (role, _, _)) in enumerate(zip(observed, expected)):
        status, reason = row[6:]
        verdict = "Accept" if status == "Pass" else "Defer" if reason != "None" else "Reject"
        rows.append(dict(intrinsic=role != "intrinsic", parentKnown=index == 2,
                         known=True, contextual=True, verdict=verdict))
    expect(tlc(HERE / "ValidationOrderReplay.tla", HERE / "ValidationOrderReplay.cfg",
               HERE / "ValidationOrder.tla", HERE / "Validation.tla", records=list(map(tla, rows))),
           "runtime parent-context order", states=len(rows))
    print("Four runtime parent-certificate verdicts match independent harness outcomes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", "--model-only", action="store_true")
    parser.add_argument("--node", "--node-only", action="store_true")
    parser.add_argument("--host-only", action="store_true")
    parser.add_argument("--parent-node-only", action="store_true")
    parser.add_argument("--version-node-only", action="store_true")
    parser.add_argument("--slashfork-node-only", action="store_true")
    parser.add_argument("--activation-node-only", action="store_true")
    parser.add_argument("--controls-only", action="store_true")
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--log", type=Path)
    parser.add_argument("--timing", type=Path)
    args = parser.parse_args()
    if args.activation_node_only:
        parent_context("tfc_wrong_scheduled_activation_precedes_missing_parent_certificate")
        return
    if args.slashfork_node_only:
        parent_context("tfc_unscheduled_slashfork_precedes_missing_parent_certificate")
        return
    if args.version_node_only:
        parent_context("tfc_unsupported_version_precedes_missing_parent_certificate")
        return
    if args.parent_node_only:
        parent_context()
        return
    if args.host_only:
        host_boundary()
        return
    if args.controls_only:
        suite = unittest.defaultTestLoader.discover(str(HERE), pattern="test_check.py")
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        if not result.wasSuccessful():
            raise SystemExit(1)
    if args.models:
        expect(tlc(HERE / "Validation.tla", HERE / "Validation.cfg"), "typed TFC validity", states=8)
        validation_order()
    if args.node:
        os.environ.setdefault("BFT_FEEDBACK_NODE", "p121")
        capture = scene(CASE, "BFT_FEEDBACK_TRACE", capture_log=True, run_id="p121")
        feedback, log, timing = capture["BFT_FEEDBACK_TRACE"], capture["log"], capture["timing"]
    elif args.replay:
        require(args.log and args.timing, "--replay needs --log and --timing")
        feedback, log, timing = args.replay.read_text(), args.log.read_text(), args.timing.read_text()
    else:
        return
    rows = project(feedback, log, timing)
    expect(replay(rows), "typed TFC recovery observations", states=len(rows))
    controls(feedback, log, timing, rows)


if __name__ == "__main__":
    main()
