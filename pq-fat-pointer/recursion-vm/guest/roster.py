# Small lookup tables pay for themselves even for a single roster hash.
# Input digits are powers g^byte. The tables recover both the raw byte
# and its contribution to the exponent of a 32-bit word.
def roster_tables():
    tabs = HeapBuf(1539)
    for i in unroll(0, 256):
        tabs[GEN ** i] = i
        tabs[GEN ** (1027+i)] = const(i // 16)
        tabs[GEN ** (1283+i)] = const(i // 2)
        for j in unroll(1, 4):
            tabs[GEN ** (256*j+i)] = GEN ** (i * (2 ** (8*j)))
    high = GEN ** 2147483648
    tabs[GEN ** 1024] = 1
    tabs[GEN ** 1025] = high * high
    tabs[GEN ** 1026] = high * high * high * high
    return tabs

def roster_word(tabs, r: Const):
    digits = StackBuf(4)
    hint_witness(digits, "bytes")
    val = StackBuf(4)
    rotated = 0
    power = digits[0]
    for i in unroll(0, 4):
        assert log(digits[i]) < 256
        val[i] = tabs[digits[i]]
        rotated += val[i] * GEN ** (8*i)
        if const(i != 0):
            power *= tabs[digits[i] * GEN ** (256*i)]
    # Undo the rotation, splitting the one byte that straddles the wrap.
    if const(r == 0):
        wrap = 0
    elif const(r == 16):
        wrap = val[2] + val[3] * 256
    elif const(r == 8):
        wrap = val[3]
    elif const(r == 12):
        wrap = tabs[digits[2] * GEN ** 1027] + val[3] * 16
    else:
        wrap = tabs[digits[3] * GEN ** 1283]
    raw = rotated * GEN ** r + wrap * (1 + GEN ** 32)
    return raw, rotated, power

@inline
def encode(tabs, x):
    raw, rotated, power = roster_word(tabs, 0)
    assert raw == x
    return power

@inline
def add_word(tabs, total):
    raw, rotated, power = roster_word(tabs, 0)
    carry = hint_witness("carry")
    assert log(carry) < 3
    assert total == power * tabs[carry * GEN ** 1024]
    return raw, power

@inline
def rotate_word(tabs, x, r: Const):
    raw, rotated, power = roster_word(tabs, r)
    assert raw == x
    return rotated, power

# A stake or a sum of stakes as a power of g, from eight checked bytes. The
# top byte is below 64, so every weight is below 2^62. That keeps both sides
# of the quorum equation in `certify` below the order of g, 2^64 - 1, where
# equal powers mean equal integers.
def roster_weight(lut, x):
    digits = StackBuf(8)
    hint_witness(digits, "weight")
    raw = 0
    for i in unroll(0, 8):
        if const(i == 7):
            assert log(digits[i]) < 64
        else:
            assert log(digits[i]) < 256
        raw += lut[digits[i]] * GEN ** (8*i)
    assert raw == x
    low = digits[0]
    high = digits[4]
    for i in unroll(1, 4):
        low *= lut[digits[i] * GEN ** (256*i)]
        high *= lut[digits[4+i] * GEN ** (256*i)]
    for i in unroll(0, 32):
        high *= high
    return low * high

@inline
def b3_g(tabs, ae, b, be, ce, d, x, y):
    a, ae = add_word(tabs, ae * be * x)
    d, de = rotate_word(tabs, d + a, 16)
    c, ce = add_word(tabs, ce * de)
    b, be = rotate_word(tabs, b + c, 12)
    a, ae = add_word(tabs, ae * be * y)
    d, de = rotate_word(tabs, d + a, 8)
    c, ce = add_word(tabs, ce * de)
    b, be = rotate_word(tabs, b + c, 7)
    return a, ae, b, be, c, ce, d

# The diagonals are a second pass with shifted lane indices.
def b3_round(tabs, s: StackBuf(32), m: StackBuf(16)):
    for pass_no in unroll(0, 2):
        next_state = StackBuf(32)
        for j in unroll(0, 4):
            i0 = j
            i1 = const(4 + (j + pass_no) % 4)
            i2 = const(8 + (j + 2 * pass_no) % 4)
            i3 = const(12 + (j + 3 * pass_no) % 4)
            a, ae, b, be, c, ce, d = b3_g(tabs, s[i0 + 16], s[i1], s[i1 + 16], s[i2 + 16], s[i3], m[pass_no * 8 + 2 * j], m[pass_no * 8 + 2 * j + 1])
            next_state[i0] = a
            next_state[i0 + 16] = ae
            next_state[i1] = b
            next_state[i1 + 16] = be
            next_state[i2] = c
            next_state[i2 + 16] = ce
            next_state[i3] = d
            next_state[i3 + 16] = 0
        s = next_state
    return s

# One BLAKE3 compression at counter zero.
def b3(tabs, key: StackBuf(8), block: StackBuf(16), n, flags):
    state = StackBuf(32)
    for i in unroll(0, 8):
        state[i] = key[i]
    for i in unroll(0, 4):
        state[8 + i] = PACKED_IV[i]
    state[12] = 0
    state[13] = 0
    state[14] = n
    state[15] = flags
    m = StackBuf(16)
    for i in unroll(0, 16):
        state[i + 16] = encode(tabs, state[i])
        m[i] = encode(tabs, block[i])
    for turn in unroll(0, 7):
        state = b3_round(tabs, state, m)
        new_m = StackBuf(16)
        for i in unroll(0, 16):
            new_m[i] = m[PACKED_PERM[i]]
        m = new_m
    out = StackBuf(8)
    for i in unroll(0, 8):
        out[i] = state[i] + state[i + 8]
    return out
