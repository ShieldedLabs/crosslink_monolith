@inline
def pack_words(words: StackBuf(8)):
    first = pack64x2(words[0] + words[1] * GEN ** 32, words[2] + words[3] * GEN ** 32)
    second = pack64x2(words[4] + words[5] * GEN ** 32, words[6] + words[7] * GEN ** 32)
    return first, second

def node_digest(r0, r1, bit0, bit1, index, width, total, signed):
    digest = StackBuf(2)
    keccak_cells([r0, r1, bit0, bit1, index, width, total, signed], digest)
    return digest[0], digest[1]

def certify(lut, r0, r1, bit0, bit1, index, width, total, signed):
    out = StackBuf(2)
    if index == GEN:
        # Expose only the public statement at the root. The slack witnesses
        # 3*signed = 2*total + 1 + slack. See `roster_weight` for the bounds.
        slack = hint_witness("slack")
        t = roster_weight(lut, total)
        s = roster_weight(lut, signed)
        assert s * s * s == t * t * GEN * roster_weight(lut, slack)
        a, b = node_digest(r0, r1, bit0, bit1, index, width, 0, 0)
        out[0] = a
        out[1] = b
    else:
        a, b = node_digest(r0, r1, bit0, bit1, index, width, total, signed)
        out[0] = a
        out[1] = b
    return out[0], out[1]

def merge(lut, child, index, width):
    half = hint_witness("half")
    assert log(half) < 1025
    assert half * half == width
    block = StackBuf(16)
    hint_witness(block, "roots")
    node_key = NODE_KEY_PLACEHOLDER
    root = b3(lut, node_key, block, 64, 75)
    r0, r1 = pack_words(root)
    bitmaps = StackBuf(4)
    hint_witness(bitmaps, "bitmaps")
    bitmap = StackBuf(2)
    keccak_cells(bitmaps, bitmap)
    counts = StackBuf(6)
    hint_witness(counts, "counts")
    for i in unroll(0, 2):
        assert roster_weight(lut, counts[2*i]) * roster_weight(lut, counts[2*i+1]) == roster_weight(lut, counts[4+i])
    for i in unroll(0, 2):
        roster = StackBuf(8)
        for j in unroll(0, 8):
            roster[j] = block[8*i+j]
        c0, c1 = pack_words(roster)
        a, b = node_digest(c0, c1, bitmaps[2*i], bitmaps[2*i+1], index * index * GEN ** i, half, counts[i], counts[2+i])
        child[GEN ** (2*i)] = a
        child[GEN ** (2*i+1)] = b
    x, y = certify(lut, r0, r1, bitmap[0], bitmap[1], index, width, counts[4], counts[5])
    return x, y

# Merge a complete binary roster subtree, checking each inner digest.
# The child proofs are ordered by increasing roster index.
def branch(lut, child, index, width, depth: Const):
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

def quorum_node(child, n, end, t0, t1):
    index = hint_witness("index")
    width = hint_witness("width")
    assert log(index) < 2048
    assert log(width) < 1025
    result = StackBuf(2)
    lut = roster_tables()
    if n == 1:
        depth = hint_witness("depth")
        assert log(depth) < 8
        a, b = match(log(depth), range(0, 8), lambda k: circuit(lut, index, width, end, t0, t1, k))
        result[0] = a
        result[1] = b
    elif n == GEN ** 2:
        a, b = branch(lut, child, index, width, 1)
        result[0] = a
        result[1] = b
    elif n == GEN ** 4:
        a, b = branch(lut, child, index, width, 2)
        result[0] = a
        result[1] = b
    else:
        assert n == GEN ** 8
        a, b = branch(lut, child, index, width, 3)
        result[0] = a
        result[1] = b
    return result[0], result[1]
