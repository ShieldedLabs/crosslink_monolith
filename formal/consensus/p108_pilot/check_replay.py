"""Compare one fixed real-engine script with production tracing on and off.

This is a component replay: no live networking and only public fixture inputs.
The captures contain public fixture signatures, never private signing keys.
"""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
TENDERLINK = ROOT / "tenderlink"
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parent / "choices"))
from checks import cargo, expect
from replay import check as check_choice, project as project_choices
from check_signer_trace import parse as parse_signatures

TEST = "engine::tests::refinement_pilot_replay::canonical_replay_capture_is_independent_of_tracing"
# Pin the active engine, fixture, probes and locked build inputs for this capture.
# This is source freshness evidence, not a hermetic build attestation.
SOURCES = sorted({
    "tenderlink/src/lib.rs", "tenderlink/src/engine.rs", "tenderlink/Cargo.toml",
    "tenderlink/Cargo.lock", "zebra-crosslink/network-trace/Cargo.toml",
    "formal/consensus/checks.py", "formal/tools/verify.py",
    "formal/consensus/p108_pilot/check_replay.py",
    "formal/consensus/p108_pilot/check_signer_trace.py",
    "formal/consensus/choices/replay.py", "formal/consensus/choices/ChoiceReplay.tla",
    "formal/consensus/choices/TL7Replay.cfg", "formal/consensus/choices/TL12Replay.cfg",
    "formal/consensus/spec/Choices.tla", "formal/consensus/spec/Voting.tla",
    *[str(p.relative_to(ROOT)) for folder in
      (ROOT / "tenderlink/src/engine", ROOT / "zebra-crosslink/network-trace/src")
      for p in folder.rglob("*.rs")],
    *[str(p.relative_to(ROOT)) for p in HERE.glob("*.rs")],
    *[str(p.relative_to(ROOT)) for p in HERE.glob("*.py")],
})



