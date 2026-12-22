//! BLINCS-128 (SLINCS-128[BLAKE3]) keys, signatures and verification, ported from the reference
//! `blincs_ref.py` of ShieldedLabs/blincs-paper and checked against its known-answer file.
//! The circuit in `lean/Quorum/Seat.lean` follows `verify` call for call.

use rayon::prelude::*;

pub const SIG_BYTES: usize = 6656;
pub const PK_BYTES: usize = 48;
pub const CHAINS: usize = 64;
/// Tree height of each hypertree layer, bottom first.
pub const LAYERS: [usize; 3] = [8, 8, 14];

const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
const MSG_PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
/// KEYED_HASH, CHUNK_START, CHUNK_END and ROOT.
const FLAGS_XOF: u32 = 0x1B;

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

#[inline(always)]
fn g(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(mx);
    s[d] = (s[d] ^ s[a]).rotate_right(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(12);
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(my);
    s[d] = (s[d] ^ s[a]).rotate_right(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(7);
}

/// The first 32 bytes of one BLAKE3 compression over a block of at most 64 bytes.
pub fn compress(cv: &[u32; 8], block: &[u8], counter: u64, flags: u32) -> [u8; 32] {
    let mut bytes = [0u8; 64];
    bytes[..block.len()].copy_from_slice(block);
    let mut m = [0u32; 16];
    for (i, w) in m.iter_mut().enumerate() {
        *w = u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
    }
    let mut s = [0u32; 16];
    s[..8].copy_from_slice(cv);
    s[8..12].copy_from_slice(&IV[..4]);
    s[12] = counter as u32;
    s[13] = (counter >> 32) as u32;
    s[14] = block.len() as u32;
    s[15] = flags;
    for r in 0..7 {
        g(&mut s, 0, 4, 8, 12, m[0], m[1]);
        g(&mut s, 1, 5, 9, 13, m[2], m[3]);
        g(&mut s, 2, 6, 10, 14, m[4], m[5]);
        g(&mut s, 3, 7, 11, 15, m[6], m[7]);
        g(&mut s, 0, 5, 10, 15, m[8], m[9]);
        g(&mut s, 1, 6, 11, 12, m[10], m[11]);
        g(&mut s, 2, 7, 8, 13, m[12], m[13]);
        g(&mut s, 3, 4, 9, 14, m[14], m[15]);
        if r < 6 {
            m = MSG_PERM.map(|p| m[p]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&(s[i] ^ s[i + 8]).to_le_bytes());
    }
    out
}

pub fn words(bytes: &[u8; 32]) -> [u32; 8] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap()))
}

/// Keyed BLAKE3 output at byte offset 64 * t, for a message of at most 64 bytes.
fn xof(key: &[u32; 8], msg: &[u8], t: u64) -> [u8; 32] {
    debug_assert!(t < 1 << 58);
    compress(key, msg, t, FLAGS_XOF)
}

