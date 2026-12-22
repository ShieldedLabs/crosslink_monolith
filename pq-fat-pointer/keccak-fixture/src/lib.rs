//! Benchmark-only Keccak-256 variant of the BLINCS-128 signer.
//! Derived from crosslink_zkp_epoch/src/blincs.rs, with a new hash function.
use rayon::prelude::*;
pub const SIG_BYTES: usize = 6656;
pub const PK_BYTES: usize = 48;
pub const CHAINS: usize = 64;
pub const LAYERS: [usize; 3] = [8, 8, 14];

const DOM_KMSG: u64 = 0x1;
const DOM_HMSG_FIN: u64 = 0x2;
const DOM_KDF_SALT: u64 = 0x3;
const DOM_FORS_PRF: u64 = 0x4;
const DOM_FORS_LEAF: u64 = 0x5;
const DOM_FORS_NODE: u64 = 0x6;
const DOM_FORS_QUAD: u64 = 0x7;
const DOM_WOTS_PRF: u64 = 0x8;
const DOM_WOTS_CH: u64 = 0x9;
const DOM_WOTS_QUAD: u64 = 0xA;
const DOM_HT_NODE: u64 = 0xB;
const DOM_SK_PRF: u64 = 0xC;

const BUCKETS: [usize; 5] = [23, 14, 12, 9, 6];
const SLICES: [u32; 4] = [57, 35, 24, 12];

type Node = [u8; 16];

pub fn vote_message(identity: &[u8; 32], pk: &[u8; 48]) -> [u8; 32] {
    xof(identity, pk, 0)
}

fn frame(out: &mut [u8], key: &[u8; 32], msg: &[u8], t: u64) {
    out[..32].copy_from_slice(key);
    out[32..40].copy_from_slice(&t.to_le_bytes());
    out[40..48].copy_from_slice(&(msg.len() as u64).to_le_bytes());
    out[48..].copy_from_slice(msg);
}

fn xof(key: &[u8; 32], msg: &[u8], t: u64) -> [u8; 32] {
    let mut block = [0; 112];
    let buf = &mut block[..48 + msg.len()];
    frame(buf, key, msg, t);
    keccak256::hash(buf)
}

// The top tree accounts for over five million permutations per key.
// Batch independent chains to use the pinned Keccak library's vector path.
fn top_leaf(sk: &[u8; 32], p: &[u8; 32], leaf: u64) -> Node {
    let mut inputs = [[0u8; 48]; 32];
    for (pair, buf) in inputs.iter_mut().enumerate() {
        frame(buf, sk, &[], t_wots_prf(2, 0, leaf, pair as u64));
    }
    let mut nodes = [[0u8; 16]; 64];
    keccak256::hash_many(inputs.as_flattened(), 48, nodes.as_flattened_mut());
    let mut blocks = [[0u8; 64]; 64];
    let mut output = [[0u8; 32]; 64];
    for step in 0..4 {
        for i in 0..64 {
            frame(
                &mut blocks[i],
                p,
                &nodes[i],
                t_wots_ch(2, 0, leaf, i as u64, step),
            );
        }
        keccak256::hash_many(blocks.as_flattened(), 64, output.as_flattened_mut());
        for i in 0..64 {
            nodes[i].copy_from_slice(&output[i][..16]);
        }
    }
    let mut quads = [[0u8; 112]; 16];
    for (level, n) in [16, 4, 1].into_iter().enumerate() {
        for i in 0..n {
            frame(
                &mut quads[i],
                p,
                nodes[4 * i..4 * i + 4].as_flattened(),
                t_wots_quad(2, 0, leaf, level as u64, i as u64),
            );
        }
        keccak256::hash_many(
            quads[..n].as_flattened(),
            112,
            output[..n].as_flattened_mut(),
        );
        for i in 0..n {
            nodes[i].copy_from_slice(&output[i][..16]);
        }
    }
    nodes[0]
}

fn xof16(key: &[u8; 32], msg: &[u8], t: u64) -> Node {
    xof(key, msg, t)[..16].try_into().unwrap()
}

