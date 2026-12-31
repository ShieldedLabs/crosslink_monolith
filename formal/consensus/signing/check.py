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
ADVANCES = ((4, 2), (5, 0))
RESULTS = ("Retained", "Applied", "Success")
MODES = ("Reference", "CompactLive", "Guided")
HEX = re.compile("[a-f0-9]{64}")
WITNESS_ROWS = {
    "Case", "Advance", "Pair", "Installed", "Applied", "Retained", "SignerReturned",
    "Handoff", "Crash", "Stopped", "Periodic", "Service", "End",
}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def position(h, r):
    require((h, r) in {("4", "0"), ("4", "1"), ("4", "2"), ("5", "0")}, "unexpected position")
    return dict(height=int(h), round=int(r))


def vote(token):
    h, r, phase, seat, value = token.split(":")
    require(seat == "0" and phase in PHASES.values(), "wrong vote scope")
    require(value == "-" or HEX.fullmatch(value), "bad vote")
    return dict(**position(h, r), phase=phase, signer=seat, value=value)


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
    require(HEX.fullmatch(config), "unexpected scope")
    require(lock == "-:-" or re.fullmatch("0:[a-f0-9]{64}", lock), "bad lock")
    image = dict(config=config, **position(h, r), lock=lock)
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
    # Keep the probe events for replay and consume their independent witnesses.
    rows = []
    lines = iter(body)
    for line in lines:
        if line.startswith("Installed "):
            expected = line.replace("Installed ", "Persist ", 1)
            line = next(lines, None)
            require(line == expected, "checkpoint disagrees with installed bytes")
        elif line.startswith("Call "):
            call = event(line)
            signed = next(lines, "")
            require(signed.startswith("Signed "), "missing signer result")
            result = event(signed)
            require(result["vote"] == call["vote"], "signer result disagrees with its call")
            require(next(lines, None) == f"SignerReturned {call['vote']['phase']}",
                    "signature probe disagrees with the completed signer call")
            rows.extend([call, result])
            continue
        elif line.startswith("Publish "):
            expected = line.replace("Publish ", "Handoff ", 1)
            require(next(lines, None) == expected, "publication disagrees with sink")
        else:
            require(not line.startswith(("Persist ", "Signed ", "SignerReturned ")),
                    "checkpoint or signer observation lacks its matching event")
        rows.append(event(line))
    return rows