def coverage(data):
    """Check independent non-vacuity/completeness counts for this fixed script.

    State and wire payloads remain opaque here; the Rust fixture round-trips
    every encoded frame. The independent choice replay checks decisions.
    """
    counts, modes = Counter(), Counter()
    rows, decisions, decision_summaries, permits, publications = [], [], [], [], []
    known = {0, 0x10, 0x20, 0x21, 0x30, 0x31, 0x40, 0x41, 0x42,
             0x50, 0x51, 0x60, 0x61, 0x62, 0x63, 0x64}
    at = 0
    while at < len(data):
        if len(data) - at < 9:
            raise ValueError("truncated capture record")
        kind = data[at]
        size = int.from_bytes(data[at + 1:at + 9], "little")
        at += 9
        if kind not in known or size > len(data) - at:
            raise ValueError("unknown or incomplete capture record")
        payload = data[at:at + size]
        at += size
        rows.append((kind, payload))
        if not counts and (kind != 0 or payload != b"P108 component replay v5: three emission modes"):
            raise ValueError("missing capture version")
        counts[kind] += 1
        if kind == 0x61:
            if len(payload) < 4 or payload[0] not in (0, 1, 2):
                raise ValueError("missing emission-mode state")
            modes[payload[0]] += 1
        if kind == 0x64 and (len(payload) != 4 or any(b not in (0, 1) for b in payload)):
            raise ValueError("malformed store-state flags")
        if kind == 0x20:
            if len(payload) != 1 or payload[0] > 2:
                raise ValueError("malformed signer permit")
            permits.append(payload[0])
        if kind == 0x21 and payload:
            raise ValueError("malformed signer completion")
        if kind == 0x31:
            if len(payload) != 33 or payload[0] not in (1, 2):
                raise ValueError("malformed published signature")
            publications.append(("V" if payload[0] == 1 else "C", payload[1:].hex()))
        if kind == 0x50:
            if len(payload) <= 8:
                raise ValueError("incomplete decision callback")
            decisions.append(int.from_bytes(payload[:8], "little"))
        if kind == 0x51:
            if len(payload) < 49 or len(payload) != 49 + 4 * payload[48]:
                raise ValueError("malformed decision callback summary")
            signers = [int.from_bytes(payload[i:i + 4], "little")
                       for i in range(49, len(payload), 4)]
            if not signers or len(signers) != len(set(signers)):
                raise ValueError("missing or repeated decision signer")
            decision_summaries.append((int.from_bytes(payload[:8], "little"),
                                       int.from_bytes(payload[8:16], "little"),
                                       payload[16:48].hex(), signers))
    # Fixed-script contract: ten snapshots and eight vote rows per snapshot.
    # These counts intentionally require review when the fixture's effects change.
    snapshots = sum(modes.values())
    expected = {0: 1, 0x10: 27, 0x20: 9, 0x21: 9, 0x30: 12, 0x42: 3,
                0x31: 9, 0x50: 3, 0x51: 3, 0x60: 30, 0x61: 30, 0x62: 240, 0x63: 3, 0x64: 30}
    if dict(modes) != {0: 10, 1: 10, 2: 10} or dict(counts) != expected:
        raise ValueError("incomplete or unexpected fixed-script capture coverage")
    if permits != [0, 1, 2] * 3 or decisions != [4] * 3:
        raise ValueError("wrong signer or decision callback sequence")
    if [row[0] for row in decision_summaries] != decisions:
        raise ValueError("decision summary differs from callback height")
    mode_index = snapshots_in_mode = decisions_in_mode = 0
    for i, (kind, _) in enumerate(rows):
        if kind == 0x20 and (i + 1 == len(rows) or rows[i + 1][0] != 0x21):
            raise ValueError("signer call lacks immediate completion")
        if kind == 0x60:
            group = [row[0] for row in rows[i:i + 11]]
            if group != [0x60, 0x64, 0x61, *([0x62] * 8)]:
                raise ValueError("incomplete or reordered state snapshot")
        if kind == 0x61:
            if mode_index >= 3 or rows[i][1][0] != mode_index:
                raise ValueError("snapshot belongs to the wrong emission mode")
            snapshots_in_mode += 1
        if kind == 0x50:
            # A decision must be published from the replacement immediately
            # before the callback; its summary and successor snapshot follow.
            if (i == 0 or i + 2 >= len(rows)
                    or [rows[j][0] for j in (i - 1, i + 1, i + 2)]
                    != [0x10, 0x51, 0x60]
                    or rows[i - 1][1] != rows[i + 2][1]):
                raise ValueError("decision precedes persistence or lacks successor state")
            decisions_in_mode += 1
        if kind == 0x63:
            # A footer closes a whole mode, including its decision and all ten
            # snapshots. The next mode starts with boot persistence.
            if (mode_index >= 3 or snapshots_in_mode != 10 or decisions_in_mode != 1
                    or (rows[i + 1][0] if i + 1 < len(rows) else None)
                    != (0x10 if mode_index < 2 else None)):
                raise ValueError("final backend image precedes the complete mode script")
            installed = next((v for k, v in reversed(rows[:i]) if k == 0x10), None)
            working = next((v for k, v in reversed(rows[:i]) if k == 0x60), None)
            if rows[i][1] != installed or rows[i][1] != working:
                raise ValueError("final backend image differs from installed successor")
            mode_index += 1
            snapshots_in_mode = decisions_in_mode = 0
    if mode_index != 3:
        raise ValueError("missing emission-mode footer")
    return dict(snapshots=snapshots, modes=dict(modes),
                records={hex(k): v for k, v in sorted(counts.items())},
                decision_heights=decisions, decision_summaries=decision_summaries,
                signer_kinds=permits,
                published_signatures=publications)


