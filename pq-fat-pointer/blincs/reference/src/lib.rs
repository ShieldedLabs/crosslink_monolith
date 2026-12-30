//! BLINCS keys, signatures and verification for every shape, written plainly and checked against
//! the oracle and vectors of servil-software-factory/blincs at 226c9583. [`trace`] also lists
//! the hashes of a verification, which are the rows of a proof.

use rayon::prelude::*;

mod fixture;
pub use fixture::Fixture;

pub const KEY_BYTES: usize = 24;
pub const HEADER_BYTES: usize = 68;
pub const CHAINS: usize = 64;
pub const TREES: usize = 11;
pub const TREE_HEIGHT: usize = 12;
/// The layers of a finalizer's key, bottom first.
pub const VOTE_SHAPE: [u8; 2] = [14, 20];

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
/// CHUNK_START, CHUNK_END and ROOT.
const PLAIN: u32 = 0x0B;
/// The same with KEYED_HASH.
const KEYED: u32 = 0x1B;

const BUCKETS: [usize; 5] = [23, 14, 12, 9, 6];
const SLICES: [u32; 4] = [57, 35, 24, 12];

pub type Node = [u8; 16];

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

fn block_words(block: &[u8]) -> [u32; 16] {
    let mut bytes = [0; 64];
    bytes[..block.len()].copy_from_slice(block);
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

/// The first 32 bytes of one BLAKE3 compression over a block of at most 64 bytes.
pub fn compress(cv: &[u32; 8], block: &[u8], counter: u64, flags: u32) -> [u8; 32] {
    let mut m = block_words(block);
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
        out[4 * i..][..4].copy_from_slice(&(s[i] ^ s[i + 8]).to_le_bytes());
    }
    out
}

pub fn words(bytes: &[u8; 32]) -> [u32; 8] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

fn node(key: &[u32; 8], block: &[u8], counter: u64) -> Node {
    compress(key, block, counter, KEYED)[..16]
        .try_into()
        .unwrap()
}

fn public_key(p: &[u8], root: &Node, shape: &[u8; 4]) -> [u8; KEY_BYTES] {
    compress(&IV, &key_block(p, root, shape), 0, PLAIN)[..KEY_BYTES]
        .try_into()
        .unwrap()
}

fn key_block(p: &[u8], root: &Node, shape: &[u8; 4]) -> Vec<u8> {
    [&b"BLINCS-VK-v1"[..], p, root, shape].concat()
}

/// The counters. A position above 2^40 puts its six top bits at the top of the counter.
mod at {
    fn split(x: u64) -> u64 {
        (x >> 40) << 58
    }
    fn low(x: u64) -> u64 {
        x & ((1 << 40) - 1)
    }
    fn role(n: u64) -> u64 {
        1 << 54 | n << 51
    }
    pub fn chain(layer: u64, pos: u64, chain: u64, step: u64) -> u64 {
        split(pos) | role(0) | layer << 49 | low(pos) << 8 | chain << 2 | step
    }
    pub fn chain_secret(layer: u64, pos: u64, pair: u64) -> u64 {
        split(pos) | role(1) | layer << 49 | low(pos) << 5 | pair
    }
    pub fn chain_fold(layer: u64, pos: u64, i: u64) -> u64 {
        split(pos) | role(2) | layer << 49 | low(pos) << 9 | i
    }
    pub fn fors_fold(j: u64, i: u64) -> u64 {
        split(j) | role(3) | low(j) << 4 | i
    }
    /// `heap` is 1 at the root of a tree of `height`, and `2 * heap` and `2 * heap + 1` below it.
    pub fn tree_node(layer: u64, tree: u64, height: u8, heap: u64) -> u64 {
        let q = tree << height | heap;
        split(q) | role(4) | layer << 40 | low(q)
    }
    pub fn one(domain: u64, tag: u64) -> u64 {
        role(5) | domain << 47 | tag
    }
    pub fn fors(kind: u64, j: u64, tree: u64, i: u64) -> u64 {
        split(j) | kind << 56 | low(j) << 16 | tree << 12 | i
    }
    pub const SECRET: u64 = 1;
    pub const LEAF: u64 = 2;
    pub const NODE: u64 = 3;
}

/// The heights of a signature's one to four layers, bottom first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    heights: [u8; 4],
    layers: usize,
}

