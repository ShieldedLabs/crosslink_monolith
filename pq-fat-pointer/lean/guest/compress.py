# Each u32 is represented both by its bits and by g^value. Multiplication
# of powers adds integer exponents. The largest integer sum is below 2^34,
# far below the order of g. Lookups bind the two representations.
def b3_tables():
    tabs = HeapBuf(135555)
    # Raw digits at 0, g^(digit << 16) at 65536. Build the table in
    # pages, with a runtime outer loop to keep bytecode small.
    for i in unroll(0, 256):
        tabs[GEN ** i] = i
        tabs[GEN ** (65536 + i)] = GEN ** (i * 65536)
    for page in mul_range(GEN, GEN ** 256):
        offset = page ** 256
        base = tabs * offset
        prefix = tabs[page] * 256
        power = offset ** 65536
        for i in unroll(0, 256):
            base[GEN ** i] = prefix + i
            base[GEN ** (65536 + i)] = power * GEN ** (i * 65536)
    # High digits after rotations by 12, 8 and 7.
    for page in mul_range(1, GEN ** 64):
        base = tabs * GEN ** 131072 * page ** 64
        prefix = page ** 67108864
        for i in unroll(0, 64):
            base[GEN ** i] = prefix * GEN ** (i * 1048576)
    for i in unroll(0, 256):
        tabs[GEN ** (135168 + i)] = GEN ** (i * 16777216)
    for i in unroll(0, 128):
        tabs[GEN ** (135424 + i)] = GEN ** (i * 33554432)
    carry = GEN ** 2147483648
    tabs[GEN ** 135552] = 1
    tabs[GEN ** 135553] = carry * carry
    tabs[GEN ** 135554] = carry * carry * carry * carry
    return tabs

@inline
def b3_halves(tabs, l, h):
    assert log(l) < 65536
    assert log(h) < 65536
    return tabs[l] + tabs[h] * 65536, l * tabs[h * GEN ** 65536]

@inline
def b3_encode(tabs, x):
    parts = StackBuf(2)
    hint_witness(parts, "b3")
    raw, exp = b3_halves(tabs, parts[0], parts[1])
    assert raw == x
    return exp

@inline
def b3_add(tabs, total):
    parts = StackBuf(3)
    hint_witness(parts, "b3")
    raw, exp = b3_halves(tabs, parts[0], parts[1])
    assert log(parts[2]) < 3
    assert total == exp * tabs[parts[2] * GEN ** 135552]
    return raw, exp

@inline
def b3_rotate(tabs, x, r: Const):
    # Split x as [low:r, middle:16, high:16-r] from low to high.
    # Reordering to [middle,high,low] gives the rotated raw value and
    # exponent. The two windows coincide with the halves when r == 16.
    if const(r == 16):
        chunks = StackBuf(2)
        hint_witness(chunks, "b3")
        raw, exp = b3_halves(tabs, chunks[1], chunks[0])
        assert x == tabs[chunks[0]] + tabs[chunks[1]] * 65536
    else:
        chunks = StackBuf(3)
        hint_witness(chunks, "b3")
        l = chunks[0]
        m = chunks[1]
        h = chunks[2]
        assert log(m) < 65536
        if const(r == 12):
            assert log(l) < 4096
            assert log(h) < 16
            top = tabs[l * GEN ** 131072]
        elif const(r == 8):
            assert log(l) < 256
            assert log(h) < 256
            top = tabs[l * GEN ** 135168]
        else:
            assert log(l) < 128
            assert log(h) < 512
            top = tabs[l * GEN ** 135424]
        body = tabs[m] + tabs[h] * 65536
        assert x == tabs[l] + body * GEN ** r
        raw = body + tabs[l] * GEN ** (32 - r)
        exp = m * tabs[h * GEN ** 65536] * top
    return raw, exp