fn xof16(key: &[u32; 8], msg: &[u8], t: u64) -> Node {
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

/// The digest that 64 digits encode, if they have the bucket sizes of the scheme.
pub fn digest_of(digits: &[u8; CHAINS]) -> Option<Node> {
    let mut avail: Vec<usize> = (0..CHAINS).collect();
    let mut val = 0u128;
    let mut bit = 0;
    for (d, (&count, &width)) in BUCKETS.iter().zip(&SLICES).enumerate() {
        let picks: Vec<usize> = (0..avail.len())
            .filter(|&i| usize::from(digits[avail[i]]) == d)
            .collect();
        if picks.len() != count {
            return None;
        }
        let r: u64 = picks
            .iter()
            .enumerate()
            .map(|(j, &p)| comb(p as u64, j as u64 + 1))
            .sum();
        if r >> width != 0 {
            return None;
        }
        val |= u128::from(r) << bit;
        bit += width;
        avail.retain(|&a| usize::from(digits[a]) != d);
    }
    avail
        .iter()
        .all(|&a| digits[a] == 4)
        .then(|| val.to_le_bytes())
}

fn quad_fold(p: &[u32; 8], mut nodes: Vec<Node>, t: impl Fn(u64, u64) -> u64) -> Node {
    let mut lvl = 0;
    while nodes.len() > 1 {
        nodes = nodes
            .chunks_exact(4)
            .enumerate()
            .map(|(i, four)| xof16(p, four.as_flattened(), t(lvl, i as u64)))
            .collect();
        lvl += 1;
    }
    nodes[0]
}

fn wots_secrets(sk: &[u32; 8], layer: u64, tree: u64, leaf: u64) -> impl Iterator<Item = Node> {
    (0..32).flat_map(move |pair| {
        let raw = xof(sk, &[], t_wots_prf(layer, tree, leaf, pair));
        [raw[..16].try_into().unwrap(), raw[16..].try_into().unwrap()]
    })
}

/// The public key of one WOTS leaf. With `digits`, also the signature nodes for them.
fn wots_leaf(
    sk: &[u32; 8],
    p: &[u32; 8],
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

fn wots_pk_from_sig(
    p: &[u32; 8],
    digits: &[u8; CHAINS],
    sig: &[u8],
    layer: u64,
    tree: u64,
    leaf: u64,
) -> Node {
    let ends = (0..CHAINS)
        .map(|chain| {
            let mut x: Node = sig[16 * chain..16 * chain + 16].try_into().unwrap();
            for step in 4 - u64::from(digits[chain])..4 {
                x = xof16(p, &x, t_wots_ch(layer, tree, leaf, chain as u64, step));
            }
            x
        })
        .collect();
    quad_fold(p, ends, |lvl, grp| t_wots_quad(layer, tree, leaf, lvl, grp))
}

/// Every level of a binary Merkle tree, leaves first.
fn merkle_levels(p: &[u32; 8], leaves: Vec<Node>, t: impl Fn(u64, u64) -> u64) -> Vec<Vec<Node>> {
    let mut levels = vec![leaves];
    let mut h = 1;
    while levels.last().unwrap().len() > 1 {
        let next = levels
            .last()
            .unwrap()
            .chunks_exact(2)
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

fn merkle_root(
    p: &[u32; 8],
    leaf: Node,
    mut idx: u64,
    path: &[u8],
    t: impl Fn(u64, u64) -> u64,
) -> Node {
    let mut cur = leaf;
    for (h, sib) in path.chunks_exact(16).enumerate() {
        let mut block = [0u8; 32];
        let (first, second) = if idx & 1 == 1 { (sib, &cur[..]) } else { (&cur[..], sib) };
        block[..16].copy_from_slice(first);
        block[16..].copy_from_slice(second);
        cur = xof16(p, &block, t(h as u64 + 1, idx >> 1));
        idx >>= 1;
    }
    cur
}

fn bits(bytes: &[u8; 32], start: usize, len: usize) -> u64 {
    (0..len).fold(0, |acc, i| {
        let at = start + i;
        acc | u64::from(bytes[at / 8] >> (at % 8) & 1) << i
    })
}

/// The FORS leaf indices and the hypertree index a message selects under randomizer `r`.
fn message_indices(p: &[u32; 8], r: &[u8], msg: &[u8]) -> ([u64; 16], u64) {
    let k_msg = xof(p, r, DOM_KMSG << 54);
    let d_msg = blake3::keyed_hash(&k_msg, msg);
    let digest = xof(p, d_msg.as_bytes(), DOM_HMSG_FIN << 54);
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
        let (sk_w, p_w) = (words(&sk_seed), words(&p));
        let leaves = (0..1u64 << LAYERS[2])
            .into_par_iter()
            .map(|leaf| wots_leaf(&sk_w, &p_w, 2, 0, leaf, None).0)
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

    pub fn sign(&self, msg: &[u8], opt_rand: &[u8; 32]) -> Vec<u8> {
        let (sk_w, p_w) = (words(&self.sk_seed), words(&self.p));
        let sk_prf = xof(&sk_w, &self.p, DOM_SK_PRF << 54);
        let k_salt = xof(&words(&sk_prf), opt_rand, DOM_KDF_SALT << 54);
        let r = blake3::keyed_hash(&k_salt, msg);
        let (fors, ht) = message_indices(&p_w, r.as_bytes(), msg);
        let mut sig = Vec::with_capacity(SIG_BYTES);
        sig.extend_from_slice(r.as_bytes());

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

/// What verification computes from a signature: the root it leads to, and the digits each layer's
/// WOTS signature was opened with. The circuit takes those digits as hints.
pub struct Trace {
    pub root: Node,
    pub digits: [[u8; CHAINS]; 3],
}

pub fn trace(p: &[u8; 32], msg: &[u8], sig: &[u8]) -> Trace {
    assert_eq!(sig.len(), SIG_BYTES);
    let p_w = words(p);
    let (fors, ht) = message_indices(&p_w, &sig[..32], msg);
    let roots = fors
        .iter()
        .enumerate()
        .map(|(tree, &sel)| {
            let tree = tree as u64;
            let chunk = &sig[32 + 192 * tree as usize..][..192];
            let leaf = xof16(&p_w, &chunk[..16], t_fors_leaf(ht, tree, sel));
            merkle_root(&p_w, leaf, sel, &chunk[16..], |h, node| {
                t_fors_node(ht, tree, h, node)
            })
        })
        .collect();
    let mut cur = quad_fold(&p_w, roots, |lvl, grp| t_fors_quad(ht, lvl, grp));
    let mut digits = [[0u8; CHAINS]; 3];
    let mut pos = 32 + 3072;
    let mut rem = ht;
    for (layer, &height) in LAYERS.iter().enumerate() {
        let layer64 = layer as u64;
        let (leaf, tree) = (rem & ((1 << height) - 1), rem >> height);
        digits[layer] = digits_of(&cur);
        let wots_pk =
            wots_pk_from_sig(&p_w, &digits[layer], &sig[pos..pos + 1024], layer64, tree, leaf);
        pos += 1024;
        cur = merkle_root(&p_w, wots_pk, leaf, &sig[pos..pos + 16 * height], |h, node| {
            t_ht_node(layer64, tree, h, node)
        });
        pos += 16 * height;
        rem = tree;
    }
    assert_eq!(pos, SIG_BYTES);
    Trace { root: cur, digits }
}

pub fn verify(pk: &[u8; PK_BYTES], msg: &[u8], sig: &[u8]) -> bool {
    sig.len() == SIG_BYTES && trace(pk[..32].try_into().unwrap(), msg, sig).root == pk[32..]
}
