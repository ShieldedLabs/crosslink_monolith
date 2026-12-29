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
