"""Measure ONLY the offline WL1/2 checker against its pinned authored fixture.

No network, private trace, node execution, general command selection or rates.
Run from any directory: python3 -B formal/consensus/performance/local_wallet_resources.py
Output is local, uncommitted JSON. See README.md for measurement boundaries.
"""

import hashlib
import importlib.util
import json
import platform
import statistics
import subprocess
import sys
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
CHECKER = ROOT / "formal/consensus/wallet_views/trace_check.py"
FIXTURE = ROOT / "formal/consensus/wallet_views/authored_calls.jsonl"
FIXTURE_SHA256 = "e5be8964b0d6addf769859c39edbe2c6136e4712904476b6c9d092dfdabd3d77"
CHECKER_SHA256 = "2914de9002735e3b22438756c2f6524f28e0909bd23160493733703c2a7c2ecd"
PASSES = 4096
RESPONSES = 7
WARMUPS = 2
REPEATS = 5


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fixture_rows():
    data = FIXTURE.read_bytes()
    if digest(data) != FIXTURE_SHA256:
        raise ValueError("pinned authored fixture changed; review it before measuring")
    rows = [json.loads(line) for line in data.decode("utf-8").splitlines()]
    if len(rows) != RESPONSES:
        raise ValueError("authored fixture no longer has seven call windows")
    return rows


def checked_checker_hash():
    checker_hash = digest(CHECKER.read_bytes())
    if checker_hash != CHECKER_SHA256:
        raise ValueError("pinned offline checker changed; review it before measuring")
    return checker_hash


def load_checker():
    checked_checker_hash()
    spec = importlib.util.spec_from_file_location("p4_wallet_trace_check", CHECKER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.check_trace


def child_measurement(passes=PASSES):
    """One fresh interpreter; elapsed/CPU bracket only the repeated checker calls."""
    if sys.platform != "linux":
        raise RuntimeError("ru_maxrss is reported as KiB only on Linux")
    import resource  # Only the Linux measurement needs this Unix-only module.
    rows = fixture_rows()  # fixed input: parsing and source loading are outside timers
    checker_digest = checked_checker_hash()
    checker = load_checker()
    start_elapsed = time.monotonic_ns()
    start_cpu = time.process_time_ns()
    for _ in range(passes):
        if checker(rows) != RESPONSES:
            raise ValueError("offline checker did not validate seven responses")
    cpu_ns = time.process_time_ns() - start_cpu
    elapsed_ns = time.monotonic_ns() - start_elapsed
    peak_rss_kib = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return {"elapsed_monotonic_ns": elapsed_ns, "cpu_process_ns": cpu_ns,
            "peak_rss_kib": peak_rss_kib, "checked_responses": passes * RESPONSES,
            "checker_sha256": checker_digest,
            "measurement_script_sha256": digest(Path(__file__).read_bytes())}


def invoke_child():
    # Fixed executable, script, fixture and checker. No shell or user-selected command.
    result = subprocess.run([sys.executable, "-I", "-B", str(Path(__file__).resolve()),
                             "--internal-child"], cwd=ROOT, capture_output=True,
                            text=True, check=True, timeout=120)
    return json.loads(result.stdout)


def source_revision():
    revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT,
                              capture_output=True, text=True, check=True, timeout=10).stdout.strip()
    if len(revision) != 40 or any(ch not in "0123456789abcdef" for ch in revision):
        raise ValueError("cannot identify local source revision")
    return revision


def collect(invoke=invoke_child):
    fixture_rows()  # fail before running children if input is not the reviewed fixture
    checker_hash = checked_checker_hash()
    script_hash = digest(Path(__file__).read_bytes())
    revision = source_revision()
    warmups = []
    samples = []
    for index in range(WARMUPS + REPEATS):
        sample = invoke()
        if not isinstance(sample, dict) or set(sample) != {
                "elapsed_monotonic_ns", "cpu_process_ns", "peak_rss_kib",
                "checked_responses", "checker_sha256", "measurement_script_sha256"}:
            raise ValueError("unexpected child measurement fields")
        if (sample["checker_sha256"] != checker_hash or
                sample["measurement_script_sha256"] != script_hash or
                sample["checked_responses"] != PASSES * RESPONSES):
            raise ValueError("source changed or measured workload was incomplete")
        if any(type(sample[key]) is not int or sample[key] <= 0 for key in
               ("elapsed_monotonic_ns", "cpu_process_ns", "peak_rss_kib")):
            raise ValueError("invalid child clock or peak RSS result")
        # Source bytes must remain identical throughout warmup and measurement.
        fixture_rows()
        if checked_checker_hash() != checker_hash or digest(Path(__file__).read_bytes()) != script_hash:
            raise ValueError("checker or measurement script changed during measurement")
        (warmups if index < WARMUPS else samples).append({
            key: sample[key] for key in ("elapsed_monotonic_ns", "cpu_process_ns",
                                         "peak_rss_kib", "checked_responses")})
    if source_revision() != revision:
        raise ValueError("source revision changed during measurement")
    return {
        "evidence_kind": "offline_checker_resource_observation_not_node_performance",
        "synthetic_input": True,
        "source": {"repository_head": revision,
                   "checker": str(CHECKER.relative_to(ROOT)), "checker_sha256": checker_hash,
                   "fixture": str(FIXTURE.relative_to(ROOT)), "fixture_sha256": FIXTURE_SHA256,
                   "measurement_script_sha256": script_hash},
        "build": {"python_version": sys.version, "python_executable": sys.executable,
                  "python_child_flags": ["-I", "-B"], "platform": platform.platform(),
                  "machine": platform.machine()},
        "workload": {"checker": "WL1/2 complete call-window trace checker",
                     "fixture_rows_per_pass": RESPONSES, "passes_per_process": PASSES,
                     "warmup_processes": WARMUPS, "measured_processes": REPEATS,
                     "fixture_parsing_timed": False},
        "clocks": {"elapsed": "time.monotonic_ns around checker loop in child",
                   "cpu": "time.process_time_ns around same loop in child",
                   "peak_rss": "Linux resource.getrusage(RUSAGE_SELF).ru_maxrss, whole child, KiB"},
        "warmups_excluded_from_summary": warmups,
        "measured": samples,
        "descriptive_medians": {key: statistics.median(sample[key] for sample in samples)
                                for key in ("elapsed_monotonic_ns", "cpu_process_ns", "peak_rss_kib")},
        "limitations": "Offline Python checker on hand-authored calls; process RSS includes startup and parsing; no node, network, wallet latency, production rate, capacity or confidence bound.",
    }


def main():
    if len(sys.argv) == 2 and sys.argv[1] == "--internal-child":
        print(json.dumps(child_measurement(), sort_keys=True))
    elif len(sys.argv) == 1:
        print(json.dumps(collect(), indent=2, sort_keys=True))
    else:
        raise SystemExit("usage: python3 -B local_wallet_resources.py (no arguments)")


if __name__ == "__main__":
    main()