def trace_correspondence(choice, signing, capture):
    """Require actual probe rows to match independent callback and signature counts."""
    observed = project_choices(choice)
    if {rule: len(rows) for rule, rows in observed.items()} != {3: 3, 7: 3, 12: 3}:
        raise ValueError("incomplete voting, lock or decision probe coverage")
    details = coverage(capture)
    if [row["height"] for row in observed[12]] != details["decision_heights"]:
        raise ValueError("decision probes disagree with actual callback heights")
    probe_decisions = []
    for line in choice.splitlines()[1:]:
        if not line.startswith("Decide "):
            continue
        action, height, round_, _, _, _, package = line.split()
        proposal, certificate, votes = package.split("/", 2)
        body = proposal.rsplit(":", 2)[1]
        phase, cert_round, cert_value = certificate.split(":")
        if action != "Decide" or phase != "C" or int(round_) != int(cert_round) or body != cert_value:
            raise ValueError("decision probe has inconsistent package fields")
        signers = [int(vote.split(":")[3]) for vote in votes.split(",")]
        probe_decisions.append((int(height), int(round_), body, signers))
    if probe_decisions != [tuple(row) for row in details["decision_summaries"]]:
        raise ValueError("decision probe disagrees with actual callback package")
    signatures = parse_signatures(signing, expected=6)
    if [row["vote"]["phase"] for row in signatures] != ["V", "C"] * 3:
        raise ValueError("signing probe order differs from actual permit sequence")
    if [kind for kind in details["signer_kinds"] if kind != 0] != [1, 2] * 3:
        raise ValueError("actual permits differ from signing probes")
    choice_counts = Counter(line.split()[0] for line in choice.splitlines()[1:])
    signing_counts = Counter(line.split()[0] for line in signing.splitlines()[1:])
    if choice_counts != {"Change": 18, "Signed": 9, "Host": 3, "Decide": 3}:
        raise ValueError("choice probes do not cover every fixed-script transition")
    if signing_counts != {"Persist": 27, "Publish": 9, "Call": 6, "Signed": 6}:
        raise ValueError("signing probes do not cover the actual backend and signer effects")
    published = []
    for line in signing.splitlines()[1:]:
        if not line.startswith("Publish "):
            continue
        token, digest = line.removeprefix("Publish ").rsplit(":", 1)
        fields = token.split(":")
        if len(fields) != 5 or fields[2] not in ("V", "C") or len(digest) != 64:
            raise ValueError("malformed publish probe")
        published.append((fields[2], digest))
    if published != details["published_signatures"]:
        raise ValueError("published signature probes differ from actual wire sends")
    for rule in (7, 12):
        expect(check_choice(rule, observed[rule]), f"P108 Rule {rule} replay", states=3)
    return dict(choice_rows={str(rule): len(rows) for rule, rows in observed.items()},
                signed_votes=len(signatures), decisions=len(observed[12]))


def without_last(text, prefix):
    lines = text.splitlines(keepends=True)
    matches = [i for i, line in enumerate(lines) if line.startswith(prefix)]
    if not matches:
        raise ValueError(f"no {prefix.strip()} probe to mutate")
    del lines[matches[-1]]
    return "".join(lines)


def tamper_last_publication(text):
    lines = text.splitlines(keepends=True)
    matches = [i for i, line in enumerate(lines) if line.startswith("Publish ")]
    if not matches:
        raise ValueError("no publication probe to mutate")
    i = matches[-1]
    head, digest = lines[i].rstrip("\n").rsplit(":", 1)
    lines[i] = f"{head}:{'0' if digest[0] != '0' else '1'}{digest[1:]}\n"
    return "".join(lines)


def tamper_last_decision_summary(data):
    """Alter one actual callback value without changing record count or framing."""
    altered = bytearray(data)
    offsets = []
    at = 0
    while at < len(altered):
        kind = altered[at]
        size = int.from_bytes(altered[at + 1:at + 9], "little")
        at += 9
        if kind == 0x51:
            offsets.append(at)
        at += size
    if not offsets:
        raise ValueError("missing decision callback summary to mutate")
    altered[offsets[-1] + 16] ^= 1
    return bytes(altered)


def fingerprints():
    return {p: hashlib.sha256((ROOT / p).read_bytes()).hexdigest() for p in SOURCES}


