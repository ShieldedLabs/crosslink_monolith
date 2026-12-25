"""Audit FC-S021 restart scenes against the node harness."""

from hashlib import file_digest
import json
import os
from pathlib import Path
import re
import subprocess

from checks import ROOT, cargo
from citations.history_check import H, check, root
from verify import fingerprint, version


def observations(directory, test):
    """Read the harness's actual verdicts, including the input to each admission."""
    log = (directory / "node.log").read_text(encoding="utf-8")
    restarts = re.findall(r"^RESTART at instruction (\d+): exiting$", log, re.MULTILINE)
    repeat = test.endswith("repeat_the_parents_certificate")
    if len(restarts) != (0 if repeat else 1) or log.count("Test done, shutting down") != 1:
        raise ValueError("missing node completion or unexpected restart boundary")
    restart = int(restarts[0]) if restarts else None
    timing = (directory / "instructions.jsonl").read_text(encoding="utf-8").splitlines()
    if len(timing) < 2:
        raise ValueError("missing instruction results")
    *events, end = map(json.loads, timing)
    if end.get("type") != "test" or end.get("test") != test or end.get("passed") is not True:
        raise ValueError("missing successful harness completion")
    expected = list(range(events[-1]["index"] + 1))
    if restart is not None:
        expected.remove(restart)
    if (expected != [event["index"] for event in events]
            or any(event["type"] != "instr" or event["test"] != test or event["failed"]
                   for event in events)):
        raise ValueError("incomplete or failed instruction results")
    fields = ("index", "kind", "accepted", "should_fail", "height", "message", "audit_input")
    return restart, [{key: event.get(key) for key in fields} for event in events]


def actual_tip(event):
    actual = event["message"].split("actually ", 1)[1]
    hashes = re.findall(r"[a-f0-9]{64}", actual)
    if len(hashes) != 1 or event["accepted"] is not True:
        raise ValueError("missing actual tip observation")
    return hashes[0]


def bft_row(data):
    return ("BFT", str(data["height"]), data["hash"], data["predecessor"], data["root"])


def decided_rows(event):
    blocks = event["audit_input"]["decided"]
    length = len(blocks)
    if (event["accepted"] is not True
            or event["message"] != f"PoS chain length: expected {length}, actually {length}"):
        raise ValueError("BFT state read differs from the instruction result")
    return [bft_row(block) for block in blocks]


def mined_rows(delivery, observed, parent, certificate):
    mined = actual_tip(observed)
    if (delivery["accepted"] is not True
            or not delivery["message"].startswith(f"LOAD_POW from the template {mined} @ ")):
        raise ValueError("mining verdict differs from the observed PoW tip")
    # The returned block hash binds the commitment. The instruction reports
    # the hash rather than exporting the header a second time.
    return [("PoW", str(int(parent[1]) + 1), mined, parent[2], certificate, None)] * 2


def repeat_rows(events, admitted, bft, certificate):
    cited = [row for row in admitted.values() if row[4] != "-"]
    if len(bft) != 2 or len(cited) != 2:
        raise ValueError("missing TFC or repeated certificate")
    first, repeat = cited
    if repeat[3] != first[2] or repeat[4] != first[4] or repeat[4] != certificate:
        raise ValueError("repeat does not carry the parent's exact certificate")
    rejected = [event["audit_input"] for event in events
                if event["kind"] == "LOAD_POW" and event["should_fail"]]
    if len(rejected) != 2:
        raise ValueError("missing signer substitution or omitted-root refusal")
    switched, omitted = rejected
    if (switched["parent"] != first[2] or omitted["parent"] != first[2]
            or switched["certificate"] == certificate
            or switched["certificate"].rsplit(":", 1)[0] != certificate.rsplit(":", 1)[0]
            or omitted["certificate"] != certificate or omitted["commitment"] == repeat[5]):
        raise ValueError("rejected inputs do not exercise the two repeat variants")
    tip, delivery, mined = events[-3:]
    if [e["kind"] for e in (tip, delivery, mined)] != ["EXPECT_POW_TIP", "LOAD_POW", "EXPECT_POW_TIP"]:
        raise ValueError("missing repeat and mined-tip reads")
    if actual_tip(tip) != repeat[2]:
        raise ValueError("the exact repeat did not become best")
    return mined_rows(delivery, mined, repeat, certificate)


