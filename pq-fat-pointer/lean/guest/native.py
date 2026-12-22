# The outside verifier checks a packed WHIR proof for each contiguous
# block of calls. Bind their ordered record digests through every level.
def native_node(child, n, end, t0, t1):
    inner = HeapBuf(2 * GROUPS)
    index = hint_witness("index")
    width = hint_witness("width")
    assert log(index) < 2048
    assert log(width) < 1025
    data = StackBuf(4)
    if width == GEN:
        assert n == 1
        groups = hint_witness("groups")
        # seat checks that the number of groups agrees with the signer bit.
        a, b = seat(inner, groups, index, end, t0, t1)
        data[0] = a
        data[1] = b
        if groups == 1:
            data[2] = 0
            data[3] = 0
        else:
            leaf = StackBuf(2)
            keccak_cells(inner[0:2*GROUPS], leaf)
            data[2] = leaf[0]
            data[3] = leaf[1]
    else:
        assert n == GEN ** 2
        a, b = merge(inner, index, width)
        data[0] = a
        data[1] = b
        roots = StackBuf(4)
        hint_witness(roots, "call_roots")
        for j in unroll(0, 2):
            bound = StackBuf(2)
            keccak_cells([inner[GEN ** (2*j)], inner[GEN ** (2*j+1)], roots[2*j], roots[2*j+1]], bound)
            child[GEN ** (2*j)] = bound[0]
            child[GEN ** (2*j+1)] = bound[1]
        merged = StackBuf(2)
        keccak_cells(roots, merged)
        data[2] = merged[0]
        data[3] = merged[1]
    digest = StackBuf(2)
    keccak_cells(data, digest)
    return digest[0], digest[1]
