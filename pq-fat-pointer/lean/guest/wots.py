# BLINCS-128 WOTS-MT. Each digit d is a run of d ones followed by
# 4-d zeroes. We constrain the inverse map from digits to digest.
# A table cell is GEN ** C(p,k), so Pascal addition is field multiplication.
def w_rank(table, digits, d: Const, count: Const):
    state = HeapBuf(195)
    state[1] = 1
    state[GEN] = 1
    state[GEN ** 2] = 1
    for i in mul_range(1, GEN ** 64):
        row = state * (i ** 3)
        pos = row[1]
        used = row[GEN]
        acc = row[GEN ** 2]
        chain = digits * (i ** 4)
        if d == 0:
            available = 1
        else:
            available = chain[GEN ** (d - 1)]
        pick = available + chain[GEN ** d]
        # Multiplication by GEN advances a counter by one.
        row[GEN ** 3] = pos * (1 + 3 * available)
        row[GEN ** 4] = used * (1 + 3 * pick)
        if pick == 1:
            # pos counts prior available chains, at most 63.
            # used + 1 is the selected column, between 1 and 23.
            assert log(used) < 23
            term = table[(pos ** 24) * used * GEN]
            row[GEN ** 5] = acc * term
        else:
            row[GEN ** 5] = acc
    assert state[GEN ** 193] == GEN ** count
    return state[GEN ** 194]


# The hinted bits are constrained in wots. Convert a little-endian
# digest slice to a power of GEN by binary exponentiation.
@inline
def w_power(bits: StackBuf(128), start: Const, width: Const):
    power = 1
    for j in unroll(0, width):
        power = power * power * (1 + 3 * bits[start + width - 1 - j])
    return power


def w_chain(tabs, key: StackBuf(8), lo, hi, flags):
    words = StackBuf(20)
    hint_witness(words[0:4], "wsig")
    # The first chain hash or the endpoint fold checks each word.
    for step in unroll(0, 4):
        if flags[GEN ** (3 - step)] == 1:
            msg = StackBuf(16)
            for j in unroll(0, 4):
                msg[j] = words[4 * step + j]
            for j in unroll(4, 16):
                msg[j] = 0
            cv = query(tabs, key, msg, lo + step, hi, 16, 27)
            for j in unroll(0, 4):
                words[4 * step + 4 + j] = cv[j]
        else:
            for j in unroll(0, 4):
                words[4 * step + 4 + j] = words[4 * step + j]
    result = [words[16], words[17], words[18], words[19]]
    return result


def wots(tabs, key: StackBuf(8), node: StackBuf(4), lo, hi, pk_lo, pk_hi):
    bits = StackBuf(128)
    hint_witness(bits, "wbits")
    for j in unroll(0, 4):
        word = 0
        for b in unroll(0, 32):
            bit = bits[32 * j + b]
            assert bit * bit == bit
            word = word + bit * GEN ** b
        assert word == node[j]

    ds = StackBuf(256)
    hint_witness(ds, "wdigits")
    for c in unroll(0, 64):
        for j in unroll(0, 4):
            bit = ds[4 * c + j]
            assert bit * bit == bit
            if j != 0:
                assert bit * ds[4 * c + j - 1] == bit

    pascal = StackBuf(1536)
    pascal[0] = GEN
    for j in unroll(1, 24):
        pascal[j] = 1
    for p in unroll(1, 64):
        pascal[24 * p] = GEN
        for k in unroll(1, 24):
            pascal[24 * p + k] = pascal[24 * (p - 1) + k - 1] * pascal[24 * (p - 1) + k]

    table = addr(pascal)
    digits = addr(ds)
    # For fixed counts the rank is a sum of C(p,k) over strictly
    # increasing positions. Its maximum is C(n,count)-1 < 2^58,
    # below the order 2^64-1 of GEN. Exponent equality is exact.
    r0 = w_rank(table, digits, 0, 23)
    r1 = w_rank(table, digits, 1, 14)
    r2 = w_rank(table, digits, 2, 12)
    r3 = w_rank(table, digits, 3, 9)
    assert r0 == w_power(bits, 0, 57)
    assert r1 == w_power(bits, 57, 35)
    assert r2 == w_power(bits, 92, 24)
    assert r3 == w_power(bits, 116, 12)

    # Exact counts give 89 chain steps, followed by 16+4+1 compressions.
    nodes = StackBuf(340)
    for c in unroll(0, 64):
        tip = w_chain(tabs, key, lo + const(4 * c), hi, digits * GEN ** (4 * c))
        for j in unroll(0, 4):
            nodes[4 * c + j] = tip[j]
    for level in unroll(0, 3):
        for group in unroll(0, 16 // (4 ** level)):
            block = StackBuf(16)
            for j in unroll(0, 16):
                # 0, 256 and 320 are the first cells of successive levels.
                block[j] = nodes[(1024 - 1024 // (4 ** level)) // 3 + group * 16 + j]
            digest = query(tabs, key, block, pk_lo + const(level * 16 + group), pk_hi, 64, 27)
            for j in unroll(0, 4):
                nodes[(1024 - 256 // (4 ** level)) // 3 + group * 4 + j] = digest[j]
    result = [nodes[336], nodes[337], nodes[338], nodes[339]]
    return result
