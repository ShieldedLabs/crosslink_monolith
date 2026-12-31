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
    "paused_proposal_cannot_lend_its_slot_to_an_old_decision",
    "recovery_rejects_an_unpublished_slot_shared_with_a_decision",
    "replacement_drops_the_previous_header_before_any_new_signature",
    "reproposal_cannot_replace_the_certified_round_with_an_identical_body",
    "stale_slot_cleanup_preserves_the_reservation_and_delayed_decision",
    "restart_after_signing_reuses_the_saved_signature",
    "live_conflicts_are_never_repaired",
    "same_id_different_header_pending_never_aliases",
    "exact_alias_fresh_valid_dec_resolves_retained_bottom",
    "lone_heavy_self_insertion_decides",
)
REPROPOSAL = "reproposal_cannot_replace_the_certified_round_with_an_identical_body"
REOPEN = "restart_after_signing_reuses_the_saved_signature"
OVERLAP = "recovery_rejects_an_unpublished_slot_shared_with_a_decision"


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
    times = {}

    def time(s):
        # Only equality is relevant. Preserve the entire u64 domain while
        # keeping ordinary round zero distinct from an absent round in TLC.
        if s == "-":
            return 0
        if not re.fullmatch(r"0|[1-9][0-9]{0,19}", s) or int(s) >= 2**64:
            raise ValueError(f"bad height or round: {s}")
        return times.setdefault(s, len(times) + 1)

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
        header, value, actual, height, rnd, signed = s.split(":")
        def optional(v):
            return 0 if v == "-" else digest(v)
        return dict(header=optional(header), value=optional(value), body=optional(actual),
                    height=time(height), round=time(rnd), signed=flag(signed))

    def region(s):
        if s == "-":
            return dict(digest=0, recomputed=0, count=0, rows=0, kind="Empty", value=0,
                        round=0, verified=False)
        stored, actual, count, rows, kind, value, rnd, verified = s.split(":")
        if kind not in ("Entry", "Polka", "Decision", "Row"):
            raise ValueError("bad certificate kind")
        return dict(digest=digest(stored), recomputed=digest(actual), count=number(count),
                    rows=number(rows), kind=kind, value=0 if value == "-" else digest(value),
                    round=time(rnd), verified=flag(verified))

    if len(fields) != 19:
        raise ValueError("incomplete retention image")
    current, valid, pending, entry, polka, decision, intent = map(reference, fields[:7])
    if bool(valid[0]) != bool(polka[0]) or bool(pending[0]) != bool(decision[0]):
        raise ValueError("incomplete certified proposal")
    roles = [(current, "Current"), (valid, "Polka"), (pending, "Decision")]
    proposals = [dict(slot=i, header=h, kind=k) for (i, h), k in roles if i]
    proofs = [(entry, "Entry", 0), (polka, "Polka", valid[0]), (decision, "Decision", pending[0])]
    height, rnd, vr = map(time, fields[8:11])
    if not height or not rnd or bool(valid[0]) != bool(vr):
        raise ValueError("missing height, round or valid proposal")
    return dict(height=height, round=rnd, validRound=vr, written=position(fields[11]),
                proposals=proposals, bodies=list(map(body, fields[12:15])),
                intent=dict(slot=intent[0], value=intent[1], published=flag(fields[7])),
                certificates=[dict(slot=i, digest=h, kind=k, proposal=p)
                              for (i, h), k, p in proofs if i], regions=list(map(region, fields[15:])))


