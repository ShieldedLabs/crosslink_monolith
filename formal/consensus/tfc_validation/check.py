"""Check one typed TFC snapshot recovery scene against independent expectations."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import unittest
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, cargo, check_lean_file, expect, scene, tla, tlc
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



def parent_bound_project(log, feedback):
    manifest = re.findall(rf"^P121 ParentBound ({HASH}) (\d+) ({HASH}) (\d+) (\d+) (Pass|Fail)$", log, re.M)
    require(len(manifest) == 3 and len({row[0] for row in manifest}) == 1 and
            len({row[2] for row in manifest}) == 3, "incomplete parent-bound fixture")
    candidates = {row[2] for row in manifest}
    events = [event[1:] for event in feedback_events(feedback) if event[0] == "Objective"]
    parent = manifest[0][0]
    first_child = next((i for i, event in enumerate(events) if event[0] in candidates), len(events))
    require(parent not in candidates and
            any(event[0] == parent and event[6:] == ["Pass", "None"] for event in events[:first_child]),
            "missing validated parent before child checks")
    objective = [event for event in events if event[0] in candidates]
    require(len(objective) == 3 and len({tuple(e[1:6]) for e in objective}) == 1,
            "incomplete parent-bound verdicts with a common snapshot and views")
    rows = []
    for (_, parent_bound, key, scheduled, bound, result), event in zip(manifest, objective):
        require(event[0] == key and event[6:] == [result, "None"], "wrong host parent-bound verdict")
        require(event[2:4] == event[4:6], "host parent-bound check changed views")
        require(scheduled == bound, "candidate does not carry its own scheduled bound")
        rows.append(dict(intrinsic=True, known=True, parentKnown=True, parentBound=int(parent_bound),
                         activations=[int(scheduled)], bound=int(bound),
                         verdict="Accept" if result == "Pass" else "Reject"))
    require(len({row["parentBound"] for row in rows}) == 1 and
            rows[0]["bound"] < rows[1]["bound"] == rows[1]["parentBound"] < rows[2]["bound"],
            "fixture must include lower, equal and higher bounds for one parent")
    return rows


def host_evidence(name, source, output, *, feedback_node=None):
    """Run exactly one isolated admission test, or read a previously retained run."""
    case = "new_network::bft::tests::" + name
    files = ["log.txt"]
    if feedback_node:
        files.append("BFT_FEEDBACK_TRACE.txt")
    if source:
        evidence = {file: (source / file).read_text(encoding="utf-8") for file in files}
    else:
        with TemporaryDirectory(prefix="p121-host-") as tmp:
            env = dict(os.environ, ZEBRA_BFT_HOST_TEST=name, TMPDIR=tmp)
            if feedback_node:
                env.update(BFT_FEEDBACK_TRACE=str(Path(tmp) / files[1]), BFT_FEEDBACK_NODE=feedback_node)
            result = subprocess.run(cargo("test", "-p", "zebra-state", "--lib", case, "--",
                                          "--exact", "--nocapture"), cwd=ROOT / "zebra-crosslink",
                                    env=env, text=True, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, timeout=1800)
            if result.returncode:
                raise SystemExit(result.stdout)
            evidence = {"log.txt": result.stdout}
            if feedback_node:
                evidence[files[1]] = (Path(tmp) / files[1]).read_text(encoding="utf-8")
    log = evidence["log.txt"]
    require(f"test {case} ... ok" in log and "1 passed; 0 failed;" in log, "missing successful exact host test")
    if output:
        output.mkdir(exist_ok=True, parents=True)
        for file, content in evidence.items():
            with (output / file).open("x", encoding="utf-8") as stream:
                stream.write(content)
    return evidence


def citation_bound_rows(log):
    matches = re.findall(rf"^P121 Citation ({HASH}) ({HASH}) (\d+) (-|\d+) (Defer|Accept|Reject)$", log, re.M)
    require(len(matches) == len(re.findall(r"^P121 Citation ", log, re.M)) == 6
            and len({pointer for pointer, *_ in matches}) == 1,
            "expected six admissions of one pointer")
    unknown, known = matches[:3], matches[3:]
    require([row[:3] for row in unknown] == [row[:3] for row in known]
            and len({row[1] for row in known}) == 3, "retry must match the three distinct PoW parents")
    require(all(row[3] == "-" for row in unknown) and len({row[3] for row in known}) == 1
            and known[0][3] != "-", "expected unresolved pointer followed by one decided bound")
    bound = int(known[0][3])
    require([int(row[2]) for row in known] == [bound - 1, bound, bound + 1], "missing TF4 boundary")
    return [dict(height=int(height), bound=[] if limit == "-" else [int(limit)], verdict=verdict)
            for _, _, height, limit, verdict in matches]


def citation_bound_host(source=None, output=None):
    evidence = host_evidence("slash_fork_citation_obeys_immutable_activation_height", source, output)
    rows = citation_bound_rows(evidence["log.txt"])

    def replay(records):
        return tlc(HERE / "CitationBoundReplay.tla", HERE / "CitationBoundReplay.cfg",
                   HERE / "ValidationReplay.tla", HERE / "Validation.tla", records=list(map(tla, records)))

    expect(replay(rows), "TF4 citation admission around the decided bound", states=6)
    for index, verdict, label in ((0, "Reject", "reject unresolved"), (3, "Accept", "accept too soon"),
                                  (4, "Reject", "reject equality")):
        substituted = rows.copy()
        substituted[index] = dict(rows[index], verdict=verdict)
        expect(replay(substituted), label, violation="ObservedCitation")
    print("Six TF4 citation admissions matched the model around one decided bound")


def parent_bound_host(source=None, output=None):
    evidence = host_evidence("scheduled_activation_respects_the_decided_parent_bound", source, output,
                             feedback_node="p121_bound")
    log, feedback = evidence["log.txt"], evidence["BFT_FEEDBACK_TRACE.txt"]
    rows = parent_bound_project(log, feedback)
    expect(parent_replay(rows), "scheduled activation against decided parent", states=3)
    for index, incorrect_parent in ((0, rows[0]["bound"]), (1, rows[1]["bound"] + 1)):
        expect(parent_replay([dict(rows[index], parentBound=incorrect_parent)]),
               "substituted parent activation bound", violation="ObservedOrder")
    print("Three host activation bounds matched the decided parent and model")


def scheduled_bounds_lean():
    check_lean_file(HERE / "ScheduledBounds.lean", ["parentBound", "monotonePrefix", "citationEligible"])
    print("Lean checked parentBound, monotonePrefix and citationEligible on finite canonical schedules")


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


INCLUSION_CASE = "tfc_parent_inclusion_bound_waits_for_certificate"
SCHEDULED_MAX_CASE = "tfc_requires_greatest_scheduled_activation"
LINKAGE_CASE = "tfc_broken_tail_linkage_precedes_missing_parent_certificate"
HEADER_COUNT_CASES = {"short": "tfc_short_tail_precedes_missing_parent_certificate",
                      "long": "tfc_long_tail_precedes_missing_parent_certificate"}


# Each entry supplies a pre-existing Rust fixture. Every fixture emits the
# same four observations, read and replayed through the same adapter.
PARENT_FAMILIES = {
    "parent": {"intrinsic-work": "tfc_intrinsic_refusal_precedes_missing_parent_certificate"},
    "version": {"unsupported-version": "tfc_unsupported_version_precedes_missing_parent_certificate"},
    "slashfork": {"unscheduled-slashfork": "tfc_unscheduled_slashfork_precedes_missing_parent_certificate"},
    "activation": {"wrong-activation": "tfc_wrong_scheduled_activation_precedes_missing_parent_certificate"},
    "inclusion": {"inherited-inclusion": INCLUSION_CASE},
    "scheduled-maximum": {"lower-bound": SCHEDULED_MAX_CASE},
    "header-count": HEADER_COUNT_CASES,
    "linkage": {"broken-linkage": LINKAGE_CASE},
}
CAPTURE_FILES = ("BFT_FEEDBACK_TRACE", "log", "timing")


def run_parent_family(family, output=None, capture=None):
    cases = PARENT_FAMILIES[family]
    for name, case in cases.items():
        nested = len(cases) > 1
        source = capture / name if capture and nested else capture
        destination = output / name if output and nested else output
        saved = ({key: (source / (key + ".txt")).read_text(encoding="utf-8")
                  for key in CAPTURE_FILES} if source else None)
        parent_context(case, output=destination, capture=saved, audit_controls=True,
                       contextual=family == "inclusion",
                       count_kind=name if family == "header-count" else None)


def parent_project(capture, case, *, contextual=False):
    """Match supplied fixture premises with independent probe and harness verdicts."""
    bad = "contextual" if contextual else "intrinsic"
    manifest = re.findall(rf"^P121 ParentCandidate ({bad}|valid) ({HASH})$", capture["log"], re.M)
    candidates = dict(manifest)
    require(len(manifest) == 2 and set(candidates) == {bad, "valid"}
            and len(set(candidates.values())) == 2, "missing or duplicate parent-context candidates")
    events = feedback_events(capture["BFT_FEEDBACK_TRACE"])
    observed = [event[1:] for event in events if event[0] == "Objective"
                and event[1] in candidates.values()]
    expected = [(bad, "Fail", "CertificateUnproven" if contextual else "None"),
                ("valid", "Fail", "CertificateUnproven"),
                ("valid", "Pass", "None"),
                (bad, "Fail", "None")]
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
        accepted = status == "Pass"
        deferred = reason == "CertificateUnproven"
        message = ("CHECK_POS: accepted" if accepted else
                   "CHECK_POS: pending: CertificateUnproven" if deferred else "CHECK_POS: rejected: None")
        require(row["accepted"] is accepted and row["should_fail"] is (not accepted and not deferred),
                "independent harness flags disagree")
        require(row["message"] == message, "independent harness verdict disagrees")
    # Every snapshot is held by this fixture. Only explicit full-parent inputs
    # supply the alternate certificate; the model does not verify signatures.
    rows = []
    for index, (row, (role, _, _)) in enumerate(zip(observed, expected)):
        status, reason = row[6:]
        verdict = "Accept" if status == "Pass" else "Defer" if reason != "None" else "Reject"
        rows.append(dict(intrinsic=True if contextual else role != "intrinsic",
                         parentKnown=index >= 2 if contextual else index == 2,
                         known=True, contextual=role == "valid" if contextual else True, verdict=verdict))
    if case == SCHEDULED_MAX_CASE:
        metadata = re.findall(rf"^P121 ScheduledBounds ({HASH}) (\d+) (\d+) (\d+)$", capture["log"], re.M)
        bounds = {key: tuple(map(int, values)) for key, *values in metadata}
        require(len(metadata) == 2 and set(bounds) == set(candidates.values()),
                "missing or duplicate scheduled-bound inputs")
        low, high, _ = bounds[candidates["valid"]]
        require(low < high and bounds[candidates["intrinsic"]] == (low, high, low)
                and bounds[candidates["valid"]] == (low, high, high), "invalid two-rule schedule fixture")
        for record, observed_row in zip(rows, observed):
            first, last, bound = bounds[observed_row[0]]
            record.update(activations=[first, last], bound=bound)
    return rows


def parent_replay(rows):
    return tlc(HERE / "ValidationOrderReplay.tla", HERE / "ValidationOrderReplay.cfg",
               HERE / "ValidationOrder.tla", HERE / "Validation.tla", records=list(map(tla, rows)))


def parent_controls(capture, case, rows, *, contextual=True):
    lines = capture["BFT_FEEDBACK_TRACE"].splitlines()
    bad = "contextual" if contextual else "intrinsic"
    candidates = {value for _, value in re.findall(
        rf"^P121 ParentCandidate ({bad}|valid) ({HASH})$", capture["log"], re.M)}
    indices = [i for i, line in enumerate(lines) if " Objective " in line and line.split()[2] in candidates]
    changes = []
    changed = lines.copy()
    changed[indices[-1]] = changed[indices[-1]].removesuffix("Fail None") + "Pass None"
    changes.append(("wrong contextual acceptance" if contextual else "wrong intrinsic acceptance", changed))
    changed = lines.copy()
    before, after = ("CertificateUnproven", "None") if contextual else ("Fail None", "Fail CertificateUnproven")
    changed[indices[0]] = changed[indices[0]].replace(before, after)
    changes.append(("contextual refusal before parent availability" if contextual else "intrinsic refusal deferred for parent", changed))
    changed = lines[:indices[0]] + lines[indices[0] + 1:]
    changed[1:] = [str(i) + " " + line.split(" ", 1)[1] for i, line in enumerate(changed[1:], 1)]
    changes.append(("missing parent-context verdict", changed))
    for label, changed in changes:
        try:
            parent_project(dict(capture, BFT_FEEDBACK_TRACE="\n".join(changed) + "\n"), case, contextual=contextual)
        except ValueError:
            print(label + ": detected")
        else:
            raise ValueError("accepted " + label)
    records = [json.loads(line) for line in capture["timing"].splitlines()]
    check = next(row for row in records if row.get("kind") == "CHECK_POS")
    check["message"] = "CHECK_POS: rejected: None" if contextual else "CHECK_POS: pending: CertificateUnproven"
    changed = dict(capture, timing="".join(json.dumps(row) + "\n" for row in records))
    try:
        parent_project(changed, case, contextual=contextual)
    except ValueError:
        print("misleading independent parent-context harness: detected")
    else:
        raise ValueError("accepted misleading independent parent-context harness")
    fault = dict(rows[-1], verdict="Accept") if contextual else dict(rows[0], verdict="Defer")
    expect(parent_replay([fault]),
           "accept wrong inherited inclusion bound" if contextual else "defer intrinsically invalid candidate",
           violation="ObservedOrder")
    if case == SCHEDULED_MAX_CASE:
        valid = rows[2]
        first, last = valid["activations"]
        for chosen in (first, last + 1):
            expect(parent_replay([dict(valid, bound=chosen)]),
                   f"accepted scheduled bound {chosen} for {first}, {last}", violation="ObservedOrder")


def header_count_manifest(capture, kind):
    metadata = re.findall(r"^P121 HeaderCount (short|long) (\d+) (\d+) (\d+)$", capture["log"], re.M)
    require(len(metadata) == 1 and metadata[0][0] == kind, "missing header-count fixture metadata")
    sigma, bad, valid = map(int, metadata[0][1:])
    require(sigma >= 2 and valid == sigma and bad == sigma + (-1 if kind == "short" else 1),
            "fixture does not isolate the exact header count")
    parameters = [int(value) for row in map(json.loads, capture["timing"].splitlines())
                  if row.get("kind") == "SET_PARAMS"
                  for value in re.findall(r"bc_confirmation_depth_sigma: (\d+)", row.get("message") or "")]
    require(parameters and set(parameters) == {sigma}, "header-count fixture differs from actual node sigma")


def linkage_manifest(capture):
    metadata = re.findall(r"^P121 HeaderLinkage (\d+) (\d+) (\d+)$", capture["log"], re.M)
    require(len(metadata) == 1, "missing broken-linkage fixture metadata")
    sigma, count, broken = map(int, metadata[0])
    require(sigma >= 2 and count == sigma and broken == 1, "fixture does not isolate one broken link")
    parameters = [int(value) for row in map(json.loads, capture["timing"].splitlines())
                  if row.get("kind") == "SET_PARAMS"
                  for value in re.findall(r"bc_confirmation_depth_sigma: (\d+)", row.get("message") or "")]
    require(parameters and set(parameters) == {sigma}, "linkage fixture differs from actual node sigma")


def parent_context(case="tfc_intrinsic_refusal_precedes_missing_parent_certificate", *,
                   contextual=False, output=None, capture=None, audit_controls=False, count_kind=None):
    os.environ.setdefault("BFT_FEEDBACK_NODE", "p121_parent")
    if capture is None:
        capture = scene(case, "BFT_FEEDBACK_TRACE", capture_log=True, run_id="p121-parent")
    if output:
        output.mkdir(parents=True, exist_ok=True)
        for key, text in capture.items():
            path = output / (key + ".txt")
            require(not path.exists(), "refusing to replace parent-context evidence")
            path.write_text(text, encoding="utf-8")
    if count_kind:
        header_count_manifest(capture, count_kind)
    if case == LINKAGE_CASE:
        linkage_manifest(capture)
    rows = parent_project(capture, case, contextual=contextual)
    expect(parent_replay(rows), "runtime parent-context order", states=len(rows))
    if contextual or audit_controls:
        parent_controls(capture, case, rows, contextual=contextual)
    print("Four runtime parent-certificate verdicts match independent harness outcomes")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", "--model-only", action="store_true")
    parser.add_argument("--lean-only", action="store_true")
    parser.add_argument("--node", "--node-only", action="store_true")
    parser.add_argument("--host-only", action="store_true")
    parser.add_argument("--parent-bound-host-only", action="store_true")
    parser.add_argument("--citation-bound-host-only", action="store_true")
    family_selection = parser.add_mutually_exclusive_group()
    family_selection.add_argument("--parent-family", choices=(*PARENT_FAMILIES, "all"))
    for family in PARENT_FAMILIES:
        family_selection.add_argument(f"--{family}-node-only", dest="parent_family",
                                      action="store_const", const=family)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--controls-only", action="store_true")
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--log", type=Path)
    parser.add_argument("--timing", type=Path)
    args = parser.parse_args()
    if args.citation_bound_host_only:
        citation_bound_host(args.capture, args.output)
        return
    if args.lean_only:
        scheduled_bounds_lean()
        return
    if args.parent_family == "all":
        for family in PARENT_FAMILIES:
            directory = "header-linkage" if family == "linkage" else family
            run_parent_family(family, args.output / directory if args.output else None,
                              args.capture / directory if args.capture else None)
        return
    if args.parent_family:
        run_parent_family(args.parent_family, args.output, args.capture)
        return
    if args.parent_bound_host_only:
        parent_bound_host(args.capture, args.output)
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
