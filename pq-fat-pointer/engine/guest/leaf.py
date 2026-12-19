# The fixed memory window is bound by three point openings of the
# committed VM memory. The remaining seven columns of each row are zero.
@inline
def pack64x2(a, b):
    assert_in_k(a, b)
    return a + Y_TOWER * b

@inline
def batch_hash(rows, k0, k1, control, a, b, c, d):
    idx = hint_witness("idx")
    assert log(idx) < 561
    row = rows * idx
    assert row[1] == k0
    assert row[GEN ** STRIDE] == k1
    assert row[GEN ** (2*STRIDE)] == a
    assert row[GEN ** (3*STRIDE)] == b
    assert row[GEN ** (4*STRIDE)] == c
    assert row[GEN ** (5*STRIDE)] == d
    assert row[GEN ** (6*STRIDE)] == control + Y_TOWER * const(27 * 2**32)
    out = [row[GEN ** (7*STRIDE)], row[GEN ** (8*STRIDE)]]
    return out

def main():
    # Reserve the absolute interval [BASE, 2*BASE) before allocating
    # nested frames. The VM and verifier both derive BASE from the width.
    reserved = HeapBuf(RESERVE_PLACEHOLDER)
    rows = GEN ** WINDOW
    for x in mul_range(1, GEN ** (WINDOW // 1024)):
        part = rows * x ** 1024
        hint_witness(part[0:1024], "io")
    id = StackBuf(2)
    hint_witness(id, "identity")
    end = hint_witness("end")
    index = hint_witness("index")
    assert index == GEN
    width = hint_witness("width")
    assert width == GEN ** WIDTH
    a, b = batch_leaf(roster_tables(), GEN, width, end, id[0], id[1], LOG_WIDTH, rows)
    result = StackBuf(2)
    keccak_cells([id[0], id[1], end, a, b], result)
    public = 1
    assert public[1] == result[0]
    assert GEN[1] == result[1]
    return
