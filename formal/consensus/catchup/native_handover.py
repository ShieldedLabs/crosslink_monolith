"""Project native archive repair followed by one signed live Tenderlink round.

After the donor closes at height 3, the fixture supplies a proposal and three
signed precommits to the receiver's normal consensus message handler.
"""
import argparse
from copy import deepcopy
from pathlib import Path
import sys
import tempfile

from native_composition import (
    ROLES, collect, digest, exact_tip, feedback, fixture_packets, load,
    marker_rows, packet_key, prefix_rows, require, role_instructions,
)
from native_continuation import transfer
from replay import snapshot_rows

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "history"))
from handover import check_handover

CASE = "crosslink_native_archive_hands_over_to_live_round"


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


def project(manifest, captures):
    items = manifest["decisions"]
    require(set(captures) == set(ROLES) and manifest["roles"] == {role: CASE for role in ROLES},
            "wrong handover fixture or role")
    require(len(items) == 5 and items[-1]["height"] == 4 and
            manifest["target"] == dict(length=5, tfc=items[-1]["tfc"]), "missing live target")
    digest(items[-1]["snapshot"])
    digest(items[-1]["tfc"])
    require(len({d["tfc"] for d in items}) == 5, "repeated handover identity")
    archive, packets = fixture_packets(dict(manifest, decisions=items[:4], target=dict(length=4, tfc=items[3]["tfc"])))
    harness(manifest, captures)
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
    for height, arrival in enumerate(receiver_decisions[:3], 1):
        require(any(e["ordinal"] < arrival["ordinal"] and height in packets[packet_key(e)]
                    for e in phase["receipts"]), "decision admission preceded matching archive receipt")

    prefix_rows(captures, "sender", archive)
    prefix_rows(captures, "receiver", items)
    observed = [(e["fields"][0], int(e["fields"][1]), e["fields"][2]) for e in receiver_decisions]
    both = captures["receiver0"]["BFT_SNAPSHOT_TRACE"] + captures["receiver1"]["BFT_SNAPSHOT_TRACE"]
    reopened = [(s["height"], s["tfc"]) for s in snapshot_rows(both) if s["run"] == 2 and s["height"]]
    return observed, reopened


def controls(manifest, captures):
    def change(role, channel, before, after):
        altered = deepcopy(captures)
        source = altered[role][channel]
        require(before in source, "control missing its target")
        altered[role][channel] = source.replace(before, after, 1)
        try:
            project(manifest, altered)
        except ValueError:
            return
        raise ValueError(f"reader accepted replacement of {before}")

    change("receiver0", "BFT_FEEDBACK_TRACE", "Decided Fetched 3 ", "Decided Engine 3 ")
    change("receiver0", "BFT_FEEDBACK_TRACE", "Decided Engine 4 ", "Decided Fetched 4 ")
    change("receiver1", "BFT_FEEDBACK_TRACE", "Decided Stored 4 ", "Decided Stored 3 ")
    # Change the packet digest of every actual archive receipt while keeping
    # its ordinal, type and size valid. Redundant status traffic is unrelated.
    altered = deepcopy(captures)
    source = altered["receiver0"]["BFT_FEEDBACK_TRACE"]
    receipts = [e for e in feedback(source) if e["kind"] == "NativeReceive" and e["data"]["type"] == 66]
    for receipt in receipts:
        source = source.replace(receipt["data"]["digest"], "0" * 64)
    altered["receiver0"]["BFT_FEEDBACK_TRACE"] = source
    try:
        project(manifest, altered)
    except ValueError:
        pass
    else:
        raise ValueError("reader accepted unpaired archived decision bytes")
    change("receiver0", "timing", '"kind":"BFT_RECV_PROPOSAL"', '"kind":"BFT_RECV_VOTE"')


def check(root):
    manifest, captures = load(root)
    observed, reopened = project(manifest, captures)
    controls(manifest, captures)
    check_handover(observed, reopened)
    print("Archive-to-live handover verified: three native fetched decisions, one live engine decision, "
          "and four matching reopened identities")
    return observed, reopened


def run(output=None):
    if output is None:
        with tempfile.TemporaryDirectory(prefix="native-handover-") as tmp:
            return run(Path(tmp))
    return check(collect(output, test=CASE))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--capture", type=Path)
    group.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.capture:
        check(args.capture)
    else:
        run(args.output)
