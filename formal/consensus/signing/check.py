"""Replay controlled single-signer crashes, including negative controls."""
import argparse
from copy import deepcopy
from itertools import product
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/Signing.tla"
SUITES = {"P-026": ("Signing", 24), "P-068": ("Terminal", 1296)}
sys.path.insert(0, str(HERE.parent))
from checks import engine_capture, expect, tla, tlc

PHASES = {"Prevote": "V", "Precommit": "C"}
CUTS = ("BeforeWrite", "IntentApplied", "BeforeSign", "AfterSign",
        "BeforePublish", "VoteApplied", "AfterPublish")
OUTCOMES = {"BeforeWrite": "Retained", "BeforePublish": "Retained",
            "IntentApplied": "Applied", "VoteApplied": "Applied"}
MODES = ("Reference", "CompactLive", "Guided")
HEX = re.compile("[a-f0-9]{64}")


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def vote(token):
    h, r, phase, seat, value = token.split(":")
    require((h, r, seat) == ("4", "0", "0") and phase in PHASES.values(), "wrong vote scope")
    require(value == "-" or HEX.fullmatch(value), "bad vote")
    return dict(height=h, round=r, phase=phase, signer=seat, value=value)


def signed(token):
    choice, digest = token.rsplit(":", 1)
    require(HEX.fullmatch(digest), "bad signature digest")
    return dict(vote=vote(choice), digest=digest)


def event(line):
    if line in ("WriteError", "Retained", "Stopped"):
        return dict(kind=line)
    kind, *fields = line.split()
    if kind in ("Signed", "Publish"):
        token, = fields
        return dict(kind=kind, **signed(token))
    require(kind in ("Persist", "Applied", "Restore", "Call"), "unknown signing observation")
    config, h, r, lock, items, *rest = fields
    require(HEX.fullmatch(config) and (h, r) == ("4", "0"), "unexpected scope")
    require(lock == "-:-" or re.fullmatch("0:[a-f0-9]{64}", lock), "bad lock")
    image = dict(config=config, height=h, round=r, lock=lock)
    if kind == "Call":
        require(not rest, "unexpected signer arguments")
        return dict(kind=kind, image=image, vote=vote(items))
    records, = rest
    intents = [] if items == "-" else list(map(vote, items.split(",")))
    own = [] if records == "-" else list(map(signed, records.split(",")))
    for slots in (intents, [record["vote"] for record in own]):
        require([v["phase"] for v in slots] in ([], ["V"], ["C"], ["V", "C"]), "bad slots")
    return dict(kind=kind, image=dict(image, intents=intents, own=own))


def observations(body):
    # Compare engine probes with independently decoded bytes and the test sink.
    rows = []
    lines = iter(body)
    for line in lines:
        if line.startswith("Installed "):
            expected = line.replace("Installed ", "Persist ", 1)
            line = next(lines, None)
            require(line == expected, "checkpoint disagrees with installed bytes")
        elif line.startswith("Publish "):
            expected = line.replace("Publish ", "Handoff ", 1)
            require(next(lines, None) == expected, "publication disagrees with sink")
        else:
            require(not line.startswith("Persist "), "unconfirmed checkpoint")
        rows.append(event(line))
    return rows


