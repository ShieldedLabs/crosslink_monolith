# Full participation for the benchmark. Every entry has positive stake
# and every signature is checked, so signed weight equals total weight.
# The trusted public roster binds the order. Only powers of two are used.
def reduce_roster(rows, size):
    nodes = HeapBuf(1024)
    base = nodes * GEN ** 1022
    for x in mul_range(1, size):
        dst = base / ((size * x) ** 2)
        dst[1] = rows[x*x]
        dst[GEN] = rows[x*x*GEN]
    for x in mul_range(GEN, size):
        parent = size / x
        left = base / (parent ** 4)
        right = left * INV_GEN * INV_GEN
        dst = base / (parent ** 2)
        pair = StackBuf(2)
        keccak_cells([left[1], left[GEN], right[1], right[GEN]], pair)
        dst[1] = pair[0]
        dst[GEN] = pair[1]
    top = base * INV_GEN * INV_GEN
    return top[1], top[GEN]

def main():
    iv = StackBuf(2)
    hint_witness(iv, "fiat_shamir_iv")
    ident = StackBuf(2)
    hint_witness(ident, "identity")
    kind = hint_witness("kind")
    assert kind == 3
    n = hint_witness("children")
    end = hint_witness("end")
    assert log(end) < 1025
    assert end != 1
    child = HeapBuf(512)
    child_pi = HeapBuf(32)
    child_fresh = HeapBuf(16 * DEFER_SIZE)
    child_carried = HeapBuf(16 * DEFER_STMT_CELLS)
    defer = HeapBuf(DEFER_STMT_CELLS)
    own = StackBuf(2)
    width = hint_witness("width")
    assert log(width) < 1025
    if n == 1:
        assert width == 1
        assert log(end) < 257
        table = tables()
        for x in mul_range(1, end):
            a, b = verify_vote(table, ident[0], ident[1])
            child[x*x] = a
            child[x*x*GEN] = b
        a, b = reduce_roster(child, end)
        own[0] = a
        own[1] = b
    else:
        if n == GEN ** 2:
            assert end == width ** 2
        elif n == GEN ** 4:
            assert end == width ** 4
        elif n == GEN ** 8:
            assert end == width ** 8
        else:
            assert n == GEN ** 16
            assert end == width ** 16
        for x in mul_range(1, n):
            row = child * x * x
            hint_witness(row[0:2], "root")
        a, b = reduce_roster(child, n)
        own[0] = a
        own[1] = b
    g_squares = exponent_tables()
    for xc in mul_range(1, n):
        carried = child_carried * xc ** DEFER_STMT_CELLS
        hint_witness(carried[0:DEFER_STMT_CELLS], "child_defer")
        pi = xc * xc
        pi_0, pi_1 = statement_digest(iv[0], iv[1], ident[0], ident[1], kind, width, child[pi], child[pi * GEN], carried)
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
