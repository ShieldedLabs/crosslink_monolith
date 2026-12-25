"""Capture isolated live-left, live-right and imported-observer branch feedback.

Example: python capture_feedback.py --binary /absolute/path/to/crosslink-test \
    --out /new/exclusive/capture-directory
The executable must already be built. This command never invokes Cargo.
"""
import argparse
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[2]
NODE_CWD = REPOSITORY / "zebra-crosslink" / "zebrad"


def require_end(path):
    """Harness success exits before libtest prints its ordinary summary."""
    text = path.read_text(encoding="utf-8")
    if not text.endswith("\n") or not text.splitlines():
        raise ValueError(f"incomplete feedback capture: {path}")
    if not re.fullmatch(r"[1-9][0-9]* End", text.splitlines()[-1]):
        raise ValueError(f"feedback capture lacks terminal End: {path}")


ROLES = ("left", "right", "observer")
TRACE_FILES = {"BFT_FEEDBACK_TRACE": "feedback", "BFT_FINALITY_TRACE": "finality",
               "FORK_TRACE": "fork"}
REPLAY_SUCCESS = "Model checking completed. No error has been found."
SCENE_SUCCESS = "Test done, shutting down"


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def built_binary(log):
    """Select the crosslink harness from Cargo's build output, never by mtime."""
    paths = set()
    finished = False
    for line in log.read_text(encoding="utf-8").splitlines():
        if not line.startswith("{"):
            continue
        row = json.loads(line)
        target = row.get("target", {})
        if row.get("reason") == "build-finished":
            finished = row.get("success") is True
        if (row.get("reason") == "compiler-artifact" and target.get("name") == "crosslink"
                and target.get("kind") == ["test"] and row.get("executable")):
            paths.add(Path(row["executable"]))
    if not finished:
        raise ValueError("expected a successful Cargo build in the artifact log")
    if len(paths) != 1:
        raise ValueError("expected exactly one crosslink test executable in Cargo output")
    return paths.pop()


def link_executable(source, destination):
    """Give all node processes a path that a later Cargo build cannot replace."""
    try:
        os.link(source, destination)
    except OSError as error:
        if error.errno != errno.EXDEV:
            raise
        shutil.copy2(source, destination)


def provenance(binary):
    sys.path.insert(0, str(REPOSITORY / "formal/tools"))
    try:
        from verify import fingerprint, version
    finally:
        sys.path.pop(0)
    inputs = sorted(path for folder in (HERE, HERE.parent / "spec")
                    for path in folder.iterdir()
                    if path.is_file() and path.suffix in (".py", ".tla", ".cfg"))
    tlc = shutil.which("tlc")
    return {
        "head": version("git", "rev-parse", "HEAD"),
        "source_digest": fingerprint(),
        "binary_sha256": sha256(binary),
        "tlc_launcher_sha256": sha256(Path(tlc)) if tlc else None,
        "checker_sha256": {str(path.relative_to(REPOSITORY)): sha256(path) for path in inputs},
    }


def outputs(root):
    """Exact serialized decisions and mined block, independent of trace files."""
    roles = {}
    expected = {"branches.txt", "mined.bin", *(f"decision-{n}.bin" for n in range(1, 27))}
    for role in ROLES[:2]:
        directory = root / role
        files = {p.name for p in directory.iterdir()
                 if p.name == "branches.txt" or p.name == "mined.bin"
                 or p.name.startswith("decision-")}
        if files != expected:
            raise ValueError(f"incomplete exported decisions or block: {directory}")
        roles[role] = {name: sha256(directory / name) for name in sorted(files)}
    return roles


def run_scenes(binary, root, timeout, environment, runner, mode):
    roles = ROLES[:1] if mode == "feedback-only" else ROLES
    for role in roles:
        directory = root / role
        directory.mkdir(parents=True)
        env = dict(environment, BFT_FEEDBACK_NODE=role)
        if mode != "off":
            for key, stem in TRACE_FILES.items():
                if mode == "feedback-only" and key != "BFT_FEEDBACK_TRACE":
                    continue
                path = directory / stem
                if mode == "failed-open":
                    path.mkdir()
                env[key] = str(path)
            env["FORK_TRACE_DECISIONS"] = "1"
        env["BFT_FEEDBACK_IMPORT" if role == "observer" else "BFT_FEEDBACK_EXPORT"] = str(
            root / "left" if role == "observer" else directory)
        name = f"feedback::crosslink_branch_feedback_{role}"
        print(f"Capturing {mode} {role}: {directory}", flush=True)
        with (directory / "log").open("x", encoding="utf-8") as log:
            result = runner([str(binary), "--include-ignored", "--exact", name, "--nocapture"],
                            cwd=NODE_CWD, env=env, stdout=log, stderr=subprocess.STDOUT,
                            timeout=timeout, check=False)
        log = directory / "log"
        if result.returncode or SCENE_SUCCESS not in log.read_text(encoding="utf-8", errors="replace"):
            raise ValueError(f"{name} did not complete successfully; see {log}")
        if mode in ("on", "feedback-only"):
            require_end(directory / "feedback")
        elif mode == "failed-open" and not all((directory / p).is_dir() for p in TRACE_FILES.values()):
            raise ValueError(f"failed-open targets changed: {directory}")


