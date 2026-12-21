#!/usr/bin/env python3
"""Compare full BLINCS proofs against a known-good reference set."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from bench_resources import limit_address_space, measure

TEMP = Path("/sys/class/thermal/thermal_zone0/temp")
FREQ = Path("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def temperature():
    return int(TEMP.read_text())


def sample():
    status = int(subprocess.check_output(["vcgencmd", "get_throttled"]).split(b"=")[1], 16)
    temp = temperature()
    require(not status & 15 and temp < 79000, f"Power or temperature limit ({status:#x}, {temp} m°C)")
    return temp, int(FREQ.read_text()), status


def cool(limit):
    deadline = time.monotonic() + 300
    while temperature() > limit:
        require(time.monotonic() < deadline, "Board did not cool down")
        time.sleep(2)
    return sample()


def run(cpus, command):
    if cpus is None:
        with tempfile.TemporaryDirectory() as tmp:
            text, wall, peak, faults = measure(command, tmp)
        return metrics(text), dict(process_us=wall, peak_kib=peak, minor_faults=faults)
    # wait4 gives per-process RSS on Pi OS even without GNU time.
    with tempfile.TemporaryFile() as log:
        samples = [sample()]
        start = time.monotonic_ns()
        with subprocess.Popen(["taskset", "-c", cpus, *command], stdout=log, stderr=log) as child:
            next_sample = time.monotonic() + 0.25
            try:
                while True:
                    pid, status, usage = os.wait4(child.pid, os.WNOHANG)
                    if pid:
                        wall = (time.monotonic_ns() - start) // 1000
                        child.returncode = os.waitstatus_to_exitcode(status)
                        break
                    if time.monotonic() >= next_sample:
                        samples.append(sample())
                        next_sample = time.monotonic() + 0.25
                    time.sleep(0.002)
            finally:
                if child.returncode is None:
                    child.terminate()
        samples.append(sample())
        require(samples[-1][2] == samples[0][2], "A new firmware warning was recorded")
        log.seek(0)
        text = log.read().decode()
        require(child.returncode == 0, text)
        stats = dict(process_us=wall, peak_kib=usage.ru_maxrss, minor_faults=usage.ru_minflt,
                     major_faults=usage.ru_majflt, start_mC=samples[0][0],
                     peak_mC=max(s[0] for s in samples), lowest_khz=min(s[1] for s in samples),
                     firmware_status=hex(samples[-1][2]))
        return metrics(text), stats


def metrics(text):
    return dict(re.findall(r"(\w+)=([0-9.]+)", text))


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def trial(args, i, order, engine, output):
    ref, digests = args.refs[engine.name]
    # Alternate which executable runs first. Both prove the same vote within a pair.
    height = (10, 11, 11, 10)[(i - 1) % 4]
    if args.kind == "flat":
        name = f"h{height}"
        prove = ["prove", ref / f"{name}.batch", output]
        verify = ["verify", ref / f"{name}.public", output]
        fields = "signatures calls words prep_s commit_s hash_s links_s open_s prove_s"
    else:
        name = "parent"
        left, right = ref / "h10.public", ref / "h11.public"
        prove = ["prove", output, left, ref / "h10.proof", right, ref / "h11.proof"]
        verify = ["verify", output, left, right]
        fields = "children mu setup_ms prep_ms opening_ms prove_ms merge_with_check_ms"
    if args.pi_cpus:
        cool(57000 if args.kind == "flat" else 64500)
    if args.pi_cpus and args.kind == "flat":
        available = re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text())
        require(available and int(available[1]) >= 5700000, "Insufficient available memory")
    record, stats = run(args.pi_cpus, [engine, args.kind, *prove])
    if args.kind == "flat":
        require(record["signatures"] == "1024" and record["calls"] == "574464", "Incomplete vote")
    else:
        require(record["children"] == "2", "Expected two children")
        # Different wire formats use different opening proof engines.
        record["opening_ms"] = record.get("auth_ms") or record["vm_ms"]
    require(stats["peak_kib"] <= 8 * 1024**2, "RSS exceeds 8 GiB")
    digest = sha(output)
    require(digest == digests[f"{name}.proof"], "Proof differs from x64 reference")
    checked, vstats = run(args.pi_cpus, [engine, args.kind, *verify])
    require(int(checked["bytes"]) == int(record["bytes"]) == output.stat().st_size, "Length mismatch")
    row = dict(trial=i, order=order, build=engine.name, cpus=args.pi_cpus,
               heights=height if args.kind == "flat" else "10-11", **stats,
               separate_verify_ms=checked["verify_ms"], verify_process_us=vstats["process_us"],
               sha256=digest)
    return row | {key: record[key] for key in (fields + " bytes verify_ms").split()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=["flat", "merge"])
    parser.add_argument("reference", type=Path, help="statements, full.sha256 and batches (flat) or proofs (merge)")
    parser.add_argument("csv", type=Path, help="new results file")
    parser.add_argument("engines", type=Path, nargs="+", help="one or more executables to compare")
    parser.add_argument("--trials", type=int, default=10, help="fresh runs of each executable")
    parser.add_argument("--first", type=int, default=1, help="first trial number after an interruption")
    parser.add_argument("--pi-cpus", help="Pi only. Pin to this CPU list and monitor firmware and heat")
    parser.add_argument("--build-reference", action="append", nargs=2, default=[],
                        metavar=("BUILD", "DIR"),
                        help="own proof vectors for a different format on the same votes")
    args = parser.parse_args()
    require(args.first > 0 and args.trials > 0, "Invalid trial count")
    args.engines = [e.resolve(strict=True) for e in args.engines]
    require(len({e.name for e in args.engines}) == len(args.engines), "Use distinct binary names")
    limit_address_space()
    custom = {name: Path(path) for name, path in args.build_reference}
    require(custom.keys() <= {e.name for e in args.engines}, "Unknown build name")
    require(len(custom) == len(args.build_reference), "Duplicate reference")
    args.refs = {}
    expected = None
    for engine in args.engines:
        ref = custom.get(engine.name, args.reference)
        digests = dict(line.split()[::-1] for line in (ref / "full.sha256").read_text().splitlines())
        inputs = [f"h{h}.{ext}" for h in [10, 11] for ext in ["batch", "public"]]
        identity = [digests[key] for key in inputs]
        require(expected is None or expected == identity, "Different input batches or statements")
        expected = identity
        for name in ["h10", "h11"]:
            for ext in ["public", "batch" if args.kind == "flat" else "proof"]:
                file = ref / f"{name}.{ext}"
                require(sha(file) == digests[file.name], f"Bad reference {file}")
            if args.kind == "merge":
                checked, _ = run(args.pi_cpus, [engine, "flat", "verify",
                                                ref / f"{name}.public", ref / f"{name}.proof"])
                require(int(checked["bytes"]) == (ref / f"{name}.proof").stat().st_size,
                        f"Wrong child length for {engine}")
        args.refs[engine.name] = (ref, digests)
        print(engine.name, sha(engine), flush=True)
    with args.csv.open("x", newline="") as logfile, tempfile.TemporaryDirectory() as tmp:
        writer = None
        for i in range(args.first, args.first + args.trials):
            engines = args.engines if i % 2 else args.engines[::-1]
            for order, engine in enumerate(engines, 1):
                output = Path(tmp) / f"{i}-{order}.proof"
                row = trial(args, i, order, engine, output)
                if writer is None:
                    writer = csv.DictWriter(logfile, fieldnames=list(row), lineterminator="\n")
                    writer.writeheader()
                writer.writerow(row)
                logfile.flush()
                print(i, engine.name, row.get("prove_s", row.get("prove_ms")),
                      row["process_us"], row["peak_kib"], row.get("peak_mC", ""), flush=True)


if __name__ == "__main__":
    main()
