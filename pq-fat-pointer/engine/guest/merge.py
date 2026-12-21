# Each child is an independent flat proof. Its native reduction ends at
# the squeeze immediately before the first WHIR round. The public digest
# binds that boundary and the terminal evaluation of the transparent basis.
FLAT_MU = FLAT_MU_PLACEHOLDER
FLAT_COUNT = FLAT_COUNT_PLACEHOLDER
FLAT_STREAM = FLAT_STREAM_PLACEHOLDER

def check_flat(gs):
    header = StackBuf(8)
    hint_witness(header, "header")
    sp = StackBuf(KECCAK_STATE)
    for j in unroll(0, 5):
        sp[j + 8] = header[j + 2]
    target = hint_witness("target")
    weight = hint_witness("basis")
    stream = HeapBuf(FLAT_STREAM)
    hint_witness(stream[0:FLAT_STREAM], "opening")
    tabs = gs * GEN ** WIN_TAB_AT
    claim, point, point1, inner, tail = open_stacked(FLAT_MU - LIG_MIN_LOG_SIZE, 1, fs_ptr(sp), target, header[0], header[1], header[7], stream, tabs, gs)
    assert claim == (weight + inner) * tail

    # Full 192-bit values, including the high limb. The root verifier
    # recomputes weight at exactly this point from the flat reduction.
    msg = StackBuf(11 + (3 * FLAT_MU + 1) // 2)
    for j in unroll(0, 8):
        msg[j] = header[j]
    pack_pair(msg, 8, target, weight)
    for j in unroll(0, FLAT_MU // 2):
        pack_pair(msg, 11 + 3*j, point[GEN ** (2*j)], point[GEN ** (2*j+1)])
    if const(FLAT_MU % 2 == 1):
        pack_last(msg, 11 + 3*(FLAT_MU // 2), point[GEN ** (FLAT_MU-1)])
    out = StackBuf(2)
    keccak_cells(msg, out)
    return out[0], out[1]

def main():
    gs = exponent_tables()
    inputs = StackBuf(2 * FLAT_COUNT)
    for i in unroll(0, FLAT_COUNT):
        a, b = check_flat(gs)
        inputs[2*i] = a
        inputs[2*i+1] = b
    digest = StackBuf(2)
    keccak_cells(inputs, digest)
    pub_ptr = GEN ** 0
    assert pub_ptr[1] == digest[0]
    assert GEN[1] == digest[1]
    return
