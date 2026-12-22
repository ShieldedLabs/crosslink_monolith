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
def encode(tabs, x, small: Const):
    raw, rotated, power = roster_word(tabs, 0)
    assert raw == x
    return power

@inline
def add_word(tabs, total, small: Const):
    raw, rotated, power = roster_word(tabs, 0)
    carry = hint_witness("carry")
    assert log(carry) < 3
    assert total == power * tabs[carry * GEN ** 1024]
    return raw, power

@inline
def rotate_word(tabs, x, r: Const, small: Const):
    raw, rotated, power = roster_word(tabs, r)
    assert raw == x
    return rotated, power

# Stake totals fit in 44 bits. Four low digits use the shared table.
# Shift the two remaining digits together by 32 bits in the exponent.
def roster_weight(lut, x):
    digits = StackBuf(6)
    hint_witness(digits, "weight")
    raw = 0
    for i in unroll(0, 6):
        if const(i == 5):
            assert log(digits[i]) < 16
        else:
            assert log(digits[i]) < 256
        raw += lut[digits[i]] * GEN ** (8*i)
    assert raw == x
    low = digits[0]
    for i in unroll(1, 4):
        low *= lut[digits[i] * GEN ** (256*i)]
    high = digits[4] * lut[digits[5] * GEN ** 256]
    for i in unroll(0, 32):
        high *= high
    return low * high
