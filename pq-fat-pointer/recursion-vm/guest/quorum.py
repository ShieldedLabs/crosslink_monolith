@inline
def pack_words(words: StackBuf(8)):
    first = pack64x2(words[0] + words[1] * GEN ** 32, words[2] + words[3] * GEN ** 32)
    second = pack64x2(words[4] + words[5] * GEN ** 32, words[6] + words[7] * GEN ** 32)
    return first, second

def node_digest(r0, r1, bit0, bit1, index, width, total, signed):
    digest = StackBuf(2)
    keccak_cells([r0, r1, bit0, bit1, index, width, total, signed], digest)
    return digest[0], digest[1]

def certify(lut, r0, r1, bit0, bit1, index, width, total, signed):
    out = StackBuf(2)
    if index == GEN:
        # Expose only the public statement at the root. The slack witnesses
        # 3*signed = 2*total + 1 + slack. See `roster_weight` for the bounds.
        slack = hint_witness("slack")
        t = roster_weight(lut, total)
        s = roster_weight(lut, signed)
        assert s * s * s == t * t * GEN * roster_weight(lut, slack)
        a, b = node_digest(r0, r1, bit0, bit1, index, width, 0, 0)
        out[0] = a
        out[1] = b
    else:
        a, b = node_digest(r0, r1, bit0, bit1, index, width, total, signed)
        out[0] = a
        out[1] = b
    return out[0], out[1]

def merge(lut, child, index, width):
    half = hint_witness("half")
    assert log(half) < 1025
    assert half * half == width
    block = StackBuf(16)
    hint_witness(block, "roots")
    node_key = NODE_KEY_PLACEHOLDER
    root = b3(lut, node_key, block, 64, 75)
    r0, r1 = pack_words(root)
    bitmaps = StackBuf(4)
    hint_witness(bitmaps, "bitmaps")
    bitmap = StackBuf(2)
    keccak_cells(bitmaps, bitmap)
    counts = StackBuf(6)
    hint_witness(counts, "counts")
    for i in unroll(0, 2):
        assert roster_weight(lut, counts[2*i]) * roster_weight(lut, counts[2*i+1]) == roster_weight(lut, counts[4+i])
    for i in unroll(0, 2):
        roster = StackBuf(8)
        for j in unroll(0, 8):
            roster[j] = block[8*i+j]
        c0, c1 = pack_words(roster)
        a, b = node_digest(c0, c1, bitmaps[2*i], bitmaps[2*i+1], index * index * GEN ** i, half, counts[i], counts[2+i])
        child[GEN ** (2*i)] = a
        child[GEN ** (2*i+1)] = b
    x, y = certify(lut, r0, r1, bitmap[0], bitmap[1], index, width, counts[4], counts[5])
    return x, y

# Merge a complete binary roster subtree, checking each inner digest.
# The child proofs are ordered by increasing roster index.
def branch(lut, child, index, width, depth: Const):
    unit = hint_witness("unit")
    assert log(unit) < 1025
    assert unit != 1
    assert width == unit ** (2 ** depth)
    tree = HeapBuf(32)
    for level in unroll(0, depth):
        for j in unroll(0, 2 ** level):
            pos = const(2 ** level + j)
            dst = tree * GEN ** (4*pos)
            a, b = merge(lut, dst, index ** (2 ** level) * GEN ** j, unit ** (2 ** (depth-level)))
            if const(level == 0):
                tree[GEN ** 2] = a
                tree[GEN ** 3] = b
            else:
                assert tree[GEN ** (2*pos)] == a
                assert tree[GEN ** (2*pos+1)] == b
    for i in unroll(0, 2 * (2 ** depth)):
        child[GEN ** i] = tree[GEN ** (2 * (2 ** depth)+i)]
    return tree[GEN ** 2], tree[GEN ** 3]

# The roster records follow the signature records: slot zero, unused, then the
# tree as a binary heap whose leaves are the second blocks of the members'
# rows, then the first blocks. All use the derive-material flag.
def roster_hash(row, k0, k1, a, b, c, d, size: Const, flags: Const):
    assert row[1] == k0
    assert row[GEN] == k1
    assert row[GEN ** 2] == a
    assert row[GEN ** 3] == b
    assert row[GEN ** 4] == c
    assert row[GEN ** 5] == d
    assert row[GEN ** 6] == Y_TOWER * const(size + flags * 2**32)
    return row[GEN ** 7], row[GEN ** 8]

