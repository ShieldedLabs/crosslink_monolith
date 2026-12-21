"""Run from pq-fat-pointer with the two archived or regenerated fixture pairs."""
import csv
import hashlib
import os
from pathlib import Path
import resource
import shutil
import subprocess
import sys
import tempfile


def run(*args):
    return subprocess.run(args, check=True, text=True, capture_output=True).stdout


def main(files: Path):
    binary = Path("engine/target/release/crosslink-engine")
    check = Path("statement/target/release/examples/witness_check")
    timer = shutil.which("time")
    expected = {name: digest for digest, name in (line.split() for line in
                Path("engine/measurements/blake3/full.sha256").read_text().splitlines()[:6])}

    def match(path, name):
        if hashlib.sha256(path.read_bytes()).hexdigest() != expected[name]:
            raise ValueError(f"Wrong fixture or result for {name}")

    limit = 8 * 1024**3
    resource.setrlimit(resource.RLIMIT_AS, (limit, limit))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    Path("/proc/self/coredump_filter").write_text("0\n")
    os.environ.update(RUST_MIN_STACK="8388608", RAYON_NUM_THREADS="16")
    os.environ.pop("_RJEM_MALLOC_CONF", None)
    for h in (10, 11):
        for ext in ("public", "batch"):
            name = f"h{h}.{ext}"
            match(files / name, name)
        if run(check, files / f"h{h}.public", files / f"h{h}.batch").strip() != "accept":
            raise ValueError(f"Rejected witness at height {h}")

    out = csv.writer(sys.stdout, lineterminator="\n")
    fields = ("signatures calls words bytes blake3_lanes prep_s commit_s hash_s links_s "
              "open_s prove_s verify_ms cold_s wall_s peak_rss_kib").split()
    out.writerow(["allocator", "pair", "height", *fields, "separate_verify_ms"])
    with tempfile.TemporaryDirectory() as scratch:
        proof = Path(scratch) / "test.proof"
        for allocator in ("default", "bounded"):
            if allocator == "bounded":
                os.environ["_RJEM_MALLOC_CONF"] = (
                    "retain:false,dirty_decay_ms:0,muzzy_decay_ms:0,narenas:4")
            for pair in range(1, 7):
                for h in (10, 11):
                    result = subprocess.run(
                        [timer, "-f", "wall_s=%e peak_rss_kib=%M", binary, "flat", "prove",
                         files / f"h{h}.batch", proof],
                        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
                    values = dict(word.split("=") for word in result.stdout.split() if "=" in word)
                    check_run = subprocess.run(
                        [binary, "flat", "verify", files / f"h{h}.public", proof],
                        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
                    verified = next(line for line in check_run.stdout.splitlines()
                                    if line.startswith("verified "))
                    verify = dict(word.split("=") for word in verified.split()[1:])
                    match(proof, f"h{h}.proof")
                    if verify["bytes"] != values["bytes"] or values["signatures"] != "1024":
                        raise ValueError("Inconsistent benchmark output")
                    out.writerow([allocator, pair, h, *[values[k] for k in fields], verify["verify_ms"]])
                    proof.unlink()


if __name__ == "__main__":
    main(Path(sys.argv[1]))