impl Shape {
    pub fn new(heights: &[u8]) -> Option<Self> {
        let total: u32 = heights.iter().map(|&h| u32::from(h)).sum();
        let valid = (1..=4).contains(&heights.len())
            && heights.iter().all(|h| (1..=40).contains(h))
            && (8..=46).contains(&total);
        if !valid {
            return None;
        }
        let mut all = [0; 4];
        all[..heights.len()].copy_from_slice(heights);
        Some(Self {
            heights: all,
            layers: heights.len(),
        })
    }

    pub fn from_bytes(bytes: [u8; 4]) -> Option<Self> {
        let v = u32::from_le_bytes(bytes);
        let heights: [u8; 4] = std::array::from_fn(|i| ((v >> (2 + 6 * i)) & 0x3f) as u8);
        let shape = Self::new(&heights[..(v & 3) as usize + 1])?;
        (shape.to_bytes() == bytes).then_some(shape)
    }

    pub fn to_bytes(self) -> [u8; 4] {
        let heights =
            (self.heights.iter().enumerate()).fold(0, |v, (i, &h)| v | u32::from(h) << (2 + 6 * i));
        (1 << 27 | heights | (self.layers as u32 - 1)).to_le_bytes()
    }

    pub fn heights(&self) -> &[u8] {
        &self.heights[..self.layers]
    }

    fn total(&self) -> usize {
        self.heights().iter().map(|&h| usize::from(h)).sum()
    }

    pub fn signature_bytes(&self) -> usize {
        HEADER_BYTES + 16 * (TREES * (1 + TREE_HEIGHT) + CHAINS * self.layers + self.total())
    }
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
        while comb(x, m) > r {
            x -= 1;
        }
        p[j] = x as usize;
        r -= comb(x, m);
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
        for pick in unrank_comb(avail.len(), count, r) {
            digits[avail[pick]] = d as u8;
        }
        avail.retain(|&a| digits[a] == 4);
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
        let r: u64 = (picks.iter().enumerate())
            .map(|(j, &p)| comb(p as u64, j as u64 + 1))
            .sum();
        if r >> width != 0 {
            return None;
        }
        val |= u128::from(r) << bit;
        bit += width;
        avail.retain(|&a| usize::from(digits[a]) != d);
    }
    (avail.iter().all(|&a| digits[a] == 4)).then(|| val.to_le_bytes())
}

/// One hash of a verification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    pub key: [u32; 8],
    pub block: [u32; 16],
    pub counter: u64,
    pub len: u32,
    pub flags: u32,
    pub out: [u8; 32],
}

/// What a verification computes.
pub struct Trace {
    pub valid: bool,
    /// The key the signature leads to.
    pub key: [u8; KEY_BYTES],
    /// The top root, which the key commits to.
    pub root: Node,
    /// The FORS leaf opened in each tree.
    pub leaves: [u16; TREES],
    /// The bottom leaf of the hypertree.
    pub position: u64,
    /// The node each layer signs.
    pub signed: Vec<Node>,
    /// Every hash, in this order: the message key, the message, the selector; for each FORS tree
    /// its leaf and then its path from the bottom; four FORS folds; for each layer its 89 chain
    /// steps, chain by chain, 21 chain folds and its path from the bottom; the key. The message
    /// takes one hash when it, its context and two bytes fit in 64; a longer one is left out.
    pub calls: Vec<Call>,
}

struct Recorder {
    key: [u32; 8],
    calls: Vec<Call>,
}

impl Recorder {
    fn full(&mut self, key: &[u32; 8], block: &[u8], counter: u64, flags: u32) -> [u8; 32] {
        let out = compress(key, block, counter, flags);
        self.calls.push(Call {
            key: *key,
            block: block_words(block),
            counter,
            len: block.len() as u32,
            flags,
            out,
        });
        out
    }

    fn node(&mut self, block: &[u8], counter: u64) -> Node {
        let key = self.key;
        self.full(&key, block, counter, KEYED)[..16]
            .try_into()
            .unwrap()
    }

    /// The root over the leaf at `heap`, whose siblings are `path`.
    fn climb<'a>(
        &mut self,
        mut node: Node,
        mut heap: u64,
        path: impl Iterator<Item = &'a [u8]>,
        counter: impl Fn(u64) -> u64,
    ) -> Node {
        for sibling in path {
            let pair = match heap & 1 {
                0 => [&node[..], sibling].concat(),
                _ => [sibling, &node[..]].concat(),
            };
            heap >>= 1;
            node = self.node(&pair, counter(heap));
        }
        assert_eq!(heap, 1);
        node
    }
}