def writer_observations(path):
    observed = []
    for ordinal, line in enumerate(path.read_text(encoding="utf-8").splitlines()[1:], 1):
        fields = line.split(maxsplit=2)
        if len(fields) < 2 or fields[0] != str(ordinal):
            raise ValueError(f"invalid feedback ordinal: {path}:{ordinal + 1}")
        row = fields[1:]
        if row[0] not in ("Begin", "Accepted", "Writer"):
            continue
        if len(row) != 2:
            raise ValueError(f"incomplete writer observation: {path}:{ordinal + 1}")
        # A repeated empty poll observes the identical writer state and has no effect.
        if row[0] == "Writer" and row[1].startswith("Proposal - - | ") and observed[-1:] == [row]:
            continue
        observed.append(row)
    if {row[0] for row in observed} != {"Begin", "Accepted", "Writer"}:
        raise ValueError(f"incomplete writer observations: {path}")
    return observed


def capture(binary, destination, timeout=600, *, audit=False, runner=subprocess.run):
    binary = Path(binary)
    if not binary.is_absolute() or not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError("--binary must name an absolute executable crosslink test binary")
    if timeout <= 0:
        raise ValueError("--timeout must be positive")
    binary = binary.resolve()
    destination = Path(destination).absolute()
    destination.mkdir(parents=True, exist_ok=False)
    with TemporaryDirectory(prefix="feedback-binary-", dir=destination) as directory:
        executable = Path(directory) / binary.name
        link_executable(binary, executable)
        return capture_scenes(executable, destination, timeout, audit, runner)


def capture_scenes(binary, destination, timeout, audit, runner):
    identity = provenance(binary)
    environment = {key: value for key, value in os.environ.items()
                   if not key.endswith(("_TRACE", "_TRACE_DECISIONS"))
                   and key not in ("BFT_FEEDBACK_NODE", "BFT_FEEDBACK_EXPORT", "BFT_FEEDBACK_IMPORT")}
    environment.update(RUST_MIN_STACK="16777216", RAYON_NUM_THREADS="2",
                       CROSSLINK_TEST_TIMINGS="off")
    run_scenes(binary, destination, timeout, environment, runner, "on")
    print(f"Replaying feedback: {destination}", flush=True)
    replay_log = destination / "replay.log"
    with replay_log.open("x", encoding="utf-8") as log:
        result = runner([sys.executable, "-B", str(HERE / "replay.py"), "--rule", "Feedback", str(destination)],
                        cwd=REPOSITORY, env=environment, stdout=log,
                        stderr=subprocess.STDOUT, timeout=timeout, check=False)
    replay = replay_log.read_text(encoding="utf-8", errors="replace")
    if result.returncode or REPLAY_SUCCESS not in replay:
        raise ValueError(f"Feedback replay did not pass; see {replay_log}")
    modes = ["on"]
    observed = outputs(destination)
    if audit:
        for mode in ("off", "failed-open"):
            run_scenes(binary, destination / mode, timeout, environment, runner, mode)
            if outputs(destination / mode) != observed:
                raise ValueError(f"exported decisions or mined block differ with tracing {mode}")
            modes.append(mode)
        standalone = destination / "feedback-only"
        run_scenes(binary, standalone, timeout, environment, runner, "feedback-only")
        left = standalone / "left"
        if writer_observations(left / "feedback") != writer_observations(destination / "left/feedback"):
            raise ValueError("feedback-only writer history differs from the complete capture")
        if any((left / stem).exists() for stem in ("finality", "fork")):
            raise ValueError("feedback-only run produced a companion capture")
        if any(sha256(left / name) != digest for name, digest in observed["left"].items()):
            raise ValueError("feedback-only run changed exported decisions or mined block")
        modes.append("feedback-only")
        print("Feedback transparency and standalone writer checks passed.", flush=True)
    if identity != provenance(binary):
        raise ValueError("source, binary or checker changed during feedback capture")
    identity.update(modes=modes, outputs=observed,
                    traces={role: {name: sha256(destination / role / name)
                                   for name in TRACE_FILES.values()} for role in ROLES},
                    tlc=next((line for line in replay.splitlines() if line.startswith("TLC2 Version ")), None))
    (destination / "manifest.json").write_text(json.dumps(identity, indent=2) + "\n", encoding="utf-8")
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--binary", type=Path, help="absolute path to a built crosslink test binary")
    source.add_argument("--build-log", type=Path, help="Cargo JSON output from a successful crosslink test build")
    parser.add_argument("--audit", action="store_true", help="compare tracing on, off and failed open")
    parser.add_argument("--out", required=True, type=Path, help="new exclusive capture directory")
    parser.add_argument("--timeout", type=int, default=600, help="seconds per node/replay process (default: 600)")
    args = parser.parse_args()
    try:
        binary = args.binary if args.binary else built_binary(args.build_log)
        result = capture(binary, args.out, args.timeout, audit=args.audit)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"feedback capture failed: {error}\n")
    print(result)


if __name__ == "__main__":
    main()
