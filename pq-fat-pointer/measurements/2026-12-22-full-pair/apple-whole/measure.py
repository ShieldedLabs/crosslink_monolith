#!/usr/bin/env python3
"""Compare a compact Apple CPU parent to its 48+1 Whole counterpart locally."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
from statistics import median
import subprocess
import sys

PIN = "a07005baa40d25ec5ecf381af875f6e2f229e341ae0988c10f8303438a00a72c"
SPLIT = "whir base: backend=split49 keep=whole"
LABELS = ("reference", "candidate")
TRAINING = ("h11-h10", "h10-h10", "h11-h11", "s8-sparse")
STAGES = ("witness", "commit", "hash", "arithmetic", "linear", "opening")


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pgo_evidence(root, hashes):
    """Check both training sets and the exact binaries copied out for timing."""
    reader = sha(root / "training-reader")
    require(reader not in hashes.values(), "Training reader must be independent")
    previous = {}
    profiles = {}
    for label in LABELS:
        directory = root / (label + "-pgo")
        training = directory / "training"
        files = {p.name for p in training.glob("*.full")}
        require(files == {name + ".full" for name in TRAINING}, "Unexpected training pairs")
        model = sha(training / "model")
        require(model != reader and model not in hashes.values(), "Instrumented binary reused")
        require(sha(directory / "full_pair") == hashes[label], "Timed executable differs from PGO output")
        profile = directory / "profile.profdata"
        require(profile.stat().st_size > 0, "Empty profile")
        profiles[label] = dict(profile_sha256=sha(profile), model_sha256=model)
        for name in TRAINING:
            path = training / (name + ".full")
            data = path.read_bytes()
            require(data and hashlib.sha256(data).hexdigest() != PIN, "Empty or held-out training proof")
            require(previous.setdefault(name, data) == data, f"Different training parents at {name}")
    return dict(reader_sha256=reader, threads=6, profiles=profiles, held_out="h10-h11",
                parents_sha256={k: hashlib.sha256(v).hexdigest() for k, v in previous.items()})


def check_dispatch(text, label, sme, diagnostic, tile256=False):
    """Fail closed on worker fallback, unexpected shape, missing kernels or split."""
    lines = text.splitlines()
    require(not re.search(r"^gpu(?: |:)", text, re.M), "Unexpected GPU activity")
    split = label == "candidate" or tile256
    tile = 256 if tile256 and label == "candidate" else 128
    expected = SPLIT + (" tile=256" if tile == 256 else "")
    require([s for s in lines if s.startswith("whir base:")] == ([expected] if split else []),
            "Wrong 48+1 selection")
    require([s for s in lines if s.startswith("signer fold:")] ==
            ["signer fold: backend=neon rows=1024 pairs=7721"] * 2,
            "Expected two completed NEON preparations")
    mode = "sme" if sme else "cpu"
    diagonal = f"signer diagonal: backend={mode} rows=1024 gates=3793" + (" planes=4" if sme else "")
    require([s for s in lines if s.startswith("signer diagonal:")] == [diagonal] * 2,
            "Unexpected signer backend")
    planes = [s for s in lines if s.startswith("blake3 planes:")]
    backends = ["sme"] if sme else ["scalar", "columns"]
    require(len(planes) == 1 and planes[0] in
            [f"blake3 planes: backend={b} planes=472" for b in backends], "Wrong hash dispatch")
    ring = [s for s in lines if s.startswith("whir ring:")]
    require(ring == (["whir ring: backend=sme-early lanes=49 planes=1568"] if sme else []),
            "Wrong ring dispatch")
    fixed = "streaming-sve" if sme else "neon-xar"
    hits = re.findall(rf"^blake3 fixed: backend={fixed} rows=(\d+) width=(\d+)$", text, re.M)
    batch = 16 if sme else 4
    require(len(hits) == 1 and 0 < int(hits[0][0]) and int(hits[0][0]) % batch == 0
            and int(hits[0][1]) in range(64, 513, 64), f"Missing completed {fixed} hash")
    if not sme:
        require("backend=streaming-sve" not in text and "backend=sme" not in text,
                "SME ran during the negative control")
    layout = [s for s in lines if s.startswith("base completed:")]
    matrix = [s for s in lines if s.startswith("matrix completed:")]
    callbacks = [s for s in lines if s.startswith("split callback returned:")]
    if diagnostic:
        kept = ("split width=56 lead=2097152 body=100663296" if split else
                "whole width=49 words=102760448")
        require(layout == [f"base completed: {kept}"], "Unexpected retained codeword")
        require(callbacks == ([f"split callback returned: rows={tile}"] if split else []),
                "First completed split callback has unexpected width")
        counts = "hash=472 signer=8 ring=1568" if sme else "hash=0 signer=0 ring=0"
        require(matrix == [f"matrix completed: {counts} other=0 portable=0"],
                "Incomplete matrix execution or portable fallback")
        span = re.findall(r'^span=NTT\s+kind="base encode" log_domain=21 lanes=(\d+) busy_ms=([0-9.]+)', text, re.M)
        require(len(span) == 1 and int(span[0][0]) == (56 if split else 49),
                "Missing base NTT diagnostic")
        return float(span[0][1])
    require(not matrix and not layout and not callbacks and "span=NTT" not in text,
            "Instrumented timed build")
    return None


def checks(root, pairs, *, sme=True, diagnostic=False, reduced=False, tile256=False):
    rows = []
    evidence = {}
    canonical = None
    for i in range(1, pairs + 1):
        pair = {}
        images = []
        for label in LABELS:
            trial = root / str(i) / label
            parent = trial / "parent.full"
            data = parent.read_bytes()
            images.append(data)
            require(len(data) == 309580 and sha(parent) == PIN, f"Wrong parent at {trial}")
            text = (trial / "prove.log").read_text()
            if reduced:
                require(SPLIT not in text, f"Tier 1 used the experimental path at {trial}")
            else:
                try:
                    elapsed = check_dispatch(text, label, sme, diagnostic, tile256)
                except ValueError as e:
                    raise ValueError(f"{trial}/prove.log: {e}") from e
                if diagnostic:
                    evidence[label] = elapsed
            item = json.loads((trial / "trial.json").read_text())
            require("verify" in item and (label == "reference" or "reference_verify" in item),
                    f"Missing independent verification in {trial}")
            require(all(f"stage_{name}" in item["prove"] for name in STAGES),
                    f"Missing stage time in {trial}")
            pair[label] = item
        require(images[0] == images[1], f"Different parent bytes in pair {i}")
        if canonical is None:
            canonical = images[0]
        require(images[0] == canonical, f"Different parent bytes across pairs at {i}")
        rows.append(pair)
    return rows, evidence


def compare(rows):
    report = {}
    for field in ("seconds", "wall_s", "peak_kib", "faults", "system_s", "user_s",
                  *("stage_" + name for name in STAGES), "verify_s", "verify_kib"):
        def value(item):
            if field == "verify_s":
                return item["verify"]["seconds"]
            if field == "verify_kib":
                return item["verify"]["peak_kib"]
            return item["prove"][field]
        a = [value(r["reference"]) for r in rows]
        b = [value(r["candidate"]) for r in rows]
        changes = [100 * (y / x - 1) for x, y in zip(a, b) if x]
        report[field] = {
            "reference": median(a), "candidate": median(b),
            "paired_pct": median(changes) if len(changes) == len(rows) else None,
            "wins": sum(y < x for x, y in zip(a, b)),
        }
    return report


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("output", type=Path)
    ap.add_argument("fixtures", type=Path)
    ap.add_argument("--pairs", type=int, default=20)
    ap.add_argument("--threads", type=int, default=6)
    ap.add_argument("--tile256", action="store_true", help="compare split128 to split256")
    ap.add_argument("--pgo", action="store_true", help="require two separately trained releases")
    args = ap.parse_args()
    require(sys.platform == "darwin" and platform.machine() == "arm64", "Native Apple Silicon only")
    require(args.threads >= 4 and args.pairs >= 6 and args.pairs % 2 == 0,
            "Use at least four threads and an even count of at least six pairs")
    root, fixtures = args.output.resolve(strict=True), args.fixtures.resolve(strict=True)
    bench = root / "source/pq-fat-pointer/verification/recursion/full/bench.py"
    hashes = {label + end: sha(root / (label + end)) for label in LABELS for end in ("", "-diag")}
    require(len(set(hashes.values())) == 4, "Expected four distinct executables")
    training = pgo_evidence(root, hashes) if args.pgo else None
    env = {k: v for k, v in os.environ.items()
           if not k.startswith("CROSSLINK_") and k not in {"_RJEM_MALLOC_CONF", "MALLOC_CONF"}}
    env.update(CROSSLINK_NO_GPU="1", CROSSLINK_GPU_TRACE="1", CROSSLINK_SME_TRACE="1")

    def run(key, *, sme=True, diagnostic=False, reduced=False):
        n = args.pairs if key == "timed" else 1
        target = root / key
        suffix = "-diag" if diagnostic else ""
        child_env = env.copy()
        if not sme:
            child_env["CROSSLINK_NO_SME"] = "1"
        if diagnostic:
            child_env["CROSSLINK_SPANS"] = "2"
        cmd = [sys.executable, "-B", str(bench), str(root / ("candidate" + suffix)),
               str(fixtures), str(target), "--compare", str(root / ("reference" + suffix)),
               "--runs", str(n), "--threads", str(args.threads), "--tier", str(int(reduced))]
        print(f"Running {key} ({n} pairs)", flush=True)
        with (root / (key + ".log")).open("x") as log:
            subprocess.run(cmd, stdout=log, stderr=subprocess.STDOUT, check=True, env=child_env)
        return checks(target, n, sme=sme, diagnostic=diagnostic, reduced=reduced, tile256=args.tile256)

    _, accelerated = run("matrix", diagnostic=True)
    _, disabled = run("no-matrix", diagnostic=True, sme=False)
    run("reduced", reduced=True)
    run("preflight")
    rows, _ = run("timed")
    require(hashes == {k: sha(root / k) for k in hashes}, "Binaries changed during run")
    first = (root / "timed/1/reference/parent.full").read_bytes()
    for key in ("matrix", "no-matrix", "reduced", "preflight"):
        for label in LABELS:
            require(first == (root / key / "1" / label / "parent.full").read_bytes(),
                    "Diagnostic parent bytes differ from timed proof")
    host = json.loads((root / "timed/host.json").read_text())
    report = dict(host=host, hashes=hashes, parent_sha256=PIN, pairs=len(rows), proof_bytes=len(first),
                  layouts=["split128", "split256"] if args.tile256 else ["compact", "split128"],
                  diagnostic_base_ntt_ms={"sme": accelerated, "no_sme": disabled},
                  median=compare(rows), below_half=sum(t["candidate"]["prove"]["seconds"] < .5 for t in rows))
    if args.pgo:
        require(training == pgo_evidence(root, hashes), "Training evidence changed")
        report["pgo"] = training
    with (root / "apple-whole.json").open("x") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
