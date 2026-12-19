# Merge a complete binary roster subtree, checking each inner digest.
# The child proofs are ordered by increasing roster index.
def packed_branch(lut, child, index, width, depth: Const):
    unit = hint_witness("unit")
    assert log(unit) < 1025
    assert unit != 1
    assert width == unit ** (2 ** depth)
    tree = HeapBuf(32)
    for level in unroll(0, depth):
        for j in unroll(0, 2 ** level):
            pos = const(2 ** level + j)
            dst = tree * GEN ** (4*pos)
            a, b = merge(lut, dst, index ** (2 ** level) * GEN ** j, unit ** (2 ** (depth-level)))
            if const(level == 0):
                tree[GEN ** 2] = a
                tree[GEN ** 3] = b
            else:
                assert tree[GEN ** (2*pos)] == a
                assert tree[GEN ** (2*pos+1)] == b
    for i in unroll(0, 2 * (2 ** depth)):
        child[GEN ** i] = tree[GEN ** (2 * (2 ** depth)+i)]
    return tree[GEN ** 2], tree[GEN ** 3]

def packed_node(child, n, end, t0, t1):
    index = hint_witness("index")
    width = hint_witness("width")
    assert log(index) < 2048
    assert log(width) < 1025
    result = StackBuf(2)
    lut = roster_tables()
    if n == 1:
        if width == GEN:
            a, b = seat(lut, child, n, index, end, t0, t1)
            result[0] = a
            result[1] = b
        else:
            assert width == GEN ** 2
            a, b = merge(lut, child, index, width)
            result[0] = a
            result[1] = b
            for i in unroll(0, 2):
                x, y = seat(lut, child, n, index * index * GEN ** i, end, t0, t1)
                assert child[GEN ** (2*i)] == x
                assert child[GEN ** (2*i+1)] == y
    elif n == GEN ** 2:
        a, b = packed_branch(lut, child, index, width, 1)
        result[0] = a
        result[1] = b
    elif n == GEN ** 4:
        a, b = packed_branch(lut, child, index, width, 2)
        result[0] = a
        result[1] = b
    else:
        assert n == GEN ** 8
        a, b = packed_branch(lut, child, index, width, 3)
        result[0] = a
        result[1] = b
    return result[0], result[1]
