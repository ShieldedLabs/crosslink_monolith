"""Compare the public v4 view. The two adapters only receive a byte pair."""

import csv
import hashlib
from io import BytesIO
from pathlib import Path
import struct
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
STEMS = ("s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11")
FIELDS = (
    "fixture", "seats", "signers", "roots", "values", "challenges", "nonces",
    "openings", "rows", "events", "view_bytes", "v4_bytes", "framing_checks", "view_sha256",
)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def stage(fixtures, dest):
    """Copy exactly the sixteen digest-pinned public files into a fresh directory."""
    want = {stem + ext for stem in STEMS for ext in (".public", ".v4")}
    dest.mkdir()
    for manifest in (HERE.parent / "v4.sha256", HERE.parent / "small.sha256",
                     ROOT / "engine/measurements/blake3/full.sha256"):
        for line in manifest.read_text().splitlines():
            digest, name = line.split()
            if name in want:
                data = (fixtures / name).read_bytes()
                require(hashlib.sha256(data).hexdigest() == digest, f"fixture digest {name}")
                (dest / name).write_bytes(data)
                want.remove(name)
    require(not want, f"unpinned files {want}")


def check_view(statement, proof, view):
    """Independently parse the test transport up to the last byte."""
    data = BytesIO(view)

    def read(size):
        value = data.read(size)
        require(len(value) == size, "incomplete view")
        return value

    require(len(statement) == 238 and read(238) == statement, "public statement")
    n = int.from_bytes(statement[76:78], "little")
    k = int.from_bytes(statement[78:206], "little").bit_count()
    require(1 <= k <= n <= 1024, "signer count")
    size = 52 * n + 80 * k
    require(read(size) == proof[12:12 + size], "public roster and hints")
    counts = [0] * 5
    rows = 0
    while data.tell() < len(view):
        tag = read(1)[0]
        require(tag < 5, "unknown event")
        counts[tag] += 1
        if tag < 4:
            read((32, 24, 24, 8)[tag])
            continue
        _folds, _remaining, depth, count, words, final = struct.unpack("<5QB", read(41))
        require(depth <= 64 and final <= 1 and count and words, "opening metadata")
        require(count <= len(view) and 8 * words <= len(view), "oversize opening")
        for _ in range(count):
            index = int.from_bytes(read(8), "little")
            require(index < 1 << depth, "index range")
            read(8 * words)
        rows += count
    require(counts[0] == counts[3] == counts[4] > 0, "level count")
    return (n, k, *counts, rows, sum(counts), len(view))


def changed(st, packet):
    for i in range(12):
        frame = bytearray(packet)
        frame[i] ^= 1
        yield st, frame, "unsupported configuration" if i < 8 else "payload length"
    yield st, packet + b"\0", "payload length"
    yield st, packet[:-1], "payload length"
    yield st[:-1], packet, "io error: unexpected end of file"
    yield st + b"\0", packet, "Slice had bytes remaining after deserialization"


def rejected(dump, st, packet, work):
    """Match the same 16 rejection checks performed by ViewCases.lean."""
    path_a, path_b, out = (work / key for key in ("changed.public", "changed.v4", "bad.view"))
    failures = 0
    for a, b, reason in changed(st, packet):
        path_a.write_bytes(a)
        path_b.write_bytes(b)
        test = subprocess.run([dump, path_a, path_b, out], capture_output=True, text=True)
        require(test.returncode == 1 and test.stderr.strip() == "Error: " + reason
                and not out.exists(), f"expected {reason} on framing check {failures}")
        failures += 1
    require(failures == 16, "framing coverage")
    return failures


def compare(lean, dump, fixtures, work):
    public = work / "public"
    stage(fixtures, public)
    variants = work / "framing"
    variants.mkdir()
    with (work / "events.tsv").open("x", newline="") as log:
        table = csv.writer(log, delimiter="\t", lineterminator="\n")
        table.writerow(FIELDS)
        for stem in STEMS:
            st, packet = (public / (stem + ext) for ext in (".public", ".v4"))
            rust, model = (work / (stem + ext) for ext in (".rust-view", ".lean-view"))
            subprocess.run([dump, st, packet, rust], check=True, cwd=public)
            result = subprocess.run([lean, "-s", "131072", "--run", work / "formal/ViewCases.lean",
                                     st, packet, model], check=True, cwd=public,
                                    text=True, stdout=subprocess.PIPE)
            view = model.read_bytes()
            require(view == rust.read_bytes(), f"public view mismatch on {stem}")
            a, b = st.read_bytes(), packet.read_bytes()
            stats = check_view(a, b, view)
            require(stats == tuple(map(int, result.stdout.split())), f"counts on {stem}")
            negative = rejected(dump, a, b, variants)
            table.writerow([stem, *stats, len(b), negative, hashlib.sha256(view).hexdigest()])
            print(f"{stem} verified and matched {stats[-2]} events, {stats[-3]} rows, "
                  f"{negative} framing checks.", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: public.py LEAN DUMP M3_FIXTURES WORKSPACE")
    compare(*(Path(item).resolve(strict=True) for item in sys.argv[1:]))
