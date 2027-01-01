//! Signs BLINCS signatures of two layers, which upstream's `blincs` cannot sign: the finalizers'
//! shape, a layer of 14 levels under one of 20, and the bonds', 14 under 14. It hashes with the
//! kernels and counters `blincs-verify` exports, on every thread the machine has.
//!
//! A signature builds one bottom tree of 2^14 one-time keys, about 5 million hashes. Making a key
//! builds the top tree: 2^20 (about 325 million hashes) for the finalizers' shape, 2^14 for the
//! bonds'.

use std::boxed::Box;
use std::sync::Mutex;
use std::vec::Vec;

use blake3_servil_core::throughput::Compressor;
use blake3_servil_core::Mode;
use blincs_verify::__internal::{
    compute_vk, derive_k_msg, derive_x, ensure_init, fold11, hash_framed_slice, parse_selector,
    t_fors_leaf, t_fors_node, t_fors_prf, t_ht_node, t_wots_chain, t_wots_fold, t_wots_prf,
    wots_mt_unrank, Shape, BASE_HEADER_LEN, FORS_A, FORS_K, FORS_SECTION_LEN, FORS_T, N,
    T_H_SALT_IN, T_H_SALT_OUT, T_PK_SEED, T_SK_PRF, T_SK_TREE, WOTS_LAYER_LEN, WOTS_LEN,
    WOTS_STEPS,
};

use super::{BLINCS_BOND_SHAPE, BLINCS_BOND_SIGNATURE_BYTES, BLINCS_PUBLIC_KEY_BYTES, BLINCS_SHAPE, BLINCS_SIGNATURE_BYTES};

type Node = [u8; N];

/// A thread builds a tree by tiles of 2^8 leaves. A key keeps the top tree's nodes from the tiles'
/// roots up (128 KiB for the finalizers' shape), and a signature builds again the one tile it needs.
const TILE_HEIGHT: u8 = 8;
const TILE: usize = 1 << TILE_HEIGHT;

/// A hypertree of two layers, each at least a tile high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layers {
    bottom: u8,
    top: u8,
}

impl Layers {
    /// The finalizers' hot and cold keys: 14 under 20, [`BLINCS_SHAPE`].
    pub(super) const FINALIZER: Layers = Layers { bottom: 14, top: 20 };
    /// Bond keys: 14 under 14, [`BLINCS_BOND_SHAPE`].
    pub(super) const BOND: Layers = Layers { bottom: 14, top: 14 };

    /// Any two layers, for tests of shapes the chain does not take.
    #[cfg(test)]
    pub(super) const fn new(bottom: u8, top: u8) -> Layers {
        Layers { bottom, top }
    }

    const fn shape(self) -> Shape {
        Shape::pack_const(&[self.bottom, self.top])
    }

    const fn top_tiles(self) -> usize {
        1 << (self.top - TILE_HEIGHT)
    }

    /// The length of [`BlincsSigner::tree`].
    pub(super) const fn tree_bytes(self) -> usize {
        self.top_tiles() * N
    }

    pub(super) const fn signature_bytes(self) -> usize {
        self.shape().sig_len()
    }

    /// The first four bytes of each of its signatures.
    pub(super) const fn shape_bytes(self) -> [u8; 4] {
        self.shape().to_bytes()
    }
}

const fn same_shape(layers: Layers, bytes: [u8; 4], signature_bytes: usize) -> bool {
    let shape = layers.shape().to_bytes();
    shape[0] == bytes[0] && shape[1] == bytes[1] && shape[2] == bytes[2] && shape[3] == bytes[3]
        && layers.signature_bytes() == signature_bytes
        && layers.bottom >= TILE_HEIGHT && layers.top >= TILE_HEIGHT
}
const _: () = assert!(same_shape(Layers::FINALIZER, BLINCS_SHAPE, BLINCS_SIGNATURE_BYTES));
const _: () = assert!(same_shape(Layers::BOND, BLINCS_BOND_SHAPE, BLINCS_BOND_SIGNATURE_BYTES));

