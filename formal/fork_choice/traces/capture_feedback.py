"""Capture isolated live-left, live-right and imported-observer branch feedback.

Example: python capture_feedback.py --binary /absolute/path/to/crosslink-test \
    --out /new/exclusive/capture-directory
The executable must already be built. This command never invokes Cargo.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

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


def capture(binary, destination, timeout=600, *, runner=subprocess.run):
    binary = Path(binary)
    if not binary.is_absolute() or not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError("--binary must name an absolute executable crosslink test binary")
    if timeout <= 0:
        raise ValueError("--timeout must be positive")
    binary = binary.resolve()
    destination = Path(destination).absolute()
    # Never append to or overwrite another capture, including a failed one.
    destination.mkdir(parents=True, exist_ok=False)
    environment = {key: value for key, value in os.environ.items()
                   if not key.endswith(("_TRACE", "_TRACE_DECISIONS"))
                   and key not in ("BFT_FEEDBACK_NODE", "BFT_FEEDBACK_EXPORT", "BFT_FEEDBACK_IMPORT")}
    environment.update(RUST_MIN_STACK="16777216", RAYON_NUM_THREADS="2",
                       CROSSLINK_TEST_TIMINGS="off")
    for role in ("left", "right", "observer"):
        directory = destination / role
        directory.mkdir()
        env = environment.copy()
        env.update(BFT_FEEDBACK_NODE=role,
                   BFT_FEEDBACK_TRACE=str(directory / "feedback"),
                   BFT_FINALITY_TRACE=str(directory / "finality"),
                   FORK_TRACE=str(directory / "fork"), FORK_TRACE_DECISIONS="1")
        if role == "observer":
            env["BFT_FEEDBACK_IMPORT"] = str(destination / "left")
        else:
            env["BFT_FEEDBACK_EXPORT"] = str(directory)
        name = f"feedback::crosslink_branch_feedback_{role}"
        print(f"Capturing {role}: {directory}", flush=True)
        with (directory / "log").open("x", encoding="utf-8") as log:
            result = runner([str(binary), "--include-ignored", "--exact", name, "--nocapture"],
                            cwd=NODE_CWD, env=env, stdout=log, stderr=subprocess.STDOUT,
                            timeout=timeout, check=False)
        if result.returncode:
            raise ValueError(f"{name} exited {result.returncode}; see {directory / 'log'}")
        require_end(directory / "feedback")
    print(f"Replaying feedback: {destination}", flush=True)
    with (destination / "replay.log").open("x", encoding="utf-8") as log:
        result = runner([sys.executable, str(HERE / "replay.py"), "--rule", "Feedback", str(destination)],
                        cwd=REPOSITORY, env=environment, stdout=log,
                        stderr=subprocess.STDOUT, timeout=timeout, check=False)
    if result.returncode:
        raise ValueError(f"Feedback replay exited {result.returncode}; see {destination / 'replay.log'}")
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path,
                        help="absolute path to an already-built crosslink integration-test binary")
    parser.add_argument("--out", required=True, type=Path, help="new exclusive capture directory")
    parser.add_argument("--timeout", type=int, default=600, help="seconds per node/replay process (default: 600)")
    args = parser.parse_args()
    try:
        result = capture(args.binary, args.out, args.timeout)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"feedback capture failed: {error}\n")
    print(result)


if __name__ == "__main__":
    main()
