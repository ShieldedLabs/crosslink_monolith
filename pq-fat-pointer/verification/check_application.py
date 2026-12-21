#!/usr/bin/env python3
"""Compare the Lean application relation with Rust on deterministic test votes.

These are raw witness files containing signatures. The adapters parse an
existing test format. Neither adapter verifies a succinct proof.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from register import examples as evidence

ROOT = Path(__file__).resolve().parents[1]
STATEMENT = ROOT / "statement"
CONTEXT = 206
ROWS = CONTEXT + 8
SIG = 6656
RECORD = 8 + 48 + 4 + 1 + 8 + SIG


def fixture(directory, examples, seats, height=10, source=None):
    """Use only the test keys from statement/examples/fixture.rs."""
    prefix = (source or directory) / f"h{height}"
    statement, batch = prefix.with_suffix(".public"), prefix.with_suffix(".batch")
    if source is None:
        subprocess.run([examples / "fixture", str(seats), batch, statement, str(height)],
                       cwd=STATEMENT, check=True)
    pub, raw = statement.read_bytes(), batch.read_bytes()
    if (len(pub) != 238 or len(raw) != ROWS + RECORD * seats or
            pub[:CONTEXT] != raw[:CONTEXT] or
            int.from_bytes(pub[76:78], "little") != seats or
            int.from_bytes(pub[78:CONTEXT], "little") != 2**seats - 1 or
            int.from_bytes(raw[CONTEXT:ROWS], "little") != seats):
        raise ValueError(f"Unexpected layout of {seats}-seat test vote")
    if seats == 1024:
        digests = dict(line.split()[::-1] for line in
                       (ROOT / "engine/measurements/blake3/full.sha256").read_text().splitlines())
        for path, data in [(statement, pub), (batch, raw)]:
            if hashlib.sha256(data).hexdigest() != digests[path.name]:
                raise ValueError("Full fixture digest differs from baseline for " + path.name)
    return pub, raw


def flip(data, offset):
    return data[:offset] + bytes([data[offset] ^ 1]) + data[offset+1:]


def sparse_votes(examples, pub, raw):
    """Exercise the exact weighted threshold at byte, word and endpoint boundaries."""
    def example(n, weight, indices, good):
        if (len(set(indices)) != len(indices) or not all(0 <= i < n for i in indices)
                or not (8 < n <= 1024 and 0 < weight < 2**32)):
            raise ValueError("Invalid sparse roster parameters")
        k = len(indices)
        if good != (2 * (n - k) < k * weight):
            raise ValueError("Sparse test disagrees with the threshold equation")
        # Rust reconstructs the ordered commitment. Independently check the
        # generation of every other byte against the pinned public input.
        cmd = [examples / "mask_fixture", str(n), str(weight), *map(str, indices)]
        pair = subprocess.run(cmd, input=raw, stdout=subprocess.PIPE, check=True).stdout
        statement, witness = pair[:238], pair[238:]
        bitmap = sum(1 << i for i in indices)
        context = pub[:76] + n.to_bytes(2, "little") + bitmap.to_bytes(128, "little")
        body = bytearray(context + n.to_bytes(8, "little"))
        for i in range(n):
            offset = ROWS + RECORD * i
            body.extend(raw[offset:offset+56])
            if i in indices:
                body.extend(weight.to_bytes(4, "little"))
                body.extend(raw[offset+60:offset+RECORD])
            else:
                body.extend((1).to_bytes(4, "little") + bytes(1))
        if (statement[:CONTEXT] != context or witness != body or
                len(body) != ROWS + 61*n + (8+SIG)*k):
            raise ValueError("Unexpected sparse test layout")
        return f"sparse {n} {weight} {indices}", statement, witness, good

    for n, indices in [(9, (7, 8)), (33, (31, 32)), (1023, (1022,)),
                       (1024, (0,)), (1024, (1023,)), (1024, (0, 31, 32, 1023))]:
        boundary, remainder = divmod(2 * (n - len(indices)), len(indices))
        if remainder:
            raise ValueError("Expected an integral two-thirds boundary")
        tie = example(n, boundary, indices, False)
        more = example(n, boundary + 1, indices, True)
        if tie[1][CONTEXT:] == more[1][CONTEXT:]:
            raise ValueError("The two sparse test roots should differ")
        yield tie
        yield more
    yield example(1024, 1, (), False)
    yield example(1024, 2**32-1, (1023,), True)


def cases(directory, examples, full, source):
    for n in (1, 3, 8):
        yield f"all {n}", *fixture(directory, examples, n), True
    pub, raw = fixture(directory, examples, 3)
    rows = [raw[ROWS+i*RECORD:ROWS+(i+1)*RECORD] for i in range(3)]
    stakes = [int.from_bytes(row[56:60], "little") for row in rows]
    if stakes != [3, 2, 1]:
        raise ValueError("Test roster must have stakes 3, 2 and 1")

    def selected(mask):
        st = pub[:78] + bytes([mask]) + pub[79:]
        data = [row if mask >> i & 1 else row[:60] + b"\x00" for i, row in enumerate(rows)]
        return st, st[:CONTEXT] + raw[CONTEXT:ROWS] + b"".join(data)

    # Same keys, commitment and vote in all eight cases. Only masks 011 and
    # 111 exceed four units out of six. Mask 101 is exactly two thirds.
    for mask in range(8):
        yield f"bitmap {mask:03b}", *selected(mask), mask in (3, 7)
    sparse, body = selected(3)
    # Structural errors have no typed raw witness. Keep each bincode vector
    # length consistent with its payload where possible, so field width is
    # tested independently from mere truncation or trailing bytes.
    yield "layout empty public", b"", raw, False
    yield "layout empty batch", pub, b"", False
    yield "layout partial context", pub, raw[:CONTEXT - 1], False
    yield "layout partial count", pub, raw[:ROWS - 1], False
    yield "layout count disagrees", pub, pub[:CONTEXT] + (2).to_bytes(8, "little") + b"".join(rows[:2]), False
    yield "layout invalid option tag", pub, raw[:ROWS + 60] + b"\x02" + raw[ROWS + 61:], False
    yield "layout absent last tag", sparse, body[:-1], False
    yield "layout truncated first length", pub, raw[:ROWS + 7], False
    for label, offset, width in (("key", ROWS, 48), ("signature", ROWS + 61, SIG)):
        payload = raw[offset + 8:offset + 8 + width]
        suffix = raw[offset + 8 + width:]
        for desc, changed in (("short", payload[:-1]), ("long", payload + b"!")):
            value = len(changed).to_bytes(8, "little") + changed
            yield f"layout {desc} {label}", pub, raw[:offset] + value + suffix, False

    yield "extra signature", sparse, body[:ROWS] + raw[ROWS:], False
    yield "missing signature", pub, raw[:ROWS] + body[ROWS:], False
    yield "extra statement byte", pub + b"!", raw, False
    yield "truncated statement", pub[:-1], raw, False
    yield "truncated last signature", pub, raw[:-1], False
    yield "extra batch byte", pub, raw + b"!", False
    yield "wrong commitment", flip(pub, 237), raw, False
    yield "wrong public vote", flip(pub, 32), raw, False
    for name, pos in (("namespace", 0), ("vote hash", 63), ("height", 64),
                      ("round", 72), ("high bit", 90)):
        yield name, flip(pub, pos), flip(raw, pos), False
    for name, pos in (("key", 55), ("stake", 56), ("salt", 69), ("FORS", 69 + 32),
                      ("hypertree", 69 + 32 + 192 * 16), ("last sibling", RECORD - 1)):
        yield name, pub, flip(raw, ROWS + pos), False
    yield "row order", pub, raw[:ROWS] + rows[1] + rows[0] + rows[2], False
    yield "repeat key", pub, raw[:ROWS] + rows[0] + rows[0] + rows[2], False
    wrong = rows[0][:69] + rows[1][69:] + rows[1][:69] + rows[0][69:]
    yield "signatures exchanged", pub, raw[:ROWS] + wrong + rows[2], False
    if full:
        for h in [10, 11]:
            pub, raw = fixture(directory, examples, 1024, h, source)
            yield f"h{h} full", pub, raw, True
            if h == 10:
                yield from sparse_votes(examples, pub, raw)


def full_rows(raw: bytes) -> bytes:
    """Repack an all-signers test batch into the v3 roster representation."""
    n = int.from_bytes(raw[CONTEXT:ROWS], "little")
    if not (1 <= n <= 1024 and len(raw) == ROWS + RECORD * n):
        raise ValueError("Expected a complete, fully selected batch")
    buf = bytearray()
    for off in range(ROWS, len(raw), RECORD):
        if (int.from_bytes(raw[off:off+8], "little") != 48 or raw[off+60] != 1 or
                int.from_bytes(raw[off+61:off+69], "little") != SIG):
            raise ValueError("Invalid full roster test row")
        buf.extend(raw[off+8:off+60])
    return bytes(buf)


def align_files(votes: dict, full: bool):
    """Various matching and different inputs for the same roster prefix."""
    raw = votes["all 3"][1].read_bytes()
    roster = full_rows(raw)
    slots = bytes(range(240))
    tail = b"sample"
    all_three = roster + slots
    two = roster + slots[:160]
    moved = roster[52:104] + roster[:52] + roster[104:]
    heavier = roster[:48] + (4).to_bytes(4, "little") + roster[52:]
    # The fixed and submitted policies see exactly the same two input files.
    yield "empty suffix", "fixed", "all 3", "all 3", all_three, True, True
    yield "preserved suffix", "fixed", "all 3", "all 3", all_three + tail, True, True
    yield "fixed bitmap", "fixed", "all 3", "bitmap 011", two, True, False
    yield "submitted bitmap", "submitted", "all 3", "bitmap 011", two, True, True
    yield "different order", "fixed", "all 3", "all 3", moved + slots, True, False
    yield "different stake", "fixed", "all 3", "all 3", heavier + slots, True, False
    yield "exchanged signatures", "fixed", "all 3", "signatures exchanged", all_three, True, False
    yield "other root", "fixed", "wrong commitment", "wrong commitment", all_three, True, False
    yield "other vote", "submitted", "wrong public vote", "all 3", all_three, True, False
    yield "missing hint byte", "fixed", "all 3", "all 3", all_three[:-1], False, False
    yield "two thirds", "submitted", "all 3", "bitmap 101", two, False, False
    yield "partial batch", "fixed", "all 3", "layout partial count", all_three, True, False
    if full:
        buf = (ROOT / "engine/tests/vectors/flat-1024.proof").read_bytes()
        member_bytes = full_rows(votes["h10 full"][1].read_bytes())
        if len(member_bytes) != 53248 or not buf.startswith(member_bytes):
            raise ValueError("The raw vote and the signed fixture have different rosters")
        yield "signed fixture", "fixed", "h10 full", "h10 full", buf, True, True


def compare_rosters(formal, lean, votes, full, directory, report):
    """Exercise the raw batch, caller pins and returned roster together."""
    native = ROOT / "verification/rust/target/release/examples/roster"
    if not native.is_file():
        raise ValueError("Build the portable roster example before running the combined check")
    rust_args, lean_args, cases = [], [], []
    for name, mode, pins, vote, proof, admitted, matched in align_files(votes, full):
        st, batch = votes[vote]
        buf = directory / f"roster-{len(cases)}.proof"
        buf.write_bytes(proof)
        rust_args.extend((st, buf))
        lean_args.extend((mode, votes[pins][0], st, batch, buf))
        public = st.read_bytes()
        front = 52 * int.from_bytes(public[76:78], "little")
        hints = 80 * int.from_bytes(public[78:206], "little").bit_count()
        suffix = len(proof) - front - hints
        expected = f"{front+hints} {front} {hints} {suffix}" if admitted else "reject"
        result = f"match {hints} {suffix}" if matched else "no match"
        receipt = dict(name=name, mode=mode, pins=pins, vote=vote, size=len(proof),
                       proof=hashlib.sha256(proof).hexdigest(), admitted=admitted, matched=matched,
                       roster=hashlib.sha256(proof[:front]).hexdigest() if admitted else None)
        cases.append((expected, result, receipt))
    native_rows = subprocess.run([native, "--regions", *rust_args], check=True, text=True,
                                 stdout=subprocess.PIPE).stdout.splitlines()
    reference = subprocess.run([*lean, "-s", "131072", "--run", "RosterComparisonCli.lean", *lean_args],
                               cwd=formal, check=True, text=True, stdout=subprocess.PIPE).stdout.splitlines()
    for (expected, result, row), rust, joint in zip(cases, native_rows, reference, strict=True):
        if (expected, result) != (rust, joint):
            raise ValueError(f"Unexpected paired result for {row['name']}. Rust {rust}, Lean {joint}")
    rows = [row for _, _, row in cases]
    hits = sum(row["matched"] for row in rows)
    if report is not None:
        with report.with_name("rosters.json").open("x") as stream:
            json.dump(rows, stream, sort_keys=True)
    print(f"Compared the caller, signed batch and proof roster on {len(rows)} inputs "
          f"({hits} matches, {len(rows)-hits} rejections).")


def compare(formal, lean, full, source, report=None):
    target = STATEMENT / "target"
    subprocess.run(["cargo", "build", "--locked", "--release", "--target-dir", target,
                    "--example", "witness_check", "--example", "fixture", "--example", "mask_fixture"],
                   cwd=STATEMENT, check=True)
    examples = target / "release/examples"
    with tempfile.TemporaryDirectory() as work:
        labels, files, examples_run, outputs, votes = {}, [], [], {}, {}
        for label, pub, raw, good in cases(Path(work), examples, full, source):
            if label in labels:
                raise ValueError("Repeated test case " + label)
            labels[label] = "accept" if good else "reject"
            examples_run.append(evidence.describe("vote", label, pub, raw, labels[label]))
            for ext, data in [("public", pub), ("batch", raw)]:
                out = Path(work) / f"case-{len(labels)}.{ext}"
                out.write_bytes(data)
                files.append(str(out))
            votes[label] = (Path(files[-2]), Path(files[-1]))
        for who, cmd in [("Rust", [examples / "witness_check"]),
                         ("Lean", [*lean, "--run", "WitnessCli.lean", "--trace"])]:
            run = subprocess.run(cmd + files, cwd=formal, text=True,
                                 stdout=subprocess.PIPE, check=True)
            values = run.stdout.splitlines()
            if len(values) != len(labels):
                raise ValueError(f"{who} returned {len(values)} results for {len(labels)} cases")
            for (label, want), actual in zip(labels.items(), values, strict=True):
                if who == "Lean" and not (label.startswith(("layout ", "sparse ")) or label.endswith(" full") or label in {
                    "extra statement byte", "truncated statement", "truncated last signature",
                    "extra batch byte", "wrong public vote",
                }):
                    want += " traced"
                if actual != want:
                    raise ValueError(f"{who} on {label} returned {actual}, expected {want}")
            outputs[who] = values
        if report is not None:
            compare_rosters(formal, lean, votes, full, Path(work), report)
        outputs["Header"] = evidence.check_headers(formal, lean, files[::2])
        evidence.record(report, examples_run, outputs)
        passed = sum(v == "accept" for v in labels.values())
        print(f"Raw witnesses. Lean and Rust agree on {len(labels)} decisions "
              f"({passed} accepted, {len(labels)-passed} rejected).")
        structural = sum(label.startswith("layout ") for label in labels)
        print(f"Raw decisions include {structural} malformed layouts rejected in Lean and Rust.")
        traced = sum(value.endswith(" traced") for value in values)
        print(f"The disclosed Lean plan matched direct verification on {traced} decoded small witnesses.")
        if full:
            sparse = [v for k, v in labels.items() if k.startswith("sparse ")]
            print(f"Checked {len(sparse)} sparse vote cases ({sparse.count('accept')} accepted, "
                  f"{sparse.count('reject')} rejected).")
            print("Verified both 1,024-signature witnesses h10 and h11 against the pinned digests.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--formal", type=Path, default=ROOT / "formal")
    parser.add_argument("--lean", help="Pinned executable with LEAN_PATH already set")
    tests = parser.add_mutually_exclusive_group()
    tests.add_argument("--full", action="store_true", help="Regenerate two full signed votes")
    tests.add_argument("--full-fixtures", type=Path, help="Reuse pinned h10 and h11 test files")
    parser.add_argument("--evidence", type=Path, help="New file for verified case results")
    args = parser.parse_args()
    compare(args.formal.resolve(), [args.lean] if args.lean else ["lake", "env", "lean"],
            args.full or args.full_fixtures is not None, args.full_fixtures, args.evidence)
