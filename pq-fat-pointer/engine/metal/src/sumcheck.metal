// The first four rounds of the BLAKE3 call sumcheck for 64 calls at a time.
//
// A plane is 64 consecutive calls. Every witness coordinate of the plane is
// one 64-bit word with one bit per call. The circuit of
// native-blake3/src/circuit.rs runs on those words: each adder emits 32
// gates whose two linear inputs are words x and y. The round messages are
// sums of gate weights selected by bits of the gate's key words, exactly as
// native-blake3/src/sumcheck/columns.rs computes them with GFNI on x86-64.
//
// Kernel `transpose` writes the plane's words. Kernel `histograms` runs the
// circuit, one SIMD group per G function column, and accumulates four
// 256-bucket tables of 192-bit weights per pass in threadgroup memory. Its
// last step reduces each table to the eight sums of weights whose key has
// bit b set. Pass 0 also records the gate pairs for the later CPU rounds
// and the four tail bits of the mixed products.
#include <metal_stdlib>
using namespace metal;

constant uint IO_BITS = 36 * 32;
constant uint ADDS = 7 * 8 * 6;
constant uint CARRY_BITS = ADDS * 32;
constant uint USED_BITS = IO_BITS + CARRY_BITS;
constant uint WORDS_PER_ROW = 64;       // u64 words of one strip row
constant uint IV_LOW[4] = {0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au};
constant uint TABLES_PER_PASS = 4;

struct PlaneParams {
    uint planes;       // threadgroups
    uint active;       // active calls in the trace
    uint stride;       // rows per strip
    uint pass;         // unused: the sums are taken in one pass
    uint write_pairs;  // nonzero when the gate pairs are stored
};

// --- Kernel 1: bit-slice one plane of the trace. -------------------------
//
// bits[plane][c] for coordinate c < USED_BITS: bit (c % 64) of row word
// (c / 64) across the 64 calls of the plane, call l in bit l.
kernel void transpose(const device ulong* strips [[buffer(0)]],
                      device ulong* bits [[buffer(1)]],
                      constant PlaneParams& p [[buffer(2)]],
                      uint plane [[threadgroup_position_in_grid]],
                      ushort tid [[thread_index_in_threadgroup]],
                      ushort group [[simdgroup_index_in_threadgroup]],
                      ushort lane [[thread_index_in_simdgroup]]) {
    // Thread l holds the words of call l. For each word, a ballot over the
    // 32 calls of a SIMD group gives one half of every bit's column.
    threadgroup uint halves[2 * 64];
    const uint words = USED_BITS / 64;  // 186
    device ulong* out = bits + plane * USED_BITS;
    uint call = plane * 64 + tid;
    for (uint w0 = 0; w0 < words; w0 += 8) {
        // Eight consecutive words of this call: one cache line of its row.
        ulong mine[8];
        for (uint k = 0; k < 8; k++) {
            uint w = w0 + k;
            ulong v = 0;
            if (w < words) {
                uint strip = w / WORDS_PER_ROW;
                uint row = strip * p.stride + call;
                v = strips[(ulong)row * WORDS_PER_ROW + (w % WORDS_PER_ROW)];
            }
            mine[k] = v;
        }
        for (uint k = 0; k < 8; k++) {
            ulong v = mine[k];
            for (uint b = 0; b < 64; b++) {
                simd_vote vote = simd_ballot((v >> b) & 1ul);
                uint column = (uint)(simd_vote::vote_t)vote;
                if (lane == 0) halves[group * 64 + b] = column;
            }
            threadgroup_barrier(mem_flags::mem_threadgroup);
            if (w0 + k < words) {
                out[(w0 + k) * 64 + tid] = (ulong)halves[tid] | ((ulong)halves[64 + tid] << 32);
            }
            threadgroup_barrier(mem_flags::mem_threadgroup);
        }
    }
}

// --- Key words of one gate, as in columns.rs. ----------------------------
inline void quartet_products(ulong x, ulong y, thread ulong& packed, thread ulong& mix) {
    ulong adjacent = (x ^ (x >> 1)) & (y ^ (y >> 1));
    ulong x2 = x ^ (x >> 2);
    ulong y2 = y ^ (y >> 2);
    ulong diagonal = x2 & y2;
    mix = (x2 ^ (x2 >> 1)) & (y2 ^ (y2 >> 1));
    packed = (adjacent & 0x5555555555555555ul)
           | ((diagonal & 0x1111111111111111ul) << 1)
           | ((diagonal & 0x2222222222222222ul) << 2);
}

inline void inputs(ulong x, thread ulong& packed, thread ulong& a8) {
    ulong a = x ^ (x >> 4);
    ulong b = x ^ (x >> 8);
    packed = (b & 0x00ff00ff00ff00fful)
           | ((a & 0x000f000f000f000ful) << 8)
           | ((a & 0x0f000f000f000f00ul) << 4);
    a8 = a ^ (a >> 8);
}

