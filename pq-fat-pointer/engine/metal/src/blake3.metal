// Standard BLAKE3 compression for keyed single-chunk hashes of whole 64-byte
// blocks: the leaf images and 64-byte parent nodes of a WHIR Merkle tree.
#include <metal_stdlib>
using namespace metal;

constant uint IV[8] = {0x6A09E667u, 0xBB67AE85u, 0x3C6EF372u, 0xA54FF53Au,
                       0x510E527Fu, 0x9B05688Cu, 0x1F83D9ABu, 0x5BE0CD19u};
constant uchar MSG_SCHEDULE[7][16] = {
    {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15},
    {2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8},
    {3, 4, 10, 12, 13, 2, 7, 14, 6, 5, 9, 0, 11, 15, 8, 1},
    {10, 7, 12, 9, 14, 3, 13, 15, 4, 0, 11, 2, 5, 8, 1, 6},
    {12, 13, 9, 11, 15, 10, 14, 8, 7, 2, 5, 3, 0, 1, 6, 4},
    {9, 14, 11, 5, 8, 12, 15, 1, 13, 3, 0, 10, 2, 6, 4, 7},
    {11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13},
};

constant uint CHUNK_START = 1u;
constant uint CHUNK_END = 2u;
constant uint ROOT = 8u;
constant uint KEYED_HASH = 16u;

inline void g(thread uint* v, uint a, uint b, uint c, uint d, uint x, uint y) {
    v[a] = v[a] + v[b] + x;
    v[d] = rotate(v[d] ^ v[a], 16u);
    v[c] = v[c] + v[d];
    v[b] = rotate(v[b] ^ v[c], 20u);
    v[a] = v[a] + v[b] + y;
    v[d] = rotate(v[d] ^ v[a], 24u);
    v[c] = v[c] + v[d];
    v[b] = rotate(v[b] ^ v[c], 25u);
}

// One full block with chunk counter zero. Leaves the chaining value in cv.
inline void compress(thread uint* cv, const device uint* m, uint flags) {
    uint v[16] = {cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
                  IV[0], IV[1], IV[2], IV[3], 0u, 0u, 64u, flags};
    uint mm[16];
    for (uint i = 0; i < 16; i++) mm[i] = m[i];
    for (uint r = 0; r < 7; r++) {
        constant uchar* s = MSG_SCHEDULE[r];
        g(v, 0, 4, 8, 12, mm[s[0]], mm[s[1]]);
        g(v, 1, 5, 9, 13, mm[s[2]], mm[s[3]]);
        g(v, 2, 6, 10, 14, mm[s[4]], mm[s[5]]);
        g(v, 3, 7, 11, 15, mm[s[6]], mm[s[7]]);
        g(v, 0, 5, 10, 15, mm[s[8]], mm[s[9]]);
        g(v, 1, 6, 11, 12, mm[s[10]], mm[s[11]]);
        g(v, 2, 7, 8, 13, mm[s[12]], mm[s[13]]);
        g(v, 3, 4, 9, 14, mm[s[14]], mm[s[15]]);
    }
    for (uint i = 0; i < 8; i++) cv[i] = v[i] ^ v[i + 8];
}

struct Params {
    uint blocks;      // 64-byte blocks per input
    uint start;       // CHUNK_START on the first block, or 0 after a prefix
    uint count;       // inputs
};

// One thread per input of `blocks` whole blocks, continuing from the key or
// prefix chaining value `cv`. The last block carries CHUNK_END and ROOT.
kernel void chain(const device uint* data [[buffer(0)]],
                  device uint* out [[buffer(1)]],
                  constant uint* cv_in [[buffer(2)]],
                  constant Params& p [[buffer(3)]],
                  uint tid [[thread_position_in_grid]]) {
    if (tid >= p.count) return;
    uint cv[8];
    for (uint i = 0; i < 8; i++) cv[i] = cv_in[i];
    const device uint* m = data + tid * p.blocks * 16;
    for (uint b = 0; b < p.blocks; b++) {
        uint flags = KEYED_HASH | (b == 0 ? p.start : 0u)
                   | (b + 1 == p.blocks ? (CHUNK_END | ROOT) : 0u);
        compress(cv, m + 16 * b, flags);
    }
    for (uint i = 0; i < 8; i++) out[tid * 8 + i] = cv[i];
}