def run(output):
    before = fingerprints()
    env = {k: v for k, v in os.environ.items()
           if not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
    env.pop("P108_TRACE_CASE", None)
    build = subprocess.run(cargo("test", "--lib", "--no-run", "--message-format=json", cwd=TENDERLINK),
                           cwd=TENDERLINK, env=env, text=True,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=600)
    (output / "build.log").write_text(build.stdout)
    if build.returncode:
        raise ValueError(f"test build failed; see {output / 'build.log'}")
    executables = set()
    for line in build.stdout.splitlines():
        try:
            row = json.loads(line)
        except ValueError:
            continue
        if (row.get("reason") == "compiler-artifact"
                and row.get("target", {}).get("name") == "tenderlink"
                and row.get("executable")):
            executables.add(row["executable"])
    if len(executables) != 1:
        raise ValueError("could not identify exactly one Tenderlink test executable")
    binary, = executables
    captures = []
    for name, enabled in (("tracing-off", False), ("tracing-off-repeat", False),
                          ("tracing-on", True), ("trace-open-failed", False)):
        child_env = dict(env, P108_CAPTURE=str(output / f"{name}.bin"))
        if enabled:
            child_env.update(CHOICE_TRACE=str(output / "choice.trace"),
                             SIGNING_TRACE=str(output / "signing.trace"))
        elif name == "trace-open-failed":
            # A directory is not a trace file. Production must continue when
            # the recorder cannot open either stream.
            for probe in ("unopenable-choice", "unopenable-signing"):
                (output / probe).mkdir(exist_ok=True)
            child_env.update(CHOICE_TRACE=str(output / "unopenable-choice"),
                             SIGNING_TRACE=str(output / "unopenable-signing"))
        result = subprocess.run([binary, "--exact", TEST, "--test-threads=1", "--nocapture"],
                                cwd=TENDERLINK, env=child_env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        (output / f"{name}.log").write_text(result.stdout)
        if result.returncode or "1 passed; 0 failed;" not in result.stdout:
            raise ValueError(f"{name} did not execute and pass exactly once")
        captures.append((output / f"{name}.bin").read_bytes())
        coverage(captures[-1])
    if not captures[0] or any(capture != captures[0] for capture in captures[1:]):
        raise ValueError("replay or tracing changed the captured state or ordered effects")
    for trace in ("choice.trace", "signing.trace"):
        if not (output / trace).is_file() or not (output / trace).stat().st_size:
            raise ValueError(f"missing enabled production trace: {trace}")
    choice = (output / "choice.trace").read_text()
    signing = (output / "signing.trace").read_text()
    correspondence = trace_correspondence(choice, signing, captures[2])
    for label, altered_choice, altered_signing, altered_capture in (
        ("missing decision probe", without_last(choice, "Decide "), signing, captures[2]),
        ("missing signed-vote probe", choice, without_last(signing, "Signed "), captures[2]),
        ("missing publication probe", choice, without_last(signing, "Publish "), captures[2]),
        ("altered publication digest", choice, tamper_last_publication(signing), captures[2]),
        ("altered decision callback", choice, signing,
         tamper_last_decision_summary(captures[2])),
    ):
        try:
            trace_correspondence(altered_choice, altered_signing, altered_capture)
        except ValueError:
            pass
        else:
            raise ValueError(f"negative control passed: {label}")
    if fingerprints() != before:
        raise ValueError("source changed during replay; evidence is inconclusive")
    summary = dict(equal=True, coverage=coverage(captures[0]), canonical_bytes=len(captures[0]),
                   trace_correspondence=correspondence,
                   mutation_controls=["missing decision probe", "missing signed-vote probe",
                                      "missing publication probe", "altered publication digest",
                                      "altered decision callback"],
                   capture_sha256=hashlib.sha256(captures[0]).hexdigest(),
                   source_sha256=before, scope="fixed component script, not production runtime replay",
                   requested_toolchain=env.get("RUSTUP_TOOLCHAIN"),
                   cargo_profile=env.get("FORMAL_CARGO_PROFILE", "dev"))
    (output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"Tracing on/off match: {len(captures[0])} canonical bytes.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="retain captures in a new or empty directory")
    args = parser.parse_args()
    if not shutil.which("cargo"):
        parser.error("missing dependency: Cargo")
    try:
        if args.output:
            output = args.output.resolve()
            output.mkdir(parents=True, exist_ok=True)
            if any(output.iterdir()):
                raise ValueError("use an empty output directory to preserve existing evidence")
            run(output)
            print(output)
        else:
            with tempfile.TemporaryDirectory(prefix="p108-replay-") as tmp:
                run(Path(tmp))
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