def validate(rows, prefix, recovery, failure):
    require(prefix and prefix[0]["kind"] == "Persist" and
            len({r["image"]["config"] for r in rows if "image" in r}) == 1,
            "missing checkpoint or changed roster")
    require(recovery and recovery[0]["kind"] == "Restore" and
            sum(r["kind"] == "Restore" for r in rows) == 1, "expected recovery after crash")
    # Match the independent backend result to the production error probe.
    # Stopped follows the attempts to use the failed engine before restart.
    markers = [(i, r["kind"]) for i, r in enumerate(rows)
               if r["kind"] in ("Applied", "Retained", "WriteError", "Stopped")]
    if failure:
        require([kind for _, kind in markers] == [failure, "WriteError", "Stopped"]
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


def retirement(body, height, round_number, outcome):
    crash = body.index("Crash")
    prefix = observations(body[:crash])
    recovery = observations(body[crash+1:])
    rows = prefix + recovery
    validate(rows, prefix, recovery, None if outcome == "Success" else outcome)

    def pos(record):
        return record["height"], record["round"]

    def signatures(part):
        return [(pos(r["vote"]), r["vote"]["phase"]) for r in part if r["kind"] == "Signed"]

    old = (4, 1)
    expected = old if outcome == "Retained" else (height, round_number)
    installed = [pos(r["image"]) for r in prefix if r["kind"] in ("Persist", "Applied")]
    require(installed[-1] == expected and pos(recovery[0]["image"]) == expected,
            "missing advance or wrong recovery position")
    require(signatures(prefix) == [(old, "V")], "missing old prevote")
    expected_votes = [] if expected == old else [(expected, "V")]
    require(signatures(recovery) == expected_votes + [(expected, "C")],
            "wrong signatures after delayed prevotes")
    require(all(r["vote"]["value"] == "-" for r in rows if "vote" in r), "expected nil votes")
    for part, target in [(prefix, [(old, "V")]), (recovery, [(expected, "V"), (expected, "C")])]:
        published = {(pos(r["vote"]), r["vote"]["phase"]) for r in part if r["kind"] == "Publish"}
        require(published == set(target), "wrong votes sent across retirement")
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
    validate(rows, prefix, recovery, OUTCOMES.get(cut))
    require(all((r[k]["height"], r[k]["round"]) == (4, 0)
                for r in rows for k in ("image", "vote") if k in r), "changed position")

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


def recovery_pair(body):
    # One recovery call signs the pending prevote and then a fresh precommit.
    # Arming the timer also sends that same prevote a second time.
    crash = body.index("Crash")
    prefix = observations(body[:crash])
    recovery = observations(body[crash+1:])
    rows = prefix + recovery
    validate(rows, prefix, recovery, None)
    pv, pc = vote("4:0:V:0:-"), vote("4:0:C:0:-")
    require(not any("vote" in r for r in prefix), "unexpected pre-crash vote")
    require([r["vote"] for r in recovery if r["kind"] == "Signed"] == [pv, pc],
            "expected two fresh votes in one recovery")
    require([r["vote"] for r in recovery if r["kind"] == "Publish"] == [pv, pv, pc],
            "expected prevote, its replay and precommit")
    return rows


def advance_keys():
    for (h, r), outcome, mode in product(ADVANCES, RESULTS, MODES):
        yield h, r, outcome, mode


def parse(text):
    lines = text.splitlines()
    require(lines and lines.pop(0) == "Signing 3" and text.endswith("\n"), "incomplete trace")
    cases = {}

    def take(label, *fields):
        require(lines and lines.pop(0).split() == [label, *map(str, fields)],
                f"missing or reordered {label}")
        end = lines.index("End")
        body = lines[:end]
        del lines[:end+1]
        return body

    for key in product(PHASES, ("Block", "Nil"), CUTS, MODES):
        cases[key] = scenario(take("Case", *key), *key[:3])
    for key in advance_keys():
        cases[key] = retirement(take("Advance", *key), *key[:3])
    for mode in MODES:
        cases["Pair", mode] = recovery_pair(take("Pair", mode))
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


def verify_witness(text, witness):
    require(witness.startswith("SigningWitness 1\n") and witness.endswith("\n"),
            "missing or incomplete signing witness manifest")
    observed = [line for line in text.splitlines()
                if line and line.split(maxsplit=1)[0] in WITNESS_ROWS]
    require(observed and observed == witness.splitlines()[1:],
            "signing capture differs from the independent case manifest")
    return len(observed)


def probe_controls(text, witness):
    markers = ("Installed", "Persist", "Call", "Signed", "SignerReturned", "Restore", "Publish", "Handoff",
               "Applied", "Retained", "WriteError", "Stopped")
    source = text.splitlines(keepends=True)

    def reject(lines, control):
        require(lines != source, f"control changed nothing: {control}")
        try:
            parse("".join(lines))
        except ValueError:
            return
        raise AssertionError(f"accepted {control}")

    for marker in markers:
        lines = source.copy()
        del lines[next(i for i, line in enumerate(lines) if line.split()[0] == marker)]
        reject(lines, f"missing {marker} observation")

    for marker, index in (("Installed", 1), ("Handoff", -1), ("SignerReturned", 1)):
        lines = source.copy()
        at = next(i for i, line in enumerate(lines) if line.split()[0] == marker)
        fields = lines[at].split()
        if marker == "SignerReturned":
            fields[index] = "C" if fields[index] == "V" else "V"
        else:
            value = fields[index]
            fields[index] = value[:-1] + ("0" if value[-1] != "0" else "1")
        lines[at] = " ".join(fields) + "\n"
        reject(lines, f"altered {marker} witness")

    lines = source.copy()
    at = next(i for i, line in enumerate(lines) if line.startswith("Publish "))
    require(lines[at + 1].startswith("Handoff "), "fixture lacks adjacent handoff")
    lines[at], lines[at + 1] = lines[at + 1], lines[at]
    reject(lines, "reordered publish and handoff")

    # Removing both halves of a redundant checkpoint preserves the local
    # pairwise join. The separate manifest must still see the missing effect.
    at = next(i for i in range(len(source) - 3) if source[i].startswith("Installed ")
              and source[i + 1].startswith("Persist ") and source[i:i+2] == source[i+2:i+4])
    omitted = "".join(source[:at] + source[at+2:])
    parse(omitted)
    try:
        verify_witness(omitted, witness)
    except ValueError:
        pass
    else:
        raise AssertionError("accepted missing paired installed/persist observation")

    print(f"Missing observations rejected for all {len(markers)} event types; "
          "altered, reordered and jointly missing witnesses rejected")


def controls(cases):
    key = ("Precommit", "Block", "AfterSign", "Reference")
    rows = deepcopy(cases[key])
    first = next(i for i, r in enumerate(rows) if r["kind"] == "Call")
    rows[first-1]["image"]["intents"] = []
    check([rows], "Signing without a saved choice", "AuthorizedCalls")

    # Match skipping the precommit checkpoint in Engine::materialize.
    # Both signatures and the first vote's durable authorization survive.
    rows = list(cases["Pair", "Guided"])
    first, second = (i for i, r in enumerate(rows) if r["kind"] == "Call")
    saved = rows[second-1]
    require(saved["kind"] == "Persist" and
            saved["image"]["intents"] == [rows[first]["vote"], rows[second]["vote"]],
            "expected both intentions in the checkpoint")
    del rows[second-1]
    check([rows], "Second vote lacks authorization during recovery", "AuthorizedCalls")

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

    # Reinstall an old, internally consistent intention and repeat the same
    # vote. SignOnce and authorization against the latest image still pass.
    # The earlier successful or applied checkpoint must forbid the call.
    for h, r, outcome in [(4, 2, "Applied"), (5, 0, "Success")]:
        rows = deepcopy(cases[h, r, outcome, "Reference"])
        call = next(i for i, e in enumerate(rows) if e["kind"] == "Call")
        restore = next(i for i, e in enumerate(rows) if e["kind"] == "Restore")
        rows[restore+1:restore+1] = rows[call-1:call+2]
        check([rows], f"Re-sign round 1 after advancing to ({h}, {r})", "RetiredVotes")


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
    batch = [cases[k] for k in advance_keys() if suite != "P-068" or k[2] != "Success"]
    check(batch, f"{suite} round and height advances", suite=suite)
    if suite == "P-026":
        check([cases["Pair", mode] for mode in MODES], "P-061 two votes in one recovery")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--replay", type=Path, help="use an existing signing_recovery_boundaries trace")
    parser.add_argument("--witness", type=Path, help="independent manifest from the same capture")
    parser.add_argument("--property", choices=SUITES)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--model-only", action="store_true")
    group.add_argument("--engine-only", action="store_true")
    group.add_argument("--controls-only", action="store_true")
    args = parser.parse_args()
    if bool(args.replay) != bool(args.witness):
        parser.error("--replay and --witness must be supplied together")
    suites = [args.property] if args.property else SUITES
    if not (args.engine_only or args.controls_only):
        for suite in suites:
            model(suite)
    if args.model_only:
        sys.exit()
    if args.replay:
        text, witness = args.replay.read_text(), args.witness.read_text()
    else:
        captured = engine_capture(
            ["signing_recovery_boundaries"], "SIGNING_TRACE", "SIGNING_WITNESS_TRACE")
        text, witness = captured["SIGNING_TRACE"], captured["SIGNING_WITNESS_TRACE"]
    print(f"Matched {verify_witness(text, witness)} independent manifest observations.", flush=True)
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
        probe_controls(text, witness)
