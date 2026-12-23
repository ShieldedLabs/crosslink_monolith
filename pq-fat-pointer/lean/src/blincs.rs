//! BLINCS-128 witness generation. Keep the order of compression queries and
//! signature nodes synchronized with guest/blincs.py, including the initial
//! hash of the vote digest and the words that name the signer: the whole
//! 48-byte public key in the guests, the finalizer's 32 bytes in v5.
use crate::{calls::SignatureTrace, wots::wots};

type Node = [u32; 4];
type Key = [u32; 8];

fn read_node(h: &mut impl SignatureTrace, bytes: &[u8]) -> Node {
    let x = core::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()));
    if let Some(h) = h.advice()
        && !crate::batch::active()
    {
        h.push("bsig", x.map(u64::from));
    }
    x
}

fn hash(h: &mut impl SignatureTrace, key: Key, input: &[u32], counter: u64) -> Key {
    let mut block = [0; 16];
    block[..input.len()].copy_from_slice(input);
    h.hash_block(key, block, counter, input.len() as u32 * 4)
}

fn compress_node(h: &mut impl SignatureTrace, key: Key, input: &[u32], counter: u64) -> Node {
    hash(h, key, input, counter)[..4].try_into().unwrap()
}

fn climb(
    h: &mut impl SignatureTrace,
    key: Key,
    mut node: Node,
    mut index: u64,
    path: &[u8],
    base: u64,
    shift: u32,
) -> Node {
    for (level, bytes) in path.as_chunks::<16>().0.iter().enumerate() {
        let sibling = read_node(h, bytes);
        let pair = if index & 1 == 0 {
            [node, sibling]
        } else {
            [sibling, node]
        };
        index >>= 1;
        let counter = base | ((level as u64 + 1) << shift) | index;
        node = compress_node(h, key, pair.as_flattened(), counter);
    }
    node
}

/// Emit 561 compression queries and return the computed root. The guest
/// compares the root with the last four words of the roster public key.
pub fn verify_blincs(
    h: &mut impl SignatureTrace,
    pk: [u32; 12],
    identity: Key,
    sig: &[u8],
) -> Node {
    verify_named(h, pk, identity, &pk, sig)
}

/// The same queries with any single-block name for the signer in the vote's
/// own message. Every later query hashes under the public key.
pub fn verify_named(
    h: &mut impl SignatureTrace,
    pk: [u32; 12],
    identity: Key,
    name: &[u32],
    sig: &[u8],
) -> Node {
    assert_eq!(sig.len(), 6656);
    if let Some(h) = h.advice()
        && crate::batch::active()
    {
        h.cells("sig", crate::cells::pack_bytes(sig));
    }
    let key: Key = pk[..8].try_into().unwrap();
    let msg = hash(h, identity, name, 0);
    let salt = [read_node(h, sig), read_node(h, &sig[16..])];
    let msg_key = hash(h, key, salt.as_flattened(), 1 << 54);
    let inner = hash(h, msg_key, &msg, 0);
    let digest = hash(h, key, &inner, 2 << 54);
    if let Some(h) = h.advice() {
        h.push(
            "bbits",
            digest[..if h.keccak || crate::batch::active() {
                8
            } else {
                7
            }]
                .iter()
                .flat_map(|&word| (0..32).map(move |i| u64::from((word >> i) & 1))),
        );
    }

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
        let ctr = (5 << 54) | (ht << 15) | (tree << 11) | index;
        let secret = read_node(h, chunk);
        let leaf = compress_node(h, key, &secret, ctr);
        let base = (6 << 54) | (ht << 19) | (tree << 15);
        *root = climb(h, key, leaf, index, &chunk[16..], base, 11);
    }
    for (level, groups) in [4, 1].into_iter().enumerate() {
        for group in 0..groups {
            let counter = (7 << 54) | (ht << 4) | ((level as u64) << 2) | group as u64;
            let block = roots[group * 4..][..4].as_flattened();
            roots[group] = compress_node(h, key, block, counter);
        }
    }

    let mut node = roots[0];
    let mut rem = ht;
    let mut pos = 32 + 16 * 192;
    for (layer, height) in [8, 8, 14].into_iter().enumerate() {
        let layer = layer as u64;
        let leaf = rem & ((1 << height) - 1);
        rem >>= height;
        let base = (9 << 54) | (layer << 44) | (rem << 22) | (leaf << 8);
        let pk_base = (10 << 54) | (layer << 42) | (rem << 20) | (leaf << 6);
        let public = wots(h, key, node, base, pk_base, &sig[pos..][..1024]);
        pos += 1024;
        let base = (11 << 54) | (layer << 40) | (rem << 18);
        node = climb(h, key, public, leaf, &sig[pos..][..16 * height], base, 14);
        pos += 16 * height;
    }
    debug_assert_eq!(pos, sig.len());
    node
}