fn t_fors_prf(ht: u64, tree: u64, pair: u64) -> u64 {
    DOM_FORS_PRF << 54 | ht << 14 | tree << 10 | pair
}
fn t_fors_leaf(ht: u64, tree: u64, leaf: u64) -> u64 {
    DOM_FORS_LEAF << 54 | ht << 15 | tree << 11 | leaf
}
fn t_fors_node(ht: u64, tree: u64, h: u64, node: u64) -> u64 {
    DOM_FORS_NODE << 54 | ht << 19 | tree << 15 | h << 11 | node
}
fn t_fors_quad(ht: u64, lvl: u64, grp: u64) -> u64 {
    DOM_FORS_QUAD << 54 | ht << 4 | lvl << 2 | grp
}
fn t_wots_prf(layer: u64, tree: u64, leaf: u64, pair: u64) -> u64 {
    DOM_WOTS_PRF << 54 | layer << 41 | tree << 19 | leaf << 5 | pair
}
fn t_wots_ch(layer: u64, tree: u64, leaf: u64, chain: u64, step: u64) -> u64 {
    DOM_WOTS_CH << 54 | layer << 44 | tree << 22 | leaf << 8 | chain << 2 | step
}
fn t_wots_quad(layer: u64, tree: u64, leaf: u64, lvl: u64, grp: u64) -> u64 {
    DOM_WOTS_QUAD << 54 | layer << 42 | tree << 20 | leaf << 6 | lvl << 4 | grp
}
fn t_ht_node(layer: u64, tree: u64, h: u64, node: u64) -> u64 {
    DOM_HT_NODE << 54 | layer << 40 | tree << 18 | h << 14 | node
}

fn comb(n: u64, k: u64) -> u64 {
    if k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut res = 1u128;
    for i in 1..=k {
        res = res * u128::from(n - k + i) / u128::from(i);
    }
    res as u64
}

/// The `k` positions below `n`, increasing, whose rank in the combinatorial number system is `r`.
fn unrank_comb(n: usize, k: usize, mut r: u64) -> Vec<usize> {
    assert!(r < comb(n as u64, k as u64));
    let mut p = vec![0usize; k];
    let mut top = n as u64 - 1;
    for j in (0..k).rev() {
        let m = j as u64 + 1;
        let mut x = top;
        let mut c = comb(x, m);
        while c > r {
            c = (u128::from(c) * u128::from(x - m) / u128::from(x)) as u64;
            x -= 1;
        }
        p[j] = x as usize;
        r -= c;
        top = x.wrapping_sub(1);
    }
    assert_eq!(r, 0);
    p
}

/// The 64 digits, each 0 to 4, that a 16-byte digest selects.
pub fn digits_of(digest: &Node) -> [u8; CHAINS] {
    let val = u128::from_le_bytes(*digest);
    let mut digits = [4u8; CHAINS];
    let mut avail: Vec<usize> = (0..CHAINS).collect();
    let mut bit = 0;
    for (d, (&count, &width)) in BUCKETS.iter().zip(&SLICES).enumerate() {
        let r = ((val >> bit) & ((1u128 << width) - 1)) as u64;
        bit += width;
        let picks = unrank_comb(avail.len(), count, r);
        for &pick in &picks {
            digits[avail[pick]] = d as u8;
        }
        let mut next = 0;
        avail = avail
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let keep = picks.get(next) != Some(i);
                next += usize::from(!keep);
                keep
            })
            .map(|(_, &a)| a)
            .collect();
    }
    digits
}

fn quad_fold(p: &[u8; 32], mut nodes: Vec<Node>, t: impl Fn(u64, u64) -> u64) -> Node {
    let mut lvl = 0;
    while nodes.len() > 1 {
        nodes = nodes
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, four)| xof16(p, four.as_flattened(), t(lvl, i as u64)))
            .collect();
        lvl += 1;
    }
    nodes[0]
}

