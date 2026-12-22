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
    field = "verified" if phase == "verify" else "prove"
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
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--threads", type=int, default=8)
    parser.add_argument("--tier", type=int, choices=range(3), default=2)
    parser.add_argument("--verifier", type=Path, help="independent build of the same parent profile")
    args = parser.parse_args()
    require(args.runs > 0 and args.threads > 0, "Positive counts required")
    exe = args.binary.resolve(strict=True)
    verifier = (args.verifier or exe).resolve(strict=True)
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
    os.environ.setdefault("_RJEM_MALLOC_CONF", "retain:false,narenas:4")
    host = dict(cpu=cpu(), machine=platform.machine(), os=platform.system(), kernel=platform.release(),
                threads=args.threads, tier=args.tier, address_limit=None if DARWIN else LIMIT,
                public_bytes=476, parent_sha256=expected, binary=digest(exe), verifier=digest(verifier),
                allocator=os.environ["_RJEM_MALLOC_CONF"])
    (args.output / "host.json").write_text(json.dumps(host, indent=2) + "\n")
    print(json.dumps(host), flush=True)
    trials = []
    for i in range(args.runs):
        root = args.output / str(i + 1)
        root.mkdir()
        for name in public:
            (root / name).write_bytes((cases / name).read_bytes())
        target = root / "parent.full"
        prove = measure(root, "prove", [exe, "prove", *public, *proofs, target.name])
        require(digest(target) == expected, f"Unexpected parent at {target}")
        verify = measure(root, "verify", [verifier, "verify", *public, target.name])
        require(prove["parent_bytes"] == verify["parent_bytes"] == target.stat().st_size,
                f"Wrong size at {target}")
        result = dict(prove=prove, verify=verify)
        (root / "trial.json").write_text(json.dumps(result, indent=2) + "\n")
        trials.append(result)
        print(json.dumps(result), flush=True)
    reverse = subprocess.run([verifier, "verify", *reversed(public), target.name],
                             cwd=root, capture_output=True, text=True)
    require(reverse.returncode != 0 and "rejected full parent" in reverse.stderr,
            "Expected explicit rejection of reversed statements")
    medians = {key: {field: statistics.median(t[key][field] for t in trials)
                     for field in trials[0][key]} for key in ("prove", "verify")}
    summary = dict(runs=len(trials), below_five=sum(t["prove"]["seconds"] < 5 for t in trials),
                   median=medians, reversed_rejected=True)
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
