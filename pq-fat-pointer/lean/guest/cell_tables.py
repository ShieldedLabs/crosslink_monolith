def tables():
    pascal = StackBuf(1536)
    pascal[0] = GEN
    for j in unroll(1, 24):
        pascal[j] = 1
    for p in unroll(1, 64):
        pascal[24*p] = GEN
        for k in unroll(1, 24):
            pascal[24*p+k] = pascal[24*(p-1)+k-1] * pascal[24*(p-1)+k]
    table = HeapBuf(4416)
    for j in unroll(0, 256):
        table[GEN ** (4160+j)] = j
    for j in unroll(0, 1536):
        table[GEN ** (65 * (j // 24) + j % 24)] = pascal[j]
    return table