def expected_rows(readout, genesis, *, skip=False):
    """Build the ordered probe projection from admitted inputs and read results."""
    restart, events = readout
    if restart is None:
        before, after = events, []
    else:
        before = [e for e in events if e["index"] < restart]
        after = [e for e in events if e["index"] > restart]
    admitted = {}
    last_certificate = None
    bft = []
    proposal = None
    cited_heights = []
    expected = [("Restore", genesis, "0")] * 2
    for event in before:
        kind, verdict = event["kind"], event["accepted"]
        if skip and kind == "BFT_RECV_PROPOSAL":
            if verdict is not True or proposal is not None:
                raise ValueError("expected exactly one delivered live proposal")
            proposal = bft_row(event["audit_input"])
        if kind == "EXPECT_POS_CHAIN_LENGTH":
            decided = decided_rows(event)
            if skip and not bft:
                if (len(decided) != 2 or decided[0][1] != "0" or decided[1][1] != "1"
                        or decided[0][3:] != ("-", root("BFT", ())) or decided[1] != proposal
                        or decided[1][3].split(":")[0] != decided[0][2]):
                    raise ValueError("live decision does not extend the observed genesis")
                bft.extend(decided)
                expected.extend(decided)
            elif decided != bft:
                raise ValueError("BFT read differs from accepted decisions")
        if kind not in ("LOAD_POW", "LOAD_POS"):
            continue
        if verdict == event["should_fail"] or verdict is None:
            raise ValueError("admission result disagrees with the scene")
        data = event["audit_input"]
        if restart is None and kind == "LOAD_POW" and data is None and event is events[-2]:
            continue  # The template block is projected from its actual verdict and tip read.
        if not verdict:
            continue
        if kind == "LOAD_POW":
            row = ("PoW", str(event["height"]), data["hash"], data["parent"],
                   data["certificate"], data["commitment"])
            if data["hash"] in admitted:
                raise ValueError("fixture accepted one PoW block twice")
            admitted[data["hash"]] = row
            if data["certificate"] != "-":
                cited_heights.append(data["certificate"].split(":")[1])
            # The activation-reserved block at height one has no ZIP 244
            # opening. Later blocks are checked in preflight and at admission.
            if event["height"] > 1:
                expected.extend([row, row])
        else:
            if not bft:
                genesis_tfc = data["predecessor"].split(":")[0]
                bft.append(("BFT", "0", genesis_tfc, "-", root("BFT", ())))
                expected.append(bft[-1])
            bft.append(bft_row(data))
            expected.append(bft[-1])
            last_certificate = data["certificate"]

    if restart is None:
        return (expected + repeat_rows(events, admitted, bft, last_certificate),)

    before_fin = [e for e in before if e["kind"] == "EXPECT_FINALIZED_TIP"]
    if len(before_fin) != 1 or len(bft) != 3:
        raise ValueError("missing initial branch and BFT decisions")
    if skip and (cited_heights != ["0", "2"] or bft[2][3].split(":")[0] != bft[1][2]):
        raise ValueError("expected BFT to retain the predecessor that PoW skipped")
    final = actual_tip(before_fin[0])
    restart_checks = ["EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP", "EXPECT_POS_CHAIN_LENGTH"]
    if not skip:
        restart_checks.extend(["LOAD_POW", "EXPECT_POW_TIP"])
    if [e["kind"] for e in after] != restart_checks:
        raise ValueError("missing post-restart state checks")
    tip = actual_tip(after[0])
    if actual_tip(after[1]) != final or decided_rows(after[2]) != bft:
        raise ValueError("unexpected restored branch or decided chain")
    if skip:
        best = [e for e in before if e["kind"] == "EXPECT_POW_TIP"]
        if len(best) != 1 or actual_tip(best[0]) != tip or admitted[final][4] != "-":
            raise ValueError("restart changed the skipped-citation tip or its empty anchor")
    reopened = [("Restore", final, "0" if skip else "1")]
    descendants = []
    parent = tip
    while parent != final and parent in admitted and len(descendants) < len(admitted):
        row = admitted[parent]
        descendants.append(row)
        parent = row[3]
    if parent != final or not descendants:
        raise ValueError("no retained descendants at restart")
    reopened.extend(reversed(descendants))
    reopened.extend(bft)
    if skip:
        return expected, reopened
    reopened.extend(mined_rows(after[3], after[4], admitted[tip], last_certificate))
    return expected, reopened