fn wots_secrets(sk: &[u8; 32], layer: u64, tree: u64, leaf: u64) -> impl Iterator<Item = Node> {
    (0..32).flat_map(move |pair| {
        let raw = xof(sk, &[], t_wots_prf(layer, tree, leaf, pair));
        [raw[..16].try_into().unwrap(), raw[16..].try_into().unwrap()]
    })
}

/// The public key of one WOTS leaf. With `digits`, also the signature nodes for them.
fn wots_leaf(
    sk: &[u8; 32],
    p: &[u8; 32],
    layer: u64,
    tree: u64,
    leaf: u64,
    digits: Option<&[u8; CHAINS]>,
) -> (Node, Vec<u8>) {
    let mut sig = Vec::new();
    let ends = wots_secrets(sk, layer, tree, leaf)
        .enumerate()
        .map(|(chain, mut x)| {
            let cut = digits.map(|v| 4 - u64::from(v[chain]));
            for step in 0..4 {
                if cut == Some(step) {
                    sig.extend_from_slice(&x);
                }
                x = xof16(p, &x, t_wots_ch(layer, tree, leaf, chain as u64, step));
            }
            if cut == Some(4) {
                sig.extend_from_slice(&x);
            }
            x
        })
        .collect();
    let pk = quad_fold(p, ends, |lvl, grp| t_wots_quad(layer, tree, leaf, lvl, grp));
    (pk, sig)
}

/// Every level of a binary Merkle tree, leaves first.
fn merkle_levels(p: &[u8; 32], leaves: Vec<Node>, t: impl Fn(u64, u64) -> u64) -> Vec<Vec<Node>> {
    let mut levels = vec![leaves];
    let mut h = 1;
    while levels.last().unwrap().len() > 1 {
        let next = levels
            .last()
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .map(|(i, pair)| xof16(p, pair.as_flattened(), t(h, i as u64)))
            .collect();
        levels.push(next);
        h += 1;
    }
    levels
}

fn auth_path(levels: &[Vec<Node>], mut idx: usize, out: &mut Vec<u8>) {
    for level in &levels[..levels.len() - 1] {
        out.extend_from_slice(&level[idx ^ 1]);
        idx >>= 1;
    }
}

fn bits(bytes: &[u8; 32], start: usize, len: usize) -> u64 {
    (0..len).fold(0, |acc, i| {
        let at = start + i;
        acc | u64::from(bytes[at / 8] >> (at % 8) & 1) << i
    })
}

/// The FORS leaf indices and the hypertree index a message selects under randomizer `r`.
fn message_indices(p: &[u8; 32], r: &[u8], msg: &[u8]) -> ([u64; 16], u64) {
    let k_msg = xof(p, r, DOM_KMSG << 54);
    let d_msg = xof(&k_msg, msg, 0);
    let digest = xof(p, &d_msg, DOM_HMSG_FIN << 54);
    (
        std::array::from_fn(|i| bits(&digest, 11 * i, 11)),
        bits(&digest, 176, 30),
    )
}

pub struct SigningKey {
    sk_seed: [u8; 32],
    p: [u8; 32],
    top: Vec<Vec<Node>>,
}

impl SigningKey {
    /// Derives the key of a 64-byte seed: about five million compressions for the top tree.
    pub fn from_seed(seed: &[u8; 64]) -> Self {
        let sk_seed: [u8; 32] = seed[..32].try_into().unwrap();
        let p: [u8; 32] = seed[32..].try_into().unwrap();
        let (sk_w, p_w) = (sk_seed, p);
        let leaves = (0..1u64 << LAYERS[2])
            .into_par_iter()
            .map(|leaf| top_leaf(&sk_w, &p_w, leaf))
            .collect();
        let top = merkle_levels(&p_w, leaves, |h, node| t_ht_node(2, 0, h, node));
        Self { sk_seed, p, top }
    }

    pub fn public(&self) -> [u8; PK_BYTES] {
        let mut pk = [0u8; PK_BYTES];
        pk[..32].copy_from_slice(&self.p);
        pk[32..].copy_from_slice(&self.top.last().unwrap()[0]);
        pk
    }

