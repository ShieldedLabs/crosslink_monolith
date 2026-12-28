"""Check native archive transfer and the receiver's durable fixed prefix.

SHA256 digests are recomputed from independent packet fixture bytes. Native observations
identify application submission and actual service output. Session numbers are
local to one node process and are never treated as global connection identities.
"""

import argparse
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE.parents[1] / "fork_choice/traces")]
from checks import ROOT, cargo, expect, tla, tlc
from harness_observations import ordered_observations
from participation import history
from replay import snapshot_rows
from s2_roster.traces.roster import check_rows, roster_rows

HASH = r"[0-9a-f]{64}"
ROLES = ("sender0", "sender1", "receiver0", "receiver1")
CHANNELS = ("BFT_FINALITY_TRACE", "BFT_SNAPSHOT_TRACE", "BFT_ROSTER_TRACE", "BFT_FEEDBACK_TRACE")
TEST = "crosslink_native_archive_repairs_a_lagging_node"


def require(value, message):
    if not value:
        raise ValueError(message)


def digest(value):
    require(isinstance(value, str) and re.fullmatch(HASH, value), "invalid packet or fixture digest")
    return value


def fixture_packets(manifest):
    require(manifest.get("digest_algorithm") == "sha256", "unsupported packet digest algorithm")
    decisions = manifest["decisions"]
    require(len(decisions) == 4 and [d["height"] for d in decisions] == list(range(4)),
            "expected genesis and three fixed decisions")
    for decision in decisions:
        digest(decision["tfc"])
        digest(decision["snapshot"])
    require(len({d["tfc"] for d in decisions}) == 4, "duplicate decision identity")
    require(manifest["target"] == dict(length=4, tfc=decisions[-1]["tfc"]), "target differs from prefix")
    initial = manifest.get("initial", dict(length=1, tfc=decisions[0]["tfc"]))
    require(initial == dict(length=1, tfc=decisions[0]["tfc"]), "initial tip differs from genesis")
    packets = {}
    for packet in manifest["packets"]:
        raw = bytes.fromhex(packet["hex"])
        require(packet["type"] == 66 and len(raw) == packet["bytes"] and len(raw) >= 11 and raw[0] == 66,
                "decision fixture framing or length differs")
        count = int.from_bytes(raw[1:3], "little")
        first = int.from_bytes(raw[3:11], "little")
        require(1 <= count <= 3 and 1 <= first <= 3 and first + count <= 4, "fixture range exceeds target")
        require(hashlib.sha256(raw).hexdigest() == packet["digest"],
                "fixture bytes differ from declared SHA256 digest")
        key = (66, len(raw), digest(packet["digest"]))
        require(key not in packets, "duplicate expected native packet")
        packets[key] = set(range(first, first + count))
    require(len(packets) == 6 and set.union(*packets.values()) == {1, 2, 3}, "missing fixture ranges")
    return decisions, packets


def feedback(text):
    require(text.endswith("\n"), "truncated native feedback")
    lines = text.splitlines()
    require(len(lines) >= 2 and re.fullmatch(r"Feedback 1 [A-Za-z0-9_]+", lines[0]), "bad feedback header")
    events = []
    for ordinal, line in enumerate(lines[1:], 1):
        parts = line.split(" ", 2)
        require(len(parts) >= 2 and parts[0] == str(ordinal), "feedback ordinal gap")
        kind = parts[1]
        require(kind != "End" or ordinal == len(lines) - 1, "early feedback completion")
        data = None
        if kind in ("NativeOffer", "NativeReceive"):
            require(len(parts) == 3, "native event has no payload")
            data = json.loads(parts[2])
            require(isinstance(data, dict) and set(data) == {"session", "type", "bytes", "digest"}, "native event shape")
            require(type(data["session"]) is int and data["session"] > 0
                    and type(data["type"]) is int and data["type"] in (64, 65, 66)
                    and type(data["bytes"]) is int and data["bytes"] > 0, "invalid native fields")
            digest(data["digest"])
        events.append(dict(ordinal=ordinal, kind=kind, data=data,
                           fields=parts[2].split() if len(parts) == 3 and data is None else []))
    require(events[-1]["kind"] == "End", "missing feedback completion")
    return events


