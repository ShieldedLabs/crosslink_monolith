//! BLAKE3 compression records for one finalizer's BLINCS vote: the hash of
//! its name, then the 405 hashes of the signature in verification order.
#[cfg(test)]
pub(crate) mod tests;
mod wots;

use anyhow::{Result, ensure};
use native_blake3::Call;
pub use wots::digits as wots_digits;

pub const CALLS: usize = 406;
pub const KEY: usize = 24;
pub const SIGNATURE: usize = 4948;
/// The layers of the hypertree, bottom first.
pub const HEIGHTS: [u32; 2] = [14, 20];
pub const TREES: usize = 11;
pub const TREE_HEIGHT: u32 = 12;
/// The version, both heights and the layer count. Any other shape is refused.
pub const SHAPE: u32 = (1 << 27) | (20 << 8) | (14 << 2) | 1;
/// The framing bytes and context that precede every vote message.
pub const FRAME: [u8; 16] = *b"\x00\x0ecrosslink vote";
pub const KEY_LABEL: [u8; 12] = *b"BLINCS-VK-v1";
pub const IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// CHUNK_START, CHUNK_END and ROOT.
pub const PLAIN: u8 = 11;
/// The same with KEYED_HASH.
pub const KEYED: u8 = 27;

const fn role(n: u64) -> u64 {
    (1 << 54) | (n << 51)
}

pub const FORS_LEAF: u64 = 2 << 56;
pub const FORS_NODE: u64 = 3 << 56;
pub const CHAIN: u64 = role(0);
pub const CHAIN_FOLD: u64 = role(2);
pub const FORS_FOLD: u64 = role(3);
pub const TREE_NODE: u64 = role(4);
pub const SELECTOR: u64 = role(5) | (1 << 47);
pub const MESSAGE_KEY: u64 = role(5) | (0xc << 47);

const HEADER: usize = 68;
const FORS_NODES: usize = TREES * (1 + TREE_HEIGHT as usize);

type Node = [u32; 4];
type Key = [u32; 8];

fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

/// The hash key P, the salt R and the nodes of a signature of the right shape.
pub fn parts(signature: &[u8]) -> Result<(&[u8], &[u8], &[u8])> {
    ensure!(signature.len() == SIGNATURE, "bad signature length");
    ensure!(signature[..4] == SHAPE.to_le_bytes(), "bad signature shape");
    let (header, nodes) = signature.split_at(HEADER);
    Ok((&header[4..36], &header[36..], nodes))
}

fn compress(trace: &mut Vec<Call>, key: Key, input: &[u32], counter: u64, flags: u8) -> Key {
    let mut call: Call = [0; 36];
    call[..8].copy_from_slice(&key);
    call[8..8 + input.len()].copy_from_slice(input);
    let len = 4 * input.len() as u32;
    call[24..28].copy_from_slice(&[counter as u32, (counter >> 32) as u32, len, flags.into()]);
    let block: [[u8; 4]; 16] = std::array::from_fn(|i| call[8 + i].to_le_bytes());
    let mut answer = key;
    blake3::platform::Platform::detect().compress_in_place(
        &mut answer,
        block.as_flattened().first_chunk().unwrap(),
        len as u8,
        counter,
        flags,
    );
    call[28..].copy_from_slice(&answer);
    trace.push(call);
    answer
}

fn hash(trace: &mut Vec<Call>, key: Key, input: &[u32], counter: u64) -> Key {
    compress(trace, key, input, counter, KEYED)
}

fn node(trace: &mut Vec<Call>, key: Key, input: &[u32], counter: u64) -> Node {
    *hash(trace, key, input, counter).first_chunk().unwrap()
}

/// Climb from the leaf at `heap`, which is 1 at the root and `2 * heap` and
/// `2 * heap + 1` below it.
fn climb<'a>(
    trace: &mut Vec<Call>,
    key: Key,
    mut x: Node,
    mut heap: u64,
    path: impl Iterator<Item = &'a [u8]>,
    base: u64,
) -> Node {
    for sibling in path {
        let sibling: Node = words(sibling);
        let pair = if heap & 1 == 0 {
            [x, sibling]
        } else {
            [sibling, x]
        };
        heap >>= 1;
        x = node(trace, key, pair.as_flattened(), base | heap);
    }
    debug_assert_eq!(heap, 1);
    x
}

