//! The witness for one BLINCS-128 signature: every BLAKE3 compression its check makes, in the
//! order of a seat's rows in guest/circuit_layout.py, and the digits the guest rechecks.

use crate::hints::Hints;
use anyhow::{Result, ensure};
use native_blake3::Call;

/// Compressions in one signature check: the 405 of BLINCS, then the one of the finalizer's message.
pub(crate) const CALLS: usize = 406;
/// The hash that ends in the finalizer's key.
pub(crate) const KEY: usize = 404;
/// The message the finalizer signs, which is a hash of the vote and the finalizer's name.
pub(crate) const VOTE: usize = 405;

// CHUNK_START, CHUNK_END and ROOT, and the same with KEYED_HASH.
const PLAIN: u32 = 11;
const KEYED: u32 = 27;
const IV: Key = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

type Node = [u32; 4];
type Key = [u32; 8];

pub(crate) fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

struct Trace<'a> {
    hints: &'a mut Hints,
    calls: Vec<Call>,
}

fn compression(key: Key, input: &[u32], counter: u64, flags: u32) -> Call {
    let mut call = [0; 36];
    call[..8].copy_from_slice(&key);
    call[8..][..input.len()].copy_from_slice(input);
    call[24] = counter as u32;
    call[25] = (counter >> 32) as u32;
    call[26] = 4 * input.len() as u32;
    call[27] = flags;
    let answer = native_blake3::compress(call[..28].try_into().unwrap());
    call[28..].copy_from_slice(&answer);
    call
}

impl Trace<'_> {
    /// The first 32 bytes of block `counter` of the keyed hash of a one-block input.
    fn hash(&mut self, key: Key, input: &[u32], counter: u64) -> Key {
        let call = compression(key, input, counter, KEYED);
        self.calls.push(call);
        call[28..].try_into().unwrap()
    }

    fn node(&mut self, key: Key, input: &[u32], counter: u64) -> Node {
        self.hash(key, input, counter)[..4].try_into().unwrap()
    }

    /// The root over the node at `heap`, which is 1 at the root.
    fn climb<'a>(
        &mut self,
        key: Key,
        mut node: Node,
        mut heap: u64,
        path: impl Iterator<Item = &'a [u8]>,
        base: u64,
    ) -> Node {
        for bytes in path {
            let sibling = words(bytes);
            let pair = if heap & 1 == 0 {
                [node, sibling]
            } else {
                [sibling, node]
            };
            heap >>= 1;
            node = self.node(key, pair.as_flattened(), base | heap);
        }
        node
    }

    fn wots(&mut self, key: Key, node: Node, base: u64, mut fold: u64, sig: &[u8]) -> Node {
        let digest = (node.into_iter().rev()).fold(0u128, |n, w| (n << 32) | u128::from(w));
        let digits = digits(digest);
        let mut ranks = Vec::with_capacity(18);
        for (start, width) in [(0, 57usize), (57, 7), (64, 28), (92, 24), (116, 12)] {
            let rank = (digest >> start) & ((1 << width) - 1);
            ranks.extend_from_slice(&rank.to_le_bytes()[..width.div_ceil(8)]);
        }
        self.hints.digits("ranks", &ranks);
        self.hints.digits("kdigits", &digits);
        let mut nodes = [[0; 4]; 64];
        for (c, d) in digits.into_iter().enumerate() {
            nodes[c] = words(&sig[16 * c..]);
            for step in 4 - u64::from(d)..4 {
                nodes[c] = self.node(key, &nodes[c], base | ((c as u64) << 2) | step);
            }
        }
        for groups in [16, 4, 1] {
            for group in 0..groups {
                let block: [Node; 4] = nodes[4 * group..][..4].try_into().unwrap();
                nodes[group] = self.node(key, block.as_flattened(), fold);
                fold += 1;
            }
        }
        nodes[0]
    }
}

