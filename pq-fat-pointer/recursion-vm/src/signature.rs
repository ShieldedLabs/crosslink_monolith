//! The witness for one BLINCS-128 signature: every BLAKE3 compression its check makes, in the
//! order guest/blincs.py looks them up, and the digits and bits the guest rechecks.

use crate::{cells, hints::Hints};
use anyhow::{Result, ensure};
use native_blake3::Call;

/// Compressions in one signature check.
pub(crate) const CALLS: usize = 561;

type Node = [u32; 4];
type Key = [u32; 8];

pub(crate) fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

struct Trace<'a> {
    hints: &'a mut Hints,
    calls: Vec<Call>,
}

impl Trace<'_> {
    /// The first 32 bytes of block `counter` of the keyed hash of a one-block input.
    fn hash(&mut self, key: Key, input: &[u32], counter: u64) -> Key {
        // CHUNK_START, CHUNK_END, ROOT and KEYED_HASH.
        const FLAGS: u32 = 27;
        let mut call = [0; 36];
        call[..8].copy_from_slice(&key);
        call[8..][..input.len()].copy_from_slice(input);
        call[24] = counter as u32;
        call[25] = (counter >> 32) as u32;
        call[26] = 4 * input.len() as u32;
        call[27] = FLAGS;
        let answer = native_blake3::compress(call[..28].try_into().unwrap());
        call[28..].copy_from_slice(&answer);
        self.hints
            .cells("idx", vec![cells::count(self.calls.len())]);
        self.calls.push(call);
        answer
    }

    fn node(&mut self, key: Key, input: &[u32], counter: u64) -> Node {
        self.hash(key, input, counter)[..4].try_into().unwrap()
    }

    fn climb(
        &mut self,
        key: Key,
        mut node: Node,
        mut index: u64,
        path: &[u8],
        base: u64,
        shift: u32,
    ) -> Node {
        for (level, bytes) in path.as_chunks::<16>().0.iter().enumerate() {
            let sibling = words(bytes);
            let pair = if index & 1 == 0 {
                [node, sibling]
            } else {
                [sibling, node]
            };
            index >>= 1;
            let counter = base | ((level as u64 + 1) << shift) | index;
            node = self.node(key, pair.as_flattened(), counter);
        }
        node
    }

    fn wots(&mut self, key: Key, node: Node, base: u64, pk_base: u64, sig: &[u8]) -> Node {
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
        for (level, groups) in [16, 4, 1].into_iter().enumerate() {
            for group in 0..groups {
                let counter = pk_base | ((level as u64) << 4) | group as u64;
                let block: [Node; 4] = nodes[4 * group..][..4].try_into().unwrap();
                nodes[group] = self.node(key, block.as_flattened(), counter);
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

/// Check `sig` as the finalizer's signature on the vote and return its compressions.
pub(crate) fn trace(
    hints: &mut Hints,
    vote: &[u8; 32],
    finalizer: &[u8; 32],
    pk: &[u8; 48],
    sig: &[u8],
) -> Result<Vec<Call>> {
    ensure!(sig.len() == 6656, "wrong signature length");
    hints.cells("sig", cells::pack_bytes(sig));
    let mut t = Trace {
        hints,
        calls: Vec::with_capacity(CALLS),
    };
    let key: Key = words(pk);
    let msg = t.hash(words(vote), &words::<8>(finalizer), 0);
    let msg_key = t.hash(key, &words::<8>(sig), 1 << 54);
    let inner = t.hash(msg_key, &msg, 0);
    let digest = t.hash(key, &inner, 2 << 54);
    t.hints.push(
        "bbits",
        (0..256).map(|i| u64::from((digest[i / 32] >> (i % 32)) & 1)),
    );

    // The first 176 bits select sixteen FORS leaves. The next 30 bits
    // select one hypertree path across layers of height 8, 8 and 14.
    let ht = u64::from((digest[5] >> 16) | ((digest[6] & 0x3fff) << 16));
    let mut roots = [[0; 4]; 16];
    for (tree, root) in roots.iter_mut().enumerate() {
        let bit = 11 * tree;
        let i = bit / 32;
        let window = u64::from(digest[i]) | (u64::from(digest[i + 1]) << 32);
        let index = (window >> (bit % 32)) & 0x7ff;
        let chunk = &sig[32 + 192 * tree..][..192];
        let tree = tree as u64;
        let counter = (5 << 54) | (ht << 15) | (tree << 11) | index;
        let leaf = t.node(key, &words::<4>(chunk), counter);
        let base = (6 << 54) | (ht << 19) | (tree << 15);
        *root = t.climb(key, leaf, index, &chunk[16..], base, 11);
    }
    for (level, groups) in [4, 1].into_iter().enumerate() {
        for group in 0..groups {
            let counter = (7 << 54) | (ht << 4) | ((level as u64) << 2) | group as u64;
            let block: [Node; 4] = roots[group * 4..][..4].try_into().unwrap();
            roots[group] = t.node(key, block.as_flattened(), counter);
        }
    }

    let mut node = roots[0];
    let mut rem = ht;
    let mut rest = &sig[32 + 16 * 192..];
    for (layer, height) in [8, 8, 14].into_iter().enumerate() {
        let layer = layer as u64;
        let leaf = rem & ((1 << height) - 1);
        rem >>= height;
        let base = (9 << 54) | (layer << 44) | (rem << 22) | (leaf << 8);
        let pk_base = (10 << 54) | (layer << 42) | (rem << 20) | (leaf << 6);
        let (chains, tail) = rest.split_at(1024);
        let (path, tail) = tail.split_at(16 * height);
        let public = t.wots(key, node, base, pk_base, chains);
        let base = (11 << 54) | (layer << 40) | (rem << 18);
        node = t.climb(key, public, leaf, path, base, 14);
        rest = tail;
    }
    ensure!(node == words::<4>(&pk[32..]), "invalid BLINCS signature");
    ensure!(t.calls.len() == CALLS, "unexpected compression count");
    Ok(t.calls)
}
