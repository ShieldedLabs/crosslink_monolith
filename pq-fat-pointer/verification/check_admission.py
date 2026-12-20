#!/usr/bin/env python3
"""Check both admission executables against independent, deterministic cases.

Only reports the offset after the disclosed roster and opaque hint slots.
No vote or commitment is authenticated by either admission function.
"""
import argparse
import hashlib
from itertools import product
from pathlib import Path
import struct
import subprocess
import tempfile

from register import examples as evidence

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 1 << 20


def header(n, mask, height=1, round_no=1 << 31):
    return (bytes(range(64)) + struct.pack("<QIH", height, round_no, n)
            + mask.to_bytes(128, "little") + bytes(range(32)))


def row(number, stake):
    # Put a distinguishing byte near the end of some rows.
    key = (number + 1).to_bytes(48, "big" if number & 1 else "little")
    return key + struct.pack("<I", stake)


def corpus():
    statement = (ROOT / "lean/tests/vectors/packed-1024.public").read_bytes()
    proof = (ROOT / "engine/tests/vectors/flat-1024.proof").read_bytes()
    digests = dict(line.split()[::-1] for line in
                   (ROOT / "engine/measurements/blake3/full.sha256").read_text().splitlines())
    for name, data in [("h10.public", statement), ("h10.proof", proof)]:
        if digests[name] != hashlib.sha256(data).hexdigest():
            raise ValueError("Unexpected reference fixture " + name)
    yield "signed fixture", statement, proof, 135168
    for n in (1, 7, 8, 9, 31, 32, 33, 63, 64, 65, 1023, 1024):
        full = (1 << n) - 1
        raw = b"".join(row(i, 0xffffffff) for i in range(n))
        yield f"all {n}", header(n, full), raw + bytes(80*n), 132*n
        if n < 1024:
            yield f"unused bit {n}", header(n, full | (1 << n)), raw + bytes(80*(n+1)), None
        # A single signer with exactly the least possible weight for strict quorum.
        sparse = b"".join(row(i, 1) for i in range(n - 1))
        single = header(n, 1 << (n - 1), 1 << 56, 0xffffffff)
        yield f"sparse {n}", single, sparse + row(n-1, 2*n-1) + bytes(80), 52*n+80
        if n > 1:
            yield f"threshold {n}", single, sparse + row(n-1, 2*n-2) + bytes(80), None
    for weights in product((1, 2, 5), repeat=3):
        roster = b"".join(row(i, w) for i, w in enumerate(weights))
        for mask in range(8):
            selected = [w for i, w in enumerate(weights) if mask >> i & 1]
            prefix = roster + bytes(80 * len(selected))
            required = (2 * sum(weights)) // 3 + 1
            expected = len(prefix) if sum(selected) >= required else None
            yield f"quorum {weights}/{mask}", header(3, mask), prefix, expected
    for k in range(48):
        first = bytes(48) + struct.pack("<I", 1)
        key = bytes(k) + bytes([1]) + bytes(47-k)
        yield f"key byte {k}", header(2, 3), first + key + first[48:] + bytes(160), 264
    s, p = header(1, 1), row(0, 1) + bytes(80)
    for label, st, body in (
        ("zero seats", header(0, 1), p), ("too many seats", header(1025, 1), p),
        ("genesis", header(1, 1, height=0), p),
        ("round", header(1, 1, round_no=0x7fffffff), p),
        ("empty statement", b"", p), ("short statement", s[:-1], p),
        ("extra statement byte", s + b"!", p), ("empty proof", s, b""),
        ("short roster", s, p[:51]), ("short hints", s, p[:-1]),
        ("zero stake", s, row(0, 0) + bytes(80)),
        ("zero non-signer", header(2, 1), row(0, 3) + row(1, 0) + bytes(80)),
        ("duplicate non-signer key", header(2, 1), row(0, 3) + row(0, 1) + bytes(80)),
        ("oversize proof", s, p.ljust(LIMIT+1, b"!")),
    ):
        yield label, st, body, None
    yield "payload at byte limit", s, p.ljust(LIMIT, b"!"), 132
    yield "opaque suffix", s, p + b"opaque", 132
    yield "opaque root and hints", s[:-32] + bytes(32), p[:52] + b"?" * 80, 132