    pub fn sign(&self, msg: &[u8; 32], opt_rand: &[u8; 32]) -> Vec<u8> {
        let (sk_w, p_w) = (self.sk_seed, self.p);
        let sk_prf = xof(&sk_w, &self.p, DOM_SK_PRF << 54);
        let k_salt = xof(&sk_prf, opt_rand, DOM_KDF_SALT << 54);
        let r = xof(&k_salt, msg, 0);
        let (fors, ht) = message_indices(&p_w, &r, msg);
        let mut sig = Vec::with_capacity(SIG_BYTES);
        sig.extend_from_slice(&r);

        let mut roots = Vec::with_capacity(16);
        for (tree, &sel) in fors.iter().enumerate() {
            let tree = tree as u64;
            let secrets: Vec<Node> = (0..1024)
                .flat_map(|pair| {
                    let raw = xof(&sk_w, &[], t_fors_prf(ht, tree, pair));
                    [raw[..16].try_into().unwrap(), raw[16..].try_into().unwrap()]
                })
                .collect();
            let leaves = secrets
                .iter()
                .enumerate()
                .map(|(i, s)| xof16(&p_w, s, t_fors_leaf(ht, tree, i as u64)))
                .collect();
            let levels = merkle_levels(&p_w, leaves, |h, node| t_fors_node(ht, tree, h, node));
            sig.extend_from_slice(&secrets[sel as usize]);
            auth_path(&levels, sel as usize, &mut sig);
            roots.push(levels.last().unwrap()[0]);
        }
        let mut cur = quad_fold(&p_w, roots, |lvl, grp| t_fors_quad(ht, lvl, grp));

        let mut rem = ht;
        for (layer, &height) in LAYERS.iter().enumerate() {
            let layer64 = layer as u64;
            let (leaf, tree) = (rem & ((1 << height) - 1), rem >> height);
            let digits = digits_of(&cur);
            if layer == 2 {
                sig.extend(wots_leaf(&sk_w, &p_w, layer64, tree, leaf, Some(&digits)).1);
                auth_path(&self.top, leaf as usize, &mut sig);
                cur = self.top.last().unwrap()[0];
            } else {
                let mut wots_sig = Vec::new();
                let leaves = (0..1u64 << height)
                    .map(|i| {
                        let hint = (i == leaf).then_some(&digits);
                        let (pk, s) = wots_leaf(&sk_w, &p_w, layer64, tree, i, hint);
                        if i == leaf {
                            wots_sig = s;
                        }
                        pk
                    })
                    .collect();
                let levels =
                    merkle_levels(&p_w, leaves, |h, node| t_ht_node(layer64, tree, h, node));
                sig.extend(wots_sig);
                auth_path(&levels, leaf as usize, &mut sig);
                cur = levels.last().unwrap()[0];
            }
            rem = tree;
        }
        assert_eq!(sig.len(), SIG_BYTES);
        sig
    }
}

mod verify;
pub use verify::verify;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batched_top_leaf_matches_scalar() {
        for i in [0, 1, 654, (1 << 14) - 1] {
            let (s, p) = ([11; 32], [13; 32]);
            assert_eq!(top_leaf(&s, &p, i), wots_leaf(&s, &p, 2, 0, i, None).0);
        }
    }

    #[test]
    fn signature_binds_both_vote_and_key() {
        let sk = SigningKey::from_seed(&[17; 64]);
        let mut pk = sk.public();
        let message = vote_message(&[42; 32], &pk);
        let mut sig: [u8; SIG_BYTES] = sk.sign(&message, &[0; 32]).try_into().unwrap();
        assert!(verify(&pk, &message, &sig));
        assert!(!verify(&pk, &vote_message(&[41; 32], &pk), &sig));
        for i in [0, 32, 2048, 3104, 4256, 5408, 6655] {
            sig[i] ^= 1;
            assert!(!verify(&pk, &message, &sig));
            sig[i] ^= 1;
        }
        pk[47] ^= 1;
        assert!(!verify(&pk, &message, &sig));
    }
}
