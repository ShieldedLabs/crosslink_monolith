def main():
    iv = StackBuf(2)
    hint_witness(iv, "fiat_shamir_iv")
    ident = StackBuf(2)
    hint_witness(ident, "identity")
    kind = hint_witness("kind")
    n = hint_witness("children")
    child = HeapBuf(2 * GROUPS)
    child_pi = HeapBuf(2 * GROUPS)
    child_fresh = HeapBuf(GROUPS * DEFER_SIZE)
    child_carried = HeapBuf(GROUPS * DEFER_STMT_CELLS)
    defer = HeapBuf(DEFER_STMT_CELLS)
    own = StackBuf(2)
    sub = StackBuf(1)
    end = hint_witness("end")
    # BEGIN NODE BODY
    if kind == 1:
        assert n == 1
        a, b = compression_group(b3_tables())
        own[0] = a
        own[1] = b
        sub[0] = 0
    else:
        assert kind == 2
        index = hint_witness("index")
        width = hint_witness("width")
        assert log(index) < 2048
        assert log(width) < 1025
        if width == GEN:
            sub[0] = 1
            a, b = seat(child, n, index, end, ident[0], ident[1])
            own[0] = a
            own[1] = b
        else:
            assert n == GEN ** 2
            sub[0] = 2
            a, b = merge(child, index, width)
            own[0] = a
            own[1] = b

    # END NODE BODY
    g_squares = exponent_tables()
    for xc in mul_range(1, n):
        carried = child_carried * xc ** DEFER_STMT_CELLS
        hint_witness(carried[0:DEFER_STMT_CELLS], "child_defer")
        pi = xc * xc
        pi_0, pi_1 = statement_digest(iv[0], iv[1], ident[0], ident[1], sub[0], end, child[pi], child[pi * GEN], carried)
        child_pi[pi] = pi_0
        child_pi[pi * GEN] = pi_1
    for xc in mul_range(1, n):
        pi = xc * xc
        verify_sub(child_pi[pi], child_pi[pi * GEN], iv[0], iv[1], g_squares, child_fresh * xc ** DEFER_SIZE)
    if n == 1:
        leaf_value = hint_witness("leaf_defer")
        for k in unroll(0, BYTECODE_VARS):
            defer[GEN ** k] = 0
        defer[GEN ** DEFER_STMT_BC_VALUE] = leaf_value
    else:
        aggregate_claims(n, child_pi, child_fresh, child_carried, defer)
    a, b = statement_digest(iv[0], iv[1], ident[0], ident[1], kind, end, own[0], own[1], defer)
    pub_ptr = GEN ** 0
    assert pub_ptr[1] == a
    assert GEN[1] == b
    return
