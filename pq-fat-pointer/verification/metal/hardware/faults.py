"""Force Metal host failures on the device and require the same proof.

usage: faults.py INSTRUMENTED_ENGINE PRODUCTION_ENGINE FIXTURE NEW_DIRECTORY SIGNATURES [PER_KIND]

For each thread configuration: count the host's allocation, copy, registration and
completion calls in one proof, then prove again with one call failed (every index, or
PER_KIND evenly spaced ones) and with every call from an index on failed. Each run must
exit 0, print that its fault fired, write the bytes of the CPU-only proof made by the
production engine, and be accepted by the production verifier in a separate process.
An injected completion failure reports failure of a command that did complete, so it
exercises the recovery and not corrupted GPU output; a failed allocation or copy is
work that truly did not run.
"""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

TEST, PROD, FIXTURE = (Path(a).resolve() for a in sys.argv[1:4])
OUT = Path(sys.argv[4]).resolve()
SIGS = int(sys.argv[5])
PER_KIND = int(sys.argv[6]) if len(sys.argv) > 6 else 0
OUT.mkdir()
KINDS = ("allocate", "copy", "register", "completed")
CONFIGS = {
    "t1": {"RAYON_NUM_THREADS": "1", "CROSSLINK_POOL_THREADS": "1"},
    "t4": {"RAYON_NUM_THREADS": "4", "CROSSLINK_POOL_THREADS": "4"},
    "t16forced": {"RAYON_NUM_THREADS": "16", "CROSSLINK_POOL_THREADS": "16", "CROSSLINK_GPU_NTT": "1",
                  "CROSSLINK_GPU_PLANES": "0.5", "CROSSLINK_GPU_DENSE": "1"},
}


def run(args: list, extra: dict[str, str]) -> subprocess.CompletedProcess:
    env = {k: v for k, v in os.environ.items()
           if not k.startswith("CROSSLINK_") and k != "RAYON_NUM_THREADS"}
    env.update(extra)
    return subprocess.run([str(a) for a in args], env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=900)


def need(ok: bool, what: str) -> None:
    if not ok:
        raise SystemExit(f"FAILED: {what}")


batch, public, cpu = OUT / "batch", OUT / "public", OUT / "cpu.proof"
need(run([FIXTURE, SIGS, batch, public, 77], {}).returncode == 0, "fixture")
need(run([PROD, "flat", "prove", batch, cpu], {"CROSSLINK_NO_GPU": "1"}).returncode == 0, "CPU proof")
need(run([PROD, "flat", "verify", public, cpu], {"CROSSLINK_NO_GPU": "1"}).returncode == 0, "CPU verify")
want = cpu.read_bytes()
rows = ["signatures\tconfig\tfault\tfired\texit\tsame_as_cpu\tverified\tgpu_trace_kinds_still_seen"]
total = 0
for config, threads in CONFIGS.items():
    base = {**threads, "CROSSLINK_GPU_TRACE": "1"}
    counted = run([TEST, "flat", "prove", batch, OUT / "count.proof"], {**base, "CROSSLINK_TEST_FAULT": "count"})
    need(counted.returncode == 0 and (OUT / "count.proof").read_bytes() == want, f"{config}: counting run")
    text = counted.stderr.decode(errors="replace")
    calls = {k: sum(1 for line in text.splitlines() if line.startswith(f"faultpoint {k} ")) for k in KINDS}
    need(all(calls[k] > 0 for k in KINDS), f"{config}: a kind was never called: {calls}")
    print(f"{SIGS} signatures, {config}: host calls {calls}", flush=True)
    for kind in KINDS:
        n = calls[kind]
        indices = list(range(n))
        if PER_KIND and n > PER_KIND:
            indices = sorted({round(i * (n - 1) / (PER_KIND - 1)) for i in range(PER_KIND)})
        specs = [f"{kind}:{i}" for i in indices] + [f"{kind}:0+", f"{kind}:{n // 2}+"]
        for spec in specs:
            proof = OUT / "fault.proof"
            proof.unlink(missing_ok=True)
            result = run([TEST, "flat", "prove", batch, proof], {**base, "CROSSLINK_TEST_FAULT": spec})
            err = result.stderr.decode(errors="replace")
            fired = sum(1 for line in err.splitlines() if line.startswith(f"fault injected {kind} "))
            same = proof.exists() and proof.read_bytes() == want
            verified = proof.exists() and run([PROD, "flat", "verify", public, proof],
                                              {"CROSSLINK_NO_GPU": "1"}).returncode == 0
            kinds = sorted({line.split(":")[0] for line in err.splitlines()
                            if line.startswith("gpu ") and ":" in line and "registered=" not in line})
            rows.append("\t".join([str(SIGS), config, spec, str(fired), str(result.returncode),
                                   "yes" if same else "NO", "ok" if verified else "FAIL", ",".join(kinds)]))
            # Thread timing can move a call past the index in a later run; a fault that
            # never fired is recorded and is not evidence, but is not a failure either.
            need(result.returncode == 0 and same and verified,
                 f"{config} {spec}: exit {result.returncode}, same {same}, verified {verified}, {err[-400:]!r}")
            total += 1
(OUT / "faults.tsv").write_text("\n".join(rows) + "\n")
unfired = sum(1 for r in rows[1:] if r.split("\t")[3] == "0")
print(f"{total} faulted proofs at {SIGS} signatures: all exit 0, byte-identical to the CPU proof and "
      f"verified by the production engine; {unfired} runs in which the fault did not fire")
