#!/usr/bin/env python3
"""Fresh-process full 2-to-1 proofs against two pinned 1,024-signer children."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import resource
import statistics
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
DARWIN = sys.platform == "darwin"
APPLE_ARM = DARWIN and platform.machine() == "arm64"
LIMIT = 8 * 1024**3


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pins(path):
    return {name: sha for sha, name in map(str.split, path.read_text().splitlines())}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def cpu():
    if DARWIN:
        return subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip()
    model = Path("/proc/device-tree/model")
    if model.is_file():
        return model.read_bytes().rstrip(b"\0").decode()
    for row in Path("/proc/cpuinfo").read_text().splitlines():
        if row.startswith("model name"):
            return row.split(":", 1)[1].strip()
    return platform.machine()


def pressure():
    path = Path("/proc/pressure/cpu")
    if path.is_file():
        return int(path.read_text().splitlines()[0].split("total=")[1])
    return None


def measure(root, phase, command):
    log = root / (phase + ".log")
    with log.open("xb") as output:
        busy = pressure()
        start = time.perf_counter_ns()
        proc = subprocess.Popen(command, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = (time.perf_counter_ns() - start) * 1e-9
        proc.returncode = os.waitstatus_to_exitcode(status)
    require(proc.returncode == 0, f"{phase} failed. See {log}")
    text = log.read_text()
    field = "prove" if phase == "prove" else "verified"
    match = re.search(rf"^full_pair {field}_s=([0-9.]+) parent_bytes=(\d+) public_bytes=(\d+)$", text, re.M)
    require(match and int(match[3]) == 476, f"Missing {phase} record in {log}")
    rss = int(usage.ru_maxrss) // (1024 if DARWIN else 1)
    require(0 < rss <= LIMIT // 1024, f"RSS outside budget in {log}")
    result = dict(seconds=float(match[1]), wall_s=elapsed, peak_kib=rss, faults=usage.ru_minflt,
                  user_s=usage.ru_utime, system_s=usage.ru_stime, parent_bytes=int(match[2]))
    if busy is not None:
        result["system_cpu_pressure_us"] = pressure() - busy
    for name, seconds in re.findall(r"^stage=(\w+) wall_s=([0-9.]+)$", text, re.M):
        result["stage_" + name] = float(seconds)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--reference-first", action="store_true",
                        help="keep the reference verifier first in paired trials")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--threads", type=int, default=min(6, os.cpu_count() or 1) if APPLE_ARM else 8)
    parser.add_argument("--tier", type=int, choices=range(3), default=0 if APPLE_ARM else 2)
    parser.add_argument("--compare", type=Path, help="alternate with this reference build and check both verifiers")
    parser.add_argument("--verifier", type=Path, help="independent build of the same parent profile")
    parser.add_argument("--new-conf", help="Use these jemalloc settings only for the candidate on Linux")
    args = parser.parse_args()
    if args.new_conf is not None:
        require(args.compare and sys.platform == "linux" and args.new_conf,
                "--new-conf needs nonempty candidate settings and a paired Linux run")
    require(args.runs > 0 and args.threads > 0, "Positive counts required")
    exe = args.binary.resolve(strict=True)
    reference = args.compare.resolve(strict=True) if args.compare else None
    verifier = (args.verifier or reference or exe).resolve(strict=True)
    if reference:
        require(reference != exe, "Supply two distinct builds for a paired trial")
        require(verifier == reference, "The reference build verifies every paired trial")
    cases = args.fixtures.resolve(strict=True)
    expected = pins(HERE / "parents.sha256")["h10-h11.full"]
    refs = pins(HERE / "../../compact/v5/cases/certificates.sha256")
    public = ["h10.public", "h11.public"]
    proofs = [cases / "h10.v5", cases / "h11.v5"]
    for path in [*proofs, *(cases / f for f in public)]:
        require(digest(path) == refs[path.name], f"Wrong fixture {path}")
    for name in public:
        data = (cases / name).read_bytes()
        require(len(data) == 238 and data[76:78] == bytes([0, 4]) and data[78:206] == b"\xff" * 128,
                "Expected a full 1,024-signer statement")
    args.output.mkdir()
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    if not DARWIN:
        soft, hard = resource.getrlimit(resource.RLIMIT_AS)
        require(all(x == resource.RLIM_INFINITY or x >= LIMIT for x in (soft, hard)), "Address limit below 8 GiB")
        resource.setrlimit(resource.RLIMIT_AS, (LIMIT, LIMIT))
    os.environ.update(CROSSLINK_NO_GPU="1", CROSSLINK_STAGE_RUSAGE="1",
                      RAYON_NUM_THREADS=str(args.threads), CROSSLINK_POOL_THREADS=str(args.threads),
                      CROSSLINK_LOW_MEMORY=str(args.tier))
    if not DARWIN:
        os.environ.setdefault("_RJEM_MALLOC_CONF", "retain:false,narenas:4")
    host = dict(cpu=cpu(), machine=platform.machine(), os=platform.system(), kernel=platform.release(),
                threads=args.threads, tier=args.tier, address_limit=None if DARWIN else LIMIT,
                public_bytes=476, parent_sha256=expected, binary=digest(exe), verifier=digest(verifier),
                allocator=os.environ.get("_RJEM_MALLOC_CONF"),
                reference=digest(reference) if reference else None,
                alternating_readers=bool(reference and not args.reference_first))
    if args.new_conf is not None:
        host["reference_allocator"] = host["allocator"]
        host["allocator"] = args.new_conf

    def select_allocator(binary):
        if args.new_conf is not None:
            key = "allocator" if binary == exe else "reference_allocator"
            os.environ["_RJEM_MALLOC_CONF"] = host[key]

    (args.output / "host.json").write_text(json.dumps(host, indent=2) + "\n")
    print(json.dumps(host), flush=True)
    def trial(root, binary, index):
        root.mkdir()
        for name in public:
            (root / name).write_bytes((cases / name).read_bytes())
        target = root / "parent.full"
        select_allocator(binary)
        prove = measure(root, "prove", [binary, "prove", *public, *proofs, target.name])
        require(digest(target) == expected, f"Unexpected parent at {target}")
        length = target.stat().st_size
        require(prove["parent_bytes"] == length, f"Wrong prover size at {target}")
        result = {"prove": prove}
        checks = [("verify", verifier)]
        if reference and binary != reference:
            checks = [("reference_verify", reference), ("verify", binary)]
            if index % 2 and not args.reference_first:
                checks.reverse()
        for key, reader in checks:
            select_allocator(reader)
            result[key] = measure(root, key, [reader, "verify", *public, target.name])
            require(result[key]["parent_bytes"] == length, f"Wrong verifier size at {target}")
            if index == 0:
                reverse = subprocess.run([reader, "verify", *reversed(public), target.name],
                                         cwd=root, capture_output=True, text=True)
                require(reverse.returncode != 0 and "rejected full parent" in reverse.stderr,
                        "Expected explicit rejection of reversed statements")
        (root / "trial.json").write_text(json.dumps(result, indent=2) + "\n")
        return result

    builds = [("reference", reference), ("candidate", exe)] if reference else [("candidate", exe)]
    samples = {name: [] for name, _ in builds}
    for i in range(args.runs):
        root = args.output / str(i + 1)
        if reference:
            root.mkdir()
        for name, binary in builds[::(-1)**i]:
            result = trial(root / name if reference else root, binary, i)
            samples[name].append(result)
            print(json.dumps(dict(build=name, pair=i + 1, **result)), flush=True)

    def medians(trials):
        return {key: {field: statistics.median(t[key][field] for t in trials)
                      for field in trials[0][key]} for key in trials[0]}

    trials = samples["candidate"]
    def below(seconds):
        return sum(t["prove"]["seconds"] < seconds for t in trials)

    summary = dict(runs=len(trials), below_five=below(5), below_one=below(1),
                   below_half=below(0.5), median=medians(trials), reversed_rejected=True)
    if reference:
        others = samples["reference"]
        deltas = [100 * (c["prove"]["seconds"] / b["prove"]["seconds"] - 1)
                  for c, b in zip(trials, others, strict=True)]
        summary.update(reference=medians(others), wins=sum(d < 0 for d in deltas),
                       paired_change_percent=statistics.median(deltas))
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