def parse(text):
    lines = text.splitlines()
    if len(lines) < 2 or lines[0] != "Retention 3" or not text.endswith("\n"):
        raise ValueError("empty or incomplete retention trace")
    rows = []
    for index, line in enumerate(lines[1:]):
        seq, event, *fields = line.split()
        if number(seq) != index:
            raise ValueError("missing, repeated or reordered observation")
        if event in ("Commit", "Restore", "Write", "Copy", "Install"):
            row = image(fields)
            writing = event in ("Write", "Copy", "Install")
            if row["written"] > 3 or bool(row["written"]) != writing:
                raise ValueError("missing or unexpected proposal write position")
        elif event in ("Body", "Certificate"):
            site = fields.pop(0) if event == "Body" else "Certificate"
            if event == "Body" and site not in ("Candidate", "Current", "Decision", "Fixture"):
                raise ValueError("unknown allocation site")
            a, b, c, *extra, result = fields
            intent, published = extra if event == "Body" else ("-", "false")
            if event == "Certificate" and extra:
                raise ValueError("extra certificate fields")
            row = dict(site=site, roles=list(map(position, (a, b, c))), intent=position(intent),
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
        if any(r.get("site") == "Fixture" for r in rows):
            raise ValueError("synthetic allocation in a node trace")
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


def audited_capture(case, marker, count):
    captures = [
        engine_capture([case], "RETENTION_TRACE", capture_log=True, mode=mode,
                       extra={"RETENTION_AUDIT": "1"})
        for mode in ("on", "off", "open-failure")
    ]
    witnesses = [
        [line.split(marker, 1)[1] for line in capture["log"].splitlines() if marker in line]
        for capture in captures
    ]
    if len(witnesses[0]) != count or witnesses[0] != witnesses[1] or witnesses[0] != witnesses[2]:
        raise ValueError("retention witnesses are incomplete or differ across recorder modes")
    return captures[0]["RETENTION_TRACE"], witnesses[0]


def match_allocations(trace, witness):
    rows = parse(trace)
    events = trace.splitlines()[1:]
    observed = [line.split(maxsplit=1)[1] for row, line in zip(rows, events, strict=True)
                if row["event"] in ("Body", "Certificate")]
    if len(witness) != 637 or observed != witness:
        raise ValueError("allocation capture differs from ordered fixture inputs or return values")
    return rows


def resequence(events):
    return "Retention 3\n" + "".join(f"{i} {line}\n" for i, line in enumerate(events))


def require_rejected(check, variants):
    for trace in variants:
        try:
            check(trace)
        except ValueError:
            continue
        raise AssertionError("accepted an incomplete, reordered or misleading retention capture")


def audit_allocations():
    trace, witness = audited_capture("pool_role_assignments", "RETENTION_ALLOC ", 637)
    matrix = match_allocations(trace, witness)
    allocations(matrix)
    events = [row.split(maxsplit=1)[1] for row in trace.splitlines()[1:]]
    i = next(i for i, row in enumerate(events) if row.startswith("Body Fixture "))
    free = events[i].split()
    if free[2:] != ["-", "-", "-", "-", "false", "0"]:
        raise ValueError("allocator fixture lacks the first all-free case")
    # Either index is legal on its own, but the real allocator returned zero.
    replacement = events[:i] + [" ".join([*free[:-1], "1"])] + events[i+1:]
    swapped = events[:i] + events[i:i+2][::-1] + events[i+2:]
    require_rejected(lambda text: match_allocations(text, witness), map(resequence, (
        events[:-1], events[:i] + events[i+1:], events[:i+1] + events[i:], swapped, replacement,
    )))
    print("Matched all ordered allocation probes across three recorder modes; rejected five controls.")
    return matrix


def slot_witness(fields, ref):
    slot, expected = ref.split(":")
    index = number(slot)
    if index >= 3:
        raise ValueError("invalid retained slot")
    physical, _, body, _, round_, _ = fields[12 + index].split(":")
    if physical != expected:
        raise ValueError("reported reference does not match the physical header")
    return f"{slot}:{physical}:{body}:{round_}"


def match_reproposal(trace, witness):
    rows = parse(trace)
    if [row.split()[0] for row in witness] != ["before", "copy", "after", "restored"]:
        raise ValueError("expected proposal state and immediate physical copy observations")
    before, physical_copy, after, restored = [row.split()[1:] for row in witness]
    if (len(before) != 4 or len(after) != 4 or after != restored
            or before[:2] != ["0", "0"] or after[:2] != ["1", "0"]
            or before[2] != before[3] or before[3] != after[3]):
        raise ValueError("fixture did not retain the original certified proposal")
    old_slot, old_header, old_body, old_round = before[3].split(":")
    new_slot, new_header, new_body, new_round = after[2].split(":")
    if (old_slot == new_slot or old_header == new_header or old_body != new_body
            or (old_round, new_round) != ("0", "1")):
        raise ValueError("fixture did not copy the same body under a distinct signed header")
    if physical_copy != [old_slot, new_slot, "true", "false", old_body, new_body]:
        raise ValueError("physical copy did not clear a previously present header and keep the body")

    observed_before, observed_after, copies, restores = [], [], [], []
    for i, (row, raw) in enumerate(zip(rows, trace.splitlines()[1:], strict=True)):
        fields = raw.split()[2:]
        if row["event"] == "Copy":
            if fields[11] != new_slot:
                raise ValueError("copy probe names a different destination")
            header, _, body, _, _, _ = fields[12 + number(new_slot)].split(":")
            if header != "-" or body != new_body:
                raise ValueError("copy probe disagrees with the retained body or headerless destination")
            copies.append(i)
        if row["event"] == "Restore" and "-" in fields[:2]:
            raise ValueError("restore probe lost a retained proposal")
        if row["event"] in ("Commit", "Restore") and "-" not in fields[:2]:
            state = [fields[9], fields[10], slot_witness(fields, fields[0]), slot_witness(fields, fields[1])]
            if row["event"] == "Restore":
                if state != restored:
                    raise ValueError("restore probe differs from actual recovered proposal references")
                restores.append(i)
            elif state == before:
                observed_before.append(i)
            elif state == after:
                observed_after.append(i)
    if (len(copies) != 1 or len(restores) != 1
            or not any(i < copies[0] for i in observed_before)
            or not any(copies[0] < i < restores[0] for i in observed_after)):
        raise ValueError("missing or reordered commit, copy or restore boundary")
    return rows


def audit_reproposal():
    trace, witness = audited_capture(REPROPOSAL, "RETENTION_LIVE ", 4)
    match_reproposal(trace, witness)
    events = [row.split(maxsplit=1)[1] for row in trace.splitlines()[1:]]
    copy = next(i for i, row in enumerate(events) if row.startswith("Copy "))
    restore = next(i for i, row in enumerate(events) if row.startswith("Restore "))
    wrong_body = events[copy].split()
    slot = 13 + number(wrong_body[12])
    parts = wrong_body[slot].split(":")
    parts[2] = ("0" if parts[2][0] != "0" else "1") + parts[2][1:]
    wrong_body[slot] = ":".join(parts)
    require_rejected(lambda text: match_reproposal(text, witness), map(resequence, (
        events[:copy] + events[copy+1:],
        events[:copy] + [" ".join(wrong_body)] + events[copy+1:],
        events[:restore] + events[restore+1:],
    )))
    missed_clear = witness[1].replace(" true false ", " true true ", 1)
    require_rejected(lambda rows: match_reproposal(trace, rows),
                     [[witness[0], missed_clear, *witness[2:]]])
    print("Matched physical copy and retained proposal identities across three modes; rejected four controls.")


def match_body_writes(trace, witness):
    parse(trace)
    expected_kinds = ["Install", "Write", "Install"] * 3
    if [line.split()[0] for line in witness] != expected_kinds:
        raise ValueError("missing independent body write and install observations")
    actual = []
    for line in trace.splitlines()[1:]:
        _, event, *fields = line.split()
        if event in {"Install", "Write"}:
            slot = fields[11]
            header, _, body, *_ = fields[12 + number(slot)].split(":")
            if (header == "-") != (event == "Write"):
                raise ValueError("unsigned write or authenticated install carried the wrong header state")
            actual.append(f"{event} {slot} {header} {body}")
    if actual != witness:
        raise ValueError("body probes differ from the actual buffered writes or order")


def audit_body_writes():
    trace, witness = audited_capture("paused_proposal_cannot_lend_its_slot_to_an_old_decision",
                                    "RETENTION_STORED ", 9)
    match_body_writes(trace, witness)
    events = [line.split(maxsplit=1)[1] for line in trace.splitlines()[1:]]
    install = next(i for i, line in enumerate(events) if line.startswith("Install "))
    wrong = witness[0].split()
    wrong[2] = "-"
    require_rejected(lambda text: match_body_writes(text, witness),
                     [resequence(events[:install] + events[install+1:])])
    require_rejected(lambda rows: match_body_writes(trace, rows),
                     [[" ".join(wrong), *witness[1:]]])
    print("Matched nine physical buffered writes and installs; rejected two controls.")


def reopen_fields(witness, stage):
    label, *fields = witness.split()
    names = ("height round published current pending intent pending_header pending_body "
             "reserved_header reserved_body votes certificate digest count value proof_round own").split()
    if label != stage or len(fields) != len(names):
        raise ValueError(f"missing or malformed {stage} checkpoint witness")
    return dict(zip(names, fields, strict=True))


def retained_image(row):
    """Project only roles and physical data separately checked from backend bytes."""
    _, _, *f = row.split()
    pending_slot = number(f[2].split(":")[0])
    reserved_slot = number(f[6].split(":")[0])
    region_slot = number(f[5].split(":")[0])
    if pending_slot >= 3 or reserved_slot >= 3 or region_slot >= 4:
        raise ValueError("out-of-range retained role")
    pending_header, _, pending_body, *_ = f[12 + pending_slot].split(":")
    reserved_header, _, reserved_body, *_ = f[12 + reserved_slot].split(":")
    digest, actual, count, votes, kind, value, proof_round, verified = f[15 + region_slot].split(":")
    if digest != actual or verified != "true" or kind != "Decision":
        raise ValueError("retention probe did not observe a complete retained decision proof")
    return dict(height=f[8], round=f[9], published=f[7], current=f[0], pending=f[2], intent=f[6],
                pending_header=pending_header, pending_body=pending_body, reserved_header=reserved_header,
                reserved_body=reserved_body, votes=votes, certificate=f[5], digest=digest, count=count,
                value=value, proof_round=proof_round)


def match_reopen(trace, witness):
    rows = parse(trace)
    raw = trace.splitlines()[1:]
    restores = [i for i, row in enumerate(rows) if row["event"] == "Restore"]
    if len(restores) != 2 or len(witness) != 8:
        raise ValueError("expected two complete reopen and publication observations")
    images = []
    for case, (copied, at) in enumerate(zip(("false", "true"), restores, strict=True)):
        image, opened, saved, effects = witness[4 * case:4 * case + 4]
        image_fields = image.split()
        outcome = effects.split()
        if (len(image_fields) != 3 or image_fields[:2] != ["image", copied]
                or not re.fullmatch(r"[0-9a-f]{64}", image_fields[2])
                or len(outcome) != 4 or outcome[:3] != ["effects", "1", "3"]):
            raise ValueError("missing distinct checkpoint case or wrong recovery effects")
        # The eager store writes once per descriptor commit and once for the
        # single new own vote in this fixture. The latter has no Retention row.
        publications = number(outcome[3]) - number(outcome[1])
        if publications <= 0:
            raise ValueError("recovery made no durable descriptor writes")
        images.append(image_fields[2])
        before = reopen_fields(opened, "opened")
        after = reopen_fields(saved, "published")
        saved_signature = before.pop("own")
        reserved, _ = before["intent"].split(":")
        pending, header = before["pending"].split(":")
        if (before["published"] != "false" or before["current"] != "-" or before["reserved_header"] != "-"
                or reserved == pending or header != before["pending_header"] or saved_signature in ("-", header)
                or before["pending_body"] != before["reserved_body"]
                or before["count"] != "3" or before["votes"] != "3"):
            raise ValueError("checkpoint did not preserve distinct roles and the prior signed header")
        expected_publication = dict(before, published="true", current=f"{reserved}:{saved_signature}",
                                    reserved_header=saved_signature)
        if after.pop("own") != saved_signature or after != expected_publication:
            raise ValueError("reopened publication changed retained evidence or the saved header")
        if retained_image(raw[at]) != before:
            raise ValueError("Restore disagrees with the reopened checkpoint witness")
        observed = []
        for row, line in zip(rows[at + 1:], raw[at + 1:], strict=True):
            if row["event"] != "Commit" or line.split()[9] != "true":
                break
            observed.append(retained_image(line))
        if observed != [after] * publications:
            raise ValueError("publication rows disagree with the durable images or write count")
    if images[0] == images[1]:
        raise ValueError("both reopen cases used the same input bytes")


def match_overlap(trace, witness):
    rows = parse(trace)
    if len(witness) != 2 or witness[1] != "rejected Corrupt":
        raise ValueError("missing corrupt recovery outcome")
    if any(row["event"] == "Restore" for row in rows) or rows[-1]["event"] != "Commit":
        raise ValueError("a corrupt checkpoint produced a recovery observation")
    corrupt = reopen_fields(witness[0], "overlap")
    before = retained_image(trace.splitlines()[-1])
    old_slot, header = before["pending"].split(":")
    reserved, _ = before["intent"].split(":")
    expected = dict(before, pending=f"{reserved}:{header}", pending_header=before["reserved_header"],
                    pending_body=before["reserved_body"])
    if (old_slot == reserved or before["published"] != "false" or before["reserved_header"] != "-"
            or header != before["pending_header"] or corrupt.pop("own") != "-" or corrupt != expected):
        raise ValueError("corrupt witness did not put the retained decision in the unpublished slot")


def audit_reopen():
    trace, witness = audited_capture(REOPEN, "RETENTION_REOPEN ", 8)
    match_reopen(trace, witness)
    events = [line.split(maxsplit=1)[1] for line in trace.splitlines()[1:]]
    restore = next(i for i, row in enumerate(events) if row.startswith("Restore "))
    wrong_proof = events[restore].split()
    index, digest = wrong_proof[6].split(":")
    altered = ("0" if digest[0] != "0" else "1") + digest[1:]
    wrong_proof[6] = f"{index}:{altered}"
    region = 16 + number(index)
    wrong_proof[region] = wrong_proof[region].replace(digest, altered)
    require_rejected(lambda bad: match_reopen(bad, witness), map(resequence, (
        events[:restore] + events[restore + 1:],
        events[:restore + 1] + events[restore:],
        events[:restore] + events[restore:restore + 2][::-1] + events[restore + 2:],
        events[:restore] + [" ".join(wrong_proof)] + events[restore + 1:],
        events[:restore + 1] + events[restore + 2:],
        events[:restore + 2] + events[restore + 1:],
    )))
    corrupt, rejected = audited_capture(OVERLAP, "RETENTION_REOPEN ", 2)
    match_overlap(corrupt, rejected)
    events = [line.split(maxsplit=1)[1] for line in corrupt.splitlines()[1:]]
    require_rejected(lambda bad: match_overlap(bad, rejected),
                     [resequence(events + [events[-1].replace("Commit ", "Restore ", 1)])])
    print("Matched two durable reopen cases and one rejected overlap across three modes; rejected seven controls.")


def controls(matrix, rows):
    for event in ("Body", "Certificate"):
        held = next(r for r in matrix if r["event"] == event and r["roles"][0] and r["result"])
        for label, result in [("occupied", held["roles"][0]), ("false exhaustion", 0)]:
            replay([dict(held, result=result)], f"{event} {label}", "AllocationResults")
    reserved = next(r for r in matrix if r["event"] == "Body" and not r["published"]
                    and r["intent"] and r["intent"] not in r["roles"])
    replay([dict(reserved, result=reserved["intent"])], "Overwrite intent", "AllocationResults")

    # The reserved position must be headerless even if the old proposal
    # had identical bytes. Reinsert that header *before* aliasing any role.
    recoveries = {}
    for r in rows:
        if r["event"] == "Restore" and r["intent"]["slot"] and not r["intent"]["published"]:
            decision = next((c for c in r["certificates"] if c["kind"] == "Decision"), None)
            if decision is None:
                continue
            same = r["intent"]["value"] == r["bodies"][decision["proposal"]-1]["body"]
            recoveries[same] = r, decision
    if len(recoveries) != 2:
        raise ValueError("missing recovery with the same or a different candidate body")
    for same, (restored, pending) in recoveries.items():
        wrong = deepcopy(restored)
        staged = wrong["intent"]["slot"]
        reserved_body = wrong["bodies"][staged-1]
        if reserved_body["header"] or not reserved_body["body"]:
            raise ValueError("expected a body alone while signing is paused")
        old = wrong["bodies"][pending["proposal"]-1]
        reserved_body.update(old, body=reserved_body["body"])
        replay([wrong], f"Old header in reservation (same bytes={same})", "RetainedReferences")
        ref = next(r for r in wrong["proposals"] if r["kind"] == "Decision")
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
    for field, index, key in [("bodies", live-1, "header"), ("bodies", staged-1, "body"),
                              ("regions", pending["slot"]-1, "rows"),
                              ("regions", pending["slot"]-1, "round"),
                              ("regions", pending["slot"]-1, "recomputed")]:
        wrong = deepcopy(restored)
        wrong[field][index][key] += 1
        replay([wrong], f"Changed {field}[{index}].{key}", "RetainedReferences")

    # A retired pair has no reference or certificate to catch a mismatch.
    retired = next(r for r in rows if r["event"] == "Commit" and not r["proposals"]
                   and not r["intent"]["slot"] and any(b["header"] for b in r["bodies"]))
    for field in ("body", "height", "signed"):
        wrong = deepcopy(retired)
        unused = next(b for b in wrong["bodies"] if b["header"])
        unused[field] = False if field == "signed" else unused[field] + 1
        replay([wrong], f"Unused slot with changed {field}", "RetainedReferences")

    # A matching header left after copy would form a valid pair by itself.
    # The write boundary must nevertheless show a body without a header.
    copied = deepcopy(next(r for r in rows if r["event"] == "Copy"))
    old = next(p for p in copied["proposals"] if p["kind"] == "Polka")
    copied["bodies"][copied["written"]-1] = copied["bodies"][old["slot"]-1].copy()
    replay([copied], "Copy kept the previous round's header", "RetainedReferences")

    both = deepcopy(next(r for r in rows if r["event"] == "Commit" and r["validRound"]
                         and r["validRound"] != r["round"]
                         and {p["kind"] for p in r["proposals"]} == {"Current", "Polka"}))
    old = next(p for p in both["proposals"] if p["kind"] == "Polka")
    current = next(p for p in both["proposals"] if p["kind"] == "Current")
    if both["bodies"][current["slot"]-1]["body"] != both["bodies"][old["slot"]-1]["body"]:
        raise ValueError("expected an identical block re-proposed in a later round")
    old.update(slot=current["slot"], header=current["header"])
    next(c for c in both["certificates"] if c["kind"] == "Polka")["proposal"] = current["slot"]
    replay([both], "Same block with a different certified round", "RetainedReferences")


def engines():
    matrix = audit_allocations()
    replay(matrix, "Tenderlink allocation cases")
    audit_reproposal()
    audit_body_writes()
    audit_reopen()
    rows = parse(engine_capture(ENGINE, "RETENTION_TRACE")["RETENTION_TRACE"])
    if not {"Write", "Copy", "Install", "Commit", "Restore"} <= {r["event"] for r in rows}:
        raise ValueError("missing proposal write, publication or recovery observation")
    sites = {r["site"] for r in rows if r["event"] == "Body"}
    if not {"Candidate", "Current", "Decision"} <= sites:
        raise ValueError("missing a live allocation site")
    artificial = parse(engine_capture(["full_body_pool_stops_before_writing"],
                                      "RETENTION_TRACE")["RETENTION_TRACE"])
    exhausted = [r for r in artificial if r.get("site") == "Candidate" and not r["result"]]
    if len(exhausted) != 1:
        raise ValueError("missing forced exhaustion at the proposal API")
    replay(exhausted, "Synthetic full pool violates the honest caller guard", "LiveAllocations")
    if not any(len({p["slot"] for p in r["proposals"]}) < len(r["proposals"])
               for r in rows if r.get("proposals")):
        raise ValueError("missing shared proposal")
    replay(rows, "Tenderlink proposals and recovery")
    controls(matrix, rows)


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