inline ulong combine(ulong m, ulong n, ulong singles, ulong pairs) {
    return (m & 0x1111111111111111ul)
         | ((n & 0x1111111111111111ul) << 1)
         | ((singles & 0x0003000300030003ul) << 2)
         | ((singles & 0x000c000c000c000cul) << 4)
         | ((pairs & 0x0003000300030003ul) << 10)
         | ((pairs & 0x000c000c000c000cul) << 12);
}

inline uint tail_key(ulong mixed) {
    ulong bits = mixed & 0x0001000100010001ul;
    return (uint)((bits * 0x0001000200040008ul) >> 48) & 15u;
}

// The four key words and the tail key of a gate.
inline void masks(ulong x, ulong y, thread ulong words[4], thread uint& tail) {
    ulong u, a, v, b, first, m, pairs, n, last, o;
    inputs(x, u, a);
    inputs(y, v, b);
    quartet_products(x, y, first, m);
    quartet_products(u, v, pairs, n);
    quartet_products(a, b, last, o);
    words[0] = first;
    words[1] = pairs;
    words[2] = u & v;
    words[3] = combine(m, n, a & b, last);
    tail = tail_key(o);
}

// 64-bit shuffle through two 32-bit halves.
inline ulong shuffle64(ulong v, ushort lane) {
    uint lo = simd_shuffle((uint)v, lane);
    uint hi = simd_shuffle((uint)(v >> 32), lane);
    return ((ulong)hi << 32) | lo;
}

inline uint ballot(bool pred) {
    return (uint)(simd_vote::vote_t)simd_ballot(pred);
}

// --- The sums as parities of lane masks. ----------------------------------
//
// A step is 32 gates, one per lane. For key bit b, `ballot` gives the mask
// of gates with that bit set; for weight bit j the mask of gates whose
// weight has that bit. Bit j of the sum for key bit b is the parity of
// their intersection. Lane L keeps the sums of key bits L, L+32, ..., so the
// 264 sums of a SIMD group live in its registers until the end.
constant uint KEY_BITS = 4 * 64 + 8;          // four words and the tail, padded to eight
constant uint PER_LANE = (KEY_BITS + 31) / 32;  // 9: the tail's four bits take a ninth word

struct Sums {
    uint masks[PER_LANE];        // this lane's key-bit masks for the current step
    uint acc[PER_LANE][6];       // its sums, six words each
};

struct Circuit {
    const device ulong* bits;      // this plane's coordinates
    const device uint* weights;    // 6 words per gate
    device ulong* pairs;           // this plane's gate pairs, or null
    ushort lane;                   // bit position 0..31
};

// One adder: emit the 32 gates of a + b, fold them into the sums, return the sum bits.
// Every array index below is a constant after unrolling, so the sums stay in registers.
inline ulong add(thread Circuit& c, thread Sums& s, uint adder, ulong a, ulong b, ulong cout) {
    ulong cin = shuffle64(cout, c.lane == 0 ? 0 : c.lane - 1);
    if (c.lane == 0) cin = 0;
    ulong x = a ^ cin;
    ulong y = b ^ cin;
    uint gate = adder * 32 + c.lane;
    if (c.pairs != nullptr) {
        c.pairs[2 * gate] = x;
        c.pairs[2 * gate + 1] = y;
    }
    // The tail is a fifth word, so that the key half of every k is one in-bounds read.
    ulong words[5];
    uint tail;
    masks(x, y, words, tail);
    words[4] = tail;
    // Lane masks of the 264 key bits; lane L keeps bits L + 32k.
#pragma clang loop unroll(full)
    for (uint k = 0; k < PER_LANE; k++) {
        uint keyhalf = (uint)(words[k / 2] >> (32 * (k % 2)));
        for (uint j = 0; j < 32; j++) {
            uint m = ballot(((keyhalf >> j) & 1u) != 0);
            if (c.lane == j) s.masks[k] = m;
        }
    }
    const device uint* w = c.weights + gate * 6;
#pragma clang loop unroll(full)
    for (uint limb = 0; limb < 6; limb++) {
        uint wl = w[limb];
        for (uint j = 0; j < 32; j++) {
            uint wj = ballot(((wl >> j) & 1u) != 0);
#pragma clang loop unroll(full)
            for (uint k = 0; k < PER_LANE; k++) {
                s.acc[k][limb] ^= (popcount(wj & s.masks[k]) & 1u) << j;
            }
        }
    }
    return x ^ b;
}

// out = rotate_right(x ^ y, r): bit `lane` comes from bit (lane + r) % 32.
inline ulong mix(thread Circuit& c, ulong x, ulong y, uint r) {
    return shuffle64(x ^ y, (c.lane + r) & 31);
}

