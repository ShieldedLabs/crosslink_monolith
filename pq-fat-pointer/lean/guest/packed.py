# The table is committed before any batching challenges. Each query
# reads the checked 36-word record, including the output, directly.
def query(tabs, key: StackBuf(8), block: StackBuf(16), lo, hi, n, flags):
    idx = hint_witness("idx")
    assert log(idx) < GROUP * GROUPS
    row = tabs * GEN * idx ** 36
    out = StackBuf(8)
    for i in unroll(0, 8):
        assert row[GEN ** i] == key[i]
        out[i] = row[GEN ** (28+i)]
    for i in unroll(0, 16):
        assert row[GEN ** (8+i)] == block[i]
    assert row[GEN ** 24] == lo
    assert row[GEN ** 25] == hi
    assert row[GEN ** 26] == n
    assert row[GEN ** 27] == flags
    return out

def packed_table(rows):
    hashes = HeapBuf(2 * GROUPS)
    for g in mul_range(1, GEN ** GROUPS):
        part = rows * g ** (36 * GROUP)
        data = HeapBuf(18 * GROUP)
        for x in mul_range(1, GEN ** GROUP):
            row = part * x ** 36
            hint_witness(row[0:36], "record")
            dst = data * x ** 18
            for i in unroll(0, 18):
                dst[GEN ** i] = pack64x2(row[GEN ** (2*i)], row[GEN ** (2*i+1)])
        digest = StackBuf(2)
        keccak_cells(data[0:18 * GROUP], digest)
        hashes[g*g] = digest[0]
        hashes[g*g*GEN] = digest[1]
    root = StackBuf(2)
    keccak_cells(hashes[0:2 * GROUPS], root)
    return root[0], root[1]

# Bind all 36 input and output columns to the bit commitment at the random call
# point. Packing with g^i is linear over the bits. The last record fills
# every remaining row, so its weight is one plus all previous weights.
def packed_io(rows, coords, bits):
    eq = HeapBuf(2046)
    eqtree(coords, eq, 10)
    weights = eq * GEN ** 1022
    chain = HeapBuf(565 * 37)
    for j in unroll(0, 36):
        chain[GEN ** j] = 0
    chain[GEN ** 36] = 1
    for t in mul_range(1, GEN ** 564):
        row = rows * t ** 36
        prev = chain * t ** 37
        w = weights[t]
        for j in unroll(0, 36):
            prev[GEN ** (37+j)] = prev[GEN ** j] + w * row[GEN ** j]
        prev[GEN ** 73] = prev[GEN ** 36] + w
    last = chain * GEN ** (564 * 37)
    end = rows * GEN ** (564 * 36)
    for j in mul_range(1, GEN ** 36):
        column = bits * j ** 32
        word = 0
        for i in unroll(0, 32):
            word += column[GEN ** i] * GEN ** i
        assert word == last[j] + last[GEN ** 36] * end[j]
    return

# Evaluate linear wire forms on folded columns. The full-adder check is
# (x + cin)(y + cin) + cin + cout = 0 on each Boolean input row.
def packed_add(x, y, carries, rho, acc, power):
    out = HeapBuf(32)
    cin = 0
    for j in unroll(0, 32):
        left = x[GEN ** j] + cin
        right = y[GEN ** j]
        cout = carries[GEN ** j]
        acc += power * (left * (right + cin) + cin + cout)
        power *= rho
        out[GEN ** j] = left + right
        cin = cout
    return out, acc, power

# PACKED_GATES
def packed_absorb(sp, bits):
    chain = HeapBuf(2977)
    chain[1] = sp
    for x in mul_range(1, GEN ** 2976):
        rate = StackBuf(8)
        row = bits * x ** 4
        for i in unroll(0, 4):
            fs_pack(rate, i, row[GEN ** i], DS_OBSERVE)
        nxt = fs_perm(chain[x], rate, 4)
        chain[x * GEN] = fs_ptr(nxt)
    return chain[GEN ** 2976]

# PACKED_SLICES
def packed_verify(rows):
    h0, h1 = packed_table(rows)
    sp = StackBuf(KECCAK_STATE)
    # Same IV as native-blake3/src/recursive.rs (low limb 0x33424c43).
    keccak_cells([859982915 + Y_TOWER, 0, h0, h1], sp, final=0)
    stream = HeapBuf(11904 + STREAM_CAP)
    hint_witness(stream[0:11904 + STREAM_CAP], "packed")
    rate = StackBuf(8)
    root0, cursor = fs_next_cell(rate, 0, stream)
    root1, cursor = fs_next_cell(rate, 1, cursor)
    sp, first = squeeze(sp, rate, 2)
    ood_z = HeapBuf(18)
    state = squeeze_point_from(fs_ptr(sp), first, ood_z, 18)
    rate = StackBuf(8)
    ood, cursor = fs_next(rate, 0, cursor)
    sp, rho = squeeze(state, rate, 1)
    selector = StackBuf(10)
    for i in unroll(0, 10):
        sp, r = squeeze(sp, rate, 0)
        selector[i] = r
    z = HeapBuf(18)
    coords = z * GEN ** 8
    claim = 0
    for i in unroll(0, 10):
        rate = StackBuf(8)
        a, cursor = fs_next(rate, 0, cursor)
        b, cursor = fs_next(rate, 1, cursor)
        c, cursor = fs_next(rate, 2, cursor)
        assert claim == a + selector[i] * (b + c)
        sp, r = squeeze(sp, rate, 3)
        coords[GEN ** i] = r
        claim = a + r * (b + r * c)
    bits = cursor
    packed_io(rows, coords, bits)
    packed_gates(bits, rho, claim)
    state = packed_absorb(fs_ptr(sp), bits)
    # First challenge drawn by last absorption. Check all 64 slices.
    for i in unroll(0, 13):
        sp, r = squeeze(state, rate, 0)
        state = fs_ptr(sp)
        if const(i // 5 != 0):
            z[GEN ** (i-5)] = r
    slices = HeapBuf(64)
    map_first, unused, state, cursor = opening_message(state, bits * GEN ** 11904, slices, 64, 0)
    packed_slices(bits, z, slices)
    packed_open(state, map_first, slices, cursor, root0, root1, z, ood_z, ood)
    return

def packed_open(sp, map_first, slices, cursor, root0, root1, z, ood_z, ood):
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
    target += lam * ood
    gs = exponent_tables()
    tabs = gs * GEN ** WIN_TAB_AT
    final_claim, point, point1, inner, tail = open_stacked(18 - LIG_MIN_LOG_SIZE, 1, fs_ptr(sp), target, root0, root1, GEN ** 262144, cursor, tabs, gs)
    weight = ring_switch_weight(z, point1, c_table, GEN ** 18)
    chain = HeapBuf(19)
    eq_prefix_chain(chain, lam, ood_z, point1, GEN ** 18)
    assert (inner + weight + chain[GEN ** 18]) * tail == final_claim
    return