def packet_key(event):
    data = event["data"]
    return data["type"], data["bytes"], data["digest"]


def native(events, kind, packet_type):
    return [e for e in events if e["kind"] == kind and e["data"]["type"] == packet_type]


def marker_rows(instructions):
    markers = []
    for row in instructions:
        if row["kind"] != "NATIVE_REPAIR":
            continue
        require(row["accepted"] is True and not row["should_fail"], "native barrier failed")
        message = row["message"] or ""
        require(message.startswith("NATIVE_REPAIR "), "missing native barrier state")
        data = json.loads(message.removeprefix("NATIVE_REPAIR "))
        require(set(data) == {"action", "role", "length", "tfc"}, "native barrier fields")
        markers.append((row["index"], data))
    return markers


def role_instructions(manifest, captures, role):
    first, second = captures[role + "0"], captures[role + "1"]
    test_name = manifest.get("roles", {}).get(role + "1", TEST)
    if isinstance(test_name, dict):
        test_name = test_name["test_name"]
    instructions, restarts = ordered_observations(first["timing"] + second["timing"],
                                                first["log"] + second["log"], test_name)
    require(len(restarts) == 1 and restarts[0][1] == ("exiting" if role == "sender" else "aborting"),
            "wrong native role restart boundary")
    return instructions, restarts[0][0]


def exact_tip(row, length, tip):
    require(row["accepted"] is True and not row["should_fail"] and row["message"] ==
            f"PoS chain length: expected {length}, actually {length}; tip expected {tip}, actually {tip}",
            "native receiver or archive has wrong exact tip")


def prefix_rows(captures, role, decisions):
    text = {channel: captures[role + "0"][channel] + captures[role + "1"][channel]
            for channel in CHANNELS if channel != "BFT_FEEDBACK_TRACE"}
    snapshots = snapshot_rows(text["BFT_SNAPSHOT_TRACE"])
    voters = roster_rows(text["BFT_ROSTER_TRACE"], text["BFT_SNAPSHOT_TRACE"])
    expected = [(run, height) for run in (1, 2) for height in range(len(decisions))]
    require([(row["run"], row["height"]) for row in snapshots] == expected
            and len(voters) == len(expected), "incomplete native role decision history")
    prefixes = [[], []]
    for snapshot, roster in zip(snapshots, voters):
        run, height = snapshot["run"], snapshot["height"]
        require(run in (1, 2) and snapshot["event"] == ("Applied" if run == 1 else "Restored"),
                "wrong native role history lifetime")
        expected = decisions[height]
        require(snapshot["tfc"] == snapshot["publishedTFC"] == expected["tfc"]
                and snapshot["firstParent"] == snapshot["chainSnapshot"] == snapshot["publishedSnapshot"] == expected["snapshot"],
                "native decision history differs from independent target")
        prefixes[run - 1].append(dict(tfc=expected["tfc"], snapshot=expected["snapshot"],
            roster={field: [(key, str(power)) for key, power in roster[field]] for field in ("selected", "active")}))
    require(prefixes[0] == prefixes[1], "native restart changed exact voting context")
    states = history(text["BFT_FINALITY_TRACE"])
    require(sum(row["boot"] for row in states) == 2 and not any(row["stopped"] for row in states),
            "native lifetime history incomplete or permanently stopped")
    return prefixes, voters, states


