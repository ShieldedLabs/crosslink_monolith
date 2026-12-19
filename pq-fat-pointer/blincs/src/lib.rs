//! BLINCS-128 as used by the zkpsigs prototype (FORS 16×11, WOTS 64, heights 8/8/14).
//! Only the fixture generator and differential tests depend on the Epoch reference.
#![cfg_attr(not(any(feature = "fixtures", test)), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "fixtures")]
mod fixtures;
#[cfg(feature = "fixtures")]
pub use fixtures::{key, sign, FixtureKey};

pub const PK_BYTES: usize = 48;
pub const SIG_BYTES: usize = 6656;

mod compress;
use compress::xof;

type Node = [u32; 4];
type Key = [u32; 8];

fn words<const N: usize>(src: &[u8]) -> [u32; N] {
    core::array::from_fn(|i| u32::from_le_bytes(src[i * 4..][..4].try_into().unwrap()))
}

fn hash<const N: usize>(key: &Key, block: &[u32; N], counter: u64) -> Node {
    let [a, b, c, d, ..] = xof(key, block, counter);
    [a, b, c, d]
}

// The largest coefficient needed is C(63, 23). Pascal's recurrence keeps
// unranking division-free, including on a 32-bit VM.
static BINOMIAL: [[u64; 24]; 64] = {
    let mut c = [[0; 24]; 64];
    c[0][0] = 1;
    let mut n = 1;
    while n < 64 {
        c[n][0] = 1;
        let mut k = 1;
        while k < 24 {
            c[n][k] = c[n - 1][k - 1] + c[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    c
};

/// Split the 128-bit value into 57/35/24/12-bit ranks. Each rank chooses
/// positions in the remaining (unassigned) slots, in combinadic order.
fn digits(d: Node) -> [u8; 64] {
    let lo = u64::from(d[0]) | (u64::from(d[1]) << 32);
    let hi = u64::from(d[2]) | (u64::from(d[3]) << 32);
    let ranks = [
        lo & ((1 << 57) - 1),
        (lo >> 57) | ((hi & ((1 << 28) - 1)) << 7),
        (hi >> 28) & 0xff_ffff,
        hi >> 52,
    ];
    let mut out = [4; 64];
    let mut remaining = 64;
    for (digit, mut rank) in ranks.into_iter().enumerate() {
        let mut k = [23, 14, 12, 9][digit];
        let mut pos = remaining;
        remaining -= k;
        for slot in out.iter_mut().rev() {
            if *slot == 4 {
                pos -= 1;
                let value = BINOMIAL[pos][k];
                if value <= rank {
                    *slot = digit as u8;
                    rank -= value;
                    k -= 1;
                    if k == 0 {
                        break;
                    }
                }
            }
        }
        debug_assert_eq!((k, rank), (0, 0));
    }
    out
}

fn quad_fold(key: &Key, nodes: &mut [Node], base: u64, level_shift: u32) -> Node {
    let mut len = nodes.len();
    let mut level = 0u64;
    while len > 1 {
        len /= 4;
        for group in 0..len {
            let block: &[u32; 16] = nodes[group * 4..][..4].as_flattened().try_into().unwrap();
            nodes[group] = hash(key, block, base | (level << level_shift) | group as u64);
        }
        level += 1;
    }
    nodes[0]
}

fn climb(
    key: &Key,
    mut node: Node,
    mut index: u64,
    path: &[u8],
    base: u64,
    height_shift: u32,
) -> Node {
    for level in 0..path.len() / 16 {
        let sibling = words(&path[16 * level..]);
        let pair = if index & 1 == 0 {
            [node, sibling]
        } else {
            [sibling, node]
        };
        index >>= 1;
        let counter = base | ((level as u64 + 1) << height_shift) | index;
        let block: &[u32; 8] = pair.as_flattened().try_into().unwrap();
        node = hash(key, block, counter);
    }
    node
}

fn root(p: &Key, msg: &[u8; 32], sig: &[u8; SIG_BYTES]) -> Node {
    // The randomizer and vote digest each fit one keyed BLAKE3 block.
    let msg_key = xof(p, &words::<8>(sig), 1 << 54);
    let digest = xof(p, &xof(&msg_key, &words::<8>(msg), 0), 2 << 54);
    let ht = u64::from((digest[5] >> 16) | ((digest[6] & 0x3fff) << 16));

    let mut roots = [[0; 4]; 16];
    for (tree, root) in roots.iter_mut().enumerate() {
        let bit = 11 * tree;
        let i = bit / 32;
        let window = u64::from(digest[i]) | (u64::from(digest[i + 1]) << 32);
        let index = (window >> (bit % 32)) & 0x7ff;
        let chunk = &sig[32 + 192 * tree..][..192];
        let tree = tree as u64;
        let ctr = (5 << 54) | (ht << 15) | (tree << 11) | index;
        let leaf = hash(p, &words::<4>(chunk), ctr);
        let base = (6 << 54) | (ht << 19) | (tree << 15);
        *root = climb(p, leaf, index, &chunk[16..], base, 11);
    }
    let mut node = quad_fold(p, &mut roots, (7 << 54) | (ht << 4), 2);
    let mut rem = ht;
    let mut pos = 32 + 16 * 192;
    for (layer, height) in [8, 8, 14].into_iter().enumerate() {
        let layer = layer as u64;
        let leaf = rem & ((1 << height) - 1);
        rem >>= height;
        let base = (9 << 54) | (layer << 44) | (rem << 22) | (leaf << 8);
        let mut ends = [[0; 4]; 64];
        // Fixed bucket sizes give exactly 89 chain hashes per layer.
        for (chain, digit) in digits(node).into_iter().enumerate() {
            let mut x = words::<4>(&sig[pos..]);
            pos += 16;
            for step in (4 - u64::from(digit))..4 {
                x = hash(p, &x, base | ((chain as u64) << 2) | step);
            }
            ends[chain] = x;
        }
        let base = (10 << 54) | (layer << 42) | (rem << 20) | (leaf << 6);
        let pk = quad_fold(p, &mut ends, base, 4);
        let base = (11 << 54) | (layer << 40) | (rem << 18);
        node = climb(p, pk, leaf, &sig[pos..][..16 * height], base, 14);
        pos += 16 * height;
    }
    debug_assert_eq!(pos, SIG_BYTES);
    node
}

/// Verify a single signature over the 32-byte vote message, without allocation.
pub fn verify(pk: &[u8; PK_BYTES], msg: &[u8; 32], sig: &[u8; SIG_BYTES]) -> bool {
    root(&words(pk), msg, sig) == words::<4>(&pk[32..])
}

#[cfg(test)]
mod tests;
