# Each seat has its own 561 checked compressions. The Keccak memory
# bus constrains each cell to 128 bits. Read all four message cells,
# including zero padding, and bind the key, counter, length and flags.
@inline
def batch_hash(rows, k0, k1, control, a, b, c, d):
    idx = hint_witness("idx")
    assert log(idx) < 561
    row = rows * idx
    assert row[1] == k0
    assert row[GEN ** 561] == k1
    assert row[GEN ** 1122] == a
    assert row[GEN ** 1683] == b
    assert row[GEN ** 2244] == c
    assert row[GEN ** 2805] == d
    assert row[GEN ** 3366] == control + Y_TOWER * const(27 * 2**32)
    out = [row[GEN ** 3927], row[GEN ** 4488]]
    return out

def batch_table(rows, k: Const):
    hashes = HeapBuf(530)
    for g in mul_range(1, GEN ** (33 * (2 ** k))):
        part = rows * g ** 153
        hint_witness(part[0:153], "record")
        digest = StackBuf(2)
        keccak_cells(part[0:153], digest)
        hashes[g*g] = digest[0]
        hashes[g*g*GEN] = digest[1]
    tail = rows * GEN ** (5049 * (2 ** k))
    hint_witness(tail[0:27 * (2 ** k)], "record")
    digest = StackBuf(2)
    keccak_cells(tail[0:27 * (2 ** k)], digest)
    hashes[GEN ** (66 * (2 ** k))] = digest[0]
    hashes[GEN ** (66 * (2 ** k)+1)] = digest[1]
    root = StackBuf(2)
    keccak_cells(hashes[0:66 * (2 ** k)+2], root)
    return root[0], root[1]

# The 561 signature records of a seat are column-major. One offset
# addresses all nine columns without an exponentiation per lookup.
def fold_seat(start, dst, rows, weights):
    chain = HeapBuf(340)
    for j in unroll(0, 10):
        chain[GEN ** j] = start[GEN ** j]
    for x in mul_range(1, GEN ** 33):
        prev = chain * x ** 10
        w = weights * x ** 17
        part = rows * x ** 17
        for j in unroll(0, 10):
            acc = prev[GEN ** j]
            for i in unroll(0, 17):
                if const(j == 9):
                    acc += w[GEN ** i]
                else:
                    acc += w[GEN ** i] * part[GEN ** (561*j+i)]
            prev[GEN ** (10+j)] = acc
    for j in unroll(0, 10):
        dst[GEN ** j] = chain[GEN ** (330+j)]
    return

# Split the equality tensor to avoid unrolling the full domain. The
# native prover repeats the final compression through the padded tail.
def batch_io(rows, coords, bits, k: Const):
    low = HeapBuf(62)
    high = HeapBuf(510)
    eqtree(coords, low, 5)
    eqtree(coords * GEN ** 5, high, 5+k)
    upper = high * GEN ** (2 ** (5+k) - 2)
    weights = HeapBuf(8192)
    for x in mul_range(1, GEN ** (2 ** (5+k))):
        dst = weights * x ** 32
        for j in unroll(0, 32):
            dst[GEN ** j] = low[GEN ** (30+j)] * upper[x]
    chain = HeapBuf(90)
    for j in unroll(0, 9):
        chain[GEN ** j] = 0
    chain[GEN ** 9] = 1
    for x in mul_range(1, GEN ** (2 ** k)):
        prev = chain * x ** 10
        fold_seat(prev, prev * GEN ** 10, rows * x ** 5049, weights * x ** 561)
    # Roster records follow the signature table in ordinary row order.
    tail = chain * GEN ** (10 * (2 ** k))
    roster = rows * GEN ** (5049 * (2 ** k))
    w = weights * GEN ** (561 * (2 ** k))
    last = HeapBuf(10)
    count = const(3 * (2 ** k) - 1)
    for j in unroll(0, 10):
        acc = tail[GEN ** j]
        for i in unroll(0, count):
            if const(j == 9):
                acc += w[GEN ** i]
            else:
                acc += w[GEN ** i] * roster[GEN ** (9*i+j)]
        last[GEN ** j] = acc
    end = roster * GEN ** (count * 9)
    for j in mul_range(1, GEN ** 9):
        column = bits * j ** 128
        word = 0
        for i in unroll(0, 64):
            word += (column[GEN ** i] + Y_TOWER * column[GEN ** (64+i)]) * GEN ** i
        assert word == last[j] + last[GEN ** 9] * end[j]
    return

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

