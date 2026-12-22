# BLINCS-128 over the Crosslink seat message. Every query is a keyed,
# single-block BLAKE3 XOF call. It authenticates its inputs as 32-bit
# words, including randomizer, FORS secrets and authentication paths.
@inline
def bl_node(cv: StackBuf(8)):
    low = [cv[0], cv[1], cv[2], cv[3]]
    return low


# Select digest bits in little-endian order. Keep the original bit
# positions in the two u32 limbs of a shifted 64-bit address.
@inline
def bl_shift(bits: StackBuf(224), start: Const, width: Const, shift: Const):
    lo = 0
    hi = 0
    for i in unroll(0, width):
        if const((shift + i) // 32 == 0):
            lo = lo + bits[start + i] * GEN ** (shift + i)
        else:
            hi = hi + bits[start + i] * GEN ** (shift + i - 32)
    return lo, hi


def bl_path(tabs, key: StackBuf(8), leaf: StackBuf(4), index, sides: StackBuf(14), lo, hi, height: Const, shift: Const):
    cur = leaf
    for level in unroll(0, height):
        side = sides[level]
        # side is the low bit of index. Clear it before dividing by x.
        index = (index + side) / GEN
        sib = StackBuf(4)
        hint_witness(sib, "bsig")
        block = StackBuf(16)
        for j in unroll(0, 4):
            mask = side * (cur[j] + sib[j])
            block[j] = cur[j] + mask
            block[j + 4] = sib[j] + mask
        for j in unroll(8, 16):
            block[j] = 0
        ctr = lo + const((level + 1) * (2 ** shift)) + index
        out = query(tabs, key, block, ctr, hi, 32, 27)
        cur = bl_node(out)
    return cur


# A FORS secret, its 11 siblings, and the index fixed by the digest.
def bl_fors(tabs, key: StackBuf(8), index, sides: StackBuf(14), leaf_lo, leaf_hi, path_lo, path_hi):
    block = StackBuf(16)
    hint_witness(block[0:4], "bsig")
    for j in unroll(4, 16):
        block[j] = 0
    out = query(tabs, key, block, leaf_lo + index, leaf_hi, 16, 27)
    leaf = bl_node(out)
    result = bl_path(tabs, key, leaf, index, sides, path_lo, path_hi, 11, 11)
    return result


@inline
def bl_layer(tabs, key: StackBuf(8), node: StackBuf(4), bits: StackBuf(224), layer: Const, start: Const, height: Const):
    # 30 hypertree bits follow the 16 FORS indices. At each layer
    # consume the low height bits and use the remainder as the tree.
    leaf, unused = bl_shift(bits, start, height, 0)
    amt = const(206 - start - height)
    first = const(start + height)
    clo, chi = bl_shift(bits, first, amt, 22)
    plo, phi = bl_shift(bits, first, amt, 20)
    tlo, thi = bl_shift(bits, first, amt, 18)
    chain_lo = clo + leaf * 256
    chain_hi = chi + const(9 * 4194304 + layer * 4096)
    quad_lo = plo + leaf * 64
    quad_hi = phi + const(10 * 4194304 + layer * 1024)
    pk = wots(tabs, key, node, chain_lo, chain_hi, quad_lo, quad_hi)
    sides = StackBuf(14)
    for j in unroll(0, height):
        sides[j] = bits[start + j]
    for j in unroll(height, 14):
        sides[j] = 0
    top_hi = thi + const(11 * 4194304 + layer * 256)
    result = bl_path(tabs, key, pk, leaf, sides, tlo, top_hi, height, 14)
    return result


def verify_blincs(tabs, pk: StackBuf(12), identity: StackBuf(8)):
    key = StackBuf(8)
    message = StackBuf(16)
    for i in unroll(0, 8):
        key[i] = pk[i]
    for i in unroll(0, 12):
        message[i] = pk[i]
    for i in unroll(12, 16):
        message[i] = 0
    vote = query(tabs, identity, message, 0, 0, 48, 27)
    randomizer = StackBuf(16)
    hint_witness(randomizer[0:4], "bsig")
    hint_witness(randomizer[4:8], "bsig")
    for i in unroll(8, 16):
        randomizer[i] = 0
    msg_key = query(tabs, key, randomizer, 0, 4194304, 32, 27)
    voted = StackBuf(16)
    for i in unroll(0, 8):
        voted[i] = vote[i]
        voted[i + 8] = 0
    mid = query(tabs, msg_key, voted, 0, 0, 32, 27)
    finish = StackBuf(16)
    for i in unroll(0, 8):
        finish[i] = mid[i]
        finish[i + 8] = 0
    digest = query(tabs, key, finish, 0, 8388608, 32, 27)
    bits = StackBuf(224)
    hint_witness(bits, "bbits")
    for j in unroll(0, 7):
        word = 0
        for i in unroll(0, 32):
            bit = bits[32 * j + i]
            assert bit * bit == bit
            word = word + bit * GEN ** i
        assert word == digest[j]

    leaf_lo, leaf_hi = bl_shift(bits, 176, 30, 15)
    path_lo, path_hi = bl_shift(bits, 176, 30, 19)
    quad_lo, quad_hi = bl_shift(bits, 176, 30, 4)
    roots = StackBuf(64)
    for tree in unroll(0, 16):
        index, unused = bl_shift(bits, 11 * tree, 11, 0)
        sides = StackBuf(14)
        for i in unroll(0, 11):
            sides[i] = bits[11 * tree + i]
        for i in unroll(11, 14):
            sides[i] = 0
        root = bl_fors(tabs, key, index, sides, leaf_lo + const(tree * 2048), leaf_hi + const(5 * 4194304), path_lo + const(tree * 32768), path_hi + const(6 * 4194304))
        for j in unroll(0, 4):
            roots[4 * tree + j] = root[j]
    folded = StackBuf(16)
    for group in unroll(0, 4):
        block = StackBuf(16)
        for j in unroll(0, 16):
            block[j] = roots[16 * group + j]
        q = query(tabs, key, block, quad_lo + group, quad_hi + const(7 * 4194304), 64, 27)
        for j in unroll(0, 4):
            folded[4 * group + j] = q[j]
    fors = query(tabs, key, folded, quad_lo + 4, quad_hi + const(7 * 4194304), 64, 27)
    first = bl_node(fors)
    a = bl_layer(tabs, key, first, bits, 0, 176, 8)
    b = bl_layer(tabs, key, a, bits, 1, 184, 8)
    c = bl_layer(tabs, key, b, bits, 2, 192, 14)
    for i in unroll(0, 4):
        assert c[i] == pk[8 + i]
    return
