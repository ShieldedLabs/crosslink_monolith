// The additive NTT's butterfly layers over GF(2^64), one to three layers in place.
//
// The buffer is 2^log_d rows of `num_ntts` words, row-major, as `encode_interleaved_in_place`
// in pcs/src/ntt leaves it. Layer L splits the rows into 2^L blocks and pairs the top half of
// each block with its bottom half: u ^= v * t, v ^= u, with one twiddle t per block. A pass
// fuses up to three layers: each thread owns one row group of 2^layers rows and runs the
// group's butterflies breadth-first, as `radix8_schedule` in kernels.rs does.
//
// The GPU has no carry-less multiply. A twiddle is the same for every butterfly of its block,
// so each threadgroup builds, per twiddle, sixteen 16-entry tables of t * (nibble << 4k) in
// threadgroup memory, and a product is sixteen lookups and XORs. The twiddles themselves are
// F_2-linear in the block index: subset sums of one row of the eval table (twiddles.rs).

constant ulong NTT_POLY = 0x1Bul;   // x^64 + x^4 + x^3 + x + 1, without the x^64

struct NttParams {
    uint log_d;          // log2 of the rows
    uint layer;          // first layer of the pass
    uint layers;         // 1 to 3
    uint num_ntts;       // words per row
    uint l;              // log domain size of the eval table (== log_d)
    uint tgs_per_block;  // threadgroups per layer-`layer` block
    uint tg_threads;     // threads per threadgroup
};

// s_i at the block's coset representative: the subset sum of row i's basis values over the
// bits of the block index, with i = l - layer - 1 (AdditiveNttF64::twiddle).
inline ulong ntt_twiddle(const device ulong* evals, uint l, uint layer, uint block) {
    uint i = l - layer - 1;
    uint start = i * l - (i * (i - 1)) / 2;
    uint n = l - i - 1;
    ulong t = 0;
    for (uint j = 0; j < n; j++) {
        if ((block >> j) & 1u) t ^= evals[start + 1 + j];
    }
    return t;
}

// v * t through t's nibble tables.
inline ulong ntt_mul(ulong v, const threadgroup ulong* T) {
    ulong r = 0;
#pragma clang loop unroll(full)
    for (uint k = 0; k < 16; k++) {
        r ^= T[k * 16 + ((v >> (4 * k)) & 15ul)];
    }
    return r;
}

#define NTT_BF(a, b, q) { x[a] ^= ntt_mul(x[b], tables + (q) * 256); x[b] ^= x[a]; }