def harness_outcomes(manifest, captures):
    """Validate actual passing instruction boundaries independently of feedback."""
    decisions, _ = fixture_packets(manifest)
    send_rows, send_restart = role_instructions(manifest, captures, "sender")
    recv_rows, recv_restart = role_instructions(manifest, captures, "receiver")
    require(not any(row["kind"] in ("LOAD_POS", "RECV_STP_PACKET")
                    and row["index"] < recv_restart for row in recv_rows),
            "receiver used an independent import or synthetic delivery path")
    sender_tips = [row for row in send_rows if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    require(sender_tips and any(row["index"] > send_restart for row in sender_tips), "missing restored sender tip")
    exact_tip(sender_tips[0], 1, decisions[0]["tfc"])
    for row in sender_tips[1:]:
        exact_tip(row, 4, decisions[3]["tfc"])
    receiver_tips = [row for row in recv_rows if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    require(len(receiver_tips) >= 3, "missing receiver tip boundaries")
    exact_tip(receiver_tips[0], 1, decisions[0]["tfc"])
    for row in receiver_tips[1:]:
        exact_tip(row, 4, decisions[3]["tfc"])
    require(receiver_tips[0]["index"] < recv_restart
            and any(row["index"] < recv_restart for row in receiver_tips[1:])
            and receiver_tips[-1]["index"] > recv_restart, "target not observed around restart")
    recv_markers = marker_rows(recv_rows)
    require([data["action"] for _, data in recv_markers] == [0, 1, 4, 3], "missing receiver readiness, seal or reconnect")
    for index, data in recv_markers:
        action = data["action"]
        require(data == dict(action=action, role="receiver", length=1 if action == 0 else 4,
                             tfc=decisions[0 if action == 0 else 3]["tfc"]), "receiver barrier state differs")
        require((index > recv_restart) == (action == 3), "receiver barrier crossed wrong lifetime")
    sender_markers = marker_rows(send_rows)
    require([data["action"] for _, data in sender_markers] == [4, 2], "missing sender seal or service barrier")
    for index, data in sender_markers:
        action = data["action"]
        require(data == dict(action=action, role="sender", length=4, tfc=decisions[3]["tfc"])
                and (index > send_restart) == (action == 2), "sender barrier state differs")
    return {"sender": send_rows, "receiver": recv_rows}


def project(manifest, captures):
    require(set(captures) == set(ROLES), "missing native composition lifetime")
    decisions, fixtures = fixture_packets(manifest)
    events = {role: feedback(captures[role]["BFT_FEEDBACK_TRACE"]) for role in ROLES}
    require(not any(e["kind"] in ("NativeOffer", "NativeReceive") for e in events["sender0"]),
            "preparation sender had unexpected native service")
    harness_outcomes(manifest, captures)
    requests = native(events["receiver0"], "NativeOffer", 65)
    request_receipts = native(events["sender1"], "NativeReceive", 65)
    replies = native(events["sender1"], "NativeOffer", 66)
    receipts = native(events["receiver0"], "NativeReceive", 66)
    require(requests and request_receipts and replies and receipts, "missing native request/reply composition")
    require({packet_key(e) for e in request_receipts} <= {packet_key(e) for e in requests},
            "sender request lacks receiver submission")
    require({packet_key(e) for e in receipts} <= {packet_key(e) for e in replies},
            "receiver decision lacks sender submission")
    require(all(packet_key(e) in fixtures for e in replies + receipts), "response differs from independent packet fixture")
    require(set.union(*(fixtures[packet_key(e)] for e in receipts)) == {1, 2, 3}, "received archive does not cover target")
    require(min(e["ordinal"] for e in request_receipts) < min(e["ordinal"] for e in replies), "archive reply preceded request")
    require(min(e["ordinal"] for e in requests) < min(e["ordinal"] for e in receipts), "receiver got decision before request")
    require(len({e["data"]["session"] for e in requests + receipts}) == 1, "transfer switched receiver sessions")
    sender_sessions = {e["data"]["session"] for e in events["sender1"] if e["data"]}
    require(len(sender_sessions) >= 2 and any(e["data"] for e in events["receiver1"]),
            "sender did not observe a new native session after receiver restart")
    transfer_sessions = {e["data"]["session"] for e in request_receipts + replies}
    require(len(transfer_sessions) == 1, "archive transfer switched sender sessions")
    fresh_offers = [e for e in native(events["sender1"], "NativeOffer", 64)
                    if e["data"]["session"] not in transfer_sessions]
    require(any(packet_key(offer) == packet_key(receipt) for offer in fresh_offers
                for receipt in native(events["receiver1"], "NativeReceive", 64)),
            "reopened receiver lacks a status receipt from a fresh sender session")
    receiver_decisions = [e for e in events["receiver0"] if e["kind"] == "Decided"
                          and len(e["fields"]) >= 2 and e["fields"][1] != "0"]
    expected_admissions = [["Fetched", str(d["height"]), d["tfc"], d["snapshot"]]
                           for d in decisions[1:]]
    require([e["fields"][:4] for e in receiver_decisions] == expected_admissions,
            "receiver progress was not the exact fetched decision prefix")
    for event, decision in zip(receiver_decisions, decisions[1:]):
        require(any(receipt["ordinal"] < event["ordinal"]
                    and decision["height"] in fixtures[packet_key(receipt)] for receipt in receipts),
                "fetched decision preceded its matching native receipt")
    prefixes, roster, states = prefix_rows(captures, "receiver", decisions)
    prefix_rows(captures, "sender", decisions)
    run = 0
    samples = []
    for row in states:
        run += int(row["boot"])
        if run == 2:
            require(row["snapshot"] == decisions[3]["snapshot"], "receiver restored wrong final snapshot")
            samples.append(dict(live=prefixes[0], restored=prefixes[1], stopped=row["stopped"],
                                suspended=row["suspended"], task=row["task"], output=any(output != "Stop" for output in row["outputs"])))
    require(samples and not samples[-1]["suspended"], "receiver restoration did not finish")
    return dict(samples=samples, roster=roster, packets=len(receipts), target=manifest["target"])


def replay(result):
    expect(check_rows(result["roster"]), "native receiver roster inputs", states=len(result["roster"]))
    module = HERE.parent / "history/HistoryReplay.tla"
    expect(tlc(module, module.with_suffix(".cfg"), HERE.parent / "spec/DecisionHistory.tla",
               records=[tla(row) for row in result["samples"]]), "native receiver durable prefix")


def controls(manifest, captures):
    def reject(label, changed_manifest, changed_captures):
        try:
            project(changed_manifest, changed_captures)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted " + label)

    changed_manifest = deepcopy(manifest)
    changed_manifest["target"]["tfc"] = "0" * 64
    reject("wrong target tip", changed_manifest, captures)
    changed_manifest = deepcopy(manifest)
    raw = bytearray.fromhex(changed_manifest["packets"][0]["hex"])
    raw[-1] ^= 1
    changed_manifest["packets"][0]["hex"] = raw.hex()
    reject("fixture body changed without digest update", changed_manifest, captures)

    def mutate_events(role, change):
        changed = deepcopy(captures)
        lines = changed[role]["BFT_FEEDBACK_TRACE"].splitlines()
        body = [line.split(" ", 2)[1:] for line in lines[1:]]
        body = change(body)
        changed[role]["BFT_FEEDBACK_TRACE"] = lines[0] + "\n" + "".join(
            str(index) + " " + " ".join(fields) + "\n" for index, fields in enumerate(body, 1))
        return changed

    def omit(kind):
        return lambda rows: [fields for fields in rows if not (
            fields[0] == kind and json.loads(fields[1])["type"] == 66)]

    reject("missing native receipt", manifest, mutate_events("receiver0", omit("NativeReceive")))
    reject("missing sender offer", manifest, mutate_events("sender1", omit("NativeOffer")))

    def wrong_received(rows):
        for fields in rows:
            if fields[0] == "NativeReceive":
                packet = json.loads(fields[1])
                if packet["type"] == 66:
                    packet["digest"] = "0" * 64
                    fields[1] = json.dumps(packet)
                    break
        return rows
    reject("wrong received packet", manifest, mutate_events("receiver0", wrong_received))

    def stale_session(rows):
        for fields in rows:
            if fields[0] in ("NativeOffer", "NativeReceive"):
                packet = json.loads(fields[1])
                packet["session"] = 1
                fields[1] = json.dumps(packet)
        return rows
    reject("missing new sender session after reopen", manifest, mutate_events("sender1", stale_session))

    def split_sender_transfer(rows):
        for fields in rows:
            if fields[0] == "NativeOffer":
                packet = json.loads(fields[1])
                if packet["type"] == 66:
                    packet["session"] = 3
                    fields[1] = json.dumps(packet)
        return rows
    reject("reply offered on a different sender transfer session", manifest,
           mutate_events("sender1", split_sender_transfer))

    def wrong_reopened_status(rows):
        for fields in rows:
            if fields[0] == "NativeReceive":
                packet = json.loads(fields[1])
                if packet["type"] == 64:
                    packet["digest"] = "0" * 64
                    fields[1] = json.dumps(packet)
        return rows
    reject("reopened status lacks fresh sender attribution", manifest,
           mutate_events("receiver1", wrong_reopened_status))

    def premature_receive(rows):
        response = next(index for index, fields in enumerate(rows) if fields[0] == "NativeReceive"
                        and json.loads(fields[1])["type"] == 66)
        first_request = next(index for index, fields in enumerate(rows) if fields[0] == "NativeOffer"
                             and json.loads(fields[1])["type"] == 65)
        received = rows.pop(response)
        rows.insert(first_request, received)
        return rows
    reject("decision receipt before request", manifest, mutate_events("receiver0", premature_receive))
    def imported_decision(rows):
        for fields in rows:
            if fields[0] == "Decided" and fields[1].startswith("Fetched "):
                fields[1] = fields[1].replace("Fetched ", "CertifiedImport ", 1)
                break
        return rows
    reject("independent import substituted for native progress", manifest,
           mutate_events("receiver0", imported_decision))
    changed = deepcopy(captures)
    instructions = [json.loads(line) for line in changed["receiver0"]["timing"].splitlines()]
    substitute = next(row for row in instructions if row.get("kind") == "LOAD_POW")
    substitute["kind"] = "RECV_STP_PACKET"
    changed["receiver0"]["timing"] = "".join(json.dumps(row) + "\n" for row in instructions)
    reject("synthetic receiver delivery", manifest, changed)
    changed = deepcopy(captures)
    changed["receiver1"]["BFT_FEEDBACK_TRACE"] = "\n".join(
        changed["receiver1"]["BFT_FEEDBACK_TRACE"].splitlines()[:-1]) + "\n"
    reject("incomplete receiver capture", manifest, changed)


def load(root, *, feedback_required=True, roles=ROLES):
    manifest = json.loads((root / "manifest.json").read_text())
    captures = {role: {key: (root / role / (key + ".txt")).read_text() for key in
                      ("log", "timing", *(channel for channel in CHANNELS
                           if feedback_required or channel != "BFT_FEEDBACK_TRACE"))} for role in roles}
    return manifest, captures


def check(root, *, no_tlc=False):
    """Check an existing capture without changing its evidence files."""
    manifest, captures = load(root)
    result = project(manifest, captures)
    controls(manifest, captures)
    if not no_tlc:
        replay(result)
    print(f"Matched {result['packets']} native archived decision receipts and restored exact target {result['target']}")
    return result


def collect(output, *, recording="on", test=TEST):
    """Run the isolated two-node coordinator and preserve its complete output."""
    require(recording in ("on", "off", "open-failure"), "unknown recording mode")
    root = Path(output).resolve()
    root.mkdir(parents=True, exist_ok=True)
    require(not any(root.iterdir()), f"native repair requires a fresh evidence directory: {root}")
    env = {key: value for key, value in os.environ.items()
           if not key.endswith(("_TRACE", "_TRACE_DECISIONS"))}
    env.pop("CROSSLINK_NATIVE_REPAIR_ROLE", None)
    env.update(CROSSLINK_NATIVE_REPAIR_DIR=str(root),
               CROSSLINK_NATIVE_REPAIR_RECORDING=recording,
               RUST_MIN_STACK=str(16 * 1024 * 1024), RAYON_NUM_THREADS="2")
    log = root / "coordinator.log"
    with log.open("w", encoding="utf-8") as stream:
        result = subprocess.run(
            cargo("test", "-p", "zebrad", "--test", "crosslink", test,
                  "--", "--exact", "--nocapture"),
            cwd=ROOT / "zebra-crosslink", env=env, text=True, stdout=stream,
            stderr=subprocess.STDOUT, timeout=1800,
        )
    require(result.returncode == 0, f"native repair coordinator failed; see {log}")
    require(f"NativeRepair Completed {root}" in log.read_text(encoding="utf-8").splitlines(),
            f"native repair coordinator completion marker missing; see {log}")
    return root


def run(output=None, *, no_tlc=False):
    """Collect, check and replay one fresh native transfer, including controls."""
    if output is None:
        with tempfile.TemporaryDirectory(prefix="native-composition-") as temporary:
            return check(collect(temporary), no_tlc=no_tlc)
    return check(collect(output), no_tlc=no_tlc)


def fingerprint(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def behavioral_outcomes(root, recording):
    """Compare harness results and durable context without assuming packet traces."""
    manifest, captures = load(root, feedback_required=recording == "on")
    rows = harness_outcomes(manifest, captures)
    decisions, _ = fixture_packets(manifest)
    outcomes = {}
    for role in ("sender", "receiver"):
        prefixes, _, states = prefix_rows(captures, role, decisions)
        require(states[-1]["snapshot"] == decisions[-1]["snapshot"]
                and not states[-1]["suspended"], "native role did not finish restoring target")
        canonical = [{key: row[key] for key in ("index", "kind", "accepted", "should_fail")}
                     for row in rows[role]]
        # Exact tips and marker payloads have already been independently checked.
        # Other messages can describe an asynchronously observed engine step.
        outcomes[role] = dict(instructions=len(canonical), outcomes_sha256=fingerprint(canonical),
                              prefixes_sha256=fingerprint(prefixes), target=manifest["target"])
    if recording != "on":
        for role in ROLES:
            require(not (root / role / "BFT_FEEDBACK_TRACE.txt").exists(),
                    "disabled or failed recorder unexpectedly created feedback")
            diagnostic = "cannot start branch feedback trace" in captures[role]["log"]
            require(diagnostic == (recording == "open-failure"),
                    f"unexpected feedback recorder diagnostic in {recording}/{role}")
    inputs = {role: hashlib.sha256((root / f"{role}.zeccltf").read_bytes()).hexdigest()
              for role in ("sender", "receiver")}
    return dict(inputs=inputs, outcomes=outcomes)


def recording_controls(output=None):
    """Run identical supplied inputs with the feedback recorder on, off and failing."""
    if output is None:
        with tempfile.TemporaryDirectory(prefix="native-recording-") as temporary:
            return recording_controls(temporary)
    root = Path(output).resolve()
    root.mkdir(parents=True, exist_ok=True)
    require(not any(root.iterdir()), f"recording controls require a fresh directory: {root}")
    modes = {}
    for mode in ("on", "off", "open-failure"):
        capture = collect(root / mode, recording=mode)
        if mode == "on":
            check(capture)
        modes[mode] = behavioral_outcomes(capture, mode)
    require(all(result == modes["on"] for result in modes.values()),
            "feedback recorder changed supplied inputs or canonical harness/durable outcomes")
    result = dict(identical_inputs=True, identical_outcomes=True, modes=modes,
                  native_receipt_evidence="on only")
    (root / "result.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print("Native recorder controls: identical inputs, passing harness outcomes and restored prefixes in all three modes")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path, nargs="?", help="replay an existing capture")
    parser.add_argument("--output", type=Path, help="collect into a fresh evidence directory")
    parser.add_argument("--recording-controls", action="store_true", help="collect and compare all three recorder modes")
    parser.add_argument("--no-tlc", action="store_true")
    args = parser.parse_args()
    if args.capture is not None and args.output is not None:
        parser.error("capture and --output are mutually exclusive")
    if args.recording_controls and (args.capture is not None or args.no_tlc):
        parser.error("--recording-controls requires fresh collection and TLC replay")
    if args.recording_controls:
        recording_controls(args.output)
    elif args.capture is not None:
        check(args.capture, no_tlc=args.no_tlc)
    else:
        run(args.output, no_tlc=args.no_tlc)


if __name__ == "__main__":
    main()
