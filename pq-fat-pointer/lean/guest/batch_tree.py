# The final 2*width records are indexed like a binary heap, with slot
# zero unused. The leaf and parent keys are the fixed derivation keys
# for the ordered public roster. Both types use the derive-material flag.
def roster_hash(row, key: StackBuf(8), a, b, c, d, size: Const):
    k0, k1 = pack_words(key)
    assert row[1] == k0
    assert row[GEN] == k1
    assert row[GEN ** 2] == a
    assert row[GEN ** 3] == b
    assert row[GEN ** 4] == c
    assert row[GEN ** 5] == d
    assert row[GEN ** 6] == Y_TOWER * const(size + 75 * 2**32)
    return row[GEN ** 7], row[GEN ** 8]

# Six cells per node hold roster and bitmap digests followed by the
# total and signed stake in the exponent. Leaves bound stake to 32 bits.
def batch_seat(dst, rows, roster, table, index, end, t0, t1):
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
        digits = StackBuf(32)
        hint_witness(digits, "stake_bits")
        raw = 0
        power = 1
        for j in unroll(0, 32):
            bit = digits[31-j]
            assert bit * bit == bit
            raw = raw * GEN + bit
            power = power * power * (1 + 3 * bit)
        assert raw == stake
        dst[GEN ** 4] = power
        dst[GEN ** 5] = 1 + selected * (1 + power)
        pk = StackBuf(3)
        hint_witness(pk, "pk")
        leaf_key = LEAF_KEY_PLACEHOLDER
        a, b = roster_hash(roster, leaf_key, pk[0], pk[1], pk[2], stake, 56)
        dst[1] = a
        dst[GEN] = b
        if selected == 1:
            verify_vote(rows, table, pk, t0, t1)
    return

def batch_leaf(lut, index, width, end, t0, t1, k: Const):
    rows = HeapBuf(40536)
    batch_verify(rows, k)
    table = tables()
    roster = rows * width ** 5049
    tree = HeapBuf(96)
    first = index ** (2 ** k)
    for x in mul_range(1, width):
        pos = width * x
        batch_seat(tree * pos ** 6, rows * x ** 5049, roster * pos ** 9, table, first * x, end, t0, t1)
    for level in unroll(0, k):
        for i in unroll(0, 2 ** (k-level-1)):
            pos = const(2 ** (k-level-1) + i)
            dst = tree * GEN ** (6*pos)
            left = tree * GEN ** (12*pos)
            right = left * GEN ** 6
            node_key = NODE_KEY_PLACEHOLDER
            a, b = roster_hash(roster * GEN ** (9*pos), node_key, left[1], left[GEN], right[1], right[GEN], 64)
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
    words = StackBuf(8)
    hint_witness(words, "roster")
    h0, h1 = pack_words(words)
    assert h0 == top[1]
    assert h1 == top[GEN]
    a, b = certify(lut, words, top[GEN ** 2], top[GEN ** 3], index, width, totals[0], totals[1])
    return a, b

def batch_node(child, n, end, t0, t1):
    index = hint_witness("index")
    width = hint_witness("width")
    assert log(index) < 2048
    assert log(width) < 1025
    result = StackBuf(2)
    lut = roster_tables()
    if n == 1:
        if width == GEN:
            a, b = batch_leaf(lut, index, width, end, t0, t1, 0)
            result[0] = a
            result[1] = b
        elif width == GEN ** 2:
            a, b = batch_leaf(lut, index, width, end, t0, t1, 1)
            result[0] = a
            result[1] = b
        elif width == GEN ** 4:
            a, b = batch_leaf(lut, index, width, end, t0, t1, 2)
            result[0] = a
            result[1] = b
        else:
            assert width == GEN ** 8
            a, b = batch_leaf(lut, index, width, end, t0, t1, 3)
            result[0] = a
            result[1] = b
    elif n == GEN ** 2:
        a, b = packed_branch(lut, child, index, width, 1)
        result[0] = a
        result[1] = b
    elif n == GEN ** 4:
        a, b = packed_branch(lut, child, index, width, 2)
        result[0] = a
        result[1] = b
    else:
        assert n == GEN ** 8
        a, b = packed_branch(lut, child, index, width, 3)
        result[0] = a
        result[1] = b
    return result[0], result[1]
