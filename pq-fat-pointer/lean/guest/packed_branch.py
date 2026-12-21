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
