//! Native verifier for the experimental Keccak variant of the zkpsigs signature.
//! The layout, digit encoding and addressing follow ../../blincs/src/lib.rs.
//! The new hash framing changes both the public keys and the signatures.

type Node = [u8; 16];
type Key = [u8; 32];

/// The largest input is 112 bytes, including the key and the two u64 fields.
/// Keccak-256 absorbs it and its padding in a single 136-byte rate block.
fn xof(key: &Key, msg: &[u8], counter: u64) -> Key {
    let mut input = [0; 112];
    input[..32].copy_from_slice(key);
    input[32..40].copy_from_slice(&counter.to_le_bytes());
    input[40..48].copy_from_slice(&(msg.len() as u64).to_le_bytes());
    input[48..48 + msg.len()].copy_from_slice(msg);
    keccak256::hash(&input[..48 + msg.len()])
}

fn hash(key: &Key, msg: &[u8], counter: u64) -> Node {
    xof(key, msg, counter)[..16].try_into().unwrap()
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
    let lo = u64::from_le_bytes(d[..8].try_into().unwrap());
    let hi = u64::from_le_bytes(d[8..].try_into().unwrap());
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
            let block = nodes[group * 4..][..4].as_flattened();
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
        let sibling: Node = path[16 * level..][..16].try_into().unwrap();
        let pair = if index & 1 == 0 {
            [node, sibling]
        } else {
            [sibling, node]
        };
        index >>= 1;
        let counter = base | ((level as u64 + 1) << height_shift) | index;
        let block = pair.as_flattened();
        node = hash(key, block, counter);
    }
    node
}

fn root(p: &Key, msg: &[u8; 32], sig: &[u8; 6656]) -> Node {
    let msg_key = xof(p, &sig[..32], 1 << 54);
    let digest = xof(p, &xof(&msg_key, msg, 0), 2 << 54);
    let ht = u64::from(u32::from_le_bytes(digest[22..26].try_into().unwrap()) & 0x3fff_ffff);

    let mut roots = [[0; 16]; 16];
    for (tree, root) in roots.iter_mut().enumerate() {
        let bit = 11 * tree;
        let window = u32::from_le_bytes(digest[bit / 8..][..4].try_into().unwrap());
        let index = u64::from((window >> (bit % 8)) & 0x7ff);
        let chunk = &sig[32 + 192 * tree..][..192];
        let tree = tree as u64;
        let ctr = (5 << 54) | (ht << 15) | (tree << 11) | index;
        let leaf = hash(p, &chunk[..16], ctr);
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
        let mut ends = [[0; 16]; 64];
        // Fixed bucket sizes give exactly 89 chain hashes per layer.
        for (chain, digit) in digits(node).into_iter().enumerate() {
            let mut x: Node = sig[pos..][..16].try_into().unwrap();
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
    debug_assert_eq!(pos, 6656);
    node
}

/// Verify a single signature over the 32-byte vote message, without allocation.
pub fn verify(pk: &[u8; 48], msg: &[u8; 32], sig: &[u8; 6656]) -> bool {
    root(pk[..32].try_into().unwrap(), msg, sig) == pk[32..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_use_explicit_little_endian_lengths_without_zero_padding() {
        let key = [0x73; 32];
        let counter = 0x0123_4567_89ab_cdef;
        for n in [0, 16, 32, 48, 64] {
            let msg = vec![0xa3; n];
            let mut encoded = key.to_vec();
            encoded.extend([0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
            encoded.extend([n as u8, 0, 0, 0, 0, 0, 0, 0]);
            encoded.extend(&msg);
            assert_eq!(keccak256::permutations(encoded.len()), 1);
            assert_eq!(xof(&key, &msg, counter), keccak256::hash(&encoded));
        }
    }

    #[test]
    fn rejects_blake3_vector() {
        let mut pk = [0u8; 48];
        pk[..32].copy_from_slice(&core::array::from_fn::<_, 32, _>(|i| 0xa0 + i as u8));
        pk[32..].copy_from_slice(&[
            0x6f, 0x0a, 0x0d, 0xa6, 0xf4, 0x08, 0xa0, 0x13, 0x22, 0x0a, 0xb7, 0xbb, 0xba, 0x9c,
            0x00, 0xbb,
        ]);
        let msg = core::array::from_fn(|i| i as u8);
        assert!(!verify(
            &pk,
            &msg,
            include_bytes!("../../blincs/tests/vote.sig")
        ));
    }
}