template <uint LAYERS>
inline void ntt_body(device ulong* data, const device ulong* evals, constant NttParams& p,
                     uint tg, ushort tid, threadgroup ulong* base, threadgroup ulong* tables) {
    constexpr uint RADIX = 1u << LAYERS;
    constexpr uint TWIDDLES = RADIX - 1;
    const uint block = tg / p.tgs_per_block;
    const uint part = tg - block * p.tgs_per_block;
    // Twiddle q: q = 0 is this layer's; 1, 2 the next layer's halves; 3..6 the third layer's quarters.
    for (uint q = tid; q < TWIDDLES; q += p.tg_threads) {
        uint depth = q == 0 ? 0 : (q < 3 ? 1 : 2);
        uint sub = q == 0 ? 0 : (q < 3 ? q - 1 : q - 3);
        ulong t = ntt_twiddle(evals, p.l, p.layer + depth, (block << depth) + sub);
        threadgroup ulong* b = base + q * 64;
        for (uint j = 0; j < 64; j++) {
            b[j] = t;
            t = (t << 1) ^ ((t >> 63) ? NTT_POLY : 0ul);
        }
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint e = tid; e < TWIDDLES * 256; e += p.tg_threads) {
        uint q = e >> 8, k = (e >> 4) & 15, v = e & 15;
        const threadgroup ulong* b = base + q * 64 + 4 * k;
        ulong r = 0;
        if (v & 1) r ^= b[0];
        if (v & 2) r ^= b[1];
        if (v & 4) r ^= b[2];
        if (v & 8) r ^= b[3];
        tables[e] = r;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    const uint s = 1u << (p.log_d - p.layer - LAYERS);  // rows of one sub-slab
    const uint items = s * p.num_ntts;
    const uint item = part * p.tg_threads + tid;
    if (item >= items) return;
    const uint j = item / p.num_ntts;
    const uint lane = item - j * p.num_ntts;
    const ulong stride = (ulong)s * p.num_ntts;
    device ulong* d = data + (ulong)block * (stride * RADIX) + (ulong)j * p.num_ntts + lane;
    ulong x[RADIX];
#pragma clang loop unroll(full)
    for (uint q = 0; q < RADIX; q++) x[q] = d[q * stride];
    if (LAYERS == 3) {
        NTT_BF(0, 4, 0) NTT_BF(1, 5, 0) NTT_BF(2, 6, 0) NTT_BF(3, 7, 0)
        NTT_BF(0, 2, 1) NTT_BF(1, 3, 1) NTT_BF(4, 6, 2) NTT_BF(5, 7, 2)
        NTT_BF(0, 1, 3) NTT_BF(2, 3, 4) NTT_BF(4, 5, 5) NTT_BF(6, 7, 6)
    } else if (LAYERS == 2) {
        NTT_BF(0, 2, 0) NTT_BF(1, 3, 0)
        NTT_BF(0, 1, 1) NTT_BF(2, 3, 2)
    } else {
        NTT_BF(0, 1, 0)
    }
#pragma clang loop unroll(full)
    for (uint q = 0; q < RADIX; q++) d[q * stride] = x[q];
}

#define NTT_KERNEL(NAME, LAYERS)                                                              \
    kernel void NAME(device ulong* data [[buffer(0)]], const device ulong* evals [[buffer(1)]], \
                     constant NttParams& p [[buffer(2)]], uint tg [[threadgroup_position_in_grid]], \
                     ushort tid [[thread_index_in_threadgroup]]) {                            \
        threadgroup ulong base[7 * 64];                                                       \
        threadgroup ulong tables[7 * 256];                                                    \
        ntt_body<LAYERS>(data, evals, p, tg, tid, base, tables);                              \
    }

NTT_KERNEL(ntt_pass1, 1)
NTT_KERNEL(ntt_pass2, 2)
NTT_KERNEL(ntt_pass3, 3)

// --- The lane-major message into block 0 of the codeword. --------------------------------
//
// Lane t of a codeword row is message block `row_words - 1 - t`, lanes below `pad` are zero
// (stage.rs, transpose_lane_major). A threadgroup turns 32 rows: it gathers each lane's
// 32 words, consecutive in the message, into a tile, then writes the 32 rows consecutively.
struct TransposeParams {
    uint rows;        // message rows, 2^log_rows
    uint row_words;   // lanes per codeword row
    uint pad;         // zero lanes at the front of a row
};

kernel void ntt_transpose(const device ulong* msg [[buffer(0)]],
                          device ulong* out [[buffer(1)]],
                          constant TransposeParams& p [[buffer(2)]],
                          uint tg [[threadgroup_position_in_grid]],
                          ushort tid [[thread_index_in_threadgroup]],
                          ushort threads [[threads_per_threadgroup]]) {
    threadgroup ulong tile[128 * 32];
    const uint row0 = tg * 32;
    for (uint i = tid; i < p.row_words * 32; i += threads) {
        uint lane = i / 32, r = i - lane * 32;
        tile[i] = lane < p.pad ? 0ul : msg[(ulong)(p.row_words - 1 - lane) * p.rows + row0 + r];
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint i = tid; i < p.row_words * 32; i += threads) {
        uint r = i / p.row_words, lane = i - r * p.row_words;
        out[(ulong)(row0 + r) * p.row_words + lane] = tile[lane * 32 + r];
    }
}