def scenario(body, phase, value, cut):
    published = cut == "AfterPublish"
    markers = ["Crash"] + (["Periodic", "Service"] if published else [])
    parts = []
    for marker in markers:
        end = body.index(marker)
        parts.append(observations(body[:end]))
        body = body[end+1:]
    parts.append(observations(body))
    prefix, recovery, *replays = parts
    rows = [row for part in parts for row in part]
    require(prefix and prefix[0]["kind"] == "Persist" and
            len({r["image"]["config"] for r in rows if "image" in r}) == 1,
            "missing checkpoint or changed roster")
    require(recovery and recovery[0]["kind"] == "Restore" and
            sum(r["kind"] == "Restore" for r in rows) == 1, "expected recovery after crash")
    # Match the independent backend result to the production error probe.
    # Stopped follows the attempts to use the failed engine before restart.
    markers = [(i, r["kind"]) for i, r in enumerate(rows)
               if r["kind"] in ("Applied", "Retained", "WriteError", "Stopped")]
    if cut in OUTCOMES:
        require([kind for _, kind in markers] == [OUTCOMES[cut], "WriteError", "Stopped"]
                and markers[0][0] + 1 == markers[1][0] and markers[2][0] == len(prefix)-1,
                "missing or misplaced write failure")
    else:
        require(not markers, "unexpected write failure")
    for i, row in enumerate(rows):
        if row["kind"] == "Call":
            require(i+1 < len(rows) and rows[i+1]["kind"] == "Signed" and
                    rows[i+1]["vote"] == row["vote"], "missing result")
        if row["kind"] == "Signed":
            require(i and rows[i-1]["kind"] == "Call", "missing signer call")

    # Require the expected target vote on each path. A timeout may also
    # trigger periodic replay, so multiple sends on one tick are legal.
    def count(part, kind, target=phase):
        return sum(r["kind"] == kind and r["vote"]["phase"] == PHASES[target] for r in part)

    if phase == "Precommit":
        require(count(prefix, "Signed", "Prevote") == 1 and count(prefix, "Publish", "Prevote"),
                "missing prerequisite prevote")
    require(count(prefix, "Signed") == int(cut not in ("BeforeWrite", "IntentApplied", "BeforeSign")),
            "wrong pre-crash signer count")
    require(bool(count(prefix, "Publish")) == published, "unexpected pre-crash publication count")
    # With no durable intent only the block proposal survives to drive a new prevote.
    resumes = cut != "BeforeWrite" or (phase, value) == ("Prevote", "Block")
    already_signed = published or cut == "VoteApplied"
    require(count(recovery, "Signed") == int(resumes and not already_signed), "wrong retry count")
    require(count(recovery, "Publish") == int(resumes), "wrong recovery publication count")
    for part in replays:
        require(count(part, "Publish") and not count(part, "Signed"), "expected replay without signing")
    require(all((r["vote"]["value"] == "-") == (value == "Nil") for r in rows if "vote" in r),
            "wrong choice for test scenario")
    return rows


def parse(text):
    lines = text.splitlines()
    require(lines and lines.pop(0) == "Signing 3" and text.endswith("\n"), "incomplete trace")
    cases = {}
    for key in product(PHASES, ("Block", "Nil"), CUTS, MODES):
        require(lines and lines.pop(0).split() == ["Case", *key], "missing or reordered case")
        end = lines.index("End")
        cases[key] = scenario(lines[:end], *key[:3])
        lines = lines[end+1:]
    require(not lines, "unexpected extra events")
    return cases


def model(suite):
    name, states = SUITES[suite]
    result = tlc(HERE / "SigningCases.tla", HERE / f"{name}Cases.cfg", SPEC)
    expect(result, f"{suite} predicate examples", states=states)


def check(cases, label, violation=None, suite="P-026"):
    name, _ = SUITES[suite]
    result = tlc(HERE / "SigningReplay.tla", HERE / f"{name}Replay.cfg",
                 SPEC, records=list(map(tla, cases)))
    expect(result, label, violation=violation, states=len(cases))


def probe_controls(text):
    markers = ("Installed", "Persist", "Call", "Signed", "Restore", "Publish", "Handoff",
               "Applied", "Retained", "WriteError", "Stopped")
    for marker in markers:
        lines = text.splitlines(keepends=True)
        del lines[next(i for i, line in enumerate(lines) if line.split()[0] == marker)]
        try:
            parse("".join(lines))
        except ValueError:
            continue
        raise AssertionError(f"accepted missing {marker} observation")
    print(f"Missing observations rejected for all {len(markers)} event types")


