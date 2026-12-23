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
from checks import cargo

TEST = "engine::tests::refinement_pilot_replay::canonical_replay_capture_is_independent_of_tracing"
# Pin the active engine, fixture, probes and locked build inputs for this capture.
# This is source freshness evidence, not a hermetic build attestation.
SOURCES = sorted({
    "tenderlink/src/lib.rs", "tenderlink/src/engine.rs", "tenderlink/Cargo.toml",
    "tenderlink/Cargo.lock", "zebra-crosslink/network-trace/Cargo.toml",
    "formal/consensus/checks.py", "formal/tools/verify.py",
    "formal/consensus/p108_pilot/check_replay.py",
    *[str(p.relative_to(ROOT)) for folder in
      (ROOT / "tenderlink/src/engine", ROOT / "zebra-crosslink/network-trace/src")
      for p in folder.rglob("*.rs")],
    *[str(p.relative_to(ROOT)) for p in HERE.glob("*.rs")],
})



def coverage(data):
    """Check independent non-vacuity/completeness counts for this fixed script.

    Payloads are opaque for byte comparison except mode and store-state flags.
    This is not a decoder or semantic validator for wire/storage images.
    """
    counts, modes = Counter(), Counter()
    known = {0, 0x10, 0x20, 0x21, 0x30, 0x40, 0x41, 0x42,
             0x50, 0x60, 0x61, 0x62, 0x63, 0x64}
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
        if not counts and (kind != 0 or payload != b"P108 component replay v4: three emission modes"):
            raise ValueError("missing capture version")
        counts[kind] += 1
        if kind == 0x61:
            if len(payload) < 4 or payload[0] not in (0, 1, 2):
                raise ValueError("missing emission-mode state")
            modes[payload[0]] += 1
        if kind == 0x64 and (len(payload) != 4 or any(b not in (0, 1) for b in payload)):
            raise ValueError("malformed store-state flags")
    # Fixed-script contract: ten snapshots and eight vote rows per snapshot.
    # These counts intentionally require review when the fixture's effects change.
    snapshots = sum(modes.values())
    expected = {0: 1, 0x10: 27, 0x20: 9, 0x21: 9, 0x30: 12, 0x42: 3,
                0x50: 3, 0x60: 30, 0x61: 30, 0x62: 240, 0x63: 3, 0x64: 30}
    if dict(modes) != {0: 10, 1: 10, 2: 10} or dict(counts) != expected:
        raise ValueError("incomplete or unexpected fixed-script capture coverage")
    return dict(snapshots=snapshots, modes=dict(modes),
                records={hex(k): v for k, v in sorted(counts.items())})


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
    for enabled in (False, True):
        name = "tracing-on" if enabled else "tracing-off"
        child_env = dict(env, P108_CAPTURE=str(output / f"{name}.bin"))
        if enabled:
            child_env.update(CHOICE_TRACE=str(output / "choice.trace"),
                             SIGNING_TRACE=str(output / "signing.trace"))
        result = subprocess.run([binary, "--exact", TEST, "--test-threads=1", "--nocapture"],
                                cwd=TENDERLINK, env=child_env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        (output / f"{name}.log").write_text(result.stdout)
        if result.returncode or "1 passed; 0 failed;" not in result.stdout:
            raise ValueError(f"{name} did not execute and pass exactly once")
        captures.append((output / f"{name}.bin").read_bytes())
        coverage(captures[-1])
    if not captures[0] or captures[0] != captures[1]:
        raise ValueError("tracing changed the captured state or ordered effects")
    for trace in ("choice.trace", "signing.trace"):
        if not (output / trace).is_file() or not (output / trace).stat().st_size:
            raise ValueError(f"missing enabled production trace: {trace}")
    if fingerprints() != before:
        raise ValueError("source changed during replay; evidence is inconclusive")
    summary = dict(equal=True, coverage=coverage(captures[0]), canonical_bytes=len(captures[0]),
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
