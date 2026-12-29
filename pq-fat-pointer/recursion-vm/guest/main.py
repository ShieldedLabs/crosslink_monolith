# `heads` holds four cells for each child: the vote, kind and roster end its
# statement must show. A child's program is always this one, by its IV.
def main():
    iv = StackBuf(2)
    hint_witness(iv, "fiat_shamir_iv")
    ident = StackBuf(2)
    hint_witness(ident, "identity")
    kind = hint_witness("kind")
    n = hint_witness("children")
    end = hint_witness("end")
    child = HeapBuf(16)
    heads = HeapBuf(32)
    child_pi = HeapBuf(16)
    child_fresh = HeapBuf(8 * DEFER_SIZE)
    child_carried = HeapBuf(8 * DEFER_STMT_CELLS)
    defer = HeapBuf(DEFER_STMT_CELLS)
    own = StackBuf(2)
    if kind == 2:
        for i in unroll(0, 8):
            heads[GEN ** (4*i)] = ident[0]
            heads[GEN ** (4*i+1)] = ident[1]
            heads[GEN ** (4*i+2)] = 2
            heads[GEN ** (4*i+3)] = end
        a, b = quorum_node(child, n, end, ident[0], ident[1])
        own[0] = a
        own[1] = b
    else:
        assert kind == 3
        assert ident[0] == 0
        assert ident[1] == 0
        assert end == 1
        a, b = chain_step(child, heads, n)
        own[0] = a
        own[1] = b
    g_squares = exponent_tables()
    for xc in mul_range(1, n):
        carried = child_carried * xc ** DEFER_STMT_CELLS
        hint_witness(carried[0:DEFER_STMT_CELLS], "child_defer")
        pi = xc * xc
        head = heads * xc ** 4
        pi_0, pi_1 = statement_digest(iv[0], iv[1], head[1], head[GEN], head[GEN ** 2], head[GEN ** 3], child[pi], child[pi * GEN], carried)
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
