//! Verifies a finalizer's BLINCS signature on a 32-byte vote, without allocation. The format is
//! servil-software-factory/blincs at 226c9583 (Option 3 with Design X) with layers of height 14
//! and 20. `reference` holds the signer and a verifier for every shape.
#![cfg_attr(not(any(feature = "fixtures", test)), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "fixtures")]
mod fixtures;
#[cfg(feature = "fixtures")]
pub use fixtures::{key, sign, FixtureKey};

pub const PK_BYTES: usize = 24;
pub const SIG_BYTES: usize = 4948;
/// The context of every vote signature. With the two framing bytes it fills 16 bytes, which puts
/// the vote on a node boundary for the circuit.
pub const CONTEXT: &[u8; 14] = b"crosslink vote";

mod compress;
use compress::{compress, IV, KEYED, PLAIN};

type Node = [u32; 4];
type Key = [u32; 8];

const HEIGHTS: [usize; 2] = [14, 20];
/// The version, both heights and the layer count.
const SHAPE: u32 = 1 << 27 | 20 << 8 | 14 << 2 | 1;
const TREES: usize = 11;
const FORS_LEAF: u64 = 2 << 56;
const FORS_NODE: u64 = 3 << 56;
const CHAIN: u64 = role(0);
const CHAIN_FOLD: u64 = role(2);
const FORS_FOLD: u64 = role(3);
const TREE_NODE: u64 = role(4);
const SELECTOR: u64 = role(5) | 1 << 47;
const MESSAGE_KEY: u64 = role(5) | 0xc << 47;

const fn role(n: u64) -> u64 {
    1 << 54 | n << 51
}

fn words<const N: usize>(src: &[u8]) -> [u32; N] {
    core::array::from_fn(|i| u32::from_le_bytes(src[i * 4..][..4].try_into().unwrap()))
}

fn concat<const N: usize>(parts: &[&[u32]]) -> [u32; N] {
    let mut block = [0; N];
    let mut at = 0;
    for part in parts {
        block[at..][..part.len()].copy_from_slice(part);
        at += part.len();
    }
    debug_assert_eq!(at, N);
    block
}

fn hash<const N: usize>(key: &Key, block: &[u32; N], counter: u64) -> Node {
    let [a, b, c, d, ..] = compress(key, block, counter, KEYED);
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

/// The root over the leaf at `heap`, which is 1 at the root and `2 * heap` and `2 * heap + 1`
/// below it.
fn climb<'a>(
    key: &Key,
    mut node: Node,
    mut heap: u64,
    path: impl Iterator<Item = &'a [u8]>,
    base: u64,
) -> Node {
    for sibling in path {
        let sibling = words(sibling);
        let pair = if heap & 1 == 0 {
            [node, sibling]
        } else {
            [sibling, node]
        };
        heap >>= 1;
        let block: &[u32; 8] = pair.as_flattened().try_into().unwrap();
        node = hash(key, block, base | heap);
    }
    debug_assert_eq!(heap, 1);
    node
}

/// The public key a signature of the right shape leads to.
fn signer(pk: &[u8; PK_BYTES], msg: &[u8; 32], sig: &[u8; SIG_BYTES]) -> [u32; 6] {
    let (header, nodes) = sig.split_at(68);
    let p = &words::<8>(&header[4..]);
    let salt = words::<8>(&header[36..]);

    let block: [u32; 15] = concat(&[&salt, &words::<6>(pk), &[SHAPE]]);
    let msg_key = compress(p, &block, MESSAGE_KEY, KEYED);
    let mut frame = [0; 16];
    frame[1] = CONTEXT.len() as u8;
    frame[2..].copy_from_slice(CONTEXT);
    let block: [u32; 12] = concat(&[&words::<4>(&frame), &words::<8>(msg)]);
    let inner = compress(&msg_key, &block, 0, KEYED);
    let block: [u32; 16] = concat(&[&inner, &salt]);
    let digest = compress(p, &block, SELECTOR, KEYED);
    let mut position = (u64::from(digest[7]) << 32 | u64::from(digest[6])) & ((1 << 34) - 1);

    // The first row holds the opened leaves and each later one a sibling for every tree.
    let (fors, mut rest) = nodes.split_at(16 * TREES * 13);
    let mut roots = [[0; 4]; TREES];
    for (tree, root) in roots.iter_mut().enumerate() {
        let index = u64::from(digest[tree / 2] >> (16 * (tree % 2)) & 0xfff);
        let at = position << 16 | (tree as u64) << 12;
        let mut column = fors[16 * tree..].chunks(16).step_by(TREES);
        let leaf = words::<4>(column.next().unwrap());
        let leaf = hash(p, &leaf, FORS_LEAF | at | index);
        *root = climb(p, leaf, 1 << 12 | index, column, FORS_NODE | at);
    }
    let base = FORS_FOLD | position << 4;
    let block: [u32; 12] = concat(&[
        &hash(p, &concat::<16>(&[roots[..4].as_flattened()]), base),
        &hash(p, &concat::<16>(&[roots[4..8].as_flattened()]), base | 1),
        &hash(p, &concat::<12>(&[roots[8..].as_flattened()]), base | 2),
    ]);
    let mut node = hash(p, &block, base | 3);

    for (layer, height) in HEIGHTS.into_iter().enumerate() {
        let layer = layer as u64;
        let base = CHAIN | layer << 49 | position << 8;
        let mut nodes = [[0; 4]; 64];
        // Fixed bucket sizes give exactly 89 chain hashes per layer.
        for (chain, digit) in digits(node).into_iter().enumerate() {
            let mut x = words::<4>(&rest[16 * chain..]);
            for step in (4 - u64::from(digit))..4 {
                x = hash(p, &x, base | (chain as u64) << 2 | step);
            }
            nodes[chain] = x;
        }
        let mut at = CHAIN_FOLD | layer << 49 | position << 9;
        for len in [16, 4, 1] {
            for group in 0..len {
                let block: &[u32; 16] = nodes[group * 4..][..4].as_flattened().try_into().unwrap();
                nodes[group] = hash(p, block, at);
                at += 1;
            }
        }
        let (path, after) = rest[1024..].split_at(16 * height);
        rest = after;
        let tree = position >> height;
        let heap = 1 << height | (position - (tree << height));
        let base = TREE_NODE | layer << 40 | tree << height;
        node = climb(p, nodes[0], heap, path.chunks(16), base);
        position = tree;
    }

    let block: [u32; 16] = concat(&[&words::<3>(b"BLINCS-VK-v1"), p, &node, &[SHAPE]]);
    let [key @ .., _, _] = compress(&IV, &block, 0, PLAIN);
    key
}

/// Verify a signature over the 32-byte vote message under [`CONTEXT`].
pub fn verify(pk: &[u8; PK_BYTES], msg: &[u8; 32], sig: &[u8; SIG_BYTES]) -> bool {
    words(sig) == [SHAPE] && signer(pk, msg, sig) == words(pk)
}

#[cfg(test)]
mod tests;
