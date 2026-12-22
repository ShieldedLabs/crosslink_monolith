# Binary weights checked as bounded integers in the exponent.
def weight(x):
    bits = StackBuf(44)
    hint_witness(bits, "weight")
    raw = 0
    power = 1
    for i in unroll(0, 44):
        b = bits[43-i]
        assert b * b == b
        raw = raw * GEN + b
        power = power * power * (1 + 3 * b)
    assert raw == x
    return power

@inline
def pack_words(words: StackBuf(8)):
    first = pack64x2(words[0] + words[1] * GEN ** 32, words[2] + words[3] * GEN ** 32)
    second = pack64x2(words[4] + words[5] * GEN ** 32, words[6] + words[7] * GEN ** 32)
    return first, second

def node_digest(roster: StackBuf(8), bit0, bit1, index, width, total, signed):
    r0, r1 = pack_words(roster)
    digest = StackBuf(2)
    keccak_cells([r0, r1, bit0, bit1, index, width, total, signed], digest)
    return digest[0], digest[1]

def certify(roster: StackBuf(8), bit0, bit1, index, width, total, signed):
    out = StackBuf(2)
    if index == GEN:
        # At the root expose only the public statement. The slack witnesses
        # 3*signed = 2*total + 1 + slack. All powers are below 2^46.
        slack = hint_witness("slack")
        t = weight(total)
        s = weight(signed)
        assert s * s * s == t * t * GEN * weight(slack)
        a, b = node_digest(roster, bit0, bit1, index, width, 0, 0)
        out[0] = a
        out[1] = b
    else:
        a, b = node_digest(roster, bit0, bit1, index, width, total, signed)
        out[0] = a
        out[1] = b
    return out[0], out[1]

def seat(child, n, index, end, ident0, ident1):
    tabs = HeapBuf(1 + 2 * GROUPS * GROUP)
    tabs[1] = 0
    stake = hint_witness("stake")
    selected = hint_witness("selected")
    assert selected * selected == selected
    bitmap = StackBuf(2)
    keccak_cells([selected], bitmap)
    root = StackBuf(8)
    # Leaf indices begin at the next power of two. Only indices at or
    # above the public end of the roster may contain padding.
    if stake == 0:
        assert log(index / end) < 1025
        assert selected == 0
        assert n == 1
        for j in unroll(0, 8):
            root[j] = 0
    else:
        assert log(end / index * INV_GEN) < 1024
        pk = StackBuf(12)
        hint_witness(pk, "pk")
        block = StackBuf(16)
        for j in unroll(0, 12):
            block[j] = pk[j]
        block[12] = stake
        for j in unroll(13, 16):
            block[j] = 0
        leaf_key = LEAF_KEY_PLACEHOLDER
        roster = b3(0, leaf_key, block, 0, 0, 56, 75, 1)
        for j in unroll(0, 8):
            root[j] = roster[j]
        if selected == 1:
            assert n == GEN ** GROUPS
            bind_groups(tabs, child)
            words = StackBuf(8)
            hint_witness(words, "vote")
            for j in unroll(0, 8):
                check_word(words[j])
            a, b = pack_words(words)
            assert a == ident0
            assert b == ident1
            verify_blincs(tabs, pk, words)
        else:
            assert n == 1
    x, y = certify(root, bitmap[0], bitmap[1], index, GEN, stake, stake * selected)
    return x, y

def merge(child, index, width):
    half = hint_witness("half")
    assert log(half) < 1025
    assert half * half == width
    block = StackBuf(16)
    hint_witness(block, "roots")
    node_key = NODE_KEY_PLACEHOLDER
    root = b3(0, node_key, block, 0, 0, 64, 75, 1)
    bitmaps = StackBuf(4)
    hint_witness(bitmaps, "bitmaps")
    bitmap = StackBuf(2)
    keccak_cells(bitmaps, bitmap)
    counts = StackBuf(6)
    hint_witness(counts, "counts")
    for i in unroll(0, 2):
        assert weight(counts[2*i]) * weight(counts[2*i+1]) == weight(counts[4+i])
    for i in unroll(0, 2):
        roster = StackBuf(8)
        for j in unroll(0, 8):
            roster[j] = block[8*i+j]
        a, b = node_digest(roster, bitmaps[2*i], bitmaps[2*i+1], index * index * GEN ** i, half, counts[i], counts[2+i])
        child[GEN ** (2*i)] = a
        child[GEN ** (2*i+1)] = b
    x, y = certify(root, bitmap[0], bitmap[1], index, width, counts[4], counts[5])
    return x, y