/// The length of [`BlincsSigner::tree`] for the finalizers' shape.
pub(super) const TREE_BYTES: usize = Layers::FINALIZER.tree_bytes();

/// One thread's space for the one-time keys of a tile.
struct Scratch {
    starts: Vec<Node>,
    ends: Vec<Node>,
    sixteens: Vec<Node>,
    fours: Vec<Node>,
    counters: Vec<u64>,
}

impl Scratch {
    fn new() -> Scratch {
        Scratch {
            starts: vec![[0; N]; TILE * WOTS_LEN],
            ends: vec![[0; N]; TILE * WOTS_LEN],
            sixteens: vec![[0; N]; TILE * 16],
            fours: vec![[0; N]; TILE * 4],
            counters: vec![0; TILE * 16],
        }
    }
}

/// What a seed gives for one shape.
struct Secrets {
    layers: Layers,
    p: [u8; 32],
    /// Keyed with `p`: every hash a verifier also makes.
    hash: Compressor,
    /// Keyed with a secret: the leaves of the few-time trees and the starts of the chains.
    leaves: Compressor,
    /// Keyed with a secret: a signature's salt.
    salt: Compressor,
}

/// A BLINCS signing key and the upper levels of its top tree.
pub(super) struct BlincsSigner {
    secrets: Secrets,
    public_key: [u8; BLINCS_PUBLIC_KEY_BYTES],
    /// A heap: the root at 1, the children of `i` at `2 * i` and `2 * i + 1`, the tiles' roots last.
    top: Vec<Node>,
}

/// Writes the parents of `heap[2 * len..4 * len]`, `len` nodes at `heap[len..2 * len]`, counting
/// from `counter`.
fn write_parents(hash: &Compressor, heap: &mut [Node], len: usize, counter: u64) {
    let (parents, children) = heap.split_at_mut(2 * len);
    let (pairs, _) = children[..2 * len].as_flattened().as_chunks::<32>();
    hash.compress_many_32_sequential_trunc16(pairs, counter, &mut parents[len..2 * len]);
}

/// Writes the siblings of the path from `leaf` up: through its tile, then through the levels
/// above the tiles.
fn write_path(tile: &[Node], upper: &[Node], leaf: usize, out: &mut [u8]) {
    let heaps = [(tile, TILE + leaf % TILE), (upper, upper.len() / 2 + leaf / TILE)];
    let siblings = heaps
        .into_iter()
        .flat_map(|(heap, slot)| (0..heap.len().ilog2() - 1).map(move |level| heap[(slot >> level) ^ 1]));
    for (out, sibling) in out.chunks_exact_mut(N).zip(siblings) {
        out.copy_from_slice(&sibling);
    }
}

/// Asks Windows not to run this thread at its power-saving speed, which on a processor with fast
/// and slow cores can keep it on the slow ones while fast ones are idle.
#[cfg(windows)]
fn ask_for_fast_core() {
    #[repr(C)]
    struct PowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    const THREAD_POWER_THROTTLING: i32 = 3;
    const EXECUTION_SPEED: u32 = 1;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut core::ffi::c_void;
        fn SetThreadInformation(thread: *mut core::ffi::c_void, class: i32, information: *const PowerThrottlingState, size: u32) -> i32;
    }
    let state = PowerThrottlingState { version: 1, control_mask: EXECUTION_SPEED, state_mask: 0 };
    // SAFETY: `state` is a THREAD_POWER_THROTTLING_STATE that outlives the call, and its size is given.
    // A failure leaves the thread as it was, so the result is not read.
    unsafe {
        SetThreadInformation(GetCurrentThread(), THREAD_POWER_THROTTLING, &state, core::mem::size_of::<PowerThrottlingState>() as u32);
    }
}

