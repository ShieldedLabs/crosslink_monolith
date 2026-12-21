"""Replay Tenderlink body and certificate allocations and retained references."""
import argparse
from copy import deepcopy
from itertools import product
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/Retention.tla"
sys.path.insert(0, str(HERE.parent))
from checks import engine_capture, expect, scene, tla, tlc

NODE = {
    "bft_round_decides_the_nodes_proposal": {"Polka", "Decision"},
    "bft_node_locked_on_a_value_proposes_it_again": {"Polka", "Entry"},
    "bft_quorum_for_a_replacement_proposal": {"Polka"},
    "bft_node_given_another_value_decides_what_the_rest_precommitted": {"Decision"},
}
ENGINE = (
    "full_body_pool_stops_before_writing",
    "paused_proposal_cannot_lend_its_slot_to_an_old_decision",
    "recovery_rejects_an_unpublished_slot_shared_with_a_decision",
    "same_id_different_header_pending_never_aliases",
    "exact_alias_fresh_valid_dec_resolves_retained_bottom",
    "lone_heavy_self_insertion_decides",
)


def number(s):
    if not re.fullmatch(r"0|[1-9][0-9]*", s) or int(s) >= 2**31 - 1:
        raise ValueError(f"bad number: {s}")
    return int(s)


def position(s):
    # Rust uses zero-based slots. Reserve zero in TLA+ for absence or exhaustion.
    return 0 if s == "-" else number(s) + 1


def flag(s):
    if s not in ("false", "true"):
        raise ValueError(f"bad flag: {s}")
    return s == "true"


def image(fields):
    # Intern exact 32-byte IDs. TLC needs equality only. The header's block
    # ID and the hash of the actual bytes come from different storage reads.
    ids = {}

    def digest(s):
        if not re.fullmatch(r"[0-9a-f]{64}", s):
            raise ValueError(f"bad digest: {s}")
        return ids.setdefault(s, len(ids) + 1)

    def reference(s):
        if s == "-":
            return 0, 0
        index, expected = s.split(":")
        return number(index) + 1, digest(expected)

    def body(s):
        header, value, actual = s.split(":")
        if header == value == "-":
            return dict(header=0, value=0, body=digest(actual))
        return dict(header=digest(header), value=digest(value), body=digest(actual))

    def region(s):
        if s == "-":
            return dict(digest=0, recomputed=0, count=0, rows=0, kind="Empty", value=0)
        stored, actual, count, rows, kind, value = s.split(":")
        if kind not in ("Entry", "Polka", "Decision", "Row"):
            raise ValueError("bad certificate kind")
        return dict(digest=digest(stored), recomputed=digest(actual), count=number(count),
                    rows=number(rows), kind=kind, value=0 if value == "-" else digest(value))

    if len(fields) != 15:
        raise ValueError("incomplete retention image")
    current, valid, pending, entry, polka, decision, intent = map(reference, fields[:7])
    if bool(valid[0]) != bool(polka[0]) or bool(pending[0]) != bool(decision[0]):
        raise ValueError("incomplete certified proposal")
    proposals = [dict(slot=i, header=h) for i, h in (current, valid, pending) if i]
    proofs = [(entry, "Entry", 0), (polka, "Polka", valid[0]), (decision, "Decision", pending[0])]
    return dict(proposals=proposals, bodies=list(map(body, fields[8:11])),
                intent=dict(slot=intent[0], value=intent[1], published=flag(fields[7])),
                certificates=[dict(slot=i, digest=h, kind=k, proposal=p)
                              for (i, h), k, p in proofs if i], regions=list(map(region, fields[11:])))


def parse(text):
    lines = text.splitlines()
    if len(lines) < 2 or lines[0] != "Retention 1" or not text.endswith("\n"):
        raise ValueError("empty or incomplete retention trace")
    rows = []
    for index, line in enumerate(lines[1:]):
        seq, event, *fields = line.split()
        if number(seq) != index:
            raise ValueError("missing, repeated or reordered observation")
        if event in ("Commit", "Restore"):
            row = image(fields)
        elif event in ("Body", "Certificate"):
            a, b, c, *extra, result = fields
            intent, published = extra if event == "Body" else ("-", "false")
            if event == "Certificate" and extra:
                raise ValueError("extra certificate fields")
            row = dict(roles=list(map(position, (a, b, c))), intent=position(intent),
                       published=flag(published), result=position(result))
        else:
            raise ValueError(f"unknown event: {event}")
        rows.append(dict(event=event, **row))
    return rows


def replay(rows, label, fault=None):
    if not rows:
        raise ValueError("no observations")
    for start in range(0, len(rows), 250):
        batch = rows[start:start+250]
        result = tlc(HERE / "RetentionReplay.tla", HERE / "RetentionReplay.cfg", SPEC,
                     records=list(map(tla, batch)), dfid=3)
        expect(result, f"{label} from {start + 1}", states=len(batch), violation=fault)


def nodes():
    for name, required in NODE.items():
        rows = parse(scene(name, "RETENTION_TRACE")["RETENTION_TRACE"])
        events = {r["event"] for r in rows}
        proofs = {c["kind"] for r in rows for c in r.get("certificates", [])}
        if not {"Body", "Certificate", "Commit"} <= events or not required <= proofs:
            raise ValueError(f"{name}: missing allocations or certificates")
        replay(rows, name)


