"""Collect one Linux or macOS process measurement per prover invocation."""

from pathlib import Path
import re
import resource
import subprocess
import sys
import time


def limit_address_space():
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    # macOS reserves large virtual regions. Report RSS there separately
    # from Linux runs with a constrained address space.
    if sys.platform != "darwin":
        limit = 8 * 1024**3
        soft, hard = resource.getrlimit(resource.RLIMIT_AS)
        if soft == resource.RLIM_INFINITY or soft > limit:
            resource.setrlimit(resource.RLIMIT_AS, (limit, hard))


def darwin_usage(log):
    def field(name):
        match = re.search(rf"^\s*(\d+)\s+{name}\s*$", log, re.M)
        if not match:
            sys.exit(f"Missing macOS time -l field {name}")
        return int(match[1])

    # BSD time uses bytes for peak RSS. Page reclaims are minor faults.
    return field("maximum resident set size") // 1024, field("page reclaims")


def measure(command, root):
    usage = Path(root) / "usage"
    if sys.platform == "darwin":
        command = ["/usr/bin/time", "-l", *command]
    else:
        command = ["time", "-f", "%M %R", "-o", usage, *command]
    start = time.perf_counter_ns()
    run = subprocess.run(command, capture_output=True, text=True)
    elapsed = (time.perf_counter_ns() - start) // 1000
    if run.returncode:
        sys.exit(run.stderr or run.stdout or f"Failed to run {command}")
    if sys.platform == "darwin":
        peak, faults = darwin_usage(run.stderr)
    else:
        peak, faults = map(int, usage.read_text().split())
    return run.stderr, elapsed, peak, faults
