# A chain is a list of certificate lines, committed to by the Keccak digest of
# 65 cells: the length, then for each height 0 to 31 the root of the list's
# full subtree of that height, two cells, zero where the length's bit is unset.

# Carry `node` past one height of the list, as adding one to the length carries
# past one bit. A height the length leaves out holds zeros.
def chain_height(old, new, node, up, bit, carry):
    if bit == 0:
        assert old[1] == 0
        assert old[GEN] == 0
        up[1] = 0
        up[GEN] = 0
        if carry == 0:
            new[1] = 0
            new[GEN] = 0
        else:
            new[1] = node[1]
            new[GEN] = node[GEN]
    else:
        if carry == 0:
            up[1] = 0
            up[GEN] = 0
            new[1] = old[1]
            new[GEN] = old[GEN]
        else:
            joined = StackBuf(2)
            keccak_cells([old[1], old[GEN], node[1], node[GEN]], joined)
            up[1] = joined[0]
            up[GEN] = joined[1]
            new[1] = 0
            new[GEN] = 0
    return

# One more line on a list. The first child is the proof of the line's
# certificate: only the root of a roster tree has index one and shows no
# totals, and a root is certified only with a quorum. The second child is the
# proof of the list so far, which only an empty list goes without.
def chain_step(child, heads, n):
    vote = StackBuf(2)
    hint_witness(vote, "line_vote")
    roster = StackBuf(2)
    hint_witness(roster, "line_roster")
    bitmap = StackBuf(2)
    hint_witness(bitmap, "line_bitmap")
    width = hint_witness("line_width")
    end = hint_witness("line_end")
    a, b = node_digest(roster[0], roster[1], bitmap[0], bitmap[1], GEN, width, 0, 0)
    child[1] = a
    child[GEN] = b
    heads[1] = vote[0]
    heads[GEN] = vote[1]
    heads[GEN ** 2] = 2
    heads[GEN ** 3] = end

    old = HeapBuf(65)
    hint_witness(old[0:65], "list")
    new = HeapBuf(65)
    line = StackBuf(2)
    keccak_cells([vote[0], vote[1], roster[0], roster[1], bitmap[0], bitmap[1], width, end], line)
    nodes = HeapBuf(66)
    nodes[1] = line[0]
    nodes[GEN] = line[1]
    bits = StackBuf(32)
    hint_witness(bits, "list_bits")
    length = 0
    longer = 0
    carry = 1
    for i in unroll(0, 32):
        bit = bits[i]
        assert bit * bit == bit
        length += bit * GEN ** i
        longer += (bit + carry) * GEN ** i
        node = nodes * GEN ** (2*i)
        chain_height(old * GEN ** (1 + 2*i), new * GEN ** (1 + 2*i), node, node * GEN ** 2, bit, carry)
        carry = bit * carry
    assert carry == 0
    assert old[1] == length
    new[1] = longer

    if n == GEN:
        assert length == 0
    else:
        assert n == GEN ** 2
        before = StackBuf(2)
        keccak_cells(old[0:65], before)
        child[GEN ** 2] = before[0]
        child[GEN ** 3] = before[1]
        heads[GEN ** 4] = 0
        heads[GEN ** 5] = 0
        heads[GEN ** 6] = 3
        heads[GEN ** 7] = 1
    after = StackBuf(2)
    keccak_cells(new[0:65], after)
    return after[0], after[1]