/// Refuses a signature that leads to any other key.
pub fn finalizer_calls(
    key: &[u8],
    identity: [u8; 32],
    finalizer: &[u8; 32],
    signature: &[u8],
) -> Result<Vec<Call>> {
    ensure!(key.len() == KEY, "bad key length");
    let pk: [u32; 6] = words(key);
    let (trace, signer) = calls(&pk, identity, finalizer, signature)?;
    ensure!(signer == pk && trace.len() == CALLS, "invalid signature");
    Ok(trace)
}

/// The hashes of checking a signature, and the key they lead to.
pub(crate) fn calls(
    pk: &[u32; 6],
    identity: [u8; 32],
    finalizer: &[u8; 32],
    signature: &[u8],
) -> Result<(Vec<Call>, [u32; 6])> {
    let (p, salt, nodes) = parts(signature)?;
    let key: Key = words(p);
    let salt: Key = words(salt);
    let mut trace = Vec::with_capacity(CALLS);
    let h = &mut trace;
    let name: Key = words(finalizer);
    let message = hash(h, words(&identity), &name, 0);

    let mut block = [0; 15];
    block[..8].copy_from_slice(&salt);
    block[8..14].copy_from_slice(pk);
    block[14] = SHAPE;
    let message_key = hash(h, key, &block, MESSAGE_KEY);
    let mut block = [0; 12];
    block[..4].copy_from_slice(&words::<4>(&FRAME));
    block[4..].copy_from_slice(&message);
    let inner = hash(h, message_key, &block, 0);
    let digest = hash(h, key, [inner, salt].as_flattened(), SELECTOR);

    // The first eleven 16-bit words each select a FORS leaf by their low 12
    // bits. The low 34 bits of the last 64 select the path up the hypertree.
    let mut position = ((u64::from(digest[7]) << 32) | u64::from(digest[6])) & ((1 << 34) - 1);
    // The opened leaves come first, then one sibling for every tree at a time.
    let (fors, mut rest) = nodes.split_at(16 * FORS_NODES);
    let mut roots = [[0; 4]; TREES];
    for (t, root) in roots.iter_mut().enumerate() {
        let index = u64::from((digest[t / 2] >> (16 * (t % 2))) & 0xfff);
        let at = (position << 16) | ((t as u64) << 12);
        let mut column = fors[16 * t..].chunks(16).step_by(TREES);
        let secret: Node = words(column.next().unwrap());
        let leaf = node(h, key, &secret, FORS_LEAF | at | index);
        *root = climb(h, key, leaf, (1 << TREE_HEIGHT) | index, column, FORS_NODE | at);
    }
    let base = FORS_FOLD | (position << 4);
    let mut folds = [[0; 4]; TREES.div_ceil(4)];
    for (i, group) in roots.chunks(4).enumerate() {
        folds[i] = node(h, key, group.as_flattened(), base | i as u64);
    }
    let mut x = node(h, key, folds.as_flattened(), base | folds.len() as u64);

    for (layer, height) in HEIGHTS.into_iter().enumerate() {
        let layer = layer as u64;
        let chains = CHAIN | (layer << 49) | (position << 8);
        let fold = CHAIN_FOLD | (layer << 49) | (position << 9);
        x = wots::wots(h, key, x, chains, fold, &rest[..1024]);
        let (path, after) = rest[1024..].split_at(16 * height as usize);
        rest = after;
        let tree = position >> height;
        let heap = (1 << height) | (position & ((1 << height) - 1));
        let base = TREE_NODE | (layer << 40) | (tree << height);
        x = climb(h, key, x, heap, path.chunks(16), base);
        position = tree;
    }
    debug_assert!(rest.is_empty());

    let mut block = [0; 16];
    block[..3].copy_from_slice(&words::<3>(&KEY_LABEL));
    block[3..11].copy_from_slice(&key);
    block[11..15].copy_from_slice(&x);
    block[15] = SHAPE;
    let [signer @ .., _, _] = compress(h, IV, &block, 0, PLAIN);
    Ok((trace, signer))
}
