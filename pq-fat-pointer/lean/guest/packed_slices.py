# Each row contains 186 used 64-bit words followed by 70 zero words.
def packed_slices(bits, z, slices):
    eq = HeapBuf(510)
    eqtree(z, eq, 8)
    weights = eq * GEN ** 254
    chain = HeapBuf(187 * 64)
    for i in unroll(0, 64):
        chain[GEN ** i] = 0
    for x in mul_range(1, GEN ** 186):
        prev = chain * x ** 64
        row = bits * x ** 64
        for i in unroll(0, 64):
            prev[GEN ** (64+i)] = prev[GEN ** i] + row[GEN ** i] * weights[x]
    for i in unroll(0, 64):
        assert chain[GEN ** (186*64+i)] == slices[GEN ** i]
    return