struct Carries {
    ulong k[6];
};

// The six carry words of the G function number `g` (0..14) of group G.
template <ushort G>
inline Carries load_carries(thread Circuit& c, uint g) {
    const uint round = g / 2, pass = g % 2;
    const uint adder = round * 48 + pass * 24 + G * 6;
    const device ulong* carries = c.bits + IO_BITS + adder * 32 + c.lane;
    Carries k;
    for (uint j = 0; j < 6; j++) k.k[j] = carries[32 * j];
    return k;
}

// MSG_SCHEDULE comes from blake3.metal, compiled into the same library.
template <ushort G>
inline void g_function(thread Circuit& c, thread Sums& s, uint round, uint pass, threadgroup ulong* xchg,
                       thread ulong& sa, thread ulong& sb, thread ulong& sc, thread ulong& sd,
                       const thread ulong* m, Carries k) {
    constexpr uint a = G;
    const uint b = 4 + (G + pass) % 4;
    const uint cc = 8 + (G + 2 * pass) % 4;
    const uint d = 12 + (G + 3 * pass) % 4;
    if (pass == 1) {
        xchg[(0 + G) * 32 + c.lane] = sa;
        xchg[(4 + G) * 32 + c.lane] = sb;
        xchg[(8 + G) * 32 + c.lane] = sc;
        xchg[(12 + G) * 32 + c.lane] = sd;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        sa = xchg[a * 32 + c.lane];
        sb = xchg[b * 32 + c.lane];
        sc = xchg[cc * 32 + c.lane];
        sd = xchg[d * 32 + c.lane];
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    const uint i = 8 * pass + 2 * G;
    const uint adder = round * 48 + pass * 24 + G * 6;
    const uchar mi = MSG_SCHEDULE[round][i];
    const uchar mj = MSG_SCHEDULE[round][i + 1];
    ulong w0 = m[mi];
    ulong w1 = m[mj];
    ulong ab = add(c, s, adder + 0, sa, sb, k.k[0]);
    sa = add(c, s, adder + 1, ab, w0, k.k[1]);
    sd = mix(c, sd, sa, 16);
    sc = add(c, s, adder + 2, sc, sd, k.k[2]);
    sb = mix(c, sb, sc, 12);
    ab = add(c, s, adder + 3, sa, sb, k.k[3]);
    sa = add(c, s, adder + 4, ab, w1, k.k[4]);
    sd = mix(c, sd, sa, 8);
    sc = add(c, s, adder + 5, sc, sd, k.k[5]);
    sb = mix(c, sb, sc, 7);
    if (pass == 1) {
        xchg[a * 32 + c.lane] = sa;
        xchg[b * 32 + c.lane] = sb;
        xchg[cc * 32 + c.lane] = sc;
        xchg[d * 32 + c.lane] = sd;
        threadgroup_barrier(mem_flags::mem_threadgroup);
        sa = xchg[(0 + G) * 32 + c.lane];
        sb = xchg[(4 + G) * 32 + c.lane];
        sc = xchg[(8 + G) * 32 + c.lane];
        sd = xchg[(12 + G) * 32 + c.lane];
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
}

template <ushort G>
inline void circuit(thread Circuit& c, thread Sums& s, threadgroup ulong* xchg, ulong one) {
    ulong m[16];
    for (uint k = 0; k < 16; k++) m[k] = c.bits[(8 + k) * 32 + c.lane];
    ulong sa = c.bits[G * 32 + c.lane];
    ulong sb = c.bits[(4 + G) * 32 + c.lane];
    ulong sc = ((IV_LOW[G] >> c.lane) & 1u) ? one : 0ul;
    ulong sd = c.bits[(24 + G) * 32 + c.lane];
    Carries now = load_carries<G>(c, 0);
    for (uint g = 0; g < 14; g++) {
        Carries next = g + 1 < 14 ? load_carries<G>(c, g + 1) : now;
        g_function<G>(c, s, g / 2, g % 2, xchg, sa, sb, sc, sd, m, now);
        now = next;
    }
}

// --- Kernel 2: the circuit and the sums of one plane, in one pass. --------
//
// 128 threads: SIMD group G owns state words {G, 4+G, 8+G, 12+G} during a
// column pass and {G, 4+(G+1)%4, 8+(G+2)%4, 12+(G+3)%4} during a diagonal
// pass; thread `lane` of the group holds bit `lane` of each word. Each group
// writes its partial sums; `reduce_sums` adds the four groups.
kernel void histograms(const device ulong* bits [[buffer(0)]],
                       const device uint* weights [[buffer(1)]],
                       device ulong* pairs [[buffer(2)]],
                       device uint* partial [[buffer(3)]],
                       constant PlaneParams& p [[buffer(4)]],
                       uint plane [[threadgroup_position_in_grid]],
                       ushort group [[simdgroup_index_in_threadgroup]],
                       ushort lane [[thread_index_in_simdgroup]]) {
    threadgroup ulong xchg[16 * 32];
    uint remaining = p.active > plane * 64 ? p.active - plane * 64 : 0;
    ulong one = remaining >= 64 ? ~0ul : ((1ul << remaining) - 1ul);
    Circuit c;
    c.bits = bits + plane * USED_BITS;
    c.weights = weights;
    c.pairs = p.write_pairs ? pairs + plane * CARRY_BITS * 2 : nullptr;
    c.lane = lane;
    Sums s;
    for (uint k = 0; k < PER_LANE; k++) {
        s.masks[k] = 0;
        for (uint l = 0; l < 6; l++) s.acc[k][l] = 0;
    }
    switch (group) {
        case 0: circuit<0>(c, s, xchg, one); break;
        case 1: circuit<1>(c, s, xchg, one); break;
        case 2: circuit<2>(c, s, xchg, one); break;
        default: circuit<3>(c, s, xchg, one); break;
    }
    // partial[plane][group][key bit][limb]
    device uint* o = partial + ((plane * 4 + group) * KEY_BITS) * 6;
    for (uint k = 0; k < PER_LANE; k++) {
        // The last word holds only the tail's bits; the other lanes' slots belong to the next group.
        if (32 * k + lane < KEY_BITS) {
            for (uint l = 0; l < 6; l++) o[(32 * k + lane) * 6 + l] = s.acc[k][l];
        }
    }
}

// out[plane][b][limb] = XOR over the four groups, for the 260 sums the CPU reads.
kernel void reduce_sums(const device uint* partial [[buffer(0)]],
                        device uint* out [[buffer(1)]],
                        constant PlaneParams& p [[buffer(2)]],
                        uint tid [[thread_position_in_grid]]) {
    const uint per_plane = 260 * 6;
    if (tid >= p.planes * per_plane) return;
    uint plane = tid / per_plane, i = tid % per_plane;
    const device uint* src = partial + (plane * 4 * KEY_BITS) * 6;
    out[tid] = src[i] ^ src[KEY_BITS * 6 + i] ^ src[2 * KEY_BITS * 6 + i] ^ src[3 * KEY_BITS * 6 + i];
}

// --- Kernel 4: the dense rows of round 7. -----------------------------------
//
// Row r covers calls 128r..128r+128, planes 2r and 2r+1 of `bits`. Coordinate c of the
// row is the sum of eq weights of the calls with bit c set: sixteen lookups in the byte
// tables of eq (`tables[k][byte]` sums eq[8k..8k+8] over the byte's bits, 192-bit words
// as three ulongs), as BitFold does on the CPU. Word USED_BITS of the row is the sum of
// eq over the row's active calls, `ones[n]`.
struct DenseParams {
    uint rows;
    uint active;
};

kernel void dense_rows(const device ulong* bits [[buffer(0)]],
                       const device ulong* tables [[buffer(1)]],
                       const device ulong* ones [[buffer(2)]],
                       device ulong* out [[buffer(3)]],
                       constant DenseParams& p [[buffer(4)]],
                       uint t [[thread_position_in_grid]]) {
    if (t >= p.rows * USED_BITS) return;
    const uint r = t / USED_BITS;
    const uint c = t - r * USED_BITS;
    const ulong lo = bits[(2 * r) * USED_BITS + c];
    const ulong hi = bits[(2 * r + 1) * USED_BITS + c];
    ulong s0 = 0, s1 = 0, s2 = 0;
#pragma clang loop unroll(full)
    for (uint k = 0; k < 8; k++) {
        uint i = (k * 256 + (uint)((lo >> (8 * k)) & 255ul)) * 3;
        s0 ^= tables[i];
        s1 ^= tables[i + 1];
        s2 ^= tables[i + 2];
    }
#pragma clang loop unroll(full)
    for (uint k = 0; k < 8; k++) {
        uint i = ((8 + k) * 256 + (uint)((hi >> (8 * k)) & 255ul)) * 3;
        s0 ^= tables[i];
        s1 ^= tables[i + 1];
        s2 ^= tables[i + 2];
    }
    device ulong* o = out + (ulong)r * (USED_BITS + 1) * 3 + c * 3;
    o[0] = s0;
    o[1] = s1;
    o[2] = s2;
    if (c == 0) {
        uint done = min(p.active, 128u * r);
        uint n = min(128u, p.active - done);
        device ulong* e = out + (ulong)r * (USED_BITS + 1) * 3 + USED_BITS * 3;
        e[0] = ones[3 * n];
        e[1] = ones[3 * n + 1];
        e[2] = ones[3 * n + 2];
    }
}
