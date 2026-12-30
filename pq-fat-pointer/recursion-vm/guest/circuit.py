# The equality tensor of nine coordinates, as far as the rows of a seat go.
def local_rows(coords, out):
    low = HeapBuf(62)
    high = HeapBuf(30)
    eqtree(coords, low, 5)
    eqtree(coords * GEN ** 5, high, 4)
    for x in mul_range(1, GEN ** 13):
        dst = out * x ** 32
        top = high[x * GEN ** 14]
        for j in unroll(0, 32):
            dst[GEN ** j] = low[GEN ** (30+j)] * top
    return

# The rows of a Merkle path. The bit of a level says which message cell repeats the node
# below, and leaves the other to the prover. `carry` gets what the path's index bits add to
# the counters, which count the nodes of a tree from 1 at its root.
@inline
def path_rows(tab, eq, ca, carry, acc, ctr, start: Const, height: Const, bit: Const, base: Const, lz2, l23, x2, x23):
    word = 0
    total = 0
    for h in unroll(0, height):
        r = eq[GEN ** (start+h)]
        rr = r * tab[GEN ** (T_EQ+start+h)]
        below = r * tab[GEN ** (T_EQ+start+h-1)]
        acc = acc + rr * lz2 + below * x2
        ca[GEN ** (bit+h)] = rr * l23 + below * x23
        ctr = ctr + r * const(base + 2 ** (height-h-1))
        total = total + r
        carry[h] = word
        word = word * GEN + r
    return acc, ctr, total