#[cfg(not(windows))]
fn ask_for_fast_core() {}

impl Secrets {
    fn new(seed: &[u8; 32], layers: Layers) -> Secrets {
        ensure_init();
        let seed = Compressor::new(Mode::Keyed(seed));
        let shape = layers.shape().to_bytes();
        let p: [u8; 32] = *seed.compress_at(&shape, T_PK_SEED).as_bytes();
        let mut bound = [0; 36];
        bound[..32].copy_from_slice(&p);
        bound[32..].copy_from_slice(&shape);
        let secret = |counter| Compressor::new(Mode::Keyed(seed.compress_at(&bound, counter).as_bytes()));
        Secrets {
            hash: Compressor::new(Mode::Keyed(&p)),
            leaves: secret(T_SK_TREE),
            salt: secret(T_SK_PRF),
            layers,
            p,
        }
    }

    /// Hashes `input` by four nodes: the same number for each one-time key from `first` on, whose
    /// folds before these were `done`.
    fn fold(&self, layer: u8, first: u64, done: u8, input: &[Node], counters: &mut [u64], out: &mut [Node]) {
        let each = out.len() / TILE;
        for (i, counter) in counters[..out.len()].iter_mut().enumerate() {
            *counter = t_wots_fold(layer, first + (i / each) as u64, done) + (i % each) as u64;
        }
        let (fours, _) = input.as_flattened().as_chunks::<64>();
        self.hash.compress_many_at_trunc16(fours, &counters[..out.len()], out);
    }

    /// The heap of tile `index` of `layer`'s tree `tree`, whose height is `height`.
    fn tile(&self, layer: u8, height: u8, tree: u64, index: usize, scratch: &mut Scratch) -> [Node; 2 * TILE] {
        let Scratch { starts, ends, sixteens, fours, counters } = scratch;
        let first = (tree << height) + (index * TILE) as u64;
        let (pairs, _) = starts.as_flattened_mut().as_chunks_mut::<32>();
        self.leaves.compress_counter_range(&[], t_wots_prf(layer, first, 0), pairs);
        self.hash.compress_chains_16_strided_trunc16(starts, t_wots_chain(layer, first, 0, 0), 4, u32::from(WOTS_STEPS), ends);

        let mut heap = [[0; N]; 2 * TILE];
        self.fold(layer, first, 0, ends, counters, sixteens);
        self.fold(layer, first, 16, sixteens, counters, fours);
        self.fold(layer, first, 20, fours, counters, &mut heap[TILE..]);
        for level in 1..=TILE_HEIGHT {
            let len = TILE >> level;
            write_parents(&self.hash, &mut heap, len, t_ht_node(layer, tree, height, level, (index * len) as u64));
        }
        heap
    }

