# BLINCS-128 with one 128-bit cell per node and BLAKE3 table lookups.
# p[j] = g^(65 * available[j] + selected[j]). A digit d advances
# position for buckets <= d and the selected count for d alone.
# The radix exceeds 64, so the four final addresses pin all counts.
# Only 58 Pascal lookups per layer. The same digit controls the chain.
@inline
def step_digit(rows, table, k0, k1, base, sig, nodes: StackBuf(85), c: Const, p0, p1, p2, p3, r0, r1, r2, r3, d: Const):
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
        cv = batch_hash(rows, k0, k1, base + const(c*4+step) + Y_TOWER * 16, state, 0, 0, 0)
        state = cv[0]
    nodes[c] = state
    return p0, p1, p2, p3, r0, r1, r2, r3

def batch_wots(rows, table, k0, k1, message, base, quad, sig):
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
        p0, p1, p2, p3, r0, r1, r2, r3 = match(log(ds[c]), range(0, 5), lambda d: step_digit(rows, table, k0, k1, base, sig, nodes, c, p0, p1, p2, p3, r0, r1, r2, r3, d))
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
            cv = batch_hash(rows, k0, k1, quad + const(level*16+g) + Y_TOWER * 64, nodes[pos], nodes[pos+1], nodes[pos+2], nodes[pos+3])
            nodes[(256 - 64 // (4 ** level)) // 3 + g] = cv[0]
    return nodes[84]

@inline
def extract(bits: StackBuf(256), start: Const, width: Const):
    v = 0
    for i in unroll(0, width):
        v = v + bits[start+i] * GEN ** i
    return v

@inline
def climb(rows, k0, k1, node, index, bits: StackBuf(256), off: Const, path, base, height: Const, shift: Const):
    for h in unroll(0, height):
        bit = bits[off+h]
        index = (index + bit) * INV_GEN
        sibling = path[GEN ** h]
        mask = (sibling + node) * bit
        addr_word = base + const((h+1) * (2 ** shift)) + index
        out = batch_hash(rows, k0, k1, addr_word + Y_TOWER * 32, node + mask, sibling + mask, 0, 0)
        node = out[0]
    return node

@inline
def layer(rows, table, k0, k1, node, bits: StackBuf(256), off: Const, height: Const, level: Const, sig):
    leaf = extract(bits, off, height)
    rem = extract(bits, off+height, 206-off-height)
    ch = const(9 * 2**54 + level * 2**44) + rem * GEN ** 22 + leaf * 256
    quad = const(10 * 2**54 + level * 2**42) + rem * GEN ** 20 + leaf * 64
    path = const(11 * 2**54 + level * 2**40) + rem * GEN ** 18
    pk = batch_wots(rows, table, k0, k1, node, ch, quad, sig)
    top = climb(rows, k0, k1, pk, leaf, bits, off, sig * GEN ** 64, path, height, 14)
    return top

# The message is BLAKE3 of the finalizer's identity, keyed by the vote's digest.
def verify_vote(rows, table, pk: StackBuf(3), who0, who1, t0, t1):
    k0 = pk[0]
    k1 = pk[1]
    sig = HeapBuf(416)
    hint_witness(sig[0:416], "sig")
    msg = batch_hash(rows, t0, t1, Y_TOWER * 32, who0, who1, 0, 0)
    salt = batch_hash(rows, k0, k1, GEN ** 54 + Y_TOWER * 32, sig[1], sig[GEN], 0, 0)
    mid = batch_hash(rows, salt[0], salt[1], Y_TOWER * 32, msg[0], msg[1], 0, 0)
    digest = batch_hash(rows, k0, k1, GEN ** 55 + Y_TOWER * 32, mid[0], mid[1], 0, 0)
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
        addr_word = const(5 * 2**54 + t * 2**11) + ht * GEN ** 15 + idx
        leaf = batch_hash(rows, k0, k1, addr_word + Y_TOWER * 16, chunk[1], 0, 0, 0)
        path = const(6 * 2**54 + t * 2**15) + ht * GEN ** 19
        roots[t] = climb(rows, k0, k1, leaf[0], idx, bits, t*11, chunk * GEN, path, 11, 11)
    for g in unroll(0, 5):
        counter = const(7 * 2**54 + g) + ht * 16
        out = batch_hash(rows, k0, k1, counter + Y_TOWER * 64, roots[4*g], roots[4*g+1], roots[4*g+2], roots[4*g+3])
        roots[16+g] = out[0]
    n0 = layer(rows, table, k0, k1, roots[20], bits, 176, 8, 0, sig * GEN ** 194)
    n1 = layer(rows, table, k0, k1, n0, bits, 184, 8, 1, sig * GEN ** 266)
    n2 = layer(rows, table, k0, k1, n1, bits, 192, 14, 2, sig * GEN ** 338)
    assert n2 == pk[2]
    return