def direct_cases(cases):
    # The Aeneas interpreter constructs a list for each slice lookup.
    # Run up to 33 rows, plus fast length and high-bit rejections including
    # the last unused bit at length 1,023. The proof covers all lengths.
    for i, (_, st, _, _) in enumerate(cases):
        n = int.from_bytes(st[76:78], "little")
        mask = int.from_bytes(st[78:206], "little")
        if n <= 33 or n > 1024 or mask >> n:
            yield i


def check_regions(name, case, output):
    label, statement, proof, used = case
    if used is None:
        expected = "reject"
    else:
        rows = 52 * int.from_bytes(statement[76:78], "little")
        hints = 80 * int.from_bytes(statement[78:206], "little").bit_count()
        if used != rows + hints or used > len(proof):
            raise ValueError(f"Invalid expected prefix in {label}")
        expected = f"{used} {rows} {hints} {len(proof)-used}"
    if output != expected:
        raise ValueError(f"{name} on {label} returned {output}, expected {expected}")
    return output.split()[0]


def run_model(adapter, lean, paths, cases):
    chosen = list(direct_cases(cases))
    inputs = [name for i in chosen for name in paths[2*i:2*i+2]]
    cmd = [*lean, "-s", "1048576", "--run", str(adapter)]
    run = subprocess.run(cmd + inputs, check=True, text=True, stdout=subprocess.PIPE)
    results = ["skipped"] * len(cases)
    for i, output in zip(chosen, run.stdout.splitlines(), strict=True):
        results[i] = check_regions("Aeneas", cases[i], output)
    failed = results.count("reject")
    print(f"Extracted Aeneas model returned {len(chosen)} normal results "
          f"({len(chosen)-failed} exact offsets, {failed} rejections).")
    return results


def compare(formal, rust, lean, report=None, aeneas=None):
    cases = list(corpus())
    if not cases or len({row[0] for row in cases}) != len(cases):
        raise ValueError("Missing or duplicate admission cases")
    with tempfile.TemporaryDirectory() as work:
        paths = []
        for i, (_, statement, proof, _) in enumerate(cases):
            for ext, content in [("st", statement), ("proof", proof)]:
                path = Path(work) / f"{i}.{ext}"
                path.write_bytes(content)
                paths.append(str(path))
        outputs = {}
        for name, cmd in [
            ("Rust", [str(rust)]),
            ("Lean", [*lean, "--run", "RosterCli.lean"]),
        ]:
            run = subprocess.run(cmd + ["--regions"] + paths, cwd=formal, check=True, stdout=subprocess.PIPE,
                                 text=True)
            results = run.stdout.splitlines()
            if len(results) != len(cases):
                raise ValueError(f"{name} returned {len(results)} lines for {len(cases)} cases")
            outputs[name] = [check_regions(name, case, result)
                             for case, result in zip(cases, results, strict=True)]
        outputs["Header"] = evidence.check_headers(formal, lean, paths[::2])
        if aeneas is not None:
            outputs["Aeneas"] = run_model(aeneas, lean, paths, cases)
        elif report is not None:
            raise ValueError("An admission report needs the extracted model adapter")
    evidence.record(report, [evidence.describe("admission", label, statement, proof,
        "reject" if used is None else str(used)) for label, statement, proof, used in cases], outputs)
    passed = sum(row[3] is not None for row in cases)
    if aeneas is not None:
        direct = sum(1 for x in outputs["Aeneas"] if x not in {"skipped", "reject"})
        print(f"Reconstructed all three regions byte for byte on {passed} Rust and Lean inputs, "
              f"including {direct} direct model results.")
    print(f"Roster admission only. Lean and Rust agree on {len(cases)} decisions "
          f"({passed} exact offsets, {len(cases)-passed} rejections).")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--formal", type=Path, default=ROOT / "formal")
    parser.add_argument("--rust", type=Path,
                        default=ROOT / "verification/rust/target/release/examples/roster")
    parser.add_argument("--lean", help="Pinned executable with LEAN_PATH already set")
    parser.add_argument("--aeneas", type=Path, help="Official joint replay model adapter")
    parser.add_argument("--evidence", type=Path, help="New file for verified case results")
    args = parser.parse_args()
    compare(args.formal.resolve(), args.rust.resolve(),
            [args.lean] if args.lean else ["lake", "env", "lean"], args.evidence, args.aeneas)