fn framed(ctx: &[u8], msg: &[u8]) -> Vec<u8> {
    let len = u8::try_from(ctx.len()).expect("a context has at most 255 bytes");
    [&[0, len][..], ctx, msg].concat()
}

fn selector(digest: &[u8; 32], shape: &Shape) -> ([u16; TREES], u64) {
    let leaves =
        std::array::from_fn(|i| u16::from_le_bytes([digest[2 * i], digest[2 * i + 1]]) & 0xfff);
    let position = u64::from_le_bytes(digest[24..].try_into().unwrap());
    (leaves, position & ((1 << shape.total()) - 1))
}

/// The hashes of checking `sig`, or nothing if its shape or length is wrong.
pub fn trace(vk: &[u8; KEY_BYTES], ctx: &[u8], msg: &[u8], sig: &[u8]) -> Option<Trace> {
    let shape_bytes: [u8; 4] = sig.get(..4)?.try_into().unwrap();
    let shape = Shape::from_bytes(shape_bytes)?;
    if sig.len() != shape.signature_bytes() || ctx.len() > 255 {
        return None;
    }
    let (p, r) = (&sig[4..36], &sig[36..68]);
    let key = words(p.try_into().unwrap());
    let mut t = Recorder { key, calls: vec![] };

    let block = [r, vk, &shape_bytes].concat();
    let msg_key = t.full(&key, &block, at::one(0xc, 0), KEYED);
    let message = framed(ctx, msg);
    let inner = match message.len() {
        ..=64 => t.full(&words(&msg_key), &message, 0, KEYED),
        _ => *blake3::keyed_hash(&msg_key, &message).as_bytes(),
    };
    let digest = t.full(&key, &[&inner[..], r].concat(), at::one(1, 0), KEYED);
    let (leaves, position) = selector(&digest, &shape);

    let nodes: Vec<&[u8]> = sig[HEADER_BYTES..].chunks(16).collect();
    let (fors, mut rest) = nodes.split_at(TREES * (1 + TREE_HEIGHT));
    let roots: Vec<Node> = (0..TREES)
        .map(|i| {
            let (tree, leaf) = (i as u64, u64::from(leaves[i]));
            let start = t.node(fors[i], at::fors(at::LEAF, position, tree, leaf));
            let path = fors[TREES + i..].iter().step_by(TREES).copied();
            t.climb(start, 1 << TREE_HEIGHT | leaf, path, |heap| {
                at::fors(at::NODE, position, tree, heap)
            })
        })
        .collect();
    let folds: Vec<Node> = (roots.chunks(4).enumerate())
        .map(|(i, four)| t.node(four.as_flattened(), at::fors_fold(position, i as u64)))
        .collect();
    let mut root = t.node(folds.as_flattened(), at::fors_fold(position, 3));

    let mut signed = vec![];
    let mut pos = position;
    for (layer, &height) in shape.heights().iter().enumerate() {
        let layer = layer as u64;
        signed.push(root);
        let mut ends = vec![];
        for (chain, digit) in digits_of(&root).into_iter().enumerate() {
            let mut x: Node = rest[chain].try_into().unwrap();
            for step in 4 - u64::from(digit)..4 {
                x = t.node(&x, at::chain(layer, pos, chain as u64, step));
            }
            ends.push(x);
        }
        let mut i = 0;
        while ends.len() > 1 {
            ends = (ends.chunks(4))
                .map(|four| {
                    i += 1;
                    t.node(four.as_flattened(), at::chain_fold(layer, pos, i - 1))
                })
                .collect();
        }
        let tree = pos >> height;
        let leaf = pos - (tree << height);
        let path = rest[CHAINS..][..usize::from(height)].iter().copied();
        root = t.climb(ends[0], 1 << height | leaf, path, |heap| {
            at::tree_node(layer, tree, height, heap)
        });
        rest = &rest[CHAINS + usize::from(height)..];
        pos = tree;
    }
    let block = key_block(p, &root, &shape_bytes);
    let key: [u8; KEY_BYTES] = t.full(&IV, &block, 0, PLAIN)[..KEY_BYTES]
        .try_into()
        .unwrap();
    Some(Trace {
        valid: key == *vk,
        key,
        root,
        leaves,
        position,
        signed,
        calls: t.calls,
    })
}