def allocations(rows):
    # Independently enumerate each allocator's domain. Duplicates cannot fill
    # in for a missing input, even when the two choices happen to be identical.
    bodies = [(*r["roles"], r["intent"], r["published"]) for r in rows if r["event"] == "Body"]
    proofs = [tuple(r["roles"]) for r in rows if r["event"] == "Certificate"]
    expected = {(*slots, flag) for slots in product(range(4), repeat=4) for flag in (False, True)}
    for actual, domain in [(bodies, expected), (proofs, set(product(range(5), repeat=3)))]:
        if len(actual) != len(domain) or set(actual) != domain:
            raise ValueError("incomplete or duplicate allocation cases")
    print(f"{len(bodies)} body and {len(proofs)} certificate assignments")


def controls(matrix, rows):
    for event in ("Body", "Certificate"):
        held = next(r for r in matrix if r["event"] == event and r["roles"][0] and r["result"])
        for label, result in [("occupied", held["roles"][0]), ("false exhaustion", 0)]:
            replay([dict(held, result=result)], f"{event} {label}", "AllocationResults")
    reserved = next(r for r in matrix if r["event"] == "Body" and not r["published"]
                    and r["intent"] and r["intent"] not in r["roles"])
    replay([dict(reserved, result=reserved["intent"])], "Overwrite intent", "AllocationResults")

    # Recreate the stale-header bug. A delayed decision sees the old header
    # left behind when a paused proposal replaced the bytes in its slot.
    recoveries = {}
    for r in rows:
        if r["event"] == "Restore" and r["intent"]["slot"] and not r["intent"]["published"]:
            decision = next(c for c in r["certificates"] if c["kind"] == "Decision")
            same = r["intent"]["value"] == r["bodies"][decision["proposal"]-1]["body"]
            recoveries[same] = r, decision
    if len(recoveries) != 2:
        raise ValueError("missing recovery with the same or a different candidate body")
    for same, (restored, pending) in recoveries.items():
        wrong = deepcopy(restored)
        staged = wrong["intent"]["slot"]
        ref = next(r for r in wrong["proposals"] if r["slot"] == pending["proposal"])
        if wrong["bodies"][staged - 1]["header"] != ref["header"]:
            raise ValueError("expected the previous header in the reserved slot")
        ref["slot"] = staged
        next(c for c in wrong["certificates"] if c["kind"] == "Decision")["proposal"] = staged
        label = "Overlap with identical bytes" if same else "Reuse stale header"
        replay([wrong], label, "RetainedReferences")
    # A certificate could mask a missing header-to-body check. Corrupt a
    # current proposal before it has any other evidence for its block ID.
    single = deepcopy(next(r for r in rows if len(r.get("proposals", [])) == 1
                           and not r["certificates"] and not r["intent"]["slot"]))
    single["bodies"][single["proposals"][0]["slot"] - 1]["body"] += 1
    replay([single], "Uncertified proposal with wrong body", "RetainedReferences")

    restored, pending = recoveries[False]
    staged, live = restored["intent"]["slot"], pending["proposal"]
    for field, index, key in [("bodies", live-1, "header"),
                              ("bodies", staged-1, "body"), ("regions", pending["slot"]-1, "rows"),
                              ("regions", pending["slot"]-1, "recomputed")]:
        wrong = deepcopy(restored)
        wrong[field][index][key] += 1
        replay([wrong], f"Changed {field}[{index}].{key}", "RetainedReferences")


def engines():
    text = engine_capture(["pool_role_assignments"], "RETENTION_TRACE")["RETENTION_TRACE"]
    matrix = parse(text)
    allocations(matrix)
    replay(matrix, "Tenderlink allocation cases")
    rows = parse(engine_capture(ENGINE, "RETENTION_TRACE")["RETENTION_TRACE"])
    if not any(r["event"] == "Body" and not r["result"] for r in rows):
        raise ValueError("missing exhaustion at the proposal API")
    if not any(len({p["slot"] for p in r["proposals"]}) < len(r["proposals"])
               for r in rows if r.get("proposals")):
        raise ValueError("missing shared proposal")
    replay(rows, "Tenderlink proposals and recovery")
    controls(matrix, rows)
    lines = text.splitlines(keepends=True)
    for broken in (lines[:-1], lines[:2] + lines[3:], lines[:3] + lines[2:]):
        try:
            allocations(parse("".join(broken)))
        except ValueError:
            continue
        raise AssertionError("accepted an incomplete or repeated allocation trace")
    print("Rejected missing final, intermediate or repeated allocations")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--node-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    mode.add_argument("--replay", type=Path, metavar="RETENTION_TRACE")
    args = parser.parse_args()
    if args.replay:
        replay(parse(args.replay.read_text(encoding="ascii")), args.replay.name)
    else:
        if not (args.node_only or args.engine_only):
            model = tlc(HERE / "RetentionCases.tla", HERE / "RetentionCases.cfg", SPEC, dfid=3)
            expect(model, "Allocation and reference cases", states=781)
        if not (args.model_only or args.engine_only):
            nodes()
        if not (args.model_only or args.node_only):
            engines()
