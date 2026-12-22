"""Recursive regression run on one machine, from public deterministic fixtures.

Every flat child is proved, then verified by a separate process. Every parent is
verified by a separate process in a new directory holding only the ordered public
statements and the parent. Rejections must be the ordinary error exit (1): a signal,
an abort or a timeout is reported as a fault, never as a rejection.

usage: regress.py ENGINE FIXTURES NEW_DIRECTORY [small|full|all]
"""
from __future__ import annotations

import hashlib
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ENGINE = Path(sys.argv[1]).resolve()
FIXTURES = Path(sys.argv[2]).resolve()
OUT = Path(sys.argv[3]).resolve()
WHICH = sys.argv[4] if len(sys.argv) > 4 else "all"
OUT.mkdir()
ROWS: list[str] = []
COUNTS = {"children": 0, "parents": 0, "rejections": 0, "refusals": 0}


def log_ceil(n: int) -> int:
    return 0 if n <= 1 else (n - 1).bit_length()


def mu(signers: int) -> int:
    """The stack dimension of RecSchedule.stack: children of one parent share it."""
    active = signers * 561
    block = max(10, log_ceil(active) - 4)
    strips = 3 * ((active + (1 << block) - 1) >> block)
    return block + 6 + log_ceil(strips)


def run(args: list[str], env: dict[str, str] | None = None, cwd: Path | None = None,
        timeout: int = 1800) -> subprocess.CompletedProcess:
    full = {k: v for k, v in os.environ.items() if not k.startswith("CROSSLINK_")}
    full.update(env or {})
    return subprocess.run(args, cwd=cwd, env=full, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=timeout)


def need(ok: bool, what: str) -> None:
    if not ok:
        raise SystemExit(f"FAILED: {what}")


CPU = {"CROSSLINK_NO_GPU": "1"}


def gpu(threads: int) -> dict[str, str]:
    return {"RAYON_NUM_THREADS": str(threads), "CROSSLINK_POOL_THREADS": str(threads),
            "CROSSLINK_GPU_TRACE": "1"}


class Child:
    def __init__(self, name: str, seats: int, signers: str, stakes: str, height: int,
                 count: int, rate: int = 1):
        self.name, self.count, self.rate = name, count, rate
        self.batch = OUT / f"{name}.batch"
        self.public = OUT / f"{name}.public"
        self.proof = OUT / f"{name}.proof"
        self.kernels = ""
        result = run([str(FIXTURES), str(seats), signers, stakes, str(height),
                      str(self.batch), str(self.public)])
        need(result.returncode == 0, f"fixture {name}: {result.stderr[-300:]!r}")

    def prove(self, env: dict[str, str], label: str) -> "Child":
        result = run([str(ENGINE), "--log-inv-rate", str(self.rate), "flat", "prove",
                      str(self.batch), str(self.proof)], env)
        need(result.returncode == 0, f"prove {self.name}: {result.stderr[-300:]!r}")
        text = result.stderr.decode(errors="replace")
        seen = sorted({line.split(":")[0] for line in text.splitlines()
                       if line.startswith("gpu ") and ":" in line})
        self.kernels = label + ("[" + ",".join(seen) + "]" if seen else "[no Metal dispatch]")
        # A separate process, without the batch, checks the child.
        check = run([str(ENGINE), "--log-inv-rate", str(self.rate), "flat", "verify",
                     str(self.public), str(self.proof)], CPU)
        need(check.returncode == 0, f"verify {self.name}: {check.stderr[-300:]!r}")
        COUNTS["children"] += 1
        return self