def controls(cases):
    key = ("Precommit", "Block", "AfterSign", "Reference")
    rows = deepcopy(cases[key])
    first = next(i for i, r in enumerate(rows) if r["kind"] == "Call")
    rows[first-1]["image"]["intents"] = []
    check([rows], "Signing without a saved choice", "AuthorizedCalls")

    rows = deepcopy(cases[key])
    restored = next(r for r in rows if r["kind"] == "Restore")
    restored["image"]["lock"] = "-:-"
    check([rows], "Lost lock", "RecoveredImage")

    rows = deepcopy(cases["Prevote", "Nil", "BeforeSign", "Reference"])
    next(r for r in rows if r["kind"] == "Restore")["image"]["intents"] = []
    check([rows], "Forgotten nil", "RecoveredImage")

    # Give the conflicting second vote its own valid checkpoint. Only the
    # cross-restart history can detect that this signer already chose a block.
    rows = deepcopy(cases["Prevote", "Block", "AfterSign", "Reference"])
    i = next(i for i, r in enumerate(rows) if r["kind"] == "Restore")
    saved = deepcopy(rows[i])
    saved["kind"] = "Persist"
    saved["image"]["intents"][0]["value"] = "-"
    rows.insert(i+1, saved)
    for row in rows[i+2:]:
        if "vote" in row:
            row["vote"]["value"] = "-"
    check([rows], "Conflicting retry", "ConsistentSignatures")

    rows = deepcopy(cases["Prevote", "Block", "AfterPublish", "Guided"])
    send = next(i for i, r in enumerate(rows) if r["kind"] == "Publish")
    signed_at = next(i for i, r in enumerate(rows) if r["kind"] == "Signed")
    rows.insert(signed_at+1, rows.pop(send))
    check([rows], "Send before signed record persisted", "DurablePublications")

    rows = deepcopy(cases["Precommit", "Nil", "AfterPublish", "Reference"])
    # The targeted reply still matches the signer and an earlier checkpoint.
    # Only the latest checkpoint has lost the correct signature.
    saved = deepcopy(next(r for r in reversed(rows) if r["kind"] == "Persist"))
    record = next(v for v in saved["image"]["own"] if v["vote"]["phase"] == "C")
    record["digest"] = "0" * 64
    assert rows[-1]["kind"] == "Publish"
    rows.insert(-1, saved)
    check([rows], "Replay after saved signature changed", "DurablePublications")

    rows = deepcopy(cases["Prevote", "Block", "VoteApplied", "Reference"])
    before = next(r for r in reversed(rows) if r["kind"] == "Persist")
    next(r for r in rows if r["kind"] == "Restore")["image"] = before["image"]
    check([rows], "Ignore applied write on recovery", "RecoveredImage")


def terminal_controls(cases):
    # These records match the bytes that landed. Only P-068 prevents
    # the old engine from acting on those bytes before recovery.
    rows = deepcopy(cases["Prevote", "Nil", "IntentApplied", "CompactLive"])
    error = next(i for i, r in enumerate(rows) if r["kind"] == "WriteError")
    call = next(i for i, r in enumerate(rows) if r["kind"] == "Call")
    rows[error+1:error+1] = rows[call:call+2]
    check([rows], "Sign after write error", "TerminalErrors", "P-068")

    rows = deepcopy(cases["Precommit", "Block", "VoteApplied", "Guided"])
    error = next(i for i, r in enumerate(rows) if r["kind"] == "WriteError")
    rows.insert(error+1, next(r for r in reversed(rows) if r["kind"] == "Publish"))
    check([rows], "Publish after write error", "TerminalErrors", "P-068")


def replay(cases, suite):
    # Each history spans the restart. P-068 needs only the failed writes.
    cuts = OUTCOMES if suite == "P-068" else CUTS
    for phase, value in product(PHASES, ("Block", "Nil")):
        batch = [cases[phase, value, cut, mode] for cut, mode in product(cuts, MODES)]
        check(batch, f"{suite} {phase} {value} crash boundaries", suite=suite)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--replay", type=Path, help="use an existing signing_recovery_boundaries trace")
    parser.add_argument("--property", choices=SUITES)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--model-only", action="store_true")
    group.add_argument("--engine-only", action="store_true")
    group.add_argument("--controls-only", action="store_true")
    args = parser.parse_args()
    suites = [args.property] if args.property else SUITES
    if not (args.engine_only or args.controls_only):
        for suite in suites:
            model(suite)
    if args.model_only:
        sys.exit()
    text = args.replay.read_text() if args.replay else engine_capture(
        ["signing_recovery_boundaries"], "SIGNING_TRACE")["SIGNING_TRACE"]
    cases = parse(text)
    for kind in ("Persist", "Signed", "Publish", "WriteError", "Applied", "Retained"):
        print(kind, sum(r["kind"] == kind for rows in cases.values() for r in rows), flush=True)
    for suite in suites:
        if not args.controls_only:
            replay(cases, suite)
        if not args.engine_only:
            if suite == "P-068":
                terminal_controls(cases)
            else:
                controls(cases)
    if not args.engine_only:
        probe_controls(text)