def batch_verify(rows, k: Const):
    h0, h1 = batch_table(rows, k)
    sp = StackBuf(KECCAK_STATE)
    # Same IV as native-blake3/src/recursive.rs (low limb 0x33424c43).
    keccak_cells([859982915 + Y_TOWER * 2, const(10+k), h0, h1], sp, final=0)
    stream = HeapBuf(11904 + STREAM_CAP)
    hint_witness(stream[0:11904 + STREAM_CAP], "packed")
    rate = StackBuf(8)
    root0, cursor = fs_next_cell(rate, 0, stream)
    root1, cursor = fs_next_cell(rate, 1, cursor)
    sp, first = squeeze(sp, rate, 2)
    ood_z = HeapBuf(21)
    state = squeeze_point_from(fs_ptr(sp), first, ood_z, 18+k)
    rate = StackBuf(8)
    ood, cursor = fs_next(rate, 0, cursor)
    sp, rho = squeeze(state, rate, 1)
    selector = StackBuf(13)
    for i in unroll(0, 10+k):
        sp, r = squeeze(sp, rate, 0)
        selector[i] = r
    z = HeapBuf(21)
    coords = z * GEN ** 8
    claim = 0
    for i in unroll(0, 10+k):
        rate = StackBuf(8)
        a, cursor = fs_next(rate, 0, cursor)
        b, cursor = fs_next(rate, 1, cursor)
        c, cursor = fs_next(rate, 2, cursor)
        assert claim == a + selector[i] * (b + c)
        sp, r = squeeze(sp, rate, 3)
        coords[GEN ** i] = r
        claim = a + r * (b + r * c)
    bits = cursor
    batch_io(rows, coords, bits, k)
    packed_gates(bits, rho, claim)
    state = batch_absorb(fs_ptr(sp), bits)
    # First challenge drawn by last absorption. Check all 64 slices.
    for i in unroll(0, 13):
        sp, r = squeeze(state, rate, 0)
        state = fs_ptr(sp)
        if const(i // 5 != 0):
            z[GEN ** (i-5)] = r
    slices = HeapBuf(64)
    map_first, unused, state, cursor = opening_message(state, bits * GEN ** 11904, slices, 64, 0)
    batch_slices(bits, z, slices)
    batch_open(state, map_first, slices, cursor, root0, root1, z, ood_z, ood, 0, 0, k, 0)
    return

# With `wired`, one more claim: the words' value at `wire_point`.
def batch_open(sp, map_first, slices, cursor, root0, root1, z, ood_z, ood, wire_value, wire_point, k: Const, wired: Const):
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
    if const(wired == 1):
        target += lam * lam * wire_value
    gs = exponent_tables()
    tabs = gs * GEN ** WIN_TAB_AT
    final_claim, point, point1, inner, tail = open_stacked(18+k - LIG_MIN_LOG_SIZE, 1, fs_ptr(sp), target, root0, root1, GEN ** (2 ** (18+k)), cursor, tabs, gs)
    weight = ring_switch_weight(z, point1, c_table, GEN ** (18+k))
    chain = HeapBuf(28)
    eq_prefix_chain(chain, lam, ood_z, point1, GEN ** (18+k))
    weight += chain[GEN ** (18+k)]
    wire_chain = HeapBuf(28)
    if const(wired == 1):
        eq_prefix_chain(wire_chain, lam * lam, wire_point, point1, GEN ** (18+k))
        weight += wire_chain[GEN ** (18+k)]
    assert (inner + weight) * tail == final_claim
    return