const BINOMIAL: [[u64; 24]; 64] = {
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

/// The constant-weight code of a node: 23 zeros, 14 ones, 12 twos, 9 threes and 6 fours,
/// placed by the combinadic ranks in the node's bits.
pub(crate) fn digits(mut digest: u128) -> [u8; 64] {
    let mut out = [4; 64];
    let mut available = 64;
    let slices = [(23, 57), (14, 35), (12, 24), (9, 12)];
    for (d, (count, bits)) in slices.into_iter().enumerate() {
        let mut rank = (digest & ((1 << bits) - 1)) as u64;
        digest >>= bits;
        let mut pos = available;
        let mut k = count;
        for slot in out.iter_mut().rev().filter(|v| **v == 4) {
            pos -= 1;
            let term = BINOMIAL[pos][k];
            if term <= rank {
                rank -= term;
                *slot = d as u8;
                k -= 1;
                if k == 0 {
                    break;
                }
            }
        }
        debug_assert_eq!((rank, k), (0, 0));
        available -= count;
    }
    out
}

const fn role(n: u64) -> u64 {
    1 << 54 | n << 51
}

/// Check `sig` as the finalizer's signature on the vote and return its compressions.
pub(crate) fn trace(
    hints: &mut Hints,
    vote: &[u8; 32],
    finalizer: &[u8; 32],
    pk: &[u8; pq_blincs::PK_BYTES],
    sig: &[u8],
) -> Result<Vec<Call>> {
    const SHAPE: u32 = 1 << 27 | 20 << 8 | 14 << 2 | 1;
    const TREES: usize = 11;
    ensure!(
        sig.len() == pq_blincs::SIG_BYTES && words(sig) == [SHAPE],
        "wrong signature length or shape"
    );
    let mut t = Trace {
        hints,
        calls: Vec::with_capacity(CALLS),
    };
    let (header, nodes) = sig.split_at(68);
    let key: Key = words(&header[4..]);
    let salt: Key = words(&header[36..]);
    let name = compression(words(vote), &words::<8>(finalizer), 0, KEYED);

    let input = [&salt[..], &words::<6>(pk), &[SHAPE]].concat();
    let msg_key = t.hash(key, &input, role(5) | 0xc << 47);
    let mut frame = [0; 16];
    frame[1] = pq_blincs::CONTEXT.len() as u8;
    frame[2..].copy_from_slice(pq_blincs::CONTEXT);
    let inner = t.hash(msg_key, &[&words::<4>(&frame), &name[28..]].concat(), 0);
    let digest = t.hash(key, &[inner, salt].concat(), role(5) | 1 << 47);

    // Each of the first eleven 16-bit words selects a FORS leaf by its low 12 bits. The last 64
    // bits hold the position of the few-time key in the hypertree.
    let mut position = (u64::from(digest[7]) << 32 | u64::from(digest[6])) & ((1 << 34) - 1);
    let (fors, mut rest) = nodes.split_at(16 * TREES * 13);
    let mut roots = [[0; 4]; TREES];
    for (tree, root) in roots.iter_mut().enumerate() {
        let index = u64::from(digest[tree / 2] >> (16 * (tree % 2)) & 0xfff);
        let at = position << 16 | (tree as u64) << 12;
        let mut column = fors[16 * tree..].chunks(16).step_by(TREES);
        let leaf = words::<4>(column.next().unwrap());
        let leaf = t.node(key, &leaf, 2 << 56 | at | index);
        *root = t.climb(key, leaf, 1 << 12 | index, column, 3 << 56 | at);
    }
    let base = role(3) | position << 4;
    let mut folds = [[0; 4]; 3];
    for (g, group) in roots.chunks(4).enumerate() {
        folds[g] = t.node(key, group.as_flattened(), base | g as u64);
    }
    let mut node = t.node(key, folds.as_flattened(), base | 3);

    for (layer, height) in [14, 20].into_iter().enumerate() {
        let layer = (layer as u64) << 49;
        let (chains, tail) = rest.split_at(1024);
        let (path, tail) = tail.split_at(16 * height);
        rest = tail;
        let public = t.wots(
            key,
            node,
            role(0) | layer | position << 8,
            role(2) | layer | position << 9,
            chains,
        );
        let tree = position >> height;
        let heap = 1 << height | (position - (tree << height));
        let base = role(4) | layer >> 9 | tree << height;
        node = t.climb(key, public, heap, path.chunks(16), base);
        position = tree;
    }
    let block = [&words::<3>(b"BLINCS-VK-v1")[..], &key, &node, &[SHAPE]].concat();
    let last = compression(IV, &block, 0, PLAIN);
    ensure!(last[28..34] == words::<6>(pk), "invalid BLINCS signature");
    t.hints.digits(
        "words",
        &[
            key.map(u32::to_le_bytes).as_flattened(),
            node.map(u32::to_le_bytes).as_flattened(),
        ]
        .concat(),
    );
    t.calls.extend([last, name]);
    ensure!(t.calls.len() == CALLS, "unexpected compression count");
    Ok(t.calls)
}
