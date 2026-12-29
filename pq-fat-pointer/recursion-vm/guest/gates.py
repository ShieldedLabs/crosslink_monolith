def packed_mix(x, y, rot: Const):
    out = HeapBuf(32)
    for i in unroll(0, 32):
        out[GEN ** i] = x[GEN ** ((i+rot)%32)] + y[GEN ** ((i+rot)%32)]
    return out

def packed_half(a, b, c, d, m, carries, rho, acc, power, rd: Const, rb: Const):
    ab, acc, power = packed_add(a, b, carries, rho, acc, power)
    a, acc, power = packed_add(ab, m, carries * GEN ** 32, rho, acc, power)
    d = packed_mix(d, a, rd)
    c, acc, power = packed_add(c, d, carries * GEN ** 64, rho, acc, power)
    b = packed_mix(b, c, rb)
    return a, b, c, d, acc, power

def packed_round(s: StackBuf(16), m: StackBuf(16), carries, rho, acc, power):
    for p in unroll(0, 2):
        dst = StackBuf(16)
        for j in unroll(0, 4):
            b = const(4 + (j+p)%4)
            c = const(8 + (j+2*p)%4)
            d = const(12 + (j+3*p)%4)
            k = const(8*p + 2*j)
            a0, b0, c0, d0, acc, power = packed_half(s[j], s[b], s[c], s[d], m[k], carries * GEN ** (96*k), rho, acc, power, 16, 12)
            a1, b1, c1, d1, acc, power = packed_half(a0, b0, c0, d0, m[k+1], carries * GEN ** (96*(k+1)), rho, acc, power, 8, 7)
            dst[j] = a1
            dst[b] = b1
            dst[c] = c1
            dst[d] = d1
        s = dst
    return s, acc, power


def packed_gates(bits, rho, claim):
    s = StackBuf(16)
    m = StackBuf(16)
    for i in unroll(0, 8):
        s[i] = bits * GEN ** (32*i)
    iv = HeapBuf(128)
    for i in unroll(0, 4):
        for j in unroll(0, 32):
            iv[GEN ** (32*i+j)] = const((PACKED_IV[i] // (2 ** j)) % 2)
        s[8+i] = iv * GEN ** (32*i)
        s[12+i] = bits * GEN ** (32*(24+i))
    for i in unroll(0, 16):
        m[i] = bits * GEN ** (32*(8+i))
    acc = 0
    power = 1
    for turn in unroll(0, 7):
        s, acc, power = packed_round(s, m, bits * GEN ** (1152+1536*turn), rho, acc, power)
        nxt = StackBuf(16)
        for i in unroll(0, 16):
            nxt[i] = m[PACKED_PERM[i]]
        m = nxt
    for i in unroll(0, 8):
        a = s[i]
        b = s[8+i]
        for j in unroll(0, 32):
            acc += power * (a[GEN ** j] + b[GEN ** j] + bits[GEN ** (32*(28+i)+j)])
            power *= rho
    assert acc == claim
    return