def check_certificate(fields, leaf):
    pointer, keys, signatures, positions = fields
    if pointer == "-":
        if any(value != "-" for value in (*fields, leaf)):
            raise ValueError("unexpected evidence for a null certificate")
        return
    raw = bytes.fromhex(leaf)
    vote, bitmap, signature_digest = raw[:44], raw[44:60], raw[76:]
    # The 128-seat certificate bitmap occupies the first half of the leaf's
    # 32-byte field. The remaining bytes are padding.
    if len(raw) != 108 or any(raw[60:76]):
        raise ValueError("invalid certificate leaf")
    signers = [str(8 * index + bit) for index, byte in enumerate(bitmap)
               for bit in range(8) if byte & (1 << bit)]
    key_digest = H(b"ZcashCLFatPtrKey", bitmap)
    pointer_digest = H(b"ZcashCLFatPtrCmt", vote, key_digest, signature_digest).hex()
    height = int.from_bytes(vote[32:40], "little")
    round_number = int.from_bytes(vote[40:44], "little") & 0x7fff_ffff
    expected = f"{vote[:32].hex()}:{height}:{round_number}:{pointer_digest}"
    if (pointer != expected or keys != key_digest.hex() or signatures != signature_digest.hex()
            or positions != (",".join(signers) or "-")):
        raise ValueError("certificate fields do not describe the recorded leaf")


def check_audit(rows, readout, genesis, *, skip=False):
    expected_lives = expected_rows(readout, genesis, skip=skip)
    if (rows.count("PointerHistory 1\n") != len(expected_lives)
            or not rows.startswith("PointerHistory 1\n") or not rows.endswith("\n")):
        raise ValueError("incomplete recorder lifetimes")
    observed_lives = rows.split("PointerHistory 1\n")[1:]
    for life, expected in zip(observed_lives, expected_lives, strict=True):
        lines = life.splitlines()
        if len(lines) != len(expected):
            raise ValueError(f"expected {len(expected)} history rows, saw {len(lines)}")
        for number, (line, want) in enumerate(zip(lines, expected, strict=True), 1):
            f = line.split()
            if f[0] == "PoW":
                got = (*f[:5], f[13] if want[-1] is not None else None)
                check_certificate(f[4:8], f[9])
                if number > 1 and want == expected[number - 2] and line != lines[number - 2]:
                    raise ValueError("PoW preflight and admission disagree")
            elif f[0] == "BFT":
                got = (*f[:3], f[5], f[12])
                check_certificate(f[5:9], f[10])
            else:
                got = tuple(f[:3])
            if got != want:
                raise ValueError(f"history row {number} differs from the ordered harness evidence")
    return check(rows, genesis=genesis)


def controls(rows, readout, genesis, *, skip=False):
    lines = rows.splitlines()
    first = next(index for index, line in enumerate(lines) if line.startswith("PoW "))
    variants = {
        "missing PoW pair": lines[:first] + lines[first + 2:],
        "extra PoW row": lines[:first] + [lines[first]] + lines[first:],
    }
    if readout[0] is None:
        repeat = len(lines) - 4
        mined = repeat + 2
        altered = lines[repeat].split()
        altered[8] = "2"
        variants.update({
            "reordered repeat and mined descendant": lines[:repeat] + lines[mined:] + lines[repeat:mined],
            "extra leaf on exact repeat": lines[:repeat] + [" ".join(altered)] * 2 + lines[mined:],
        })
    elif skip:
        live = next(i for i, line in enumerate(lines) if line.startswith("BFT 1 "))
        restarted = lines.index("PointerHistory 1", 1)
        # The first two rows after the header are the restored frontier and
        # the first replayed PoW opening.
        restore = restarted + 1
        cited = next(i for i, line in enumerate(lines[:restarted])
                     if line.startswith("PoW ") and line.split()[4].split(":")[1:2] == ["2"])
        backfilled = lines[cited].split()
        backfilled[4] = lines[live + 1].split()[5]
        variants.update({
            "missing live decision": lines[:live] + lines[live + 1:],
            "reordered BFT decisions": lines[:live] + [lines[live + 1], lines[live]] + lines[live + 2:],
            "substituted skipped certificate": lines[:cited] + [" ".join(backfilled)] * 2 + lines[cited + 2:],
            "late restored frontier": lines[:restore] + [lines[restore + 1], lines[restore]] + lines[restore + 2:],
        })
    else:
        variants.update(sibling_controls(lines))
    for label, changed in variants.items():
        try:
            check_audit("\n".join(changed) + "\n", readout, genesis, skip=skip)
        except ValueError:
            print(label, "rejected", flush=True)
        else:
            raise AssertionError(label + " passed")