def verify_parent(parent: bytes, publics: list[bytes], rate: int, good: bool, why: str) -> None:
    """Fresh process, fresh directory, only the statements and the parent."""
    with tempfile.TemporaryDirectory(dir=OUT) as path:
        dest = Path(path)
        names = []
        for i, raw in enumerate(publics):
            (dest / str(i)).write_bytes(raw)
            names.append(str(i))
        (dest / "parent").write_bytes(parent)
        result = run([str(ENGINE), "--log-inv-rate", str(rate), "merge", "verify",
                      "parent", *names], CPU, cwd=dest, timeout=600)
        need(result.returncode == (0 if good else 1),
             f"{why}: expected {'acceptance' if good else 'rejection (exit 1)'}, "
             f"exit {result.returncode}, {result.stderr[-300:]!r}")
        if not good:
            COUNTS["rejections"] += 1


def merge(label: str, children: list[Child], rate: int = 1, negatives: bool = True) -> bytes:
    need(len({mu(c.count) for c in children}) == 1, f"{label}: mixed stack dimensions")
    target = OUT / f"{label}.parent"
    args = [str(ENGINE), "--log-inv-rate", str(rate), "merge", "prove", str(target)]
    for c in children:
        args += [str(c.public), str(c.proof)]
    # wait4 gives this one process's peak resident size (bytes on macOS).
    env = {k: v for k, v in os.environ.items() if not k.startswith("CROSSLINK_")}
    start = time.monotonic()
    proc = subprocess.Popen(args, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    errors = proc.stderr.read()
    _, status, usage = os.wait4(proc.pid, 0)
    seconds = time.monotonic() - start
    need(os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, f"merge {label}: {errors[-300:]!r}")
    peak = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    wire = target.read_bytes()
    publics = [c.public.read_bytes() for c in children]
    need(all(len(p) == 238 for p in publics), "statement size")
    verify_parent(wire, publics, rate, True, f"{label} accepted")
    COUNTS["parents"] += 1
    rejected = 0
    if negatives:
        before_count = COUNTS["rejections"]
        if publics != publics[::-1]:
            verify_parent(wire, publics[::-1], rate, False, f"{label} reversed statements")
        if len({c.name for c in children}) > 1:
            swapped = [publics[-1]] + publics[1:]
            if swapped != publics:
                verify_parent(wire, swapped, rate, False, f"{label} substituted statement")
        verify_parent(wire, publics[:-1], rate, False, f"{label} missing statement") \
            if len(publics) > 2 else None
        verify_parent(wire, publics, 2 if rate == 1 else 1, False, f"{label} other profile")
        verify_parent(wire[:-1], publics, rate, False, f"{label} truncated")
        verify_parent(wire + b"\0", publics, rate, False, f"{label} trailing byte")
        # One flipped bit in the tag, the first record header, the first child's
        # prefix, the last scalar slot region and the packed body.
        for at in (0, 8, 9, 13 + 40, len(wire) // 2, len(wire) - 40):
            bad = bytearray(wire)
            bad[at] ^= 1
            verify_parent(bytes(bad), publics, rate, False, f"{label} bit flipped at {at}")
        rejected = COUNTS["rejections"] - before_count
    ROWS.append("\t".join([
        label, str(rate), str(len(children)), ",".join(c.name for c in children),
        ",".join(str(c.count) for c in children), ";".join(c.kernels for c in children),
        str(len(wire)), hashlib.sha256(wire).hexdigest(), f"{seconds:.2f}",
        f"{peak / (1 << 30):.2f}", str(rejected)]))
    print(ROWS[-1], flush=True)
    return wire


def refuse(label: str, args: list[str]) -> None:
    """The prover must decline with the ordinary error exit."""
    result = run(args)
    need(result.returncode == 1, f"{label}: expected refusal (exit 1), exit {result.returncode}, "
         f"{result.stderr[-300:]!r}")
    COUNTS["refusals"] += 1
    print(f"{label}\trefused", flush=True)


def small() -> None:
    a = Child("a8h10", 8, "all", "desc", 10, 8).prove(CPU, "cpu")
    b = Child("b8h11", 8, "all", "desc", 11, 8).prove(gpu(4), "gpu4")
    c = Child("c6h10", 6, "all", "desc", 10, 6).prove(CPU, "cpu")
    d = Child("d12sparse", 12, "skip:4", "desc", 12, 9).prove(gpu(1), "gpu1")
    e = Child("e5of7", 7, "first:5", "equal", 13, 5).prove(CPU, "cpu")
    need(len({mu(x.count) for x in (a, b, c, d, e)}) == 1, "small pool dimension")
    merge("s2", [a, b])
    merge("s2dup", [a, a])
    merge("s2rosters", [a, c])
    merge("s3", [a, c, d])
    merge("s3aba", [a, b, a])
    merge("s4", [d, c, b, a])
    merge("s5", [a, b, c, d, e])
    merge("s6", [e, e, d, c, b, a])
    merge("s7", [a, b, c, d, e, a, b])
    merge("s8", [a, b, c, d, e, d, c, b])
    for rate in (2, 3, 4):
        x = Child(f"r{rate}a", 8, "all", "desc", 10, 8, rate).prove(CPU, "cpu")
        y = Child(f"r{rate}d", 12, "skip:4", "desc", 11, 9, rate).prove(CPU, "cpu")
        merge(f"s2rate{rate}", [x, y], rate)
    # Refusals: one child, nine children, mixed stack dimensions, no strict quorum.
    two = Child("two", 2, "all", "desc", 10, 2).prove(CPU, "cpu")
    need(mu(2) != mu(8), "expected different dimensions")
    base = [str(ENGINE), "merge", "prove"]
    refuse("one child", base + [str(OUT / "x1"), str(a.public), str(a.proof)])
    refuse("nine children", base + [str(OUT / "x9")] + [str(p) for _ in range(9)
                                                         for p in (a.public, a.proof)])
    refuse("mixed dimensions", base + [str(OUT / "xmu"), str(a.public), str(a.proof),
                                       str(two.public), str(two.proof)])
    refuse("child under another statement", base + [str(OUT / "xst"), str(b.public),
                                                    str(a.proof), str(a.public), str(a.proof)])
    q = Child("thirds", 9, "first:6", "equal", 10, 6)
    refuse("exactly two thirds of the stake", [str(ENGINE), "flat", "prove",
                                               str(q.batch), str(q.proof)])


def full() -> None:
    kids = [
        Child("f10", 1024, "all", "desc", 10, 1024).prove(gpu(4), "gpu4"),
        Child("f11", 1024, "all", "desc", 11, 1024).prove(CPU, "cpu"),
        Child("f12", 1024, "all", "desc", 12, 1024).prove(gpu(1), "gpu1"),
        Child("f13", 1024, "all", "desc", 13, 1024).prove(
            {"CROSSLINK_GPU_TRACE": "1"}, "default"),
    ]
    part = Child("f600", 600, "all", "desc", 20, 600).prove(gpu(2), "gpu2")
    sparse = Child("f1024sparse", 1024, "skip:5", "desc", 21, 1024 - 205).prove(gpu(4), "gpu4")
    need(mu(600) == mu(1024) == mu(1024 - 205), "full pool dimension")
    merge("f2", kids[:2])
    merge("f2dup", [kids[0], kids[0]], negatives=False)
    merge("f3mixed", [kids[0], part, sparse])
    for h in range(14, 18):
        kids.append(Child(f"f{h}", 1024, "all", "desc", h, 1024).prove(
            gpu(4) if h % 2 else CPU, "gpu4" if h % 2 else "cpu"))
    merge("f8", kids, negatives=False)


if WHICH in ("small", "all"):
    small()
if WHICH in ("full", "all"):
    full()
header = "label\trate\tarity\tchildren\tsigners\tchild provers\tparent bytes\tsha256\tmerge s\tpeak GiB\trejections"
(OUT / "results.tsv").write_text(header + "\n" + "\n".join(ROWS) + "\n")
print(f"{COUNTS['children']} children and {COUNTS['parents']} parents accepted by separate "
      f"processes, {COUNTS['rejections']} altered inputs rejected with exit 1, "
      f"{COUNTS['refusals']} prover refusals")
