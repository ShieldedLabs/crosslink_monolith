# Bind the full folded vector before sampling the row challenges.
def batch_absorb(state, bits):
    hashes = HeapBuf(372)
    for x in mul_range(1, GEN ** 186):
        part = bits * x ** 64
        buf = StackBuf(96)
        for j in unroll(0, 32):
            pack_pair(buf, 3*j, part[GEN ** (2*j)], part[GEN ** (2*j+1)])
        digest = StackBuf(2)
        keccak_cells(buf, digest)
        hashes[x*x] = digest[0]
        hashes[x*x*GEN] = digest[1]
    root = StackBuf(2)
    keccak_cells(hashes[0:372], root)
    rate = StackBuf(8)
    fs_pack_cell(rate, 0, root[0], DS_OBSERVE)
    fs_pack_cell(rate, 1, root[1], DS_OBSERVE)
    sp = fs_perm(state, rate, 2)
    return fs_ptr(sp)

# Accumulate the 32 carry constraints in reverse order by Horner's rule.
# Advance the common power only once per word. The transcript and order
# of the native prover's coefficients are unchanged.
def packed_add(x, y, carries, rho, acc, power):
    out = HeapBuf(32)
    block = 0
    for t in unroll(0, 32):
        j = const(31-t)
        if const(j == 0):
            cin = 0
        else:
            cin = carries[GEN ** (j-1)]
        left = x[GEN ** j] + cin
        right = y[GEN ** j]
        cout = carries[GEN ** j]
        block = block * rho + left * (right + cin) + cin + cout
        out[GEN ** j] = left + right
    acc += power * block
    power *= rho ** 32
    return out, acc, power

# Group six consecutive rows per partial sum. 31 * 6 covers every
# used 64-bit word, the remaining 70 words contribute zero.
def batch_slices(bits, z, slices):
    eq = HeapBuf(510)
    eqtree(z, eq, 8)
    weights = eq * GEN ** 254
    chain = HeapBuf(2048)
    for i in unroll(0, 64):
        chain[GEN ** i] = 0
    for x in mul_range(1, GEN ** 31):
        prev = chain * x ** 64
        row = bits * x ** 384
        w = weights * x ** 6
        for i in unroll(0, 64):
            acc = prev[GEN ** i]
            for j in unroll(0, 6):
                acc += row[GEN ** (64*j+i)] * w[GEN ** j]
            prev[GEN ** (64+i)] = acc
    for i in unroll(0, 64):
        assert chain[GEN ** (31*64+i)] == slices[GEN ** i]
    return

# Open the words at the row point, at the out-of-domain point and at `wire_point`.
def batch_open(sp, map_first, slices, cursor, root0, root1, z, ood_z, ood, wire_value, wire_point, k: Const):
    rate = StackBuf(8)
    ch = StackBuf(2 * RING_MAP_WIDTH)  # f_0 .. f_7, then g_0 .. g_7
    ch[0] = map_first
    for i in unroll(1, 2 * RING_MAP_WIDTH):
        sp, map_challenge = squeeze(sp, rate, 0)
        ch[i] = map_challenge
    map_challenges = HeapBuf(2 * RING_MAP_WIDTH)
    for i in unroll(0, 2 * RING_MAP_WIDTH):
        map_challenges[GEN ** i] = ch[i]
    # The same map as a Frobenius sum, for the transparent weight: c_(8p+b) = f_p g_b^(2^(8p)).
    c_table = HeapBuf(BASE_FIELD_BITS)
    for b in unroll(0, RING_MAP_WIDTH):
        power = ch[RING_MAP_WIDTH + b]
        for p in unroll(0, RING_MAP_WIDTH):
            c_table[GEN ** (RING_MAP_WIDTH * p + b)] = ch[p] * power
            if const(p + 1 != RING_MAP_WIDTH):
                for t in unroll(0, RING_MAP_WIDTH):
                    power = power * power
    target = ring_switch_target(slices, map_challenges)
    sp, lam = squeeze(sp, rate, 0)
    target += lam * ood + lam * lam * wire_value
    gs = exponent_tables()
    tabs = gs * GEN ** WIN_TAB_AT
    final_claim, point, point1, inner, tail = open_stacked(18+k - LIG_MIN_LOG_SIZE, 1, fs_ptr(sp), target, root0, root1, GEN ** (2 ** (18+k)), cursor, tabs, gs)
    weight = ring_switch_weight(z, point1, c_table, GEN ** (18+k))
    chain = HeapBuf(28)
    eq_prefix_chain(chain, lam, ood_z, point1, GEN ** (18+k))
    weight += chain[GEN ** (18+k)]
    wire_chain = HeapBuf(28)
    eq_prefix_chain(wire_chain, lam * lam, wire_point, point1, GEN ** (18+k))
    weight += wire_chain[GEN ** (18+k)]
    assert (inner + weight) * tail == final_claim
    return
