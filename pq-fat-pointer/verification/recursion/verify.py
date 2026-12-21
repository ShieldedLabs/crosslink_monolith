"""Check all fixtures in fresh CLI processes using only the public inputs.

Also check that invalid inputs return the ordinary error exit code.
An abort, signal or timeout does not count as correct rejection.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(engine: Path, data: Path) -> None:
    accepted = 0
    rejected = 0

    def run(where: Path, rate: int, kind: str, args: list[str], good: bool = True) -> None:
        nonlocal accepted, rejected
        result = subprocess.run(
            [engine, "--log-inv-rate", str(rate), kind, "verify", *args],
            cwd=where, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env={**os.environ, "CROSSLINK_NO_GPU": "1"}, timeout=120,
        )
        if result.returncode != (0 if good else 1):
            raise RuntimeError(
                f"{kind} {args} rate {rate}, expected acceptance {good}, "
                f"exit {result.returncode}, {result.stderr[-500:]!r}"
            )
        accepted += good
        rejected += not good

    def isolated() -> tempfile.TemporaryDirectory:
        return tempfile.TemporaryDirectory(dir=data.parent)

    for row in (data / "parents.tsv").read_text().splitlines():
        label, rate, arity, *_ = row.split("\t")
        n = int(arity)
        r = int(rate)
        parent = data / label
        raw = (parent / "public").read_bytes()
        wire = (parent / "certificate").read_bytes()
        if len(raw) != n * 238:
            raise ValueError("Incorrect statement count")
        with isolated() as path:
            dest = Path(path)
            names = [str(i) for i in range(n)]
            for i, name in enumerate(names):
                (dest / name).write_bytes(raw[238*i:238*(i+1)])
            cert = dest / "parent"
            cert.write_bytes(wire)
            run(dest, r, "merge", [cert.name, *names])
            if label == "full":
                run(dest, r, "merge", [cert.name, *reversed(names)], False)
                run(dest, 2, "merge", [cert.name, *names], False)
                for bad in (wire[:-1], wire + b"\x00", wire[:8] + b"\x01" + wire[9:],
                            wire[:8] + b"\x02" + wire[9:]):
                    cert.write_bytes(bad)
                    run(dest, r, "merge", [cert.name, *names], False)

    for name in [f"{child}{rate}" for rate in range(1, 5) for child in ("a", "b")] + [
        "full0", "full1"
    ]:
        r = 1 if name.startswith("full") else int(name[-1])
        with isolated() as path:
            dest = Path(path)
            (dest / "statement").write_bytes((data / f"{name}.statement").read_bytes())
            (dest / "proof").write_bytes((data / f"{name}.flat").read_bytes())
            run(dest, r, "flat", ["statement", "proof"])
            if name.startswith("full"):
                (dest / "proof").write_bytes((data / "full" / f"{name[-1]}.prefix").read_bytes())
                run(dest, r, "flat", ["statement", "proof"], False)
    if (accepted, rejected) != (21, 8):
        raise RuntimeError(f"Incomplete test set, got {accepted} accepted and {rejected} rejected")
    print("Fresh CLI processes accepted 10 complete children and 11 parents and rejected 8 invalid inputs")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