pub fn verify(vk: &[u8; KEY_BYTES], ctx: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    trace(vk, ctx, msg, sig).is_some_and(|t| t.valid)
}

/// The keys a seed gives for a shape.
struct Secrets {
    shape: Shape,
    p: [u8; 32],
    p_words: [u32; 8],
    tree: [u32; 8],
    salt: [u32; 8],
}

impl Secrets {
    fn new(seed: &[u8; 32], shape: Shape) -> Self {
        let seed = words(seed);
        let bytes = shape.to_bytes();
        let p = compress(&seed, &bytes, at::one(0xe, 4), KEYED);
        let bound = [&p[..], &bytes].concat();
        Self {
            shape,
            p,
            p_words: words(&p),
            tree: words(&compress(&seed, &bound, at::one(0xe, 1), KEYED)),
            salt: words(&compress(&seed, &bound, at::one(0xe, 0), KEYED)),
        }
    }

    fn public(&self, root: &Node) -> [u8; KEY_BYTES] {
        public_key(&self.p, root, &self.shape.to_bytes())
    }

    fn salt(&self, opt_rand: &[u8; 32], message: &[u8]) -> [u8; 32] {
        let inner = compress(&self.salt, opt_rand, at::one(3, 0), KEYED);
        let digest = blake3::keyed_hash(&inner, &[&[0; 8], message].concat());
        let block = [&digest.as_bytes()[..], opt_rand].concat();
        compress(&self.salt, &block, at::one(2, 0), KEYED)
    }

    fn select(&self, vk: &[u8; KEY_BYTES], r: &[u8; 32], message: &[u8]) -> ([u16; TREES], u64) {
        let block = [&r[..], vk, &self.shape.to_bytes()].concat();
        let msg_key = compress(&self.p_words, &block, at::one(0xc, 0), KEYED);
        let inner = blake3::keyed_hash(&msg_key, message);
        let block = [&inner.as_bytes()[..], r].concat();
        let digest = compress(&self.p_words, &block, at::one(1, 0), KEYED);
        selector(&digest, &self.shape)
    }

    fn pair(&self, counter: u64) -> [Node; 2] {
        let raw = compress(&self.tree, &[], counter, KEYED);
        [raw[..16].try_into().unwrap(), raw[16..].try_into().unwrap()]
    }

    /// A one-time key's public node, and what it reveals to sign `digits`.
    fn one_time(&self, layer: u64, pos: u64, digits: &[u8; CHAINS]) -> (Node, Vec<Node>) {
        let mut opened = Vec::with_capacity(CHAINS);
        let mut nodes = [[0; 16]; CHAINS];
        for (chain, end) in nodes.iter_mut().enumerate() {
            let pair = self.pair(at::chain_secret(layer, pos, chain as u64 / 2));
            let mut x = pair[chain % 2];
            for step in 0..4 {
                if step == 4 - u64::from(digits[chain]) {
                    opened.push(x);
                }
                x = node(&self.p_words, &x, at::chain(layer, pos, chain as u64, step));
            }
            if digits[chain] == 0 {
                opened.push(x);
            }
            *end = x;
        }
        let mut len = CHAINS / 4;
        let mut i = 0;
        while len > 0 {
            for group in 0..len {
                let counter = at::chain_fold(layer, pos, i);
                let four = nodes[4 * group..][..4].as_flattened();
                nodes[group] = node(&self.p_words, four, counter);
                i += 1;
            }
            len /= 4;
        }
        (nodes[0], opened)
    }

    /// The nodes of the tree over `leaves`, leaves first, whose root is at `top` in the heap.
    fn tree(&self, leaves: Vec<Node>, top: u64, counter: impl Fn(u64) -> u64) -> Vec<Vec<Node>> {
        let mut levels = vec![leaves];
        while levels.last().unwrap().len() > 1 {
            let below = levels.last().unwrap();
            let first = top * below.len() as u64 / 2;
            let level = (below.chunks(2).zip(first..))
                .map(|(pair, heap)| node(&self.p_words, pair.as_flattened(), counter(heap)))
                .collect();
            levels.push(level);
        }
        levels
    }

