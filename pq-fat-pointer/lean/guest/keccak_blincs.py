# Benchmark-only BLINCS-128 variant. A node is one 128-bit cell. Each
# invocation fits a single Keccak-f permutation with legacy 0x01 padding.
# The third cell is the LE counter followed by the unpadded byte length.
def tables():
    pascal = StackBuf(1536)
    pascal[0] = GEN
    for j in unroll(1, 24):
        pascal[j] = 1
    for p in unroll(1, 64):
        pascal[24*p] = GEN
        for k in unroll(1, 24):
            pascal[24*p+k] = pascal[24*(p-1)+k-1] * pascal[24*(p-1)+k]
    table = HeapBuf(4416)
    for j in unroll(0, 256):
        table[GEN ** (4160+j)] = j
    for j in unroll(0, 1536):
        table[GEN ** (65 * (j // 24) + j % 24)] = pascal[j]
    return table

# p[j] = g^(65 * available[j] + selected[j]). A digit d advances
# position for buckets <= d and the selected count for d alone.
# The radix exceeds 64, so the four final addresses pin all counts.
# Only 58 Pascal lookups per layer. The same digit controls the chain.
@inline
def step_digit(table, k0, k1, base, sig, nodes: StackBuf(85), c: Const, p0, p1, p2, p3, r0, r1, r2, r3, d: Const):
    if const(d == 0):
        r0 = r0 * table[p0 * GEN]
        p0 = p0 * GEN ** 66
    elif const(d // 1 != 0):
        p0 = p0 * GEN ** 65
    if const(d == 1):
        r1 = r1 * table[p1 * GEN]
        p1 = p1 * GEN ** 66
    elif const(d // 2 != 0):
        p1 = p1 * GEN ** 65
    if const(d == 2):
        r2 = r2 * table[p2 * GEN]
        p2 = p2 * GEN ** 66
    elif const(d // 3 != 0):
        p2 = p2 * GEN ** 65
    if const(d == 3):
        r3 = r3 * table[p3 * GEN]
        p3 = p3 * GEN ** 66
    elif const(d // 4 != 0):
        p3 = p3 * GEN ** 65
    state = sig[GEN ** c]
    for step in unroll(4-d, 4):
        cv = StackBuf(2)
        keccak_cells([k0, k1, base + const(c*4+step) + Y_TOWER * 16, state], cv)
        state = cv[0]
    nodes[c] = state
    return p0, p1, p2, p3, r0, r1, r2, r3

# Each rank has independent little-endian digits. Keep the second
# rank split at bit 64 to reconstruct both limbs without overflow.
@inline
def rank_bytes(raw, chunks: StackBuf(18), start: Const, n: Const, last: Const):
    word = 0
    power = 1
    for j in unroll(0, n):
        digit = chunks[start+n-1-j]
        if const(j == 0):
            if const(last == 2):
                assert log(digit) < 2
            elif const(last == 16):
                assert log(digit) < 16
            elif const(last == 128):
                assert log(digit) < 128
            else:
                assert log(digit) < 256
        else:
            assert log(digit) < 256
        power = power ** 256 * digit
        word = word * 256 + raw[digit]
    return word, power

def unpack_ranks(raw, message):
    chunks = StackBuf(18)
    hint_witness(chunks, "ranks")
    a, ra = rank_bytes(raw, chunks, 0, 8, 2)
    b, rb = rank_bytes(raw, chunks, 8, 1, 128)
    c, rc = rank_bytes(raw, chunks, 9, 4, 16)
    d, rd = rank_bytes(raw, chunks, 13, 3, 256)
    e, re = rank_bytes(raw, chunks, 16, 2, 16)
    lo = a + b * GEN ** 57
    hi = c + d * GEN ** 28 + e * GEN ** 52
    assert message == lo + Y_TOWER * hi
    return ra, rb * rc ** 128, rd, re

@inline
def bit_cell(bits: StackBuf(128)):
    lo = 0
    hi = 0
    for i in unroll(0, 64):
        a = bits[i]
        b = bits[64+i]
        assert a * a == a
        assert b * b == b
        lo = lo + a * GEN ** i
        hi = hi + b * GEN ** i
    return lo + Y_TOWER * hi

def keccak_wots(table, k0, k1, message, base, quad, sig):
    a, b, cc, e = unpack_ranks(table * GEN ** 4160, message)
    ds = StackBuf(64)
    hint_witness(ds, "kdigits")
    nodes = StackBuf(85)
    for c in unroll(0, 64):
        assert log(ds[c]) < 5
    p0 = 1
    p1 = 1
    p2 = 1
    p3 = 1
    r0 = 1
    r1 = 1
    r2 = 1
    r3 = 1
    for c in unroll(0, 64):
        p0, p1, p2, p3, r0, r1, r2, r3 = match(log(ds[c]), range(0, 5), lambda d: step_digit(table, k0, k1, base, sig, nodes, c, p0, p1, p2, p3, r0, r1, r2, r3, d))
    assert p0 == GEN ** (65 * 64 + 23)
    assert p1 == GEN ** (65 * 41 + 14)
    assert p2 == GEN ** (65 * 27 + 12)
    assert p3 == GEN ** (65 * 15 + 9)
    assert r0 == a
    assert r1 == b
    assert r2 == cc
    assert r3 == e
    for level in unroll(0, 3):
        for g in unroll(0, 16 // (4 ** level)):
            pos = const((256 - 256 // (4 ** level)) // 3 + 4*g)
            cv = StackBuf(2)
            keccak_cells([k0, k1, quad + const(level*16+g) + Y_TOWER * 64, nodes[pos], nodes[pos+1], nodes[pos+2], nodes[pos+3]], cv)
            nodes[(256 - 64 // (4 ** level)) // 3 + g] = cv[0]
    return nodes[84]

@inline
def extract(bits: StackBuf(256), start: Const, width: Const):
    v = 0
    for i in unroll(0, width):
        v = v + bits[start+i] * GEN ** i
    return v

@inline
def climb(k0, k1, node, index, bits: StackBuf(256), off: Const, path, base, height: Const, shift: Const):
    for h in unroll(0, height):
        bit = bits[off+h]
        index = (index + bit) * INV_GEN
        sibling = path[GEN ** h]
        mask = (sibling + node) * bit
        out = StackBuf(2)
        addr_word = base + const((h+1) * (2 ** shift)) + index
        keccak_cells([k0, k1, addr_word + Y_TOWER * 32, node + mask, sibling + mask], out)
        node = out[0]
    return node

@inline
def layer(table, k0, k1, node, bits: StackBuf(256), off: Const, height: Const, level: Const, sig):
    leaf = extract(bits, off, height)
    rem = extract(bits, off+height, 206-off-height)
    ch = const(9 * 2**54 + level * 2**44) + rem * GEN ** 22 + leaf * 256
    quad = const(10 * 2**54 + level * 2**42) + rem * GEN ** 20 + leaf * 64
    path = const(11 * 2**54 + level * 2**40) + rem * GEN ** 18
    pk = keccak_wots(table, k0, k1, node, ch, quad, sig)
    top = climb(k0, k1, pk, leaf, bits, off, sig * GEN ** 64, path, height, 14)
    return top

def verify_vote(table, t0, t1):
    pk = StackBuf(3)
    hint_witness(pk, "pk")
    k0 = pk[0]
    k1 = pk[1]
    sig = HeapBuf(416)
    hint_witness(sig[0:416], "sig")
    msg = StackBuf(2)
    keccak_cells([t0, t1, Y_TOWER * 48, k0, k1, pk[2]], msg)
    salt = StackBuf(2)
    keccak_cells([k0, k1, GEN ** 54 + Y_TOWER * 32, sig[1], sig[GEN]], salt)
    mid = StackBuf(2)
    keccak_cells([salt[0], salt[1], Y_TOWER * 32, msg[0], msg[1]], mid)
    digest = StackBuf(2)
    keccak_cells([k0, k1, GEN ** 55 + Y_TOWER * 32, mid[0], mid[1]], digest)
    bits = StackBuf(256)
    hint_witness(bits, "bbits")
    for i in unroll(0, 2):
        half = StackBuf(128)
        for j in unroll(0, 128):
            half[j] = bits[i*128+j]
        assert bit_cell(half) == digest[i]
    ht = extract(bits, 176, 30)
    roots = StackBuf(21)
    for t in unroll(0, 16):
        idx = extract(bits, t*11, 11)
        chunk = sig * GEN ** (2 + t*12)
        leaf = StackBuf(2)
        addr_word = const(5 * 2**54 + t * 2**11) + ht * GEN ** 15 + idx
        keccak_cells([k0, k1, addr_word + Y_TOWER * 16, chunk[1]], leaf)
        path = const(6 * 2**54 + t * 2**15) + ht * GEN ** 19
        roots[t] = climb(k0, k1, leaf[0], idx, bits, t*11, chunk * GEN, path, 11, 11)
    for g in unroll(0, 5):
        out = StackBuf(2)
        counter = const(7 * 2**54 + g) + ht * 16
        keccak_cells([k0, k1, counter + Y_TOWER * 64, roots[4*g], roots[4*g+1], roots[4*g+2], roots[4*g+3]], out)
        roots[16+g] = out[0]
    n0 = layer(table, k0, k1, roots[20], bits, 176, 8, 0, sig * GEN ** 194)
    n1 = layer(table, k0, k1, n0, bits, 184, 8, 1, sig * GEN ** 266)
    n2 = layer(table, k0, k1, n1, bits, 192, 14, 2, sig * GEN ** 338)
    assert n2 == pk[2]
    stake = hint_witness("stake")
    stake_bits = StackBuf(32)
    hint_witness(stake_bits, "stake_bits")
    val = 0
    for j in unroll(0, 32):
        b = stake_bits[j]
        assert b*b == b
        val = val + b * GEN ** j
    assert stake == val
    assert stake != 0
    roster = StackBuf(2)
    keccak_cells([1, k0, k1, pk[2], stake], roster)
    return roster[0], roster[1]
