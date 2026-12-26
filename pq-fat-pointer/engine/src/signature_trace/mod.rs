//! BLAKE3 compression records for a BLINCS-128 signature.
mod wots;

use anyhow::{Result, ensure};
use native_blake3::Call;
pub use wots::digits as wots_digits;

const SIGNATURE_CALLS: usize = 561;

fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

fn hash_block(trace: &mut Vec<Call>, key: Key, block: [u32; 16], counter: u64, len: u32) -> Key {
    // CHUNK_START | CHUNK_END | ROOT | KEYED_HASH.
    const FLAGS: u8 = 27;
    let mut answer = key;
    let bytes = block.map(u32::to_le_bytes);
    blake3::platform::Platform::detect().compress_in_place(
        &mut answer,
        bytes.as_flattened().first_chunk().unwrap(),
        len as u8,
        counter,
        FLAGS,
    );
    let mut call = [0; 36];
    call[..8].copy_from_slice(&key);
    call[8..24].copy_from_slice(&block);
    call[24..28].copy_from_slice(&[counter as u32, (counter >> 32) as u32, len, FLAGS.into()]);
    call[28..].copy_from_slice(&answer);
    trace.push(call);
    answer
}

pub fn finalizer_calls(
    key: &[u8],
    identity: [u8; 32],
    finalizer: &[u8; 32],
    signature: &[u8],
) -> Result<Vec<Call>> {
    named_calls(key, identity, finalizer, signature)
}

fn named_calls(key: &[u8], identity: [u8; 32], name: &[u8], signature: &[u8]) -> Result<Vec<Call>> {
    ensure!(
        key.len() == 48 && signature.len() == 6656,
        "bad signature trace input"
    );
    let mut trace = Vec::with_capacity(SIGNATURE_CALLS);
    let pk = words::<12>(key);
    let name: Vec<_> = name
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| u32::from_le_bytes(w))
        .collect();
    let identity = words::<8>(&identity);
    let root = verify_named(&mut trace, pk, identity, &name, signature);
    ensure!(
        root == pk[8..] && trace.len() == SIGNATURE_CALLS,
        "invalid signature"
    );
    Ok(trace)
}

type Node = [u32; 4];
type Key = [u32; 8];

fn read_node(bytes: &[u8]) -> Node {
    words(bytes)
}

fn hash(h: &mut Vec<Call>, key: Key, input: &[u32], counter: u64) -> Key {
    let mut block = [0; 16];
    block[..input.len()].copy_from_slice(input);
    hash_block(h, key, block, counter, input.len() as u32 * 4)
}

fn compress_node(h: &mut Vec<Call>, key: Key, input: &[u32], counter: u64) -> Node {
    hash(h, key, input, counter)[..4].try_into().unwrap()
}

fn climb(
    h: &mut Vec<Call>,
    key: Key,
    mut node: Node,
    mut index: u64,
    path: &[u8],
    base: u64,
    shift: u32,
) -> Node {
    for (level, bytes) in path.as_chunks::<16>().0.iter().enumerate() {
        let sibling = read_node(bytes);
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

/// Trace the signature and return its computed public root.
fn verify_named(h: &mut Vec<Call>, pk: [u32; 12], identity: Key, name: &[u32], sig: &[u8]) -> Node {
    assert_eq!(sig.len(), 6656);
    let key: Key = pk[..8].try_into().unwrap();
    let msg = hash(h, identity, name, 0);
    let salt = [read_node(sig), read_node(&sig[16..])];
    let msg_key = hash(h, key, salt.as_flattened(), 1 << 54);
    let inner = hash(h, msg_key, &msg, 0);
    let digest = hash(h, key, &inner, 2 << 54);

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
        let secret = read_node(chunk);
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
        let public = wots::wots(h, key, node, base, pk_base, &sig[pos..][..1024]);
        pos += 1024;
        let base = (11 << 54) | (layer << 40) | (rem << 18);
        node = climb(h, key, public, leaf, &sig[pos..][..16 * height], base, 14);
        pos += 16 * height;
    }
    debug_assert_eq!(pos, sig.len());
    node
}