# Everything about a signature's rows that does not depend on the signature. What does is
# linear in the digest's bits, but for the chains, whose tables `chain_digit` reads.
def signature_tables(tab, eq, wire, t0, t1):
    col = wire * GEN ** W_COL
    cell = wire * GEN ** W_CELL
    el = tab * GEN ** T_EQ
    con = tab * GEN ** T_CONST
    l = StackBuf(9)
    for m in unroll(0, 9):
        l[m] = col[GEN ** m] * cell[GEN ** m]
    x7 = StackBuf(6)
    x8 = StackBuf(6)
    for m in unroll(0, 6):
        x7[m] = col[GEN ** m] * cell[GEN ** 7]
        x8[m] = col[GEN ** m] * cell[GEN ** 8]
    lz = l[0] + l[1] + l[4] + l[5] + l[6]
    lz2 = lz + l[2]
    lc = lz + l[3]
    full = lc + l[2]
    l23 = l[2] + l[3]
    x23 = x7[2] + x7[3]
    pair = x7[2] + x8[3]
    ca = HeapBuf(168)
    cv = HeapBuf(168)

    # The message key takes the salt, which is the prover's, and the selector repeats it.
    r0 = eq[1]
    r1 = eq[GEN]
    r2 = eq[GEN ** 2]
    e0 = el[1]
    e1 = el[GEN]
    name = eq[GEN ** ROW_NAME]
    ename = el[GEN ** ROW_NAME]
    key = eq[GEN ** ROW_KEY]
    acc = r0 * e0 * lz + name * ename * full
    acc = acc + r1 * (e1 * full + (x7[0] + x8[1]) * e0 + (x7[3] + x8[4]) * ename)
    acc = acc + r2 * (el[GEN ** 2] * (full + l[7] + l[8]) + pair * e1 + (col[GEN ** 4] * cell[GEN ** 2] + col[GEN ** 5] * cell[GEN ** 3]) * e0)
    acc = acc + key * el[GEN ** ROW_KEY] * (full + l[7] + l[8])
    ctr = r0 * const(2**54 + 5 * 2**51 + 12 * 2**47) + r2 * const(2**54 + 5 * 2**51 + 2**47)
    short = 0
    long = 0
    mid = 0
    wide = r2

    index = 0
    for t in unroll(0, 11):
        at = const(ROW_FORS + 13*t)
        r = eq[GEN ** at]
        acc = acc + r * el[GEN ** at] * lc
        ctr = ctr + r * const(2 * 2**56 + t * 2**12)
        short = short + r
        carry = StackBuf(12)
        acc, ctr, total = path_rows(tab, eq, ca, carry, acc, ctr, at+1, 12, 12*t, 3 * 2**56 + t * 2**12, lz2, l23, x7[2], x23)
        long = long + total
        index = index + (r + total) * GEN ** 16
        for i in unroll(0, 12):
            cv[GEN ** (12*t+i)] = r * GEN ** i + carry[i]
    for g in unroll(0, 4):
        r = eq[GEN ** (ROW_FOLDS+g)]
        part = el[GEN ** (ROW_FOLDS+g)] * full
        if const(g // 2 == 0):
            for i in unroll(0, 4):
                part = part + x7[2+i] * el[GEN ** (52*g + 13*i + 15)]
            wide = wide + r
        else:
            for i in unroll(0, 3):
                if const(g == 3):
                    part = part + x7[2+i] * el[GEN ** (ROW_FOLDS+i)]
                else:
                    part = part + x7[2+i] * el[GEN ** (52*g + 13*i + 15)]
            mid = mid + r
        acc = acc + r * part
        ctr = ctr + r * const(2**54 + 3 * 2**51 + g)
        index = index + r * GEN ** 4
    acc = acc + eq[GEN ** (ROW_FOLDS+3)] * el[GEN ** (ROW_FOLDS+3)] * l[7]

    chains = StackBuf(2)
    quads = StackBuf(2)
    paths = StackBuf(2)
    carries = StackBuf(40)
    for y in unroll(0, 2):
        at = LAYER_AT[y]
        height = LAYER_HEIGHT[y]
        total = 0
        before = 0
        third = 0
        for j in unroll(0, 89):
            here = tab * GEN ** (at+j)
            r = eq[GEN ** (at+j)]
            rr = r * here[GEN ** T_EQ]
            step = rr * l[2] + r * el[GEN ** (at+j-1)] * x7[2]
            here[GEN ** T_STEP] = step
            acc = acc + rr * lc + step
            here[GEN ** T_SUM] = total
            total = total + r
            s1 = r * 3
            s2 = s1 + before * 2
            here[GEN ** T_S1] = s1
            here[GEN ** T_S2] = s2
            here[GEN ** T_S3] = s2 + third
            third = before
            before = r
        tab[GEN ** (T_SUM+at+89)] = total
        chains[y] = total
        short = short + total
        ctr = ctr + total * const(2**54 + y * 2**49)

        quad = 0
        for g in unroll(0, 21):
            r = eq[GEN ** (at+89+g)]
            rr = r * el[GEN ** (at+89+g)]
            acc = acc + rr * full
            quad = quad + r
            ctr = ctr + r * const(2**54 + 2 * 2**51 + y * 2**49 + g)
            if const(g // 16 == 0):
                for i in unroll(0, 4):
                    tab[GEN ** (T_SLOT + 64*y + 4*g + i)] = rr * l[2+i]
                    tab[GEN ** (T_FROM + 64*y + 4*g + i)] = r * x7[2+i]
            else:
                part = 0
                for i in unroll(0, 4):
                    part = part + x7[2+i] * el[GEN ** (at + 89 + 4*(g-16) + i)]
                acc = acc + r * part
        quads[y] = quad
        wide = wide + quad

        carry = StackBuf(20)
        acc, ctr, total = path_rows(tab, eq, ca, carry, acc, ctr, at+110, height, 132 + LAYER_BIT[y], 2**54 + 4 * 2**51 + y * 2**40, lz2, l23, x7[2], x23)
        for i in unroll(0, height):
            carries[20*y+i] = carry[i]
        paths[y] = total
        long = long + total
        acc = acc + eq[GEN ** (at+109+height)] * el[GEN ** (at+109+height)] * l[7]

    # Bits 192 to 225 of the digest are the position in the hypertree. A layer's leaf is the
    # position without the bits of the layers below.
    for b in unroll(0, 34):
        v = index * GEN ** b
        for y in unroll(0, 2):
            low = LAYER_BIT[y]
            high = LAYER_BIT[y] + LAYER_HEIGHT[y]
            if const((b+1) // (low+1) != 0):
                v = v + (chains[y] * GEN ** 8 + quads[y] * GEN ** 9) * GEN ** (b-low)
                if const(b // high == 0):
                    v = v + carries[20*y+b-low]
                else:
                    v = v + paths[y] * GEN ** (b-low)
        cv[GEN ** (132+b)] = v
    for b in unroll(166, 168):
        ca[GEN ** b] = 0
        cv[GEN ** b] = 0
    for x in mul_range(1, GEN ** 42):
        bits_a = ca * x ** 4
        bits_v = cv * x ** 4
        sum_a = tab * GEN ** T_NA * x ** 16
        sum_v = tab * GEN ** T_NV * x ** 16
        sum_a[1] = 0
        sum_v[1] = 0
        for i in unroll(0, 4):
            for n in unroll(0, 2 ** i):
                sum_a[GEN ** (2**i + n)] = sum_a[GEN ** n] + bits_a[GEN ** i]
                sum_v[GEN ** (2**i + n)] = sum_v[GEN ** n] + bits_v[GEN ** i]
    for n in unroll(0, 16):
        tab[GEN ** (T_RAW+n)] = n

    con[GEN ** K_PRODUCT] = wire[GEN ** W_PRODUCT]
    con[GEN ** K_COUNTER] = col[GEN ** 6]
    con[GEN ** K_A] = acc
    lengths = short * const(16 + 27 * 2**32) + (long + name) * const(32 + 27 * 2**32) + (mid + r1) * const(48 + 27 * 2**32)
    lengths = lengths + r0 * const(60 + 27 * 2**32) + wide * const(64 + 27 * 2**32) + key * const(64 + 11 * 2**32)
    con[GEN ** K_V] = ctr + Y_TOWER * lengths
    keyed = r0 + short + long + mid + wide
    con[GEN ** K_KEY0] = col[1] * keyed
    con[GEN ** K_KEY1] = col[GEN] * keyed
    con[GEN ** K_ID0] = r0 * col[GEN ** 4] + key * col[GEN ** 7]
    con[GEN ** K_ID1] = r0 * col[GEN ** 5]
    con[GEN ** K_TAIL] = key * col[GEN ** 8]
    con[GEN ** K_NAME0] = name * col[GEN ** 2]
    con[GEN ** K_NAME1] = name * col[GEN ** 3]
    con[GEN ** K_DIGEST0] = r2 * col[GEN ** 7]
    con[GEN ** K_DIGEST1] = r2 * col[GEN ** 8]
    con[GEN ** K_NODE0] = eq[GEN ** (ROW_FOLDS+3)] * col[GEN ** 7]
    con[GEN ** K_NODE1] = eq[GEN ** (LAYER_AT[1]-1)] * col[GEN ** 7]
    con[GEN ** K_TOP] = eq[GEN ** (ROW_KEY-1)] * col[GEN ** 7]
    # The key's hash takes three words of its tag, the eight of P, the four of the root and the shape.
    for n in unroll(0, 12):
        m = const((n+3) // 4)
        place = const((n+3) % 4)
        con[GEN ** (K_WORD+n)] = key * col[GEN ** (2+m)] * const(2 ** (32*place))
    fixed = key * (col[GEN ** 2] * KEY_TAG + col[GEN ** 5] * const(SHAPE * 2**96))
    # The initial value of BLAKE3.
    plain_key = [1779033703, 3144134277, 1013904242, 2773480762, 1359893119, 2600822924, 528734635, 1541459225]
    k0, k1 = pack_words(plain_key)
    fixed = fixed + key * (col[1] * k0 + col[GEN] * k1)
    fixed = fixed + r0 * col[GEN ** 5] * const(SHAPE * 2**64) + r1 * col[GEN ** 2] * VOTE_TAG
    con[GEN ** K_FIXED] = fixed + name * (col[1] * t0 + col[GEN] * t1)

    # The row of a member and the row of a node, both with the derive-material flag.
    leaf_key = LEAF_KEY_PLACEHOLDER
    k0, k1 = pack_words(leaf_key)
    r = eq[GEN ** ROW_LEAF]
    con[GEN ** K_LEAF] = el[GEN ** ROW_LEAF]
    con[GEN ** K_SEAT_A] = r * el[GEN ** ROW_LEAF] * full
    con[GEN ** K_SEAT_V] = r * (col[1] * k0 + col[GEN] * k1 + col[GEN ** 6] * Y_TOWER * const(64 + 75 * 2**32))
    for i in unroll(0, 4):
        con[GEN ** (K_HEAD+i)] = r * col[GEN ** (2+i)]
    node_key = NODE_KEY_PLACEHOLDER
    k0, k1 = pack_words(node_key)
    r = eq[GEN ** ROW_NODE]
    con[GEN ** K_INNER] = el[GEN ** ROW_NODE]
    con[GEN ** K_NODE_A] = r * el[GEN ** ROW_NODE] * full
    con[GEN ** K_LEFT] = r * pair
    con[GEN ** K_RIGHT] = r * (x7[4] + x8[5])
    con[GEN ** K_NODE_V] = wire[GEN ** W_PRODUCT] * r * (col[1] * k0 + col[GEN] * k1 + col[GEN ** 6] * Y_TOWER * const(64 + 75 * 2**32))
    return

# The rank rules are those of `step_digit`. A digit d owns the next d rows of the chains.
# The first starts from the prover's cell, and the last feeds the digit's slot of a quad,
# which is the prover's own if there is none.
@inline
def chain_digit(table, slots, bp, c: Const, p0, p1, p2, p3, r0, r1, r2, r3, a, v, d: Const):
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
    if const(d == 0):
        a = a + slots[GEN ** c]
    else:
        a = a + bp[GEN ** T_STEP] + slots[GEN ** (T_FROM - T_SLOT + c)] * bp[GEN ** (T_EQ+d-1)]
    if const(d == 1):
        v = v + bp[GEN ** T_S1]
    elif const(d == 2):
        v = v + bp[GEN ** (T_S2+1)]
    elif const(d // 3 != 0):
        v = v + bp[GEN ** (T_S3+d-1)]
    # Chain c adds 4c to the counters of its rows, summed by parts over the running sums.
    if const(c == 63):
        change = const(4 * 63)
    else:
        change = const(4*c) + const(4*c + 4)
    v = v + bp[GEN ** (T_SUM+d)] * change
    bp = bp * GEN ** d
    return bp, p0, p1, p2, p3, r0, r1, r2, r3, a, v

def wots_rows(tab, table, message, a, v, y: Const):
    ra, rb, rc, rd = unpack_ranks(table * GEN ** 4160, message)
    ds = StackBuf(64)
    hint_witness(ds, "kdigits")
    for c in unroll(0, 64):
        assert log(ds[c]) < 5
    slots = tab * GEN ** (T_SLOT + 64*y)
    bp = tab * GEN ** LAYER_AT[y]
    p0 = 1
    p1 = 1
    p2 = 1
    p3 = 1
    r0 = 1
    r1 = 1
    r2 = 1
    r3 = 1
    for c in unroll(0, 64):
        bp, p0, p1, p2, p3, r0, r1, r2, r3, a, v = match(log(ds[c]), range(0, 5), lambda d: chain_digit(table, slots, bp, c, p0, p1, p2, p3, r0, r1, r2, r3, a, v, d))
    assert p0 == GEN ** (65 * 64 + 23)
    assert p1 == GEN ** (65 * 41 + 14)
    assert p2 == GEN ** (65 * 27 + 12)
    assert p3 == GEN ** (65 * 15 + 9)
    assert r0 == ra
    assert r1 == rb
    assert r2 == rc
    assert r3 == rd
    return a, v

# P and the root in the 32-bit words that the hash of the key takes across its cells.
@inline
def key_words(lut, con, rec):
    digits = StackBuf(48)
    hint_witness(digits, "words")
    words = StackBuf(12)
    v = 0
    for n in unroll(0, 12):
        word = 0
        for i in unroll(0, 4):
            digit = digits[4*n+i]
            assert log(digit) < 256
            word = word + lut[digit] * GEN ** (8*i)
        words[n] = word
        v = v + con[GEN ** (K_WORD+n)] * word
    for i in unroll(0, 3):
        assert rec[GEN ** (SEAT_P+i)] == words[4*i] + words[4*i+1] * GEN ** 32 + Y_TOWER * (words[4*i+2] + words[4*i+3] * GEN ** 32)
    return v

# What a signature's rows come to, less its seat's weights: a part to scale by the seat's
# weight at the closing point, and the public part. `id1` is the last third of the key.
def signature(tab, table, lut, rec, id1):
    nibbles = StackBuf(64)
    hint_witness(nibbles, "nibbles")
    con = tab * GEN ** T_CONST
    a = con[GEN ** K_A]
    v = con[GEN ** K_V]
    limbs = StackBuf(4)
    for limb in unroll(0, 4):
        word = 0
        for n in unroll(0, 16):
            i = const(16*limb + 15 - n)
            nibble = nibbles[i]
            assert log(nibble) < 16
            row = tab * nibble
            word = word * 16 + row[GEN ** T_RAW]
            # Nibbles 0 to 43 select leaves, three of every four, and 48 to 56 the position.
            if const(i // 44 == 0):
                if const(i % 4 != 3):
                    a = a + row[GEN ** (T_NA + 16*(3*(i//4) + i%4))]
                    v = v + row[GEN ** (T_NV + 16*(3*(i//4) + i%4))]
            elif const(i // 48 == 1):
                if const(i // 57 == 0):
                    a = a + row[GEN ** (T_NA + 16*(i-15))]
                    v = v + row[GEN ** (T_NV + 16*(i-15))]
        limbs[limb] = word
    d0 = limbs[0] + Y_TOWER * limbs[1]
    d1 = limbs[2] + Y_TOWER * limbs[3]
    assert rec[GEN ** SEAT_DIGEST] == d0
    assert rec[GEN ** (SEAT_DIGEST+1)] == d1
    for y in unroll(0, 2):
        a, v = wots_rows(tab, table, rec[GEN ** (SEAT_NODES+y)], a, v, y)
    v = v * con[GEN ** K_COUNTER] + con[GEN ** K_FIXED] + key_words(lut, con, rec)
    v = v + con[GEN ** K_ID0] * rec[GEN ** 2] + con[GEN ** K_ID1] * id1 + con[GEN ** K_TAIL] * rec[GEN ** 3]
    v = v + con[GEN ** K_NAME0] * rec[GEN ** 4] + con[GEN ** K_NAME1] * rec[GEN ** 5]
    v = v + con[GEN ** K_DIGEST0] * d0 + con[GEN ** K_DIGEST1] * d1
    for y in unroll(0, 2):
        v = v + con[GEN ** (K_NODE0+y)] * rec[GEN ** (SEAT_NODES+y)] + con[GEN ** (K_KEY0+y)] * rec[GEN ** (SEAT_P+y)]
    v = v + con[GEN ** K_TOP] * rec[GEN ** (SEAT_P+2)]
    return a, v

# A stake below 2^52 as a power of g, so 1,024 of them stay below the 62 bits of
# `roster_weight`.
def stake_power(lut, x):
    digits = StackBuf(7)
    hint_witness(digits, "stake_digits")
    raw = 0
    for i in unroll(0, 7):
        if const(i == 6):
            assert log(digits[i]) < 16
        else:
            assert log(digits[i]) < 256
        raw += lut[digits[i]] * GEN ** (8*i)
    assert raw == x
    low = digits[0]
    high = digits[4]
    for i in unroll(1, 4):
        low *= lut[digits[i] * GEN ** (256*i)]
    for i in unroll(1, 3):
        high *= lut[digits[4+i] * GEN ** (256*i)]
    for i in unroll(0, 32):
        high *= high
    return low * high

# One seat. `sums` runs over the seats: the wires, the total stake, the signed stake.
# `at` is the seat's node in this proof's subtree, whose weight and bitmap digest go to
# `weights` and `bitmaps`, and `node` is the same one in the whole tree.
def circuit_seat(tab, table, lut, rec, at, node, end, r, e, weights, bitmaps, sums):
    selected = rec[1]
    assert selected * selected == selected
    bitmap = StackBuf(2)
    keccak_cells([selected], bitmap)
    bitmaps[at * at] = bitmap[0]
    bitmaps[at * at * GEN] = bitmap[1]
    stake = rec[GEN]
    if stake == 0:
        assert log(node / end) < 1025
        assert selected == 0
        weights[at] = 0
        for i in unroll(0, 3):
            sums[GEN ** (3+i)] = sums[GEN ** i]
    else:
        assert log(end / node * INV_GEN) < 1024
        con = tab * GEN ** T_CONST
        power = stake_power(lut, stake)
        sums[GEN ** 4] = sums[GEN] * power
        sums[GEN ** 5] = sums[GEN ** 2] * (1 + selected * (1 + power))
        weights[at] = e * con[GEN ** K_LEAF]
        id1, unused = split_limbs(rec[GEN ** 3])
        v = con[GEN ** K_SEAT_V] + con[GEN ** K_HEAD] * rec[GEN ** 2] + con[GEN ** (K_HEAD+1)] * (id1 + Y_TOWER * stake)
        v = v + con[GEN ** (K_HEAD+2)] * rec[GEN ** 4] + con[GEN ** (K_HEAD+3)] * rec[GEN ** 5]
        both = StackBuf(2)
        if selected == 1:
            sa, sv = signature(tab, table, lut, rec, id1)
            both[0] = sa
            both[1] = sv
        else:
            both[0] = 0
            both[1] = 0
        a = con[GEN ** K_SEAT_A] + both[0]
        sums[GEN ** 3] = sums[1] + r * (e * a + con[1] * (v + both[1]))
    return

# The transcript of native-blake3's circuits. The claims of the wiring sumcheck on the cells go
# into `wire`, and the caller must check that the wires come to them.
def circuit_verify(wire, seed0, seed1, k: Const):
    sp = StackBuf(KECCAK_STATE)
    # Same IV as native-blake3/src/recursive.rs (low limb 0x33424c43).
    keccak_cells([859982915 + Y_TOWER * 3, const(10+k), seed0, seed1], sp, final=0)
    stream = HeapBuf(11904 + STREAM_CAP)
    hint_witness(stream[0:11904 + STREAM_CAP], "packed")
    rate = StackBuf(8)
    root0, cursor = fs_next_cell(rate, 0, stream)
    root1, cursor = fs_next_cell(rate, 1, cursor)
    sp, first = squeeze(sp, rate, 2)
    ood_z = HeapBuf(28)
    state = squeeze_point_from(fs_ptr(sp), first, ood_z, 18+k)
    rate = StackBuf(8)
    ood, cursor = fs_next(rate, 0, cursor)
    sp, rho = squeeze(state, rate, 1)
    selector = StackBuf(20)
    for i in unroll(0, 10+k):
        sp, r = squeeze(sp, rate, 0)
        selector[i] = r
    z = HeapBuf(28)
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
    packed_gates(bits, rho, claim)
    state = batch_absorb(fs_ptr(sp), bits)
    # First challenge drawn by last absorption. Check all 64 slices.
    for i in unroll(0, 13):
        sp, r = squeeze(state, rate, 0)
        state = fs_ptr(sp)
        if const(i // 5 != 0):
            z[GEN ** (i-5)] = r

    for i in unroll(0, 10+k):
        sp, r = squeeze(state, rate, 0)
        state = fs_ptr(sp)
        wire[GEN ** (W_ROW+i)] = r
    for i in unroll(0, 9):
        sp, r = squeeze(state, rate, 0)
        state = fs_ptr(sp)
        wire[GEN ** (W_COL+i)] = r
    point = HeapBuf(28)
    # The public cells' share of the claim is a multiple of the product of the challenges,
    # which the caller adds.
    claim = 0
    product = 1
    cursor = bits * GEN ** 11904
    for i in unroll(0, 10+k):
        rate = StackBuf(8)
        a, cursor = fs_next(rate, 0, cursor)
        c, cursor = fs_next(rate, 1, cursor)
        sp, r = squeeze(state, rate, 2)
        state = fs_ptr(sp)
        wire[GEN ** (W_END+i)] = r
        point[GEN ** (8+i)] = r
        claim = a + r * (claim + c + r * c)
        product = product * r
    wire[GEN ** W_CLAIM] = claim
    wire[GEN ** W_PRODUCT] = product
    cells = wire * GEN ** W_CELL
    u, unused, state, cursor = opening_message(state, cursor, cells, 16, 0)
    folded = StackBuf(31)
    for i in unroll(0, 16):
        folded[i] = cells[GEN ** i]
    for i in unroll(0, 4):
        if const(i != 0):
            sp, u = squeeze(state, rate, 0)
            state = fs_ptr(sp)
        point[GEN ** (1+i)] = u
        for j in unroll(0, 8 // (2 ** i)):
            at = const(32 - 32 // (2 ** i) + 2*j)
            folded[32 - 16 // (2 ** i) + j] = folded[at] + u * (folded[at] + folded[at+1])
    # A cell is its low word plus Y times its high one.
    scale = 1 / (1 + Y_TOWER)
    point[1] = Y_TOWER * scale
    for i in unroll(5, 8):
        point[GEN ** i] = 0

    slices = HeapBuf(64)
    map_first, unused, state, cursor = opening_message(state, cursor, slices, 64, 0)
    batch_slices(bits, z, slices)
    batch_open(state, map_first, slices, cursor, root0, root1, z, ood_z, ood, folded[30] * scale, point, k)
    return

# A subtree of 2^k seats, whose every signature this one proof checks.
def circuit(lut, index, width, end, t0, t1, k: Const):
    assert width == GEN ** (2 ** k)
    seats = HeapBuf(GEN ** (SEAT_CELLS * 2 ** k))
    hashes = HeapBuf(GEN ** (2 * 2 ** k + 4))
    for x in mul_range(1, GEN ** (2 ** k)):
        rec = seats * x ** SEAT_CELLS
        hint_witness(rec[0:SEAT_CELLS], "seat")
        digest = StackBuf(2)
        keccak_cells(rec[0:SEAT_CELLS], digest)
        hashes[x * x] = digest[0]
        hashes[x * x * GEN] = digest[1]
    root = StackBuf(2)
    hint_witness(root, "roster_root")
    hashes[GEN ** (2 * 2 ** k)] = root[0]
    hashes[GEN ** (2 * 2 ** k + 1)] = root[1]
    hashes[GEN ** (2 * 2 ** k + 2)] = t0
    hashes[GEN ** (2 * 2 ** k + 3)] = t1
    seed = StackBuf(2)
    keccak_cells(hashes[0:2 * 2 ** k + 4], seed)
    wire = HeapBuf(W_LEN)
    # A lone seat has the rows of two.
    circuit_verify(wire, seed[0], seed[1], const(k - (k+7)//8))

    tab = HeapBuf(T_LEN)
    eq = HeapBuf(416)
    local_rows(wire * GEN ** W_ROW, eq)
    local_rows(wire * GEN ** W_END, tab * GEN ** T_EQ)
    signature_tables(tab, eq, wire, t0, t1)
    r_tree = HeapBuf(GEN ** (2 * 2 ** k))
    e_tree = HeapBuf(GEN ** (2 * 2 ** k))
    if const(k == 0):
        r_tree[1] = 1 + wire[GEN ** (W_ROW+9)]
        e_tree[1] = 1 + wire[GEN ** (W_END+9)]
        r_seat = r_tree
        e_seat = e_tree
    else:
        eqtree(wire * GEN ** (W_ROW+9), r_tree, k)
        eqtree(wire * GEN ** (W_END+9), e_tree, k)
        r_seat = r_tree * GEN ** (2 ** k - 2)
        e_seat = e_tree * GEN ** (2 ** k - 2)

    table = tables()
    weights = HeapBuf(GEN ** (2 * 2 ** k))
    bitmaps = HeapBuf(GEN ** (4 * 2 ** k))
    sums = HeapBuf(GEN ** (6 * 2 ** k))
    sums[1] = 0
    sums[GEN] = 1
    sums[GEN ** 2] = 1
    first = index ** (2 ** k)
    for x in mul_range(1, GEN ** (2 ** k)):
        circuit_seat(tab, table, lut, seats * x ** SEAT_CELLS, width * x, first * x, end, r_seat[x], e_seat[x], weights, bitmaps, sums * x ** 3)

    con = tab * GEN ** T_CONST
    nodes = HeapBuf(GEN ** (2 * 2 ** k))
    nodes[GEN] = 0
    for x in mul_range(GEN, GEN ** (2 ** k)):
        at = width / x
        left = at * at
        e = e_seat[at]
        weights[at] = e * con[GEN ** K_INNER]
        part = e * con[GEN ** K_NODE_A] + con[GEN ** K_NODE_V] + con[GEN ** K_LEFT] * weights[left] + con[GEN ** K_RIGHT] * weights[left * GEN]
        nodes[x * GEN] = nodes[x] + r_seat[at] * part
        below = bitmaps * left * left
        bitmap = StackBuf(2)
        keccak_cells([below[1], below[GEN], below[GEN ** 2], below[GEN ** 3]], bitmap)
        bitmaps[left] = bitmap[0]
        bitmaps[left * GEN] = bitmap[1]

    # The output of the top node, or of a lone seat's roster row, is the roster's digest.
    c7 = wire[GEN ** (W_COL+7)]
    c8 = wire[GEN ** (W_COL+8)]
    output = weights[GEN] * (c7 * wire[GEN ** (W_CELL+7)] + c8 * wire[GEN ** (W_CELL+8)])
    output = output + wire[GEN ** W_PRODUCT] * (c7 * root[0] + c8 * root[1])
    if const(k == 0):
        top = r_seat[1] * eq[GEN ** ROW_LEAF]
    else:
        top = r_seat[GEN] * eq[GEN ** ROW_NODE]
    total = sums[GEN ** (3 * 2 ** k)] + nodes[GEN ** (2 ** k)] + top * output
    assert total == wire[GEN ** W_CLAIM]

    totals = StackBuf(2)
    hint_witness(totals, "totals")
    for j in unroll(0, 2):
        assert roster_weight(lut, totals[j]) == sums[GEN ** (3 * 2 ** k + 1 + j)]
    a, b = certify(lut, root[0], root[1], bitmaps[GEN ** 2], bitmaps[GEN ** 3], index, width, totals[0], totals[1])
    return a, b