    /// The levels of a tree from its tiles' roots up, as a heap, built on every thread.
    fn upper_levels(&self, layer: u8, height: u8, tree: u64) -> Vec<Node> {
        let tiles = 1usize << (height - TILE_HEIGHT);
        let mut heap = vec![[0; N]; 2 * tiles];
        {
            let work = Mutex::new(heap[tiles..].iter_mut().enumerate());
            let run = || {
                ask_for_fast_core();
                let mut scratch = Scratch::new();
                loop {
                    // Taken in a statement of its own, so that the lock is free while hashing.
                    let next = work.lock().expect("no thread panics while it holds this").next();
                    let Some((index, root)) = next else { break };
                    *root = self.tile(layer, height, tree, index, &mut scratch)[1];
                }
            };
            let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get());
            std::thread::scope(|scope| {
                // The caller only waits, so that what a thread asks of Windows ends with the thread.
                for _ in 0..threads.min(tiles) {
                    scope.spawn(&run);
                }
            });
        }
        self.write_upper_levels(layer, height, tree, &mut heap);
        heap
    }

    fn write_upper_levels(&self, layer: u8, height: u8, tree: u64, heap: &mut [Node]) {
        for level in TILE_HEIGHT + 1..=height {
            write_parents(&self.hash, heap, 1 << (height - level), t_ht_node(layer, tree, height, level, 0));
        }
    }

    /// Writes the one-time signature of `signed` at `pos`.
    fn sign_one_time(&self, layer: u8, pos: u64, signed: &Node, out: &mut [u8]) {
        let digits = wots_mt_unrank(signed);
        let mut nodes = [[0; N]; WOTS_LEN];
        let (pairs, _) = nodes.as_flattened_mut().as_chunks_mut::<32>();
        self.leaves.compress_counter_range(&[], t_wots_prf(layer, pos, 0), pairs);
        for step in 0..=WOTS_STEPS {
            for (chain, node) in nodes.iter().enumerate() {
                if digits[chain] == WOTS_STEPS - step {
                    out[chain * N..][..N].copy_from_slice(node);
                }
            }
            if step < WOTS_STEPS {
                let before = nodes;
                self.hash.compress_chains_16_strided_trunc16(&before, t_wots_chain(layer, pos, 0, step), 4, 1, &mut nodes);
            }
        }
    }

    /// Writes the few-time signature that opens `leaves` at `pos`, and returns the node it signs
    /// with. It holds the opened secrets, then level by level the siblings of every tree.
    fn sign_few_time(&self, pos: u64, leaves: &[u16; FORS_K], out: &mut [u8]) -> Node {
        let mut secrets = vec![[0; N]; FORS_T];
        let mut heap = vec![[0; N]; 2 * FORS_T];
        let mut roots = [[0; N]; FORS_K];
        for (i, root) in roots.iter_mut().enumerate() {
            let tree = i as u8;
            let slot = FORS_T + usize::from(leaves[i]);
            let (pairs, _) = secrets.as_flattened_mut().as_chunks_mut::<32>();
            self.leaves.compress_counter_range(&[], t_fors_prf(pos, tree, 0), pairs);
            self.hash.compress_chains_16_strided_trunc16(&secrets, t_fors_leaf(pos, tree, 0), 1, 1, &mut heap[FORS_T..]);
            for level in 1..=FORS_A {
                write_parents(&self.hash, &mut heap, FORS_T >> level, t_fors_node(pos, tree, level as u8, 0));
            }
            out[i * N..][..N].copy_from_slice(&secrets[slot - FORS_T]);
            for level in 0..FORS_A {
                out[((level + 1) * FORS_K + i) * N..][..N].copy_from_slice(&heap[(slot >> level) ^ 1]);
            }
            *root = heap[1];
        }
        fold11(&self.hash, pos, &roots)
    }
}

impl BlincsSigner {
    /// The key of `seed` in the shape `layers`. Builds the whole top tree: seconds for the
    /// finalizers' shape, tens of milliseconds for the bonds'.
    pub(super) fn from_seed(seed: &[u8; 32], layers: Layers) -> BlincsSigner {
        let secrets = Secrets::new(seed, layers);
        let top = secrets.upper_levels(1, layers.top, 0);
        BlincsSigner::with_top(secrets, top)
    }

    /// The key of `seed`, given what [`BlincsSigner::tree`] returned for it. `None` if `tree` is
    /// not this seed's, by its length and its first tile: a tree that is wrong elsewhere gives a
    /// key whose signatures do not verify.
    pub(super) fn from_seed_and_tree(seed: &[u8; 32], layers: Layers, tree: &[u8]) -> Option<BlincsSigner> {
        if tree.len() != layers.tree_bytes() {
            return None;
        }
        let secrets = Secrets::new(seed, layers);
        let top_tiles = layers.top_tiles();
        let mut top = vec![[0; N]; 2 * top_tiles];
        top[top_tiles..].as_flattened_mut().copy_from_slice(tree);
        if secrets.tile(1, layers.top, 0, 0, &mut Scratch::new())[1] != top[top_tiles] {
            return None;
        }
        secrets.write_upper_levels(1, layers.top, 0, &mut top);
        Some(BlincsSigner::with_top(secrets, top))
    }