# Six cells per node hold roster and bitmap digests followed by the
# total and signed stake in the exponent. A member's row is 88 bytes: its
# hot key (48), stake (8) and identity (32). Leaves bound stake to 52 bits,
# so 1,024 of them stay below the 62 bits of `roster_weight`.
def seat(dst, rows, head, row, table, index, end, t0, t1):
    selected = hint_witness("selected")
    assert selected * selected == selected
    bitmap = StackBuf(2)
    keccak_cells([selected], bitmap)
    dst[GEN ** 2] = bitmap[0]
    dst[GEN ** 3] = bitmap[1]
    stake = hint_witness("stake")
    if stake == 0:
        assert log(index / end) < 1025
        assert selected == 0
        dst[1] = 0
        dst[GEN] = 0
        dst[GEN ** 4] = 1
        dst[GEN ** 5] = 1
    else:
        assert log(end / index * INV_GEN) < 1024
        digits = StackBuf(52)
        hint_witness(digits, "stake_bits")
        raw = 0
        power = 1
        for j in unroll(0, 52):
            bit = digits[51-j]
            assert bit * bit == bit
            raw = raw * GEN + bit
            power = power * power * (1 + (1 + GEN) * bit)
        assert raw == stake
        dst[GEN ** 4] = power
        dst[GEN ** 5] = 1 + selected * (1 + power)
        pk = StackBuf(3)
        hint_witness(pk, "pk")
        who = StackBuf(2)
        hint_witness(who, "finalizer")
        w0, w1 = split_limbs(who[0])
        w2, w3 = split_limbs(who[1])
        leaf_key = LEAF_KEY_PLACEHOLDER
        k0, k1 = pack_words(leaf_key)
        c0, c1 = roster_hash(head, k0, k1, pk[0], pk[1], pk[2], stake + Y_TOWER * w0, 64, 65)
        a, b = roster_hash(row, c0, c1, w1 + Y_TOWER * w2, w3, 0, 0, 24, 74)
        dst[1] = a
        dst[GEN] = b
        if selected == 1:
            verify_vote(rows, table, pk, who[0], who[1], t0, t1)
    return

def roster_leaf(lut, index,width, end, t0, t1, k: Const):
    rows = HeapBuf(40608)
    batch_verify(rows, k)
    table = tables()
    roster = rows * width ** 5049
    tree = HeapBuf(96)
    first = index ** (2 ** k)
    for x in mul_range(1, width):
        pos = width * x
        seat(tree * pos ** 6, rows * x ** 5049, roster * (width * pos) ** 9, roster * pos ** 9, table, first * x, end, t0, t1)
    for level in unroll(0, k):
        for i in unroll(0, 2 ** (k-level-1)):
            pos = const(2 ** (k-level-1) + i)
            dst = tree * GEN ** (6*pos)
            left = tree * GEN ** (12*pos)
            right = left * GEN ** 6
            node_key = NODE_KEY_PLACEHOLDER
            k0, k1 = pack_words(node_key)
            a, b = roster_hash(roster * GEN ** (9*pos), k0, k1, left[1], left[GEN], right[1], right[GEN], 64, 75)
            dst[1] = a
            dst[GEN] = b
            bitmap = StackBuf(2)
            keccak_cells([left[GEN ** 2], left[GEN ** 3], right[GEN ** 2], right[GEN ** 3]], bitmap)
            dst[GEN ** 2] = bitmap[0]
            dst[GEN ** 3] = bitmap[1]
            for j in unroll(4, 6):
                dst[GEN ** j] = left[GEN ** j] * right[GEN ** j]
    top = tree * GEN ** 6
    totals = StackBuf(2)
    hint_witness(totals, "totals")
    for j in unroll(0, 2):
        assert roster_weight(lut, totals[j]) == top[GEN ** (4+j)]
    # Use the same node digest and root quorum rule as recursive merges.
    a, b = certify(lut, top[1], top[GEN], top[GEN ** 2], top[GEN ** 3], index, width, totals[0], totals[1])
    return a, b

def quorum_node(child, n, end, t0, t1):
    index = hint_witness("index")
    width = hint_witness("width")
    assert log(index) < 2048
    assert log(width) < 1025
    result = StackBuf(2)
    lut = roster_tables()
    if n == 1:
        if width == GEN:
            a, b = roster_leaf(lut, index,width, end, t0, t1, 0)
            result[0] = a
            result[1] = b
        elif width == GEN ** 2:
            a, b = roster_leaf(lut, index,width, end, t0, t1, 1)
            result[0] = a
            result[1] = b
        elif width == GEN ** 4:
            a, b = roster_leaf(lut, index,width, end, t0, t1, 2)
            result[0] = a
            result[1] = b
        elif width == GEN ** 128:
            assert index == GEN
            a, b = circuit(lut, index, width, end, t0, t1, 7)
            result[0] = a
            result[1] = b
        else:
            assert width == GEN ** 8
            if index == GEN:
                a, b = circuit(lut, index, width, end, t0, t1, 3)
                result[0] = a
                result[1] = b
            else:
                a, b = roster_leaf(lut, index,width, end, t0, t1, 3)
                result[0] = a
                result[1] = b
    elif n == GEN ** 2:
        a, b = branch(lut, child, index, width, 1)
        result[0] = a
        result[1] = b
    elif n == GEN ** 4:
        a, b = branch(lut, child, index, width, 2)
        result[0] = a
        result[1] = b
    else:
        assert n == GEN ** 8
        a, b = branch(lut, child, index, width, 3)
        result[0] = a
        result[1] = b
    return result[0], result[1]
