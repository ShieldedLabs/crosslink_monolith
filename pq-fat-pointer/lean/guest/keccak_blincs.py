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
    table = HeapBuf(1536)
    for j in unroll(0, 1536):
        table[GEN ** j] = pascal[j]
    return table

@inline
def rank(table, ds: StackBuf(256), d: Const, count: Const):
    pos = 1
    used = 1
    acc = 1
    for i in unroll(0, 64):
        if d == 0:
            available = 1
        else:
            available = ds[4*i+d-1]
        pick = available + ds[4*i+d]
        used = used * (1 + 3 * pick)
        assert log(used) < 24
        term = table[(pos ** 24) * used]
        acc = acc * (1 + pick * (1 + term))
        pos = pos * (1 + 3 * available)
    assert used == GEN ** count
    return acc

@inline
def power(bits: StackBuf(128), start: Const, width: Const):
    acc = 1
    for j in unroll(0, width):
        acc = acc * acc * (1 + 3 * bits[start + width - 1 - j])
    return acc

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
    bits = StackBuf(128)
    hint_witness(bits, "wbits")
    assert bit_cell(bits) == message
    ds = StackBuf(256)
    hint_witness(ds, "wdigits")
    for c in unroll(0, 64):
        for j in unroll(0, 4):
            b = ds[4*c+j]
            assert b * b == b
            if j != 0:
                assert b * ds[4*c+j-1] == b
    assert rank(table, ds, 0, 23) == power(bits, 0, 57)
    assert rank(table, ds, 1, 14) == power(bits, 57, 35)
    assert rank(table, ds, 2, 12) == power(bits, 92, 24)
    assert rank(table, ds, 3, 9) == power(bits, 116, 12)
    nodes = StackBuf(85)
    for c in unroll(0, 64):
        state = StackBuf(5)
        state[0] = sig[GEN ** c]
        for step in unroll(0, 4):
            if ds[4*c+3-step] == 1:
                cv = StackBuf(2)
                keccak_cells([k0, k1, base + const(c*4+step) + Y_TOWER * 16, state[step]], cv)
                state[step+1] = cv[0]
            else:
                state[step+1] = state[step]
        nodes[c] = state[4]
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