def sibling_controls(lines):
    siblings = [i for i, line in enumerate(lines) if line.startswith("PoW 1022 ")]
    assert len(siblings) == 4 and siblings == list(range(siblings[0], siblings[0] + 4))
    left = siblings[0]
    misleading = lines[left].split()
    identity = misleading[4].split(":")
    identity[-1] = "0" * 64
    misleading[4] = ":".join(identity)
    restore = next(i for i, line in enumerate(lines) if line.startswith("Restore ")
                   and line.split()[2] == "1")
    first_sibling = lines[left].split()
    wrong_branch = " ".join(("Restore", first_sibling[2], *first_sibling[8:11]))
    return {
        "reordered siblings": lines[:left] + lines[left + 2:left + 4] + lines[left:left + 2] + lines[left + 4:],
        "misleading certificate": lines[:left] + [" ".join(misleading)] * 2 + lines[left + 2:],
        "wrong restored branch": lines[:restore] + [wrong_branch] + lines[restore + 1:],
    }


def run_audit(name, genesis, destination, *, skip=False, citation_channels=()):
    destination = destination.absolute()
    destination.mkdir(parents=True, exist_ok=False)
    test = "crosslink_" + name
    digest = fingerprint()
    build = destination / "build.jsonl"
    with build.open("x", encoding="utf-8") as log:
        subprocess.run(cargo("test", "-p", "zebrad", "--test", "crosslink",
                             "--no-run", "--message-format=json"),
                       cwd=ROOT / "zebra-crosslink", stdout=log, stderr=subprocess.STDOUT,
                       check=True, timeout=900)
    binaries = set()
    for line in build.read_text(encoding="utf-8").splitlines():
        if line.startswith("{"):
            row = json.loads(line)
            if (row.get("reason") == "compiler-artifact" and row.get("executable")
                    and row["target"]["name"] == "crosslink" and row["target"]["kind"] == ["test"]):
                binaries.add(Path(row["executable"]))
    if len(binaries) != 1:
        raise ValueError("expected one built crosslink test binary")
    binary = binaries.pop()

    def binary_digest():
        with binary.open("rb") as stream:
            return file_digest(stream, "sha256").hexdigest()

    binary_sha = binary_digest()
    first = None
    modes = ("on", "off", "failed-open")
    for mode in modes:
        directory = destination / mode
        directory.mkdir()
        trace = directory / "history.trace"
        env = {key: value for key, value in os.environ.items()
               if not key.endswith(("_TRACE", "_TRACE_DECISIONS"))}
        env.update(CROSSLINK_POINTER_HISTORY_AUDIT="1",
                   CROSSLINK_TEST_TIMINGS=str(directory / "instructions.jsonl"))
        if mode != "off":
            env["FP_HISTORY_TRACE"] = str(trace)
            env.update({channel: str(directory / channel) for channel in citation_channels})
        if mode == "failed-open":
            trace.mkdir()
            for channel in citation_channels:
                (directory / channel).mkdir()
        print("Running history audit with recorder", mode, flush=True)
        with (directory / "node.log").open("x", encoding="utf-8") as log:
            subprocess.run([str(binary), "--exact", test, "--nocapture"],
                           cwd=ROOT / "zebra-crosslink/zebrad", env=env, stdout=log,
                           stderr=subprocess.STDOUT, check=True, timeout=360)
        observed = observations(directory, test)
        if mode == "on":
            first = observed
            rows = trace.read_text(encoding="utf-8")
            matched = check_audit(rows, first, genesis, skip=skip)
            print(matched, "matched history observations", flush=True)
            controls(rows, first, genesis, skip=skip)
        elif observed != first:
            raise ValueError(f"independent results changed with recorder {mode}")
        if mode == "failed-open":
            log = (directory / "node.log").read_text(encoding="utf-8")
            channels = ["FP_HISTORY_TRACE"]
            if "CITATION_TRACE" in citation_channels:
                channels.append("CITATION_TRACE")
            for channel in channels:
                failures = [line for line in log.splitlines() if 'message="cannot open trace"' in line
                            and re.search(rf'\bkey="?{channel}"?(?=\s|$)', line)]
                if len(failures) != (1 if observed[0] is None else 2):
                    raise ValueError(f"expected {channel} open failure in every node lifetime")

    if digest != fingerprint() or binary_sha != binary_digest():
        raise ValueError("source or test binary changed during the audit")
    manifest = {"head": version("git", "rev-parse", "HEAD"), "source_digest": digest,
                "binary_sha256": binary_sha, "modes": modes,
                "channels": ["FP_HISTORY_TRACE", *citation_channels]}
    (destination / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print("Pointer-history probe audit passed in all three recorder modes.", flush=True)
    return rows, matched