# Roster and controller nodes need one hash each. Bit decomposition
# avoids paying for a table of 135,555 entries at these nodes.
def small_word(r: Const):
    bits = StackBuf(32)
    hint_witness(bits, "small")
    raw = 0
    rotated = 0
    power = 1
    for i in unroll(0, 32):
        b = bits[i]
        assert b * b == b
        raw = raw + b * GEN ** i
        rotated = rotated + b * GEN ** ((i + 32 - r) % 32)
        power = power * power * (1 + 3 * bits[(31 - i + r) % 32])
    return raw, rotated, power

def check_word(x):
    raw, rotated, power = small_word(0)
    assert raw == x
    return power

@inline
def encode(tabs, x, small: Const):
    if const(small == 1):
        power = check_word(x)
    else:
        power = b3_encode(tabs, x)
    return power

@inline
def add_word(tabs, total, small: Const):
    if const(small == 1):
        raw, rotated, power = small_word(0)
        carry = hint_witness("carry")
        assert log(carry) < 3
        high = carry ** 2147483648
        assert total == power * high * high
    else:
        raw, power = b3_add(tabs, total)
    return raw, power

@inline
def rotate_word(tabs, x, r: Const, small: Const):
    if const(small == 1):
        raw, rotated, power = small_word(r)
        assert raw == x
    else:
        rotated, power = b3_rotate(tabs, x, r)
    return rotated, power

@inline
def b3_g(tabs, ae, b, be, ce, d, x, y, small: Const):
    a, ae = add_word(tabs, ae * be * x, small)
    d, de = rotate_word(tabs, d + a, 16, small)
    c, ce = add_word(tabs, ce * de, small)
    b, be = rotate_word(tabs, b + c, 12, small)
    a, ae = add_word(tabs, ae * be * y, small)
    d, de = rotate_word(tabs, d + a, 8, small)
    c, ce = add_word(tabs, ce * de, small)
    b, be = rotate_word(tabs, b + c, 7, small)
    return a, ae, b, be, c, ce, d

# The diagonals are a second pass with shifted lane indices.
def b3_round(tabs, s: StackBuf(32), m: StackBuf(16), small: Const):
    for pass_no in unroll(0, 2):
        next_state = StackBuf(32)
        for j in unroll(0, 4):
            i0 = j
            i1 = const(4 + (j + pass_no) % 4)
            i2 = const(8 + (j + 2 * pass_no) % 4)
            i3 = const(12 + (j + 3 * pass_no) % 4)
            a, ae, b, be, c, ce, d = b3_g(tabs, s[i0 + 16], s[i1], s[i1 + 16], s[i2 + 16], s[i3], m[pass_no * 8 + 2 * j], m[pass_no * 8 + 2 * j + 1], small)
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

def b3(tabs, key: StackBuf(8), block: StackBuf(16), lo, hi, n, flags, small: Const):
    state = StackBuf(32)
    for i in unroll(0, 8):
        state[i] = key[i]
    state[8] = 1779033703
    state[9] = 3144134277
    state[10] = 1013904242
    state[11] = 2773480762
    state[12] = lo
    state[13] = hi
    state[14] = n
    state[15] = flags
    m = StackBuf(16)
    for i in unroll(0, 16):
        state[i + 16] = encode(tabs, state[i], small)
        m[i] = encode(tabs, block[i], small)
    for turn in unroll(0, 7):
        state = b3_round(tabs, state, m, small)
        new_m = StackBuf(16)
        new_m[0] = m[2]
        new_m[1] = m[6]
        new_m[2] = m[3]
        new_m[3] = m[10]
        new_m[4] = m[7]
        new_m[5] = m[0]
        new_m[6] = m[4]
        new_m[7] = m[13]
        new_m[8] = m[1]
        new_m[9] = m[11]
        new_m[10] = m[12]
        new_m[11] = m[5]
        new_m[12] = m[9]
        new_m[13] = m[14]
        new_m[14] = m[15]
        new_m[15] = m[8]
        m = new_m
    out = StackBuf(8)
    for i in unroll(0, 8):
        out[i] = state[i] + state[i + 8]
    return out
