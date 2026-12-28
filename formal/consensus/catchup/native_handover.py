"""Project native archive repair followed by one signed live Tenderlink round.

After the donor closes at height 3, the fixture supplies a proposal and three
signed precommits to the receiver's normal consensus message handler.
"""
import argparse
from copy import deepcopy
import hashlib
from pathlib import Path
import sys
import tempfile

from native_composition import (
    ROLES, collect, digest, exact_tip, feedback, fixture_packets, load,
    fingerprint, marker_rows, packet_key, prefix_rows, require, role_instructions,
)
from native_continuation import transfer
from replay import snapshot_rows

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "history"))
from handover import check_handover

CASE = "crosslink_native_archive_hands_over_to_live_round"
WIRE_CASE = "crosslink_native_archive_hands_over_to_live_wire"


def decisions(events):
    return [event for event in events if event["kind"] == "Decided"]


def harness(manifest, captures):
    sender, sender_restart = role_instructions(manifest, captures, "sender")
    receiver, receiver_restart = role_instructions(manifest, captures, "receiver")
    for role, rows, restart, expected in (
        ("sender", sender, sender_restart, [(1, False), (4, False), (4, True), (4, True)]),
        ("receiver", receiver, receiver_restart,
         [(1, False), (4, False), (5, False), (5, True), (5, True)]),
    ):
        tips = [row for row in rows if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
        require(len(tips) == len(expected), "missing exact " + role + " tips")
        for row, (length, reopened) in zip(tips, expected):
            require((row["index"] > restart) == reopened, "tip in wrong lifetime")
            exact_tip(row, length, manifest["decisions"][length - 1]["tfc"])
    markers = marker_rows(receiver)
    require([m["action"] for _, m in markers] == [0, 1, 7, 4], "unexpected repair boundaries")
    for _, marker in markers:
        height = {0: 0, 1: 3, 7: 3, 4: 4}[marker["action"]]
        require(marker == dict(action=marker["action"], role="receiver", length=height+1,
                               tfc=manifest["decisions"][height]["tfc"]), "wrong barrier identity")
    require([m["action"] for _, m in marker_rows(sender)] == [4, 2], "unexpected donor barriers")
    require(not any(row["kind"] in ("LOAD_POS", "RECV_STP_PACKET") for row in receiver),
            "receiver imported a decision or archive packet")
    messages = [row for row in receiver if row["kind"] in ("BFT_RECV_PROPOSAL", "BFT_RECV_VOTE")]
    require([row["kind"] for row in messages] == ["BFT_RECV_PROPOSAL"] + ["BFT_RECV_VOTE"]*3
            and all(markers[2][0] < row["index"] < markers[3][0] < receiver_restart
                    and row["accepted"] and not row["should_fail"] for row in messages),
            "live input outside the handover boundary")
    return messages


def native_live_frames(messages, events, archive_end, live_decision):
    expected = []
    for row in messages:
        prefix = row["kind"] + ": NATIVE_LIVE "
        require((row["message"] or "").startswith(prefix), "live input bypassed the wire fixture")
        fields = row["message"][len(prefix):].split()
        require(len(fields) == 3, "invalid live dispatch receipt")
        epoch, size, packet = fields
        digest(epoch)
        digest(packet)
        require(size.isdecimal() and int(size) > 0, "invalid live packet length")
        expected.append(fields)
    require(len({r[0] for r in expected}) == 1 and len({r[2] for r in expected}) == 4,
            "expected four different frames on one authenticated session")
    receipts = [e for e in events if e["kind"] == "NativeLiveReceive"]
    require([e["fields"] for e in receipts] == expected, "live frame receipt differs from dispatch")
    require(all(archive_end < e["ordinal"] < live_decision for e in receipts),
            "native live receipt outside decision boundary")


def project(manifest, captures, case=CASE):
    items = manifest["decisions"]
    require(set(captures) == set(ROLES) and case in (CASE, WIRE_CASE) and manifest["roles"] == {role: case for role in ROLES},
            "wrong handover fixture or role")
    require(len(items) == 5 and items[-1]["height"] == 4 and
            manifest["target"] == dict(length=5, tfc=items[-1]["tfc"]), "missing live target")
    digest(items[-1]["snapshot"])
    digest(items[-1]["tfc"])
    require(len({d["tfc"] for d in items}) == 5, "repeated handover identity")
    archive, packets = fixture_packets(dict(manifest, decisions=items[:4], target=dict(length=4, tfc=items[3]["tfc"])))
    messages = harness(manifest, captures)
    events = {role: feedback(trace["BFT_FEEDBACK_TRACE"]) for role, trace in captures.items()}
    phase = transfer(events["sender1"], events["receiver0"], packets, (1, 2, 3))
    sources = {
        "sender0": ["Engine", "Import", "Import", "Import"], "sender1": ["Stored"]*4,
        "receiver0": ["Engine", "Fetched", "Fetched", "Fetched", "Engine"], "receiver1": ["Stored"]*5,
    }
    for role, schedule in sources.items():
        expected = [[source, str(height), items[height]["tfc"], items[height]["snapshot"]]
                    for height, source in enumerate(schedule)]
        require([e["fields"][:4] for e in decisions(events[role])] == expected,
                "wrong decision ownership or identity for "+role)
    receiver_decisions = decisions(events["receiver0"])[1:]
    if case == WIRE_CASE:
        native_live_frames(messages, events["receiver0"], receiver_decisions[2]["ordinal"],
                           receiver_decisions[3]["ordinal"])
    for height, arrival in enumerate(receiver_decisions[:3], 1):
        require(any(e["ordinal"] < arrival["ordinal"] and height in packets[packet_key(e)]
                    for e in phase["receipts"]), "decision admission preceded matching archive receipt")

    prefix_rows(captures, "sender", archive)
    prefix_rows(captures, "receiver", items)
    observed = [(e["fields"][0], int(e["fields"][1]), e["fields"][2]) for e in receiver_decisions]
    both = captures["receiver0"]["BFT_SNAPSHOT_TRACE"] + captures["receiver1"]["BFT_SNAPSHOT_TRACE"]
    reopened = [(s["height"], s["tfc"]) for s in snapshot_rows(both) if s["run"] == 2 and s["height"]]
    return observed, reopened


def controls(manifest, captures, case=CASE):
    def change(role, channel, before, after):
        altered = deepcopy(captures)
        source = altered[role][channel]
        require(before in source, "control missing its target")
        altered[role][channel] = source.replace(before, after, 1)
        try:
            project(manifest, altered, case)
        except ValueError:
            return
        raise ValueError(f"reader accepted replacement of {before}")

    change("receiver0", "BFT_FEEDBACK_TRACE", "Decided Fetched 3 ", "Decided Engine 3 ")
    change("receiver0", "BFT_FEEDBACK_TRACE", "Decided Engine 4 ", "Decided Fetched 4 ")
    change("receiver1", "BFT_FEEDBACK_TRACE", "Decided Stored 4 ", "Decided Stored 3 ")
    if case == WIRE_CASE:
        receipt = next(e for e in feedback(captures["receiver0"]["BFT_FEEDBACK_TRACE"])
                       if e["kind"] == "NativeLiveReceive")
        epoch, size, packet = receipt["fields"]
        for replacement in (f"{epoch} {size} {'0'*64}", f"{'0'*64} {size} {packet}"):
            change("receiver0", "BFT_FEEDBACK_TRACE", " ".join(receipt["fields"]), replacement)
        change("receiver0", "timing", ": NATIVE_LIVE ", ": SYNTHETIC_LIVE ")
    # Change the packet digest of every actual archive receipt while keeping
    # its ordinal, type and size valid. Redundant status traffic is unrelated.
    altered = deepcopy(captures)
    source = altered["receiver0"]["BFT_FEEDBACK_TRACE"]
    receipts = [e for e in feedback(source) if e["kind"] == "NativeReceive" and e["data"]["type"] == 66]
    for receipt in receipts:
        source = source.replace(receipt["data"]["digest"], "0" * 64)
    altered["receiver0"]["BFT_FEEDBACK_TRACE"] = source
    try:
        project(manifest, altered, case)
    except ValueError:
        pass
    else:
        raise ValueError("reader accepted unpaired archived decision bytes")
    change("receiver0", "timing", '"kind":"BFT_RECV_PROPOSAL"', '"kind":"BFT_RECV_VOTE"')


def check(root, case=CASE):
    manifest, captures = load(root)
    observed, reopened = project(manifest, captures, case)
    controls(manifest, captures, case)
    check_handover(observed, reopened)
    print("Archive-to-live handover verified: three native fetched decisions, one live engine decision, "
          "and four matching reopened identities")
    if case == WIRE_CASE:
        print("Native live delivery verified: one proposal and three precommits reached the "
              "receiver on the same authenticated STP session")
    return observed, reopened


def run(output=None, case=CASE):
    if output is None:
        with tempfile.TemporaryDirectory(prefix="native-handover-") as tmp:
            return run(Path(tmp), case)
    return check(collect(output, test=case), case)


def compare_recorders(on, off, open_failure):
    """Only the enabled recorder supplies packet evidence; all three must restore the same state."""
    check(on, WIRE_CASE)
    reference = None
    for root, mode in ((on, "on"), (off, "off"), (open_failure, "open-failure")):
        manifest, captures = load(root, feedback_required=mode == "on")
        require(manifest["roles"] == dict.fromkeys(ROLES, WIRE_CASE), "unexpected fixture in recorder comparison")
        harness(manifest, captures)
        durable, outcomes, inputs = {}, {}, {}
        for role in ("sender", "receiver"):
            rows, _ = role_instructions(manifest, captures, role)
            outcomes[role] = [[row[k] for k in ("index", "kind", "accepted", "should_fail")] for row in rows]
            entries = manifest["decisions"][:4] if role == "sender" else manifest["decisions"]
            durable[role], _, _ = prefix_rows(captures, role, entries)
            inputs[role] = hashlib.sha256((root / f"{role}.zeccltf").read_bytes()).hexdigest()
        for role in ROLES:
            require((root / role / "BFT_FEEDBACK_TRACE.txt").is_file() == (mode == "on"),
                    "unexpected per-lifetime feedback file")
            require(("cannot start branch feedback trace" in captures[role]["log"]) == (mode == "open-failure"),
                    "unexpected recorder diagnostic")
        result = (inputs, fingerprint(outcomes), fingerprint(durable))
        if reference is None:
            reference = result
        require(result == reference, "recorder changed supplied inputs, outcomes or restored voting context")
    print("Native handover recorder comparison verified: identical fixture bytes, instruction outcomes "
          "and restored decisions and rosters across all three modes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--capture", type=Path)
    group.add_argument("--output", type=Path)
    group.add_argument("--compare-recorders", nargs=3, type=Path, metavar=("ON", "OFF", "OPEN_FAILURE"),
                       help="check three existing native live wire captures")
    parser.add_argument("--live-wire", action="store_true", help="require live STP frame receipts")
    parser.add_argument("--recording-controls", action="store_true", help="collect and compare three live wire recorder modes")
    args = parser.parse_args()
    case = WIRE_CASE if args.live_wire else CASE
    if args.recording_controls:
        if args.output is None:
            parser.error("--recording-controls requires --output")
        modes = [collect(args.output / mode, recording=mode, test=WIRE_CASE)
                 for mode in ("on", "off", "open-failure")]
        compare_recorders(*modes)
    elif args.compare_recorders:
        compare_recorders(*args.compare_recorders)
    elif args.capture:
        check(args.capture, case)
    else:
        run(args.output, case)