    fn fold_roots(&self, position: u64, roots: &[Node]) -> Node {
        let folds: Vec<Node> = (roots.chunks(4).enumerate())
            .map(|(i, four)| {
                let counter = at::fors_fold(position, i as u64);
                node(&self.p_words, four.as_flattened(), counter)
            })
            .collect();
        let counter = at::fors_fold(position, 3);
        node(&self.p_words, folds.as_flattened(), counter)
    }

    /// Puts the parts of a signature in their order. `fors` holds each tree's secret and path.
    fn assemble(&self, r: &[u8; 32], fors: &[Vec<Node>], layers: &[Node]) -> Vec<u8> {
        let mut sig = [&self.shape.to_bytes()[..], &self.p, r].concat();
        for level in 0..=TREE_HEIGHT {
            for tree in fors {
                sig.extend(tree[level]);
            }
        }
        sig.extend(layers.as_flattened());
        assert_eq!(sig.len(), self.shape.signature_bytes());
        sig
    }
}

fn path(levels: &[Vec<Node>], mut leaf: usize) -> Vec<Node> {
    (levels[..levels.len() - 1].iter())
        .map(|level| {
            let sibling = level[leaf ^ 1];
            leaf >>= 1;
            sibling
        })
        .collect()
}

/// A key that holds its whole top tree, so a signature builds only the layers below it.
pub struct SigningKey {
    secrets: Secrets,
    public: [u8; KEY_BYTES],
    top: Vec<Vec<Node>>,
}

impl SigningKey {
    /// Hashes every leaf of the top layer: 325 million hashes for [`VOTE_SHAPE`].
    pub fn from_seed(seed: &[u8; 32], shape: Shape) -> Self {
        let secrets = Secrets::new(seed, shape);
        let top = Self::layer(&secrets, shape.layers - 1, 0);
        let public = secrets.public(&top.last().unwrap()[0]);
        Self {
            secrets,
            public,
            top,
        }
    }

    pub fn public(&self) -> [u8; KEY_BYTES] {
        self.public
    }

    fn layer(secrets: &Secrets, layer: usize, tree: u64) -> Vec<Vec<Node>> {
        let height = secrets.shape.heights[layer];
        let layer = layer as u64;
        let leaves = (0..1usize << height)
            .into_par_iter()
            .map(|leaf| {
                let pos = tree << height | leaf as u64;
                secrets.one_time(layer, pos, &[0; CHAINS]).0
            })
            .collect();
        secrets.tree(leaves, 1, |heap| at::tree_node(layer, tree, height, heap))
    }

    pub fn sign(&self, ctx: &[u8], msg: &[u8], opt_rand: &[u8; 32]) -> Vec<u8> {
        let s = &self.secrets;
        let message = framed(ctx, msg);
        let r = s.salt(opt_rand, &message);
        let (chosen, position) = s.select(&self.public, &r, &message);

        let (fors, roots): (Vec<Vec<Node>>, Vec<Node>) = (chosen.into_par_iter().enumerate())
            .map(|(tree, leaf)| {
                let (tree, leaf) = (tree as u64, usize::from(leaf));
                let secrets: Vec<Node> = (0..1 << (TREE_HEIGHT - 1))
                    .flat_map(|pair| s.pair(at::fors(at::SECRET, position, tree, pair)))
                    .collect();
                let leaves = (secrets.iter().zip(0..))
                    .map(|(x, i)| node(&s.p_words, x, at::fors(at::LEAF, position, tree, i)))
                    .collect();
                let levels = s.tree(leaves, 1, |heap| at::fors(at::NODE, position, tree, heap));
                let opened = [vec![secrets[leaf]], path(&levels, leaf)].concat();
                (opened, levels.last().unwrap()[0])
            })
            .unzip();
        let mut root = s.fold_roots(position, &roots);

        let mut layers = vec![];
        let mut pos = position;
        for (layer, &height) in s.shape.heights().iter().enumerate() {
            let tree = pos >> height;
            let leaf = (pos - (tree << height)) as usize;
            layers.extend(s.one_time(layer as u64, pos, &digits_of(&root)).1);
            let built;
            let levels = if layer + 1 == s.shape.layers {
                &self.top
            } else {
                built = Self::layer(s, layer, tree);
                &built
            };
            layers.extend(path(levels, leaf));
            root = levels.last().unwrap()[0];
            pos = tree;
        }
        s.assemble(&r, &fors, &layers)
    }
}