    fn with_top(secrets: Secrets, top: Vec<Node>) -> BlincsSigner {
        let public_key = compute_vk(&secrets.p, &top[1], secrets.layers.shape().to_bytes());
        BlincsSigner { secrets, public_key, top }
    }

    pub(super) fn layers(&self) -> Layers {
        self.secrets.layers
    }

    pub(super) fn public_key(&self) -> &[u8; BLINCS_PUBLIC_KEY_BYTES] {
        &self.public_key
    }

    /// The nodes from which [`BlincsSigner::from_seed_and_tree`] makes the key again at once. They
    /// tell nothing of the seed.
    pub(super) fn tree(&self) -> &[u8] {
        self.top[self.secrets.layers.top_tiles()..].as_flattened()
    }

    /// Signs `message` in `context`, of at most 255 bytes: [`Layers::signature_bytes`] long. The
    /// caller checks the signature before it leaves the process: a hash that went wrong here could
    /// sign two things with one one-time key.
    pub(super) fn sign(&self, opt_rand: &[u8; 32], context: &[u8], message: &[u8]) -> Box<[u8]> {
        let Secrets { layers, p, hash, salt, .. } = &self.secrets;
        let Layers { bottom: bottom_height, top: top_height } = *layers;
        let shape = layers.shape();
        let salt_key = salt.compress_at(opt_rand, T_H_SALT_IN);
        let mut salted = [0; 64];
        salted[..32].copy_from_slice(&hash_framed_slice::<8>(salt_key.as_bytes(), context, message));
        salted[32..].copy_from_slice(opt_rand);
        let r: [u8; 32] = *salt.compress_at(&salted, T_H_SALT_OUT).as_bytes();
        let message_key = derive_k_msg(hash, &self.public_key, &r, shape);
        let selector = derive_x(hash, &hash_framed_slice::<0>(&message_key, context, message), &r);
        let (leaves, bottom_pos) = parse_selector(&selector, shape);

        let mut signature = vec![0; layers.signature_bytes()].into_boxed_slice();
        let (header, rest) = signature.split_at_mut(BASE_HEADER_LEN);
        header[..4].copy_from_slice(&shape.to_bytes());
        header[4..36].copy_from_slice(p);
        header[36..].copy_from_slice(&r);
        let (few_time, rest) = rest.split_at_mut(FORS_SECTION_LEN);
        let (bottom, top) = rest.split_at_mut(WOTS_LAYER_LEN + usize::from(bottom_height) * N);

        let few_time_root = self.secrets.sign_few_time(bottom_pos, &leaves, few_time);

        let top_pos = bottom_pos >> bottom_height;
        let bottom_leaf = (bottom_pos - (top_pos << bottom_height)) as usize;
        let bottom_tree = self.secrets.upper_levels(0, bottom_height, top_pos);
        self.write_layer(0, bottom_height, top_pos, bottom_leaf, &few_time_root, &bottom_tree, bottom);
        self.write_layer(1, top_height, 0, top_pos as usize, &bottom_tree[1], &self.top, top);
        signature
    }

    /// Writes one layer: the one-time signature of `signed` at `leaf` of the tree, then the path.
    #[allow(clippy::too_many_arguments)]
    fn write_layer(&self, layer: u8, height: u8, tree: u64, leaf: usize, signed: &Node, upper: &[Node], out: &mut [u8]) {
        let (one_time, path) = out.split_at_mut(WOTS_LAYER_LEN);
        self.secrets.sign_one_time(layer, (tree << height) + leaf as u64, signed, one_time);
        let tile = self.secrets.tile(layer, height, tree, leaf / TILE, &mut Scratch::new());
        write_path(&tile, upper, leaf, path);
    }
}
