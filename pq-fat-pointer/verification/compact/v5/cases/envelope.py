"""Independent wire checks for the two full-size repeated-child fixtures."""
from pathlib import Path


def require(ok, what):
    if not ok:
        raise ValueError(what)


for n in (2, 8):
    packet = Path(f"full{n}.rec5").read_bytes()
    require(packet[:12] == b"CLB3MR05" + bytes((1, 1, 1, n)), "header")
    offset = 12
    for i in range(1, 1 + n):
        flat = Path(f"h1{i % 2}.v5").read_bytes()
        require(flat[:8] == b"CFP" + bytes((5, 1, 1, 0, 0)), "flat header")
        require(int.from_bytes(flat[8:12], "little") + 12 == len(flat) <= 1048576, "length")
        size = int.from_bytes(packet[offset:offset + 4], "little")
        offset += 4
        require(size == 182368, "full child front size")
        require(packet[offset:offset + size] == flat[12:12 + size], "explicit reduction")
        # There are four projection values per 1,024-signer child at rate one.
        offset += size + 4 * 24
    body = len(packet) - offset
    require(0 < body <= 1048576 and len(packet) <= 5281676, "parent size")
    print(f"children={n} envelope={len(packet)} records_and_header={offset} body={body}")
