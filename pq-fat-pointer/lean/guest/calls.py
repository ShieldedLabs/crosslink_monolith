# Hash 36 individually encoded words. The compression proof ranges each
# word. A lookup on the other side must reproduce the exact same encoding.
def entry(key: StackBuf(8), block: StackBuf(16), lo, hi, n, flags, out: StackBuf(8)):
    data = StackBuf(18)
    for i in unroll(0, 4):
        data[i] = pack64x2(key[2*i], key[2*i+1])
        data[14+i] = pack64x2(out[2*i], out[2*i+1])
    for i in unroll(0, 8):
        data[4+i] = pack64x2(block[2*i], block[2*i+1])
    data[12] = pack64x2(lo, hi)
    data[13] = pack64x2(n, flags)
    digest = StackBuf(2)
    keccak_cells(data, digest)
    return digest[0], digest[1]

def compression_group(tabs):
    rows = HeapBuf(2 * GROUP)
    for i in mul_range(1, GEN ** GROUP):
        key = StackBuf(8)
        block = StackBuf(16)
        ctrl = StackBuf(4)
        hint_witness(key, "key")
        hint_witness(block, "block")
        hint_witness(ctrl, "ctrl")
        out = b3(tabs, key, block, ctrl[0], ctrl[1], ctrl[2], ctrl[3], 0)
        a, b = entry(key, block, ctrl[0], ctrl[1], ctrl[2], ctrl[3], out)
        rows[i*i] = a
        rows[i*i*GEN] = b
    digest = StackBuf(2)
    keccak_cells(rows[0:2 * GROUP], digest)
    return digest[0], digest[1]

def bind_groups(tabs, child):
    for i in mul_range(1, GEN ** GROUPS):
        rows = tabs * GEN * i ** (2 * GROUP)
        hint_witness(rows[0:2 * GROUP], "rows")
        digest = StackBuf(2)
        keccak_cells(rows[0:2 * GROUP], digest)
        child[i*i] = digest[0]
        child[i*i*GEN] = digest[1]
    return

def query(tabs, key: StackBuf(8), block: StackBuf(16), lo, hi, n, flags):
    out = StackBuf(8)
    hint_witness(out, "answer")
    idx = hint_witness("idx")
    assert log(idx) < GROUP * GROUPS
    a, b = entry(key, block, lo, hi, n, flags, out)
    row = tabs * GEN * idx * idx
    assert row[1] == a
    assert row[GEN] == b
    return out
