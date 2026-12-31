//! FlyClient: proofs of a chain's total proof of work, sampled from its ZIP 221 history trees.
//!
//! Every header commits to the root of the history tree of the blocks before it, and every tree
//! node carries the total work beneath it, so a tip leads to the work its chain claims. A proof
//! shows the last `SUFFIX_BLOCKS` blocks below the tip, and the blocks at `samples` offsets into
//! the claimed work: each one's header, its leaf, and the nodes that join the leaf to the root. A
//! block that was never mined has no valid header to show. (Bünz, Kiffer, Luu, Zamani:
//! "FlyClient: Super-Light Clients for Cryptocurrencies", 2019.)
//!
//! The offsets come from a hash of the claim itself, so the prover cannot choose them, one
//! message is the whole proof, and one proof serves every peer that asks. `positions` draws them
//! with integers alone, since prover and verifier must agree on every one.
//!
//! The tree starts again at each network upgrade, so a tip sits on one tree for each upgrade
//! below it. An upgrade's first block commits to the whole tree of the upgrade before it, which
//! chains the trees together, and every proof shows it.
//!
//! The tree's shape is ZIP 221's: the leaves split into perfect subtrees ("peaks") of falling
//! size, and the root folds the peaks together from the left. The node store holds the perfect
//! subtrees only; everything else is folded from them.
//!
//! # What a proof is worth
//!
//! Take a chain that leaves the honest one at some block, and of whose claimed work after it less
//! than half was mined. Wherever the invented blocks lie, one sample finds one of them with
//! probability at least `1 / octaves`: they are not in the suffix, which is shown whole, and the
//! offsets crowd toward the tip as FlyClient's do. All samples miss them with probability at most
//! `(1 - 1 / octaves)^samples <= 2^-SECURITY_BITS`. A forger may try in private, but the offsets
//! change only with the tip's hash, so each try costs it a new proof of work for the tip.
//!
//! # Difficulty adjustment is checked in part
//!
//! A miner that may declare any difficulty can put its work into one block of very high
//! difficulty. Its expected work is unchanged, but its luck is not: with a third of the honest
//! hash rate it shows more work than the honest chain about 28% of the time (the
//! difficulty-raising attack, FlyClient section 6.1). More connected honest peers do not help
//! against it, because one connection is enough to show the proof.
//!
//! The difficulty adjustment sets a block's target to at least 84% of the mean target of its
//! averaging window, so its work is at most `100/84` of the window's mean work, the mean of
//! inverses being at least the inverse of the mean. The trees tell the work of any run of blocks,
//! so a proof shows each block's work beside that of its window (`window_start`), and no block
//! weighs more than two or so of those before it. Such a forger has to be lucky over many
//! blocks. The timestamps, and with them the exact target, are not checked, and neither is a
//! block that no sample shows.
//!
//! A proof here only chooses where block downloads start and tells the node how far behind it is;
//! it never makes a block valid. Full validation refuses the forged block and the node drops the
//! peer that sent it. So the most a forged proof can do is keep lighter peers out for a time, and
//! `download_sources` and `fork_below_finality` bound that: never the peers near this node's own
//! tip, and never by a chain that differs from what this node has finalized. What is left is a
//! node far behind the tip, held up by a forger that proves its work and then serves nothing,
//! until the honest chain outgrows the claim. Its miners go on meanwhile: `LeadWatch` stops
//! counting a lead whose blocks do not arrive.
//!
//! @Todo: Stop `download_sources` too from counting the proof of a peer that delivers no blocks, if
//! that delay is ever seen.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        mpsc::{channel, sync_channel, Receiver, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};

use rayon::prelude::*;
use tenderlink::{stp::ConnectionKey, transport::MAX_MESSAGE_SIZE};
use zcash_history::{NodeData, NodeDataV2, NodeDataV3, Version, V1, V2, V3};
use zebra_chain::{
    block::{self, Block, Header, Height},
    parameters::{Network, NetworkUpgrade},
    primitives::zcash_history::{BlockCommitmentTreeRoots, Entry},
    serialization::{ZcashDeserialize, ZcashSerialize},
    shutdown::is_shutting_down,
    work::difficulty::ParameterDifficulty,
};

use crate::{
    constants::MAX_BLOCK_REORG_HEIGHT,
    service::{
        check::difficulty::POW_MAX_ADJUST_UP_PERCENT,
        finalized_state::ZebraDb,
        non_finalized_state::{Chain, NonFinalizedState},
    },
    HashOrHeight,
};

/// A chain of which less than half the work after its fork point was mined is proven with
/// probability at most `2^-SECURITY_BITS` for each tip its maker mines.
pub const SECURITY_BITS: u32 = 80;
/// A proof shows this many blocks below the tip, or all there are.
pub const SUFFIX_BLOCKS: u32 = 128;
/// The fewest samples a proof draws, unless its suffix already holds all of the claimed work.
pub const MIN_SAMPLES: u32 = 256;
/// A chain whose suffix holds less than `2^-MAX_OCTAVES` of its work cannot be proven.
pub const MAX_OCTAVES: u32 = 32;
/// A proof tells the work before each multiple of this many leaves that a window starts after. A
/// larger figure makes proofs smaller and the check of a block against its window looser.
const WINDOW_ALIGN: u32 = 64;
/// Two proofs within this many blocks' work of each other are not told apart. It is the reorg
/// limit: two chains that close are ones fork choice can still decide between, so nothing is
/// gained by choosing here, and a smaller figure would turn away honest peers whose proof is a
/// little old. The lower bound is `REFRESH_BLOCKS`, how far a proof may trail its peer.
pub const SLACK_BLOCKS: u32 = MAX_BLOCK_REORG_HEIGHT;

/// A history tree node of any tree version.
#[derive(Clone, Debug)]
pub enum Node {
    V1(NodeData),
    V2(NodeDataV2),
    V3(NodeDataV3),
}

fn tree_version(upgrade: NetworkUpgrade) -> Option<u8> {
    use NetworkUpgrade::*;
    match upgrade {
        Genesis | BeforeOverwinter | Overwinter | Sapling | Blossom => None,
        Heartwood | Canopy => Some(1),
        Nu5 | Nu6 | Nu6_1 | Nu6_2 => Some(2),
        _ => Some(3),
    }
}

impl Node {
    /// Parses a node of `upgrade`'s tree. Refuses sums large enough to overflow when nodes are
    /// combined, so `combine` cannot panic on a peer's bytes.
    pub fn read(upgrade: NetworkUpgrade, bytes: &[u8]) -> Option<Node> {
        let branch_id: u32 = upgrade.branch_id()?.into();
        let node = match tree_version(upgrade)? {
            1 => Node::V1(V1::from_bytes(branch_id, bytes).ok()?),
            2 => Node::V2(V2::from_bytes(branch_id, bytes).ok()?),
            _ => Node::V3(V3::from_bytes(branch_id, bytes).ok()?),
        };
        const MAX_COUNT: u64 = 1 << 48;
        let (orchard_tx, ironwood_tx) = match &node {
            Node::V1(_) => (0, 0),
            Node::V2(d) => (d.orchard_tx, 0),
            Node::V3(d) => (d.v2.orchard_tx, d.ironwood_tx),
        };
        let v1 = node.v1();
        // A message holds fewer than 2^15 nodes, so no sum of their works reaches 2^127.
        let sane = v1.subtree_total_work.bits() <= 112
            && v1.sapling_tx < MAX_COUNT
            && orchard_tx < MAX_COUNT
            && ironwood_tx < MAX_COUNT
            && v1.start_height <= v1.end_height
            && v1.end_height <= u64::from(u32::MAX)
            && node.to_bytes().len() == bytes.len();
        sane.then_some(node)
    }

    /// The leaf for `block`. `None` below the first history tree.
    pub fn from_block(network: &Network, block: Arc<Block>, roots: BlockCommitmentTreeRoots) -> Option<Node> {
        use zebra_chain::primitives::zcash_history::Version as FromBlock;
        let upgrade = NetworkUpgrade::current(network, block.coinbase_height()?);
        Some(match tree_version(upgrade)? {
            1 => Node::V1(<V1 as FromBlock>::block_to_history_node(block, network, roots)),
            2 => Node::V2(<V2 as FromBlock>::block_to_history_node(block, network, roots)),
            _ => Node::V3(<V3 as FromBlock>::block_to_history_node(block, network, roots)),
        })
    }

    /// The node in one of a `HistoryTree`'s peaks.
    pub fn from_peak(upgrade: NetworkUpgrade, peak: &Entry) -> Option<Node> {
        let branch_id: u32 = upgrade.branch_id()?.into();
        Some(match tree_version(upgrade)? {
            1 => Node::V1(zcash_history::Entry::<V1>::from_bytes(branch_id, peak.as_bytes()).ok()?.data().clone()),
            2 => Node::V2(zcash_history::Entry::<V2>::from_bytes(branch_id, peak.as_bytes()).ok()?.data().clone()),
            _ => Node::V3(zcash_history::Entry::<V3>::from_bytes(branch_id, peak.as_bytes()).ok()?.data().clone()),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Node::V1(d) => V1::to_bytes(d),
            Node::V2(d) => V2::to_bytes(d),
            Node::V3(d) => V3::to_bytes(d),
        }
    }

    /// The parent of `self` on the left and `right`. `None` for nodes of different trees.
    pub fn combine(&self, right: &Node) -> Option<Node> {
        if self.v1().consensus_branch_id != right.v1().consensus_branch_id {
            return None;
        }
        Some(match (self, right) {
            (Node::V1(l), Node::V1(r)) => Node::V1(V1::combine(l, r)),
            (Node::V2(l), Node::V2(r)) => Node::V2(V2::combine(l, r)),
            (Node::V3(l), Node::V3(r)) => Node::V3(V3::combine(l, r)),
            _ => return None,
        })
    }

    /// The hash a header commits to when this node is the root.
    pub fn hash(&self) -> [u8; 32] {
        match self {
            Node::V1(d) => V1::hash(d),
            Node::V2(d) => V2::hash(d),
            Node::V3(d) => V3::hash(d),
        }
    }

    pub fn v1(&self) -> &NodeData {
        match self {
            Node::V1(d) => d,
            Node::V2(d) => &d.v1,
            Node::V3(d) => &d.v2.v1,
        }
    }

    pub fn work(&self) -> u128 {
        self.v1().subtree_total_work.low_u128()
    }
}

// ---------------------------------------------------------------------------
// Tree shape. Leaves are numbered from 0 within one tree. A perfect subtree is named by its
// first leaf and its level (it holds `1 << level` leaves); `get` fetches one from the store.
// ---------------------------------------------------------------------------

/// The peaks of a tree of `n` leaves, from the left: (first leaf, level).
fn peaks(n: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut lo = 0;
    for level in (0..32).rev() {
        if n & (1 << level) != 0 {
            out.push((lo, level));
            lo += 1 << level;
        }
    }
    out
}

/// The fold of the subtrees to the left, `bag`, and the next one.
fn append(bag: Option<&Node>, next: &Node) -> Option<Node> {
    match bag {
        Some(bag) => bag.combine(next),
        None => Some(next.clone()),
    }
}

/// The root of the tree of the first `n` leaves.
pub fn root(n: u32, get: &impl Fn(u32, u32) -> Option<Node>) -> Option<Node> {
    let mut bag: Option<Node> = None;
    for (lo, level) in peaks(n) {
        bag = Some(append(bag.as_ref(), &get(lo, level)?)?);
    }
    bag
}

/// The nodes that leaf `k` completes: itself, and one parent for each perfect subtree it ends.
/// `get` supplies the perfect subtrees to its left.
pub fn completed_nodes(k: u32, leaf: Node, get: &impl Fn(u32, u32) -> Option<Node>) -> Option<Vec<Node>> {
    let mut nodes = vec![leaf];
    for level in 0..k.trailing_ones() {
        let size = 1u32 << level;
        let left = get(k + 1 - 2 * size, level)?;
        let parent = left.combine(&nodes[level as usize])?;
        nodes.push(parent);
    }
    Some(nodes)
}

/// The leaf holding work offset `position` in the tree of `n` leaves.
fn leaf_at(n: u32, mut position: u128, get: &impl Fn(u32, u32) -> Option<Node>) -> Option<u32> {
    for (mut lo, level) in peaks(n) {
        let work = get(lo, level)?.work();
        if position >= work {
            position -= work;
            continue;
        }
        for level in (0..level).rev() {
            let left = get(lo, level)?.work();
            if position >= left {
                position -= left;
                lo += 1 << level;
            }
        }
        return Some(lo);
    }
    None
}

// ---------------------------------------------------------------------------
// The trees under a tip.
// ---------------------------------------------------------------------------

/// One network upgrade's history tree, as a header at some height sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Epoch {
    pub upgrade: NetworkUpgrade,
    /// The height of the tree's first leaf.
    pub start: u32,
    pub leaves: u32,
}

/// The tree the block at `height` is a leaf of.
pub fn epoch_of(network: &Network, height: u32) -> Option<Epoch> {
    epochs(network, height.checked_add(1)?).pop()
}

/// The history trees below a header at `tip_height`, oldest first. The last one is the tree the
/// header commits to; the header's own block is in none of them.
pub fn epochs(network: &Network, tip_height: u32) -> Vec<Epoch> {
    let mut out: Vec<Epoch> = Vec::new();
    for (&Height(start), _) in network.activation_list().iter() {
        let upgrade = NetworkUpgrade::current(network, Height(start));
        if start >= tip_height || tree_version(upgrade).is_none() {
            continue;
        }
        if let Some(last) = out.last_mut() {
            last.leaves = start - last.start;
        }
        out.push(Epoch { upgrade, start, leaves: tip_height - start });
    }
    out
}

/// A header, and what its block commitments take of the block beyond it.
#[derive(Clone, Debug)]
pub struct Opening {
    pub header: Header,
    /// The certificate history root, or zeros if the header commits to none.
    pub history_root: [u8; 32],
    /// The authorizing data root, or zeros if the header commits to none.
    pub auth_data_root: [u8; 32],
}

// ---------------------------------------------------------------------------
// Which blocks a proof shows.
// ---------------------------------------------------------------------------

fn total_work(roots: &[Node]) -> u128 {
    roots.iter().map(Node::work).sum()
}

/// The height of the first block of the suffix of a proof for a tip at `tip_height`. `None` when
/// no history tree is below the tip.
fn suffix_start(epochs: &[Epoch], tip_height: u32) -> Option<u32> {
    Some(tip_height.saturating_sub(SUFFIX_BLOCKS).max(epochs.first()?.start))
}

/// The length of the averaging window of the block at `height`, and the height that a proof counts
/// the window's work from: that of the last leaf at or before the window's start whose number is a
/// multiple of `WINDOW_ALIGN`. `None` when the window starts below the first tree.
fn window_start(network: &Network, epochs: &[Epoch], height: u32) -> Option<(u32, u32)> {
    let window = NetworkUpgrade::averaging_window_for_height(network, Height(height)) as u32;
    let first = height.checked_sub(window)?;
    let epoch = epochs.iter().rev().find(|epoch| epoch.start <= first)?;
    Some((window, first - (first - epoch.start) % WINDOW_ALIGN))
}

/// How many times the work of the suffix must double to reach `total`.
fn octaves(total: u128, suffix_work: u128) -> Option<u32> {
    (0..=MAX_OCTAVES).find(|&octaves| total.div_ceil(1 << octaves) <= suffix_work)
}

/// How many offsets a proof draws: `SECURITY_BITS * octaves * ln 2`, rounded up.
pub const fn samples(octaves: u32) -> u32 {
    if octaves == 0 {
        return 0;
    }
    let samples = (SECURITY_BITS * octaves * 6932).div_ceil(10_000);
    if samples > MIN_SAMPLES { samples } else { MIN_SAMPLES }
}

/// The offsets into the total work whose blocks a proof shows, drawn from a hash of the claim.
///
/// Each offset is a share of the total work back from the tip: a uniform choice of octave, `(1/2,
/// 1]` of the total being the first, `(1/4, 1/2]` the second and so on, and within it a share of
/// density `1/share`, by rejection. That is FlyClient's distribution without a logarithm.
fn positions(network: &Network, tip_height: u32, tip_hash: &block::Hash, roots: &[Node], octaves: u32) -> Vec<u128> {
    let total = total_work(roots);
    let mut hasher = blake3::Hasher::new_derive_key("Crosslink 2026-12-31 FlyClient sample offsets v1");
    hasher.update(&network.magic().0);
    hasher.update(&network.genesis_hash().0);
    for parameter in [SECURITY_BITS, SUFFIX_BLOCKS, MIN_SAMPLES, octaves, tip_height] {
        hasher.update(&parameter.to_le_bytes());
    }
    hasher.update(&tip_hash.0);
    hasher.update(&total.to_le_bytes());
    for root in roots {
        let bytes = root.to_bytes();
        hasher.update(&(bytes.len() as u16).to_le_bytes());
        hasher.update(&bytes);
    }
    let mut stream = hasher.finalize_xof();
    let mut word = || {
        let mut bytes = [0; 8];
        stream.fill(&mut bytes);
        u128::from(u64::from_le_bytes(bytes))
    };

    (0..samples(octaves))
        .map(|_| loop {
            let octave = (word() * u128::from(octaves)) >> 64;
            // The share, times 2^(64 + octave).
            let share = (word() >> 1) | (1 << 63);
            if word() * share < 1 << 127 {
                let (high, low) = (total >> 64, total & u128::from(u64::MAX));
                break total - 1 - ((high * share + ((low * share) >> 64)) >> octave);
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Prover.
// ---------------------------------------------------------------------------

/// The heights of the blocks that a proof for the tip shows, in order.
fn heights_shown(network: &Network, tip_height: u32, tip_hash: &block::Hash, node: &impl Fn(&Epoch, u32, u32) -> Option<Node>) -> Option<Vec<u32>> {
    let epochs = epochs(network, tip_height);
    let roots = epochs
        .iter()
        .map(|epoch| root(epoch.leaves, &|first_leaf, level| node(epoch, first_leaf, level)))
        .collect::<Option<Vec<_>>>()?;

    let mut heights: Vec<u32> = (suffix_start(&epochs, tip_height)?..tip_height).collect();
    let mut suffix_work = 0;
    for &height in &heights {
        let epoch = epochs.iter().rev().find(|epoch| epoch.start <= height)?;
        suffix_work += node(epoch, height - epoch.start, 0)?.work();
    }
    heights.extend(epochs[1..].iter().map(|epoch| epoch.start));

    let works: Vec<u128> = roots.iter().map(Node::work).collect();
    let octaves = octaves(total_work(&roots), suffix_work)?;
    for position in positions(network, tip_height, tip_hash, &roots, octaves) {
        let (e, local) = locate(&works, position)?;
        let epoch = &epochs[e];
        heights.push(epoch.start + leaf_at(epoch.leaves, local, &|first_leaf, level| node(epoch, first_leaf, level))?);
    }
    heights.sort_unstable();
    heights.dedup();
    Some(heights)
}

/// The proof for the tip that shows the blocks at `heights`, whose openings are in `shown`.
fn write_proof(
    network: &Network,
    tip_height: u32,
    tip: &Opening,
    shown: &[(u32, Opening)],
    node: &impl Fn(&Epoch, u32, u32) -> Option<Node>,
) -> Option<Vec<u8>> {
    let mut out = tip_height.to_le_bytes().to_vec();
    write_opening(&mut out, tip);
    let epochs = epochs(network, tip_height);
    let mut windows: Vec<u32> = shown
        .iter()
        .map(|(height, _)| *height)
        .chain([tip_height])
        .filter_map(|height| Some(window_start(network, &epochs, height)?.1))
        .collect();
    windows.sort_unstable();
    let mut shown = shown;
    for epoch in &epochs {
        for (first_leaf, level) in peaks(epoch.leaves) {
            write_subtree(&mut out, epoch, first_leaf, level, &windows, &mut shown, node)?;
        }
    }
    Some(out)
}

/// Writes a perfect subtree, split at each height of `windows` inside it, and takes the blocks in
/// it off the front of `shown`.
fn write_subtree<'a>(
    out: &mut Vec<u8>,
    epoch: &Epoch,
    first_leaf: u32,
    level: u32,
    windows: &[u32],
    shown: &mut &'a [(u32, Opening)],
    node: &impl Fn(&Epoch, u32, u32) -> Option<Node>,
) -> Option<()> {
    let start = epoch.start + first_leaf;
    let end = u64::from(start) + (1 << level);
    let blocks: &'a [(u32, Opening)] = *shown;
    let block = blocks.split_first().filter(|(block, _)| u64::from(block.0) < end);
    let window = windows.get(windows.partition_point(|&window| window <= start)).filter(|&&window| u64::from(window) < end);
    if block.is_none() && window.is_none() {
        out.push(CLOSED);
        write_node(out, &node(epoch, first_leaf, level)?);
        return Some(());
    }
    out.push(OPEN);
    if level == 0 {
        let ((_, opening), rest) = block?;
        write_opening(out, opening);
        write_node(out, &node(epoch, first_leaf, 0)?);
        *shown = rest;
        return Some(());
    }
    write_subtree(out, epoch, first_leaf, level - 1, windows, shown, node)?;
    write_subtree(out, epoch, first_leaf + (1 << (level - 1)), level - 1, windows, shown, node)
}

/// What the prover keeps between proofs.
#[derive(Default)]
pub struct NodeCache {
    /// The history tree nodes that end in blocks above the finalized tip, by last block and level.
    /// The database holds the others. A block's hash fixes the chain below it, so an entry never
    /// changes.
    nodes: RefCell<HashMap<(block::Hash, u32), Node>>,
    /// The last PROOF built, and its tip.
    proof: RefCell<Option<(block::Hash, Vec<u8>)>>,
}

/// The chain a proof is cut from: a non-finalized chain, if there is one, on top of the database.
pub(crate) struct ProofChain<'a> {
    db: &'a ZebraDb,
    chain: Option<Arc<Chain>>,
    nodes: &'a NodeCache,
}

impl<'a> ProofChain<'a> {
    /// Our best chain.
    pub(crate) fn best(db: &'a ZebraDb, non_finalized: &NonFinalizedState, nodes: &'a NodeCache) -> Self {
        Self { db, chain: non_finalized.best_chain().cloned(), nodes }
    }

    /// The best chain that holds `hash`, which a finalized block needs no non-finalized chain for.
    pub(crate) fn holding(db: &'a ZebraDb, non_finalized: &NonFinalizedState, nodes: &'a NodeCache, hash: block::Hash) -> Self {
        Self { db, chain: non_finalized.find_chain(|chain| chain.contains_block_hash(hash)), nodes }
    }

    fn tip_height(&self) -> Option<u32> {
        match &self.chain {
            Some(chain) => Some(chain.non_finalized_tip_height().0),
            None => self.db.finalized_tip_height().map(|height| height.0),
        }
    }

    pub(crate) fn hash(&self, height: u32) -> Option<block::Hash> {
        self.chain.as_ref().and_then(|chain| chain.hash_by_height(Height(height))).or_else(|| self.db.hash(Height(height)))
    }

    /// The openings of our blocks at `heights`.
    // @Speed: From NU5 on, each opening reads a whole block for its authorizing data root, which
    // the database does not keep.
    fn open(&self, heights: &[u32]) -> Option<Vec<Opening>> {
        let (db, chain, network) = (self.db, self.chain.as_ref(), self.db.network());
        heights
            .par_iter()
            .map(|&height| {
                let id = HashOrHeight::Height(Height(height));
                let recent = chain.and_then(|chain| chain.block(id));
                let header = match recent {
                    Some(recent) => recent.block.header.clone(),
                    None => db.block_header(id)?,
                };
                let commits_past_header = matches!(
                    header.commitment(&network, Height(height)),
                    Ok(block::Commitment::ChainHistoryBlockTxAuthCommitment(_))
                );
                let mut opening = Opening { header: (*header).clone(), history_root: [0; 32], auth_data_root: [0; 32] };
                if commits_past_header {
                    opening.auth_data_root = match recent {
                        Some(recent) => recent.block.auth_data_root(),
                        None => db.block(id).ok()??.auth_data_root(),
                    }
                    .into();
                    if network.crosslink_is_active(Height(height)) {
                        opening.history_root = match recent {
                            Some(recent) => recent.pointer_history.as_ref()?.root(),
                            None => db.pow_history_root(Height(height))?,
                        };
                    }
                }
                Some(opening)
            })
            .collect()
    }

    fn header(&self, height: u32) -> Option<Arc<Header>> {
        let id = HashOrHeight::Height(Height(height));
        match self.chain.as_ref().and_then(|chain| chain.block(id)) {
            Some(block) => Some(block.block.header.clone()),
            None => self.db.block_header(id),
        }
    }

    /// The perfect subtree of `epoch`'s tree at `level` that starts at `first_leaf`.
    fn node(&self, epoch: &Epoch, first_leaf: u32, level: u32) -> Option<Node> {
        let end = Height(epoch.start + first_leaf + ((1u32 << level) - 1));
        let Some((chain, hash)) = self.chain.as_ref().and_then(|chain| Some((chain, chain.hash_by_height(end)?))) else {
            return Node::read(epoch.upgrade, &self.db.flyclient_node(end, level as u8)?);
        };
        let cached = self.nodes.nodes.borrow().get(&(hash, level)).cloned();
        if cached.is_some() {
            return cached;
        }
        let node = if level == 0 {
            let id = HashOrHeight::Height(end);
            let roots = BlockCommitmentTreeRoots {
                sapling: &chain.sapling_tree(id)?.root(),
                orchard: &chain.orchard_tree(id)?.root(),
                ironwood: &chain.ironwood_tree(id)?.root(),
            };
            Node::from_block(&self.db.network(), chain.block(id)?.block.clone(), roots)?
        } else {
            let left = self.node(epoch, first_leaf, level - 1)?;
            left.combine(&self.node(epoch, first_leaf + (1 << (level - 1)), level - 1)?)?
        };
        self.nodes.nodes.borrow_mut().insert((hash, level), node.clone());
        Some(node)
    }

    /// The history trees below the block at `height`, and their roots. `None` when a node is
    /// missing.
    fn trees(&self, height: u32) -> Option<(Vec<Epoch>, Vec<Node>)> {
        if !self.db.flyclient_nodes_ready() {
            return None;
        }
        let epochs = epochs(&self.db.network(), height);
        let roots = epochs
            .iter()
            .map(|epoch| root(epoch.leaves, &|first_leaf, level| self.node(epoch, first_leaf, level)))
            .collect::<Option<Vec<_>>>()?;
        Some((epochs, roots))
    }

    /// The proof for our tip at `tip_height`. `None` when the chain has no history tree yet or a
    /// node is missing.
    fn proof(&self, tip_height: u32) -> Option<Vec<u8>> {
        if !self.db.flyclient_nodes_ready() {
            return None;
        }
        let network = self.db.network();
        let node = |epoch: &Epoch, first_leaf, level| self.node(epoch, first_leaf, level);
        let tip = self.open(&[tip_height])?.pop()?;
        let heights = heights_shown(&network, tip_height, &tip.header.hash(), &node)?;
        let openings = self.open(&heights)?;
        let shown: Vec<(u32, Opening)> = heights.into_iter().zip(openings).collect();
        write_proof(&network, tip_height, &tip, &shown, &node)
    }

    /// Drops the cached nodes that the database holds by now.
    fn forget_finalized(&self) {
        let finalized_height = self.db.finalized_tip_height().map_or(0, |height| u64::from(height.0));
        self.nodes.nodes.borrow_mut().retain(|_, node| node.v1().end_height > finalized_height);
    }

    /// What our chain weighs, for comparing peers' proofs with it. `None` while there is no tip.
    pub(crate) fn weigh(&self) -> Option<OurWork> {
        self.forget_finalized();
        let tip_height = self.tip_height()?;
        let first_recent = tip_height.saturating_sub(BEHIND_BLOCKS - 1);
        let work_at = |height| Some(self.header(height)?.difficulty_threshold.to_work()?.as_u128());
        Some(OurWork {
            total: self.trees(tip_height).map(|(_, roots)| roots.iter().map(Node::work).sum()),
            recent: (first_recent..=tip_height).filter_map(work_at).sum(),
            recent_blocks: tip_height - first_recent + 1,
        })
    }
}

/// What our best chain weighs, counted as a proof counts it.
#[derive(Clone, Copy, Debug)]
pub struct OurWork {
    /// The work of the history trees below our tip. `None` while the trees' nodes are not all in
    /// the database.
    pub total: Option<u128>,
    /// The work of our last `recent_blocks` blocks: `BEHIND_BLOCKS`, or all of a shorter chain.
    pub recent: u128,
    pub recent_blocks: u32,
}

/// The PROOF answering a PROOF_REQ: for the chain's tip, or "no proof to offer".
fn serve_proof(chain: &ProofChain, packet_type: u8) -> Vec<u8> {
    let no_proof = [&[packet_type][..], &0u32.to_le_bytes()].concat();
    let Some((height, hash)) = chain.tip_height().and_then(|height| Some((height, chain.hash(height)?))) else {
        return no_proof;
    };
    if let Some((_, packet)) = chain.nodes.proof.borrow().as_ref().filter(|(tip_hash, _)| *tip_hash == hash) {
        return packet.clone();
    }
    let started = Instant::now();
    chain.forget_finalized();
    let Some(proof) = chain.proof(height) else {
        return no_proof;
    };
    let mut packet = [&[packet_type][..], proof.as_slice()].concat();
    tracing::info!(name: "flyclient.built", tip_height = height, bytes = packet.len(), ms = started.elapsed().as_millis() as u64);
    if packet.len() > MAX_MESSAGE_SIZE {
        tracing::warn!(name: "flyclient.proof_too_large", height, bytes = packet.len(), "the proof of our chain does not fit in a message");
        packet = no_proof;
    }
    chain.nodes.proof.replace(Some((hash, packet.clone())));
    packet
}

/// The tree holding work offset `position`, and the offset within it.
fn locate(works: &[u128], mut position: u128) -> Option<(usize, u128)> {
    for (e, &work) in works.iter().enumerate() {
        if position < work {
            return Some((e, position));
        }
        position -= work;
    }
    None
}

// ---------------------------------------------------------------------------
// Verifier.
// ---------------------------------------------------------------------------

fn proof_of_work_is_valid(network: &Network, header: &Header) -> bool {
    if network.disable_pow() {
        return true;
    }
    let Some(threshold) = header.difficulty_threshold.to_expanded() else {
        return false;
    };
    threshold <= network.target_difficulty_limit()
        && header.hash() <= threshold
        && header.solution.check(header).is_ok()
}

/// Whether `opening` is of a header at `height` that commits to `root` as the history tree of the
/// blocks before it; `None` is the first block of the first tree, which has nothing to commit to.
/// What the header does not commit to must be zero, or anyone could change a proof on its way.
fn commits_to(network: &Network, opening: &Opening, height: u32, root: Option<&Node>) -> bool {
    use block::Commitment::*;
    let root = root.map(Node::hash);
    let has_history = network.crosslink_is_active(Height(height));
    let terminator = if has_history { block::fat_pointer_history::crosslink(&opening.history_root) } else { [0; 32] };
    let no_history = opening.history_root == [0; 32];
    let header_only = no_history && opening.auth_data_root == [0; 32];
    match opening.header.commitment(network, Height(height)) {
        Ok(ChainHistoryActivationReserved) => header_only && root.is_none(),
        Ok(ChainHistoryRoot(actual)) => header_only && root == Some(actual.into()),
        Ok(ChainHistoryBlockTxAuthCommitment(actual)) => (has_history || no_history) && root.is_some_and(|root| {
            actual == block::ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
                &root.into(), &opening.auth_data_root.into(), &terminator,
            )
        }),
        _ => false,
    }
}

/// What a valid proof shows.
#[derive(Clone, Debug)]
pub struct Verified {
    pub tip_height: u32,
    pub tip_hash: block::Hash,
    pub tip_work: u128,
    /// The work of the blocks below the tip.
    pub work: u128,
    /// The height and hash of each block shown, lowest first. The tip is the last.
    pub shown: Vec<(u32, block::Hash)>,
}

const MALFORMED: &str = "malformed proof";
/// How many headers `verify` remembers before it starts over: a few megabytes of hashes.
const CHECKED_HEADERS: usize = 1 << 16;

/// Checks a PROOF without its packet type. `None` is a peer with no proof to offer.
///
/// The proof of work of the samples is checked last, since it costs the most, and that of the tip
/// first, so that whoever sends a false proof has mined a block for it. `checked` keeps the hashes
/// of headers whose proof of work held, so that a block shown again costs a lookup.
pub fn verify(network: &Network, body: &[u8], checked: &mut HashSet<block::Hash>) -> Result<Option<Verified>, &'static str> {
    if body.len() > MAX_MESSAGE_SIZE {
        return Err(MALFORMED);
    }
    let mut reader = Reader(body);
    let tip_height = reader.u32().ok_or(MALFORMED)?;
    if tip_height == 0 {
        return if reader.0.is_empty() { Ok(None) } else { Err(MALFORMED) };
    }
    let tip = reader.opening().ok_or(MALFORMED)?;
    let tip_hash = tip.header.hash();
    if !checked.contains(&tip_hash) && !proof_of_work_is_valid(network, &tip.header) {
        return Err("the tip has no valid proof of work");
    }

    let epochs = epochs(network, tip_height);
    let suffix_start = suffix_start(&epochs, tip_height).ok_or("no history tree below the tip")?;
    let mut trees = TreeReader { network, reader, roots: Vec::new(), work_below: 0, works_before: Vec::new(), shown: Vec::new() };
    for epoch in &epochs {
        let mut bag: Option<Node> = None;
        for (first_leaf, level) in peaks(epoch.leaves) {
            let peak = trees.subtree(epoch, first_leaf, level, bag.as_ref())?;
            bag = Some(append(bag.as_ref(), &peak).ok_or(MALFORMED)?);
        }
        let root = bag.ok_or(MALFORMED)?;
        trees.work_below += root.work();
        trees.roots.push(root);
    }
    let TreeReader { reader, roots, work_below: work, works_before, shown, .. } = trees;
    if !reader.0.is_empty() {
        return Err(MALFORMED);
    }
    if !commits_to(network, &tip, tip_height, roots.last()) {
        return Err("the tip does not commit to the blocks before it");
    }

    let suffix = shown.partition_point(|block| block.height < suffix_start);
    if shown.len() - suffix != (tip_height - suffix_start) as usize {
        return Err("a block of the suffix is missing");
    }
    let octaves = octaves(work, work - shown[suffix].work_before).ok_or("the suffix holds too little of the work")?;
    let mut wanted = vec![false; shown.len()];
    wanted[suffix..].fill(true);
    for epoch in &epochs[1..] {
        let first = shown.binary_search_by_key(&epoch.start, |block| block.height).map_err(|_| "a history tree is not tied to the tip")?;
        wanted[first] = true;
    }
    for position in positions(network, tip_height, &tip_hash, &roots, octaves) {
        let sample = shown
            .partition_point(|block| block.work_before <= position)
            .checked_sub(1)
            .filter(|&i| position - shown[i].work_before < shown[i].work)
            .ok_or("no block is shown at a sampled offset")?;
        wanted[sample] = true;
    }
    if wanted.contains(&false) {
        return Err("a block is shown that was not sampled");
    }

    let tip_work = tip.header.difficulty_threshold.to_work().ok_or("bad header difficulty")?.as_u128();
    for (height, work_before, work) in shown.iter().map(|block| (block.height, block.work_before, block.work)).chain([(tip_height, work, tip_work)]) {
        let Some((window, start)) = window_start(network, &epochs, height) else {
            continue;
        };
        let start_at = works_before.binary_search_by_key(&start, |&(height, _)| height).map_err(|_| "the work of a difficulty window is not shown")?;
        // Works and compact targets are rounded down. One more for each block outweighs the first
        // rounding, and one percent less the second.
        let window_work = work_before - works_before[start_at].1 + u128::from(height - start);
        let least_percent = (100 - POW_MAX_ADJUST_UP_PERCENT - 1) as u128;
        if work.saturating_mul(u128::from(window) * least_percent) > window_work.saturating_mul(100) {
            return Err("a block has more work than the difficulty adjustment allows it");
        }
    }

    let unchecked: Vec<&Shown> = shown.iter().filter(|block| !checked.contains(&block.hash)).collect();
    if !unchecked.par_iter().all(|block| proof_of_work_is_valid(network, &block.header)) {
        return Err("a sampled header has no valid proof of work");
    }
    if checked.len() + unchecked.len() >= CHECKED_HEADERS {
        checked.clear();
    }
    checked.extend(unchecked.iter().map(|block| block.hash).chain([tip_hash]));

    let shown = shown.iter().map(|block| (block.height, block.hash)).chain([(tip_height, tip_hash)]).collect();
    Ok(Some(Verified { tip_height, tip_hash, tip_work, work, shown }))
}

/// A block that a proof shows.
struct Shown {
    height: u32,
    hash: block::Hash,
    header: Header,
    /// The work of all blocks before this one, back to the first history tree.
    work_before: u128,
    work: u128,
}

/// Reads the trees of a proof from the left, and folds each from what the proof shows of it.
struct TreeReader<'a> {
    network: &'a Network,
    reader: Reader<'a>,
    /// The roots of the trees read so far.
    roots: Vec<Node>,
    /// The work of those trees.
    work_below: u128,
    /// The first height of each subtree read so far, and the work of all blocks before it.
    works_before: Vec<(u32, u128)>,
    /// The blocks shown so far.
    shown: Vec<Shown>,
}

impl TreeReader<'_> {
    /// Reads the perfect subtree of `epoch`'s tree at `level` that starts at `first_leaf`. `bag` is
    /// the root of the tree of the leaves before it.
    fn subtree(&mut self, epoch: &Epoch, first_leaf: u32, level: u32, bag: Option<&Node>) -> Result<Node, &'static str> {
        self.works_before.push((epoch.start + first_leaf, self.work_below + bag.map_or(0, Node::work)));
        let node = match self.reader.u8() {
            Some(CLOSED) => self.reader.node(epoch.upgrade).ok_or(MALFORMED)?,
            Some(OPEN) if level == 0 => self.leaf(epoch, first_leaf, bag)?,
            Some(OPEN) => {
                let left = self.subtree(epoch, first_leaf, level - 1, bag)?;
                let bag = append(bag, &left).ok_or(MALFORMED)?;
                let right = self.subtree(epoch, first_leaf + (1 << (level - 1)), level - 1, Some(&bag))?;
                left.combine(&right).ok_or(MALFORMED)?
            }
            _ => return Err(MALFORMED),
        };
        let start = u64::from(epoch.start + first_leaf);
        if (node.v1().start_height, node.v1().end_height) != (start, start + (1 << level) - 1) {
            return Err("a node covers other blocks than its place in the tree does");
        }
        Ok(node)
    }

    fn leaf(&mut self, epoch: &Epoch, first_leaf: u32, bag: Option<&Node>) -> Result<Node, &'static str> {
        let height = epoch.start + first_leaf;
        let opening = self.reader.opening().ok_or(MALFORMED)?;
        let node = self.reader.node(epoch.upgrade).ok_or(MALFORMED)?;
        let header = &opening.header;
        let hash = header.hash();
        let leaf = node.v1();
        let time = u32::try_from(header.time.timestamp()).map_err(|_| "bad header time")?;
        let work = header.difficulty_threshold.to_work().ok_or("bad header difficulty")?.as_u128();
        let leaf_is_header = leaf.subtree_commitment == hash.0
            && (leaf.start_time, leaf.end_time) == (time, time)
            && (leaf.start_target, leaf.end_target) == (header.difficulty_threshold.0, header.difficulty_threshold.0)
            && node.work() == work;
        if !leaf_is_header {
            return Err("a leaf does not describe its header");
        }
        // The first block of a tree commits to the whole tree before it.
        if !commits_to(self.network, &opening, height, bag.or(self.roots.last())) {
            return Err("a sampled header does not commit to the blocks before it");
        }
        let work_before = self.work_below + bag.map_or(0, Node::work);
        self.shown.push(Shown { height, hash, header: opening.header, work_before, work });
        Ok(node)
    }
}

// ---------------------------------------------------------------------------
// Packets. Integers are little-endian. A node is its ZIP 221 serialization behind a u16 length.
//
//   PROOF_REQ  (empty)
//   PROOF      tip height u32 (0: no proof to offer, and nothing follows), tip opening, then the
//              peaks of each history tree below the tip, oldest tree first, each a subtree
//
//   opening    header in its consensus serialization, certificate history root [32],
//              authorizing data root [32]
//   subtree    CLOSED, node; or OPEN and, for a single block, its opening and its leaf, else the
//              left half and the right half, each a subtree
// ---------------------------------------------------------------------------

const CLOSED: u8 = 0;
const OPEN: u8 = 1;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    fn opening(&mut self) -> Option<Opening> {
        let header = Header::zcash_deserialize(&mut self.0).ok()?;
        Some(Opening { header, history_root: self.array()?, auth_data_root: self.array()? })
    }
    fn node(&mut self, upgrade: NetworkUpgrade) -> Option<Node> {
        let len = usize::from(self.u16()?);
        Node::read(upgrade, self.take(len)?)
    }
}

fn write_opening(out: &mut Vec<u8>, opening: &Opening) {
    opening.header.zcash_serialize(&mut *out).expect("writing to a Vec does not fail");
    out.extend_from_slice(&opening.history_root);
    out.extend_from_slice(&opening.auth_data_root);
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    let bytes = node.to_bytes();
    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(&bytes);
}

// ---------------------------------------------------------------------------
// Which peers to download from. Nothing here is a mode of the node: each pass over the peers
// decides afresh from what each peer has proven and what its STATUS says.
// ---------------------------------------------------------------------------

/// A peer's tip must be more than this many blocks past our finalized tip before a proof is
/// asked of it. Up to the reorg limit a peer's blocks cannot finalize anything here, and the
/// margin beyond it keeps proofs out of the way of ordinary block relay.
pub const NEEDS_PROOF_BLOCKS: u32 = MAX_BLOCK_REORG_HEIGHT + MAX_BLOCK_REORG_HEIGHT / 10;
/// A proof stands for its peer until the peer's tip is this far past the one it stated when it was
/// asked. Half the slack, so two honest peers at one tip, each with a proof this old, still compare
/// as equal.
pub const REFRESH_BLOCKS: u32 = SLACK_BLOCKS / 2;
/// A node this many blocks behind is not synchronized: `SyncStatus::MIN_DIST_FROM_TIP` in zebrad.
/// A peer that states a tip this far past ours is asked for a proof.
pub const BEHIND_BLOCKS: u32 = 20;
/// The wait before asking a peer again, doubled for each ask it has left unanswered. A proof is a
/// few megabytes, which a slow link takes some seconds to carry.
const ASK_INTERVAL: Duration = Duration::from_secs(10);
/// The least time between two proofs from one peer, so that a peer whose tip races ahead cannot
/// keep us verifying.
const PROOF_INTERVAL: Duration = Duration::from_secs(30);
/// A peer that has left more asks than this unanswered counts as having no proof to give.
const ASKS_BEFORE_GIVING_UP: u32 = 2;
/// A peer is served one proof in this long; an honest one asks far less often.
const SERVE_INTERVAL: Duration = Duration::from_secs(5);

/// The work a peer has shown.
#[derive(Clone, Copy, Debug)]
pub struct Proven {
    pub work: u128,
    pub tip_height: u32,
    /// `SLACK_BLOCKS` blocks' work at the proven tip's difficulty.
    pub slack: u128,
    /// The tip the peer stated when it was asked.
    pub stated_height: u32,
}

/// Where the chain a peer proved leaves ours below our finalized tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fork {
    /// The lowest sampled height at which the two differ. The chains split here or lower.
    pub height: u32,
    /// Whether the peer's chain holds clearly more work than ours (`outweighs_ours`).
    pub heavier: bool,
}

/// What the sync loop remembers about one connected peer.
#[derive(Debug, Default)]
pub struct PeerState {
    pub proven: Option<Proven>,
    /// The height and hash of each block the last proof showed, lowest first.
    shown: Vec<(u32, block::Hash)>,
    /// When the last proof arrived, in UNIX seconds.
    proven_at: i64,
    /// Set when the peer's last proof showed a chain that leaves ours below our finalized tip.
    pub fork: Option<Fork>,
    /// Whether an ask is open that a proof may still answer.
    pending: bool,
    asked_at: Option<Instant>,
    /// The tip the peer stated at the last ask.
    stated_height: u32,
    unanswered: u32,
    served_at: Option<Instant>,
}

/// What a peer's STATUS and HELLO say, for one pass.
#[derive(Clone, Copy, Debug)]
pub struct PeerView {
    pub offers_proofs: bool,
    pub tip_height: u32,
}

impl PeerView {
    fn needs_proof(&self, our_finalized_height: u32) -> bool {
        self.tip_height > our_finalized_height.saturating_add(NEEDS_PROOF_BLOCKS)
    }
}

impl PeerState {
    fn current_proof(&self, view: &PeerView) -> Option<Proven> {
        self.proven.filter(|proven| view.tip_height < proven.stated_height.saturating_add(REFRESH_BLOCKS))
    }

    /// Whether the peer states a tip that would make us unsynchronized, and what it has proven
    /// does not settle it. A proof is renewed when our tip nears the proven one, and only once
    /// the peer's tip has moved on.
    fn sync_needs_proof(&self, view: &PeerView, our_tip_height: u32) -> bool {
        view.tip_height >= our_tip_height.saturating_add(BEHIND_BLOCKS)
            && self.proven.is_none_or(|proven| {
                proven.tip_height < our_tip_height.saturating_add(2 * BEHIND_BLOCKS)
                    && view.tip_height >= proven.stated_height.saturating_add(BEHIND_BLOCKS)
            })
    }

    /// How many blocks the peer's proven chain is past ours. A lead counts in height and in work,
    /// the smaller of the two: blocks of little work reach any height, and one block of great work
    /// is one block.
    fn lead(&self, our_tip_height: u32, ours: Option<&OurWork>) -> u32 {
        let Some(proven) = self.proven.filter(|_| self.fork.is_none()) else {
            return 0;
        };
        let by_height = proven.tip_height.saturating_sub(our_tip_height);
        let by_work = match ours {
            Some(&OurWork { total: Some(total), recent, recent_blocks, .. }) => {
                let more = proven.work.saturating_sub(total);
                more.saturating_mul(u128::from(recent_blocks)) / recent.max(1)
            }
            _ => u128::MAX,
        };
        by_work.min(u128::from(by_height)) as u32
    }

    /// Whether a block just committed at `height` belongs to a chain that this peer has proven to
    /// be well ahead of ours. `hash_at` reads the block's own chain, and `mined_at` is its header
    /// time.
    ///
    /// Below its suffix the proof shows only some of its chain's blocks, so a block that miners put
    /// on top of our own chain may pass for one of the peer's until our chain reaches a height the
    /// proof shows. The time tells those apart: everything the peer has proven was mined before it
    /// proved it.
    pub fn delivered(&self, our_tip_height: u32, ours: Option<&OurWork>, height: u32, mined_at: i64, hash_at: impl Fn(u32) -> Option<block::Hash>) -> bool {
        if self.lead(our_tip_height, ours) < BEHIND_BLOCKS || self.proven.is_none_or(|proven| height > proven.tip_height) {
            return false;
        }
        match self.shown[..self.shown.partition_point(|&(shown, _)| shown <= height)].last() {
            Some(&(shown, hash)) => hash_at(shown) == Some(hash) && (shown == height || mined_at <= self.proven_at),
            None => mined_at <= self.proven_at,
        }
    }

    fn gave_up(&self) -> bool {
        self.unanswered > ASKS_BEFORE_GIVING_UP
    }

    /// Forgets the peer's proof and counts the peer as having none to give.
    pub fn disown(&mut self) {
        self.proven = None;
        self.pending = false;
        self.unanswered = ASKS_BEFORE_GIVING_UP + 1;
    }

    /// Whether to send the peer a PROOF_REQ now. Counts the ask when it says yes.
    pub fn ask(&mut self, view: &PeerView, our_tip_height: u32, our_finalized_height: u32, now: Instant) -> bool {
        let wait = if self.unanswered == 0 { PROOF_INTERVAL } else { ASK_INTERVAL * (1 << self.unanswered.min(4)) };
        let due = self.asked_at.is_none_or(|asked_at| now.duration_since(asked_at) >= wait);
        let wanted = (view.needs_proof(our_finalized_height) && self.current_proof(view).is_none()) || self.sync_needs_proof(view, our_tip_height);
        if !(view.offers_proofs && wanted && due) {
            return false;
        }
        self.asked_at = Some(now);
        self.stated_height = view.tip_height;
        self.unanswered += 1;
        self.pending = true;
        true
    }

    /// Whether to answer the peer's PROOF_REQ now.
    pub fn serve(&mut self, now: Instant) -> bool {
        if self.served_at.is_some_and(|served_at| now.duration_since(served_at) < SERVE_INTERVAL) {
            return false;
        }
        self.served_at = Some(now);
        true
    }

    fn no_proof_offered(&mut self) {
        self.pending = false;
        self.unanswered = self.unanswered.max(ASKS_BEFORE_GIVING_UP + 1);
    }

    /// Whether a PROOF from the peer answers an ask. The next one does not until we ask again.
    pub fn take_proof(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }

    /// Records what the peer's PROOF, received at `received_at` in UNIX seconds, was found to
    /// prove. Returns that and the blocks it showed, or nothing if the peer has no proof to offer.
    pub fn on_verified(&mut self, verified: Option<Verified>, received_at: i64) -> Option<(Proven, Vec<(u32, block::Hash)>)> {
        let Some(Verified { tip_height, tip_work, work, shown, .. }) = verified else {
            self.no_proof_offered();
            return None;
        };
        let proven = Proven {
            work,
            tip_height,
            slack: tip_work.saturating_mul(u128::from(SLACK_BLOCKS)),
            stated_height: self.stated_height,
        };
        self.proven = Some(proven);
        self.shown = shown.clone();
        self.proven_at = received_at;
        self.fork = None;
        self.unanswered = 0;
        Some((proven, shown))
    }
}

// ---------------------------------------------------------------------------
// The thread that builds and verifies proofs, which take too long for the sync loop.
// ---------------------------------------------------------------------------

/// Work past this many waiting jobs is dropped: the peer asks again, or is asked again.
const JOBS_WAITING: usize = 16;

enum Job {
    Serve { db: ZebraDb, chain: Option<Arc<Chain>> },
    Verify { body: Vec<u8>, received_at: i64 },
}

pub(crate) enum Done {
    /// The PROOF to send to the peer.
    Packet(Vec<u8>),
    /// What `verify` made of the peer's PROOF.
    Verified { result: Result<Option<Verified>, &'static str>, received_at: i64, bytes: usize, ms: u64 },
}

/// The sync loop's end of the thread.
pub(crate) struct ProofThread {
    jobs: SyncSender<(ConnectionKey, Job)>,
    done: Receiver<(ConnectionKey, Done)>,
}

impl ProofThread {
    /// The thread ends when this is dropped. It gives PROOFs `packet_type`.
    pub fn start(network: Network, packet_type: u8) -> Self {
        let (jobs, inbox) = sync_channel::<(ConnectionKey, Job)>(JOBS_WAITING);
        let (outbox, done) = channel();
        std::thread::Builder::new()
            .name("flyclient".to_owned())
            .spawn(move || {
                let nodes = NodeCache::default();
                let mut checked = HashSet::new();
                for (peer, job) in inbox {
                    if is_shutting_down() {
                        return;
                    }
                    let result = match job {
                        Job::Serve { db, chain } => Done::Packet(serve_proof(&ProofChain { db: &db, chain, nodes: &nodes }, packet_type)),
                        Job::Verify { body, received_at } => {
                            let started = Instant::now();
                            let result = verify(&network, &body, &mut checked);
                            Done::Verified { result, received_at, bytes: body.len(), ms: started.elapsed().as_millis() as u64 }
                        }
                    };
                    if outbox.send((peer, result)).is_err() {
                        return;
                    }
                    super::wake_sync_thread();
                }
            })
            .expect("a thread starts");
        ProofThread { jobs, done }
    }

    /// Answers the peer's PROOF_REQ with a proof of our best chain.
    pub fn serve(&self, peer: ConnectionKey, db: &ZebraDb, non_finalized: &NonFinalizedState) {
        let _ = self.jobs.try_send((peer, Job::Serve { db: db.clone(), chain: non_finalized.best_chain().cloned() }));
    }

    /// Verifies the peer's PROOF, given without its packet type.
    pub fn verify(&self, peer: ConnectionKey, body: &[u8], received_at: i64) {
        let _ = self.jobs.try_send((peer, Job::Verify { body: body.to_vec(), received_at }));
    }

    /// The work finished since the last call.
    pub fn done(&self) -> Vec<(ConnectionKey, Done)> {
        self.done.try_iter().collect()
    }
}

/// The lowest height at which a proof's blocks differ from ours at or below our finalized tip.
/// This node cannot reorg onto such a chain, so the proof says nothing about where to download
/// from: the caller forgets it, or it would keep our own chain's peers out.
pub fn fork_below_finality(db: &ZebraDb, shown: &[(u32, block::Hash)]) -> Option<u32> {
    let finalized_height = db.finalized_tip_height()?.0;
    shown
        .iter()
        .filter(|(height, hash)| *height <= finalized_height && db.hash(Height(*height)).is_some_and(|ours| ours != *hash))
        .map(|(height, _)| *height)
        .min()
}

/// Whether a proof shows clearly more work than our chain has, `our_work`.
///
/// @Todo: With a fork below our finalized tip this is Crosslink's open case, not an error in the
/// peer. The canonical chain is the one with trailing finality certificates, which need not be
/// the one with the most work, and the download filter ranks by work alone: a node syncing from
/// scratch beside both chains downloads the heavier one. Rank peers by finalized chain first
/// once a certificate chain can be proven as cheaply as work can.
pub fn outweighs_ours(our_work: Option<u128>, proven: &Proven) -> bool {
    our_work.is_some_and(|ours| proven.work > ours.saturating_add(proven.slack))
}

/// How many blocks we are behind the peers, as far as they have proven it, and whether a peer that
/// may be further ahead still owes a proof.
pub fn blocks_behind(our_tip_height: u32, ours: Option<&OurWork>, peers: &[(Option<&PeerState>, PeerView)]) -> (u32, bool) {
    let (mut behind, mut asking) = (0u32, false);
    for (state, view) in peers {
        if view.tip_height < our_tip_height.saturating_add(BEHIND_BLOCKS) || state.is_some_and(|state| state.fork.is_some()) {
            continue;
        }
        behind = behind.max(state.map_or(0, |state| state.lead(our_tip_height, ours)));
        asking |= view.offers_proofs && state.is_none_or(|state| !state.gave_up() && state.sync_needs_proof(view, our_tip_height));
    }
    (behind, asking && behind < BEHIND_BLOCKS)
}

/// Stops counting proven leads whose blocks do not arrive. A node that is behind does not mine, so
/// a peer that proves a lead and keeps its blocks to itself could otherwise hold every miner.
///
/// There is one for the node, and only a delivered block resets it. Peers cost nothing to replace,
/// so an account of each peer would let them take turns.
#[derive(Debug, Default)]
pub struct LeadWatch {
    /// How long a proven lead has held us since a block of a leading chain was last committed.
    held: Duration,
    last_pass: Option<Instant>,
}

impl LeadWatch {
    /// What to report of `blocks_behind`'s result: nothing once a lead has held us for `limit`.
    pub fn report(&mut self, behind: u32, asking: bool, limit: Duration, now: Instant) -> (u32, bool) {
        let since_last_pass = self.last_pass.replace(now).map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        if self.held < limit && behind >= BEHIND_BLOCKS {
            self.held += since_last_pass;
            if self.held >= limit {
                tracing::warn!(name: "flyclient.lead_withheld", behind, held = ?self.held, "peers proved a lead and no block of it arrives; not waiting for it");
            }
        }
        if self.held < limit {
            (behind, asking)
        } else {
            (0, false)
        }
    }

    /// A block of a leading chain was committed (`PeerState::delivered`).
    pub fn delivered(&mut self) {
        self.held = Duration::ZERO;
    }
}

/// Whether block downloads may start from each peer, in the order given.
///
/// A peer whose proof shows clearly less work than another connected peer's is left out: its
/// chain is a shorter fork or an older tip, and following it far enough finalizes blocks that no
/// later reorg can undo. A peer far enough ahead to need a proof is left out until it gives one.
/// A peer that cannot give one is used only while no connected peer can. A peer whose tip is
/// near our finalized tip is always used, whatever any proof says: its blocks finalize nothing
/// here that a reorg could not undo, so no proof, true or forged, can turn this node away from
/// the peers at its own tip.
pub fn download_sources(our_finalized_height: u32, peers: &[(Option<&PeerState>, PeerView)]) -> Vec<bool> {
    #[derive(PartialEq)]
    enum Standing {
        Fine,
        Lighter,
        Waiting,
        Unprovable,
    }
    let best = peers.iter().filter_map(|(state, _)| Some(state.as_ref()?.proven?.work)).max();
    let standings: Vec<Standing> = peers
        .iter()
        .map(|(state, view)| {
            let current = state.and_then(|state| state.current_proof(view));
            match current {
                _ if !view.needs_proof(our_finalized_height) => Standing::Fine,
                Some(proven) if best.is_some_and(|best| proven.work.saturating_add(proven.slack) < best) => Standing::Lighter,
                Some(_) => Standing::Fine,
                None if view.offers_proofs && !state.is_some_and(PeerState::gave_up) => Standing::Waiting,
                None => Standing::Unprovable,
            }
        })
        .collect();
    let a_proof_is_to_be_had = standings.contains(&Standing::Waiting)
        || peers.iter().any(|(state, view)| state.is_some_and(|state| state.current_proof(view).is_some()));
    standings
        .iter()
        .map(|standing| *standing == Standing::Fine || (*standing == Standing::Unprovable && !a_proof_is_to_be_had))
        .collect()
}

/// A peer at most this many blocks past our tip is not one to sync toward: a new block reaches
/// peers at different times.
pub const AT_TIP_BLOCKS: u32 = 2;

/// Where block downloads are headed, as a person is told it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncTarget {
    /// No peer that downloads go to, or wait on, is more than `AT_TIP_BLOCKS` past our tip.
    #[default]
    AtTip,
    /// Downloads head for the tip at `height` that a peer states, and the peer proved that its
    /// chain holds more work than ours, with the proven tip at `proven_tip_height`.
    Proven { height: u32, proven_tip_height: u32 },
    /// Downloads head for the tip at `height` that a peer states, with no proof of more work than
    /// ours behind it.
    Claimed { height: u32, why: Unproven },
}

/// Why a peer's tip is only claimed. Of two peers at one height, the later reason is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unproven {
    /// The peer is close enough to our finalized tip that downloads from it need no proof.
    Near,
    /// The peer proved its chain's work, but no more than ours, or ours is not known yet.
    NoMoreThanOurs,
    /// No peer ahead can give a proof, so downloads go to the peers that cannot.
    Unprovable,
    /// The peer has been asked for a proof and has not given one.
    Asking,
}

/// What the sync loop shows of its peers' tips and proofs, to a person and to zebrad's sync status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSignal {
    /// Connected peers that have stated a tip.
    pub peers_with_tips: usize,
    /// What `LeadWatch::report` gives.
    pub blocks_behind: u32,
    pub asking_for_proof: bool,
    pub our_tip_height: u32,
    pub target: SyncTarget,
    /// What `heavier_fork_height` gives.
    pub heavier_fork_height: Option<u32>,
}

/// Where block downloads are headed: the highest tip among the peers that downloads go to or wait
/// on, and whether a proof of more work than ours stands behind it. A proven tip is told over a
/// higher claimed one, since downloads wait for a proof before they go past it. `our_work` is
/// `OurWork::total`. A peer whose chain leaves ours below our finalized tip is never the target.
pub fn sync_target(our_tip_height: u32, our_finalized_height: u32, our_work: Option<u128>, peers: &[(Option<&PeerState>, PeerView)]) -> SyncTarget {
    let sources = download_sources(our_finalized_height, peers);
    let mut proven: Option<(u32, u32)> = None;
    let mut claimed: Option<(u32, Unproven)> = None;
    for ((state, view), is_source) in peers.iter().zip(sources) {
        if view.tip_height <= our_tip_height.saturating_add(AT_TIP_BLOCKS) || state.is_some_and(|state| state.fork.is_some()) {
            continue;
        }
        let current = state.and_then(|state| state.current_proof(view));
        let needs_proof = view.needs_proof(our_finalized_height);
        let why = match current {
            Some(shown) if is_source && our_work.is_some_and(|ours| shown.work > ours) => {
                proven = proven.max(Some((view.tip_height, shown.tip_height)));
                continue;
            }
            _ if is_source && !needs_proof => Unproven::Near,
            Some(_) if is_source => Unproven::NoMoreThanOurs,
            None if is_source => Unproven::Unprovable,
            None if needs_proof && view.offers_proofs && !state.is_some_and(PeerState::gave_up) => Unproven::Asking,
            _ => continue,
        };
        claimed = claimed.max(Some((view.tip_height, why)));
    }
    match (proven, claimed) {
        (Some((height, proven_tip_height)), _) => SyncTarget::Proven { height, proven_tip_height },
        (None, Some((height, why))) => SyncTarget::Claimed { height, why },
        (None, None) => SyncTarget::AtTip,
    }
}

/// The lowest height at or below which a chain that a peer proved, with clearly more work than
/// ours, splits from ours below our finalized tip.
pub fn heavier_fork_height(peers: &[(Option<&PeerState>, PeerView)]) -> Option<u32> {
    peers.iter().filter_map(|(state, _)| state.as_ref()?.fork.filter(|fork| fork.heavier)).map(|fork| fork.height).min()
}

#[cfg(test)]
mod tests {
    use rand::{RngExt, SeedableRng};

    use super::*;

    const BRANCH_ID: u32 = 0xC2D6_D0B4;

    fn leaf(k: u32, work: u64) -> NodeData {
        NodeData {
            consensus_branch_id: BRANCH_ID,
            subtree_commitment: [k as u8; 32],
            start_time: k,
            end_time: k,
            start_target: k,
            end_target: k,
            subtree_total_work: work.into(),
            start_height: u64::from(k) + 1,
            end_height: u64::from(k) + 1,
            ..Default::default()
        }
    }

    /// The perfect subtrees of a tree of `works.len()` leaves, built the way the database
    /// builds them.
    fn store(works: &[u64]) -> HashMap<(u32, u32), Node> {
        let store = RefCell::new(HashMap::new());
        for (k, &work) in works.iter().enumerate() {
            let k = k as u32;
            let get = |lo, level| store.borrow().get(&(lo, level)).cloned();
            let nodes = completed_nodes(k, Node::V1(leaf(k, work)), &get).unwrap();
            for (level, node) in nodes.into_iter().enumerate() {
                store.borrow_mut().insert((k + 1 - (1 << level), level as u32), node);
            }
        }
        store.into_inner()
    }

    #[test]
    fn root_matches_zcash_history() {
        let works: Vec<u64> = (0..70).map(|k| 1 + k * 7 % 13).collect();
        let store = store(&works);
        let get = |lo, level| store.get(&(lo, level)).cloned();
        let mut tree = zcash_history::Tree::<V1>::new(1, vec![(0, zcash_history::Entry::new_leaf(leaf(0, works[0])))], vec![]);
        for n in 1..=works.len() as u32 {
            if n > 1 {
                tree.append_leaf(leaf(n - 1, works[n as usize - 1])).unwrap();
            }
            let expected = V1::hash(tree.root_node().unwrap().data());
            assert_eq!(root(n, &get).unwrap().hash(), expected, "tree of {n} leaves");
        }
    }

    #[test]
    fn download_sources_follow_the_proofs() {
        // Heights in units of the reorg limit, which the thresholds follow.
        const L: u32 = MAX_BLOCK_REORG_HEIGHT;
        let proven = |work: u32, tip_height| PeerState { proven: Some(Proven { work: work.into(), tip_height, slack: L.into(), stated_height: tip_height + L }), ..Default::default() };
        let view = |offers_proofs, tip_height: u32| PeerView { offers_proofs, tip_height };
        let (long, short, unasked, silent) = (proven(2 * L, 2 * L), proven(L / 2, L / 2), PeerState::default(), PeerState { unanswered: 3, ..Default::default() });
        let (long_tip, short_tip) = (3 * L, 3 * L / 2);

        // A short fork beside a long chain is left out; alone, it is all there is.
        assert_eq!(download_sources(0, &[(Some(&long), view(true, long_tip)), (Some(&short), view(true, short_tip))]), [true, false]);
        assert_eq!(download_sources(0, &[(Some(&short), view(true, short_tip))]), [true]);
        // A peer near our finalized tip is used whatever the proofs say.
        assert_eq!(download_sources(6 * L / 5, &[(Some(&long), view(true, long_tip)), (Some(&short), view(true, short_tip)), (None, view(true, 9 * L / 4))]), [true, true, true]);
        assert_eq!(download_sources(short_tip - NEEDS_PROOF_BLOCKS - 1, &[(Some(&long), view(true, long_tip)), (Some(&short), view(true, short_tip))]), [true, false]);
        // A proof that was disowned stands for nothing, and its peer is not waited on.
        let mut disowned = proven(90 * L, long_tip);
        disowned.disown();
        assert_eq!(download_sources(0, &[(Some(&disowned), view(true, long_tip)), (Some(&short), view(true, short_tip))]), [false, true]);
        // A peer far ahead waits for its proof; one that cannot give any is used only while
        // nobody can.
        assert_eq!(download_sources(0, &[(Some(&unasked), view(true, long_tip)), (None, view(false, long_tip))]), [false, false]);
        assert_eq!(download_sources(0, &[(Some(&silent), view(true, long_tip)), (None, view(false, long_tip))]), [true, true]);
        assert_eq!(download_sources(0, &[(Some(&long), view(true, long_tip)), (None, view(false, long_tip))]), [true, false]);
        // A proof that its peer has outgrown no longer stands for it.
        assert_eq!(download_sources(0, &[(Some(&long), view(true, long_tip)), (Some(&short), view(true, 4 * L))]), [true, false]);
        assert_eq!(download_sources(0, &[(Some(&short), view(false, 4 * L))]), [true]);
    }

    /// `sync_target` and `heavier_fork_height` against a plain reading of their contracts, on
    /// random peers. Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one): our
    /// heights and work, and each peer's tip, proof, unanswered asks and fork.
    #[test]
    fn sync_target_is_the_highest_tip_downloads_go_to_and_proven_only_past_our_work() {
        use rand::{seq::SliceRandom, Rng};

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        const WORK: u128 = 1000;
        // Every distance is in units of the reorg limit, which the thresholds follow.
        const L: u32 = MAX_BLOCK_REORG_HEIGHT;
        let work_jitter = WORK * u128::from(L) / 2;
        let mut counts: HashMap<&str, u32> = HashMap::new();

        for _ in 0..20_000 {
            let our_finalized_height: u32 = rng.random_range(0..20 * L);
            let our_tip_height = our_finalized_height + rng.random_range(0..=L + 1);
            let our_work = rng.random_bool(0.85).then(|| u128::from(our_tip_height) * WORK + rng.random_range(0..work_jitter));
            let n = rng.random_range(0..=6);
            let owned: Vec<(Option<PeerState>, PeerView)> = (0..n)
                .map(|_| {
                    let tip_height = (our_tip_height + rng.random_range(0..9 * L / 2)).saturating_sub(L / 2);
                    let view = PeerView { offers_proofs: rng.random_bool(0.8), tip_height };
                    if rng.random_bool(0.1) {
                        return (None, view);
                    }
                    let mut state = PeerState { unanswered: rng.random_range(0..=4), ..Default::default() };
                    if rng.random_bool(0.6) {
                        let tip = tip_height.saturating_sub(rng.random_range(0..21 * L / 10));
                        state.proven = Some(Proven {
                            work: u128::from(tip) * WORK + rng.random_range(0..work_jitter),
                            tip_height: tip,
                            slack: u128::from(SLACK_BLOCKS) * WORK,
                            stated_height: tip_height.saturating_sub(rng.random_range(0..9 * L / 10)),
                        });
                    }
                    if rng.random_bool(0.12) {
                        state.disown();
                        state.fork = Some(Fork { height: rng.random_range(0..=our_finalized_height), heavier: rng.random_bool(0.5) });
                    }
                    (Some(state), view)
                })
                .collect();
            let peers: Vec<(Option<&PeerState>, PeerView)> = owned.iter().map(|(state, view)| (state.as_ref(), *view)).collect();

            let target = sync_target(our_tip_height, our_finalized_height, our_work, &peers);
            let fork = heavier_fork_height(&peers);

            // The contract, read plainly.
            let sources = download_sources(our_finalized_height, &peers);
            let current = |i: usize| peers[i].0.and_then(|state| state.proven).filter(|proven| peers[i].1.tip_height < proven.stated_height + REFRESH_BLOCKS);
            let needs_proof = |i: usize| peers[i].1.tip_height > our_finalized_height + NEEDS_PROOF_BLOCKS;
            let waiting = |i: usize| {
                !sources[i] && needs_proof(i) && current(i).is_none() && peers[i].1.offers_proofs && !peers[i].0.is_some_and(|state| state.unanswered > ASKS_BEFORE_GIVING_UP)
            };
            let in_play = |i: usize| {
                peers[i].1.tip_height > our_tip_height + AT_TIP_BLOCKS && !peers[i].0.is_some_and(|state| state.fork.is_some()) && (sources[i] || waiting(i))
            };
            let outweighs = |i: usize| sources[i] && current(i).is_some_and(|proven| our_work.is_some_and(|ours| proven.work > ours));
            let reason = |i: usize| {
                if waiting(i) {
                    Unproven::Asking
                } else if !needs_proof(i) {
                    Unproven::Near
                } else if current(i).is_some() {
                    Unproven::NoMoreThanOurs
                } else {
                    Unproven::Unprovable
                }
            };
            let best_proven = (0..n).filter(|&i| in_play(i) && outweighs(i)).map(|i| (peers[i].1.tip_height, current(i).unwrap().tip_height)).max();
            let best_claimed = (0..n).filter(|&i| in_play(i) && !outweighs(i)).map(|i| (peers[i].1.tip_height, reason(i))).max();
            let expected = match (best_proven, best_claimed) {
                (Some((height, proven_tip_height)), _) => SyncTarget::Proven { height, proven_tip_height },
                (None, Some((height, why))) => SyncTarget::Claimed { height, why },
                (None, None) => SyncTarget::AtTip,
            };
            assert_eq!(target, expected, "seed {seed} our tip {our_tip_height} finalized {our_finalized_height} work {our_work:?} peers {peers:?} sources {sources:?}");

            // What the words on screen rest on.
            match target {
                SyncTarget::Proven { height, .. } => assert!(height > our_tip_height + AT_TIP_BLOCKS && our_work.is_some()),
                SyncTarget::Claimed { why: Unproven::Unprovable, .. } => assert!((0..n).all(|i| !waiting(i) && current(i).is_none()), "seed {seed}"),
                SyncTarget::Claimed { why: Unproven::Asking, height } => assert!((0..n).any(|i| waiting(i) && peers[i].1.tip_height == height), "seed {seed}"),
                _ => {}
            }
            let expected_fork = (0..n).filter_map(|i| peers[i].0?.fork.filter(|fork| fork.heavier)).map(|fork| fork.height).min();
            assert_eq!(fork, expected_fork, "seed {seed}");
            assert!(fork.is_none_or(|height| height <= our_finalized_height));

            // The order the peers come in changes nothing.
            let mut shuffled = peers.clone();
            shuffled.shuffle(&mut rng);
            assert_eq!(sync_target(our_tip_height, our_finalized_height, our_work, &shuffled), target, "seed {seed}");
            assert_eq!(heavier_fork_height(&shuffled), fork, "seed {seed}");

            let name = match target {
                SyncTarget::AtTip => "at tip",
                SyncTarget::Proven { .. } => "proven",
                SyncTarget::Claimed { why: Unproven::Near, .. } => "claimed near",
                SyncTarget::Claimed { why: Unproven::NoMoreThanOurs, .. } => "claimed no more than ours",
                SyncTarget::Claimed { why: Unproven::Unprovable, .. } => "claimed unprovable",
                SyncTarget::Claimed { why: Unproven::Asking, .. } => "claimed asking",
            };
            *counts.entry(name).or_default() += 1;
            if fork.is_some() {
                *counts.entry("heavier fork").or_default() += 1;
            }
        }

        eprintln!("{counts:?}");
        for name in ["at tip", "proven", "claimed near", "claimed no more than ours", "claimed unprovable", "claimed asking", "heavier fork"] {
            assert!(counts.get(name).copied().unwrap_or(0) >= 200, "seed {seed}: only {:?} cases {name}", counts.get(name));
        }
    }

    /// `blocks_behind` on random chains of known work. Every run draws a fresh seed (set
    /// `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn a_node_is_behind_by_what_its_peers_have_proven_and_by_nothing_they_state() {
        use rand::Rng;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let mut counts: HashMap<&str, u32> = HashMap::new();

        for _ in 0..50_000 {
            // Our chain has `work` in every block. The peer leaves it `depth` blocks below our tip
            // and has `peer_work` in each block after that.
            let work = 1u128 << rng.random_range(10..60u32);
            let our_tip: u32 = rng.random_range(1..4_000_000);
            let ours = OurWork { total: Some(u128::from(our_tip) * work), recent: 20 * work, recent_blocks: 20 };
            let depth = rng.random_range(0..=our_tip.min(1000));
            let lead = 1u32 << rng.random_range(0..20u32);
            let lead = rng.random_range(lead / 2..=lead);
            let peer_work = match rng.random_range(0..4) {
                0 => work / 1000,
                1 => work * 1000,
                _ => work,
            };
            let proven_tip = our_tip + lead;
            let proven = Proven {
                work: u128::from(our_tip - depth) * work + u128::from(depth + lead) * peer_work,
                tip_height: proven_tip,
                slack: 0,
                stated_height: proven_tip,
            };
            let stated = proven_tip + rng.random_range(0..200);
            let view = PeerView { offers_proofs: rng.random_bool(0.8), tip_height: stated };
            let state = PeerState { proven: rng.random_bool(0.7).then_some(proven), unanswered: rng.random_range(0..=4), ..Default::default() };
            let (behind, asking) = blocks_behind(our_tip, Some(&ours), &[(Some(&state), view)]);
            let context = format!("seed {seed} tip {our_tip} depth {depth} lead {lead} stated {stated} work {work} {state:?}");
            let mut saw = |case| *counts.entry(case).or_default() += 1;

            if stated < our_tip + BEHIND_BLOCKS {
                assert_eq!((behind, asking), (0, false), "{context}");
                saw("level");
            } else if state.proven.is_none() {
                assert_eq!((behind, asking), (0, view.offers_proofs && !state.gave_up()), "{context}");
                saw("only stated");
            } else if peer_work == work {
                // Honest work counts in full.
                assert_eq!(behind, lead, "{context}");
                saw("proven");
            } else if peer_work < work {
                assert!(behind <= lead / 1000 + 1, "cheap blocks count for their work: {behind} {context}");
                saw("cheap blocks");
            } else {
                assert!(behind <= lead, "costly blocks count as blocks: {behind} {context}");
                saw("costly blocks");
            }
            assert!(!(asking && behind >= BEHIND_BLOCKS), "{context}");

            // Another peer's bare claim never changes how far behind we are, and a peer whose
            // chain leaves ours below our finalized tip counts for nothing.
            let bare = (None, PeerView { offers_proofs: true, tip_height: rng.random_range(0..=u32::MAX) });
            assert_eq!(blocks_behind(our_tip, Some(&ours), &[bare, (Some(&state), view)]).0, behind, "{context}");
            let forked = PeerState { proven: state.proven, fork: Some(Fork { height: 0, heavier: true }), ..Default::default() };
            assert_eq!(blocks_behind(our_tip, Some(&ours), &[(Some(&forked), view)]), (0, false), "{context}");
        }

        eprintln!("{counts:?}");
        for case in ["level", "only stated", "proven", "cheap blocks", "costly blocks"] {
            assert!(counts.get(case).copied().unwrap_or(0) >= 200, "seed {seed}: only {:?} cases {case}", counts.get(case));
        }
    }

    /// Peers that prove a lead on a simulated clock and then deliver all of it, some or none, one
    /// at a time or in turns, while our own miners extend our chain whenever the node lets them.
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn a_proven_lead_holds_only_while_its_blocks_arrive() {
        use rand::Rng;

        const LIMIT: Duration = Duration::from_secs(136);
        const WORK: u128 = 1000;

        /// A peer's chain: ours up to `fork`, its own blocks from there to `tip`.
        struct Prover {
            chain: u8,
            fork: u32,
            tip: u32,
            /// The last height it delivers, and the next one.
            delivers_to: u32,
            next: u32,
            next_at: Duration,
        }

        fn hash(chain: u8, height: u32) -> block::Hash {
            let mut hash = [chain; 32];
            hash[..4].copy_from_slice(&height.to_le_bytes());
            block::Hash(hash)
        }

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let mut counts: HashMap<&str, u32> = HashMap::new();

        for run in 0..3000 {
            // The chain id of the block at each height of our best chain. 0 is the shared history,
            // 100 our own miners.
            let start: u32 = rng.random_range(20..3000);
            let mut best = vec![0u8; start as usize + 1];
            let honest = rng.random_bool(0.4);
            let provers_n: u8 = if honest { 1 } else { rng.random_range(1..=3) };
            let slowest: u64 = rng.random_range(100..LIMIT.as_millis() as u64 - 5_000);
            let gap = |rng: &mut rand_chacha::ChaCha8Rng| Duration::from_millis(rng.random_range(10..slowest));
            let mut provers: Vec<Prover> = (1..=provers_n)
                .map(|chain| {
                    let fork = start - rng.random_range(0..10);
                    let tip = start + rng.random_range(BEHIND_BLOCKS..200);
                    let delivers_to = if honest {
                        tip
                    } else if rng.random_bool(0.5) {
                        fork
                    } else {
                        rng.random_range(fork..tip)
                    };
                    Prover { chain, fork, tip, delivers_to, next: fork + 1, next_at: gap(&mut rng) }
                })
                .collect();

            let mut watch = LeadWatch::default();
            let start_instant = Instant::now();
            let mut now = Duration::ZERO;
            // How long a lead has held us since the last block of a leading chain.
            let mut held = Duration::ZERO;
            let mut holding_since_pass = Duration::ZERO;
            let mut active = 0;
            let mut switch_at = Duration::ZERO;
            let mut mine_at = Duration::ZERO;
            let mut state = PeerState::default();
            let mut delivered_any = false;
            let mut was_stalled = false;

            for _ in 0..rng.random_range(200..2000) {
                let step = Duration::from_millis(rng.random_range(50..2000));
                now += step;
                holding_since_pass += step;
                let context = format!("seed {seed} run {run} at {now:?}");
                let our_tip = best.len() as u32 - 1;
                let ours = OurWork { total: Some(u128::from(our_tip) * WORK), recent: 20 * WORK, recent_blocks: 20 };

                // Reconnecting, or another peer taking its turn, brings a fresh proof.
                if now >= switch_at {
                    active = rng.random_range(0..provers.len());
                    switch_at = now + Duration::from_millis(rng.random_range(1_000..200_000));
                    let prover = &provers[active];
                    let owner = |height: u32| if height > prover.fork { prover.chain } else { 0 };
                    let mut heights: Vec<u32> = (0..rng.random_range(0..20)).map(|_| rng.random_range(1..=prover.tip)).collect();
                    heights.extend(prover.tip.saturating_sub(SUFFIX_BLOCKS)..=prover.tip);
                    heights.sort();
                    state = PeerState {
                        proven: Some(Proven { work: u128::from(prover.tip) * WORK, tip_height: prover.tip, slack: 0, stated_height: prover.tip }),
                        shown: heights.into_iter().map(|height| (height, hash(owner(height), height))).collect(),
                        proven_at: now.as_secs() as i64,
                        ..Default::default()
                    };
                }

                let prover = &mut provers[active];
                let view = PeerView { offers_proofs: true, tip_height: prover.tip };
                let (behind, asking) = blocks_behind(our_tip, Some(&ours), &[(Some(&state), view)]);
                assert_eq!(behind, prover.tip.saturating_sub(our_tip) * u32::from(prover.tip >= our_tip + BEHIND_BLOCKS), "{context}");
                if behind >= BEHIND_BLOCKS {
                    held += holding_since_pass;
                }
                holding_since_pass = Duration::ZERO;
                let reported = watch.report(behind, asking, LIMIT, start_instant + now);

                // The first pass has nothing to measure from, so the watch may trail by one step.
                let stalled = behind >= BEHIND_BLOCKS && reported.0 == 0;
                assert!(!stalled || held >= LIMIT, "held for only {held:?}: {context}");
                assert!(held < LIMIT + Duration::from_secs(2) || reported == (0, false), "still held after {held:?}: {context}");
                if honest {
                    assert!(!stalled, "an honest peer was cut off: {context}");
                    if behind < BEHIND_BLOCKS {
                        *counts.entry("honest peer caught us up").or_default() += 1;
                        break;
                    }
                }
                if stalled && !was_stalled {
                    let case = match (delivered_any, provers_n) {
                        (false, 1) => "delivered nothing",
                        (true, 1) => "delivered some and stopped",
                        _ => "took turns",
                    };
                    *counts.entry(case).or_default() += 1;
                }
                was_stalled = stalled;

                // A block of the peer's chain arrives, mined before the peer proved it.
                if now >= prover.next_at && prover.next <= prover.delivers_to {
                    let height = prover.next;
                    let (chain, fork) = (prover.chain, prover.fork);
                    let ours_before = best.clone();
                    let mined_at = state.proven_at - rng.random_range(0..10_000);
                    let counted = state.delivered(our_tip, Some(&ours), height, mined_at, |at| Some(hash(if at > fork { chain } else { 0 }, at)));
                    assert_eq!(counted, behind >= BEHIND_BLOCKS, "{context}");
                    if counted {
                        watch.delivered();
                        held = Duration::ZERO;
                        delivered_any = true;
                    }
                    prover.next += 1;
                    prover.next_at = now + gap(&mut rng);
                    if height > our_tip {
                        best = (0..=height).map(|at| if at > fork { chain } else { ours_before[at as usize] }).collect();
                    }
                }

                // Miners extend our chain while nothing holds them. Their blocks buy a withholding
                // peer no more time.
                let our_tip = best.len() as u32 - 1;
                if reported.0 < BEHIND_BLOCKS && now >= mine_at && !honest {
                    best.push(100);
                    mine_at = now + Duration::from_millis(rng.random_range(100..60_000));
                    let mined_at = now.as_secs() as i64 + 1;
                    assert!(!state.delivered(our_tip, Some(&ours), our_tip + 1, mined_at, |at| Some(hash(best[at as usize], at))), "{context}");
                    if stalled {
                        *counts.entry("mined past a withheld lead").or_default() += 1;
                    }
                }
            }
        }

        eprintln!("{counts:?}");
        for case in ["honest peer caught us up", "delivered nothing", "delivered some and stopped", "took turns", "mined past a withheld lead"] {
            assert!(counts.get(case).copied().unwrap_or(0) >= 20, "seed {seed}: only {:?} cases {case}", counts.get(case));
        }
    }

    /// A chain's headers and history trees, without its transactions.
    struct FakeChain {
        network: Network,
        tip: u32,
        /// By height. Genesis is in no tree, so its entry is never read.
        openings: Vec<Opening>,
        works: Vec<u128>,
        /// By the first height of the tree, first leaf and level.
        nodes: HashMap<(u32, u32, u32), Node>,
    }

    /// What is false about the block at one height, in a chain whose later headers commit to it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Lie {
        LeafWork,
        LeafTime,
        LeafHash,
        Commitment,
        /// More work than the difficulty adjustment allows.
        Difficulty,
    }

    impl FakeChain {
        /// A chain up to `tip` on a network whose upgrades fall at random heights, with random
        /// targets that move no faster than the difficulty adjustment lets them.
        fn random(rng: &mut rand_chacha::ChaCha8Rng, tip: u32, lie: Option<(u32, Lie)>) -> FakeChain {
            use zcash_primitives::bft::{BftBootstrap, ZcashCrosslinkParameters, PROTOTYPE_PARAMETERS};
            use zebra_chain::{
                parameters::testnet::{ConfiguredActivationHeights, RegtestParameters},
                work::{difficulty::{ExpandedDifficulty, U256}, equihash::Solution},
            };

            let mut upgrades: [u32; 5] = std::array::from_fn(|_| rng.random_range(1..=tip + 10));
            upgrades.sort_unstable();
            let network = Network::new_regtest(RegtestParameters {
                activation_heights: ConfiguredActivationHeights {
                    nu5: Some(upgrades[0]),
                    nu6_3: Some(upgrades[1]),
                    nu7: Some(upgrades[2]),
                    nu8: Some(upgrades[3]),
                    crosslink: Some(upgrades[4]),
                    ..Default::default()
                },
                crosslink: Some(ZcashCrosslinkParameters { bootstrap: BftBootstrap::Supplied, ..PROTOTYPE_PARAMETERS }),
                nsm_reissuance_height: Some(Height(upgrades[2])),
                ..Default::default()
            });

            let easiest: U256 = network.target_difficulty_limit().into();
            let hardest = U256::one() << 170;
            let mut targets: Vec<U256> = Vec::new();
            let mut trend = 100;
            let mut header = Header {
                version: 4,
                previous_block_hash: network.genesis_hash(),
                merkle_root: block::merkle::Root([0; 32]),
                commitment_bytes: [0; 32].into(),
                time: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
                difficulty_threshold: network.target_difficulty_limit().to_compact(),
                nonce: [0; 32].into(),
                solution: Solution::Regtest([0; 36]),
            };
            let genesis = Opening { header: header.clone(), history_root: [0; 32], auth_data_root: [0; 32] };
            let mut chain = FakeChain { network, tip, openings: vec![genesis], works: vec![0], nodes: HashMap::new() };
            let network = chain.network.clone();
            // The tree before the block, which its header commits to.
            let mut tree: Option<Node> = None;

            for height in 1..=tip {
                let lie = lie.filter(|(at, _)| *at == height).map(|(_, lie)| lie);
                let upgrade = NetworkUpgrade::current(&network, Height(height));
                let window = NetworkUpgrade::averaging_window_for_height(&network, Height(height));
                if rng.random_bool(0.01) {
                    trend = [0, 84, 84, 100, 132][rng.random_range(0..5)];
                }
                let last = &targets[targets.len().saturating_sub(window)..];
                let target = if last.is_empty() {
                    easiest >> rng.random_range(0..60u32)
                } else {
                    let count = U256::from(last.len());
                    let mean = last.iter().fold(U256::zero(), |sum, &target| sum + target / count);
                    let percent: u32 = if trend == 0 { rng.random_range(84..=132) } else { trend };
                    let honest = (mean / U256::from(100) * U256::from(percent)).clamp(hardest, easiest);
                    if lie == Some(Lie::Difficulty) { mean >> 12 } else { honest }
                };
                header.difficulty_threshold = ExpandedDifficulty::from(target).to_compact();
                targets.push(header.difficulty_threshold.to_expanded().unwrap().into());

                let commits_to_auth_data = upgrade >= NetworkUpgrade::Nu5 && height > 1;
                let auth_data_root = if commits_to_auth_data { rng.random() } else { [0; 32] };
                let (history_root, terminator) = if commits_to_auth_data && upgrade >= NetworkUpgrade::Crosslink {
                    let root: [u8; 32] = rng.random();
                    (root, block::fat_pointer_history::crosslink(&root))
                } else {
                    ([0; 32], [0; 32])
                };
                let mut committed = tree.as_ref().map_or([0; 32], Node::hash);
                if lie == Some(Lie::Commitment) {
                    committed[rng.random_range(0..32)] ^= rng.random_range(1..=255u8);
                }
                header.commitment_bytes = if commits_to_auth_data {
                    <[u8; 32]>::from(block::ChainHistoryBlockTxAuthCommitmentHash::from_commitments(&committed.into(), &auth_data_root.into(), &terminator)).into()
                } else {
                    committed.into()
                };
                header.merkle_root = block::merkle::Root(rng.random());
                header.nonce = rng.random::<[u8; 32]>().into();
                header.time += chrono::Duration::seconds(rng.random_range(1..100));

                let hash = header.hash();
                let time = header.time.timestamp() as u32;
                let work = header.difficulty_threshold.to_work().unwrap().as_u128();
                let mut v1 = NodeData {
                    consensus_branch_id: upgrade.branch_id().unwrap().into(),
                    subtree_commitment: hash.0,
                    start_time: time,
                    end_time: time,
                    start_target: header.difficulty_threshold.0,
                    end_target: header.difficulty_threshold.0,
                    start_sapling_root: rng.random(),
                    end_sapling_root: rng.random(),
                    subtree_total_work: work.into(),
                    start_height: height.into(),
                    end_height: height.into(),
                    sapling_tx: rng.random_range(0..1000),
                };
                match lie {
                    Some(Lie::LeafWork) => v1.subtree_total_work = (work + 1).into(),
                    Some(Lie::LeafTime) => v1.end_time += 1,
                    Some(Lie::LeafHash) => v1.subtree_commitment[0] ^= 1,
                    Some(Lie::Commitment | Lie::Difficulty) | None => {}
                }
                let leaf = match tree_version(upgrade).unwrap() {
                    1 => Node::V1(v1),
                    version => {
                        let v2 = NodeDataV2 { v1, start_orchard_root: rng.random(), end_orchard_root: rng.random(), orchard_tx: rng.random_range(0..1000) };
                        if version == 2 {
                            Node::V2(v2)
                        } else {
                            Node::V3(NodeDataV3 { v2, start_ironwood_root: rng.random(), end_ironwood_root: rng.random(), ironwood_tx: rng.random_range(0..1000) })
                        }
                    }
                };

                let epoch = epoch_of(&network, height).unwrap();
                let get = |first_leaf, level| chain.nodes.get(&(epoch.start, first_leaf, level)).cloned();
                let k = epoch.leaves - 1;
                let completed = completed_nodes(k, leaf, &get).unwrap();
                for (level, node) in completed.into_iter().enumerate() {
                    chain.nodes.insert((epoch.start, k + 1 - (1 << level), level as u32), node);
                }
                let get = |first_leaf, level| chain.nodes.get(&(epoch.start, first_leaf, level)).cloned();
                tree = root(epoch.leaves, &get);
                chain.openings.push(Opening { header: header.clone(), history_root, auth_data_root });
                chain.works.push(work);
                header.previous_block_hash = hash;
            }
            chain
        }

        fn node(&self, epoch: &Epoch, first_leaf: u32, level: u32) -> Option<Node> {
            self.nodes.get(&(epoch.start, first_leaf, level)).cloned()
        }

        /// The heights that the chain's proof shows below the tip, and the proof.
        fn prove(&self) -> (Vec<u32>, Vec<u8>) {
            let node = |epoch: &Epoch, first_leaf: u32, level: u32| self.node(epoch, first_leaf, level);
            let tip = &self.openings[self.tip as usize];
            let heights = heights_shown(&self.network, self.tip, &tip.header.hash(), &node).unwrap();
            let shown: Vec<(u32, Opening)> = heights.iter().map(|&height| (height, self.openings[height as usize].clone())).collect();
            let proof = write_proof(&self.network, self.tip, tip, &shown, &node).unwrap();
            (heights, proof)
        }
    }

    /// Proofs of random chains. Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay
    /// one).
    ///
    /// - An honest chain's proof verifies, and states the chain's work.
    /// - Changing, adding or removing bytes breaks it, unless that names another tip.
    /// - A lie about a block is refused exactly if the proof shows the block. One about its
    ///   difficulty needs an averaging window to be refused by.
    /// - A run of invented blocks that makes up half of the work after some block is shown.
    ///
    /// Regtest does not check proof of work, so `a_proof_of_mainnet_blocks_verifies` covers it.
    #[test]
    fn only_true_proofs_of_random_chains_verify() {
        use rand::Rng;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let mut counts: HashMap<String, u32> = HashMap::new();
        let mut checked = HashSet::new();
        let mut saw = |case: String| *counts.entry(case).or_default() += 1;

        for run in 0..200 {
            let longest = 1u32 << rng.random_range(2..13);
            let tip = rng.random_range(2..=longest);
            let lie = rng.random_bool(0.5).then(|| {
                let lie = [Lie::LeafWork, Lie::LeafTime, Lie::LeafHash, Lie::Commitment, Lie::Difficulty][rng.random_range(0..5)];
                // The tip has no leaf yet.
                let last = if matches!(lie, Lie::Commitment | Lie::Difficulty) { tip } else { tip - 1 };
                let first = if rng.random_bool(0.5) { last.saturating_sub(SUFFIX_BLOCKS).max(1) } else { 1 };
                (rng.random_range(first..=last), lie)
            });
            let context = format!("seed {seed} run {run} tip {tip} lie {lie:?}");
            let chain = FakeChain::random(&mut rng, tip, lie);
            let (heights, proof) = chain.prove();
            assert!(proof.len() < MAX_MESSAGE_SIZE, "{} bytes: {context}", proof.len());
            let verified = verify(&chain.network, &proof, &mut checked);

            if let Some((height, lie)) = lie {
                let shown = height == tip || heights.contains(&height);
                let has_window = height as usize > NetworkUpgrade::averaging_window_for_height(&chain.network, Height(height));
                let refused = shown && (lie != Lie::Difficulty || has_window);
                assert_eq!(verified.is_err(), refused, "{:?}: {context}", verified.err());
                saw(format!("{lie:?} {}", if refused { "refused" } else { "passed over" }));
                continue;
            }

            let verified = verified.unwrap_or_else(|error| panic!("{error}: {context}")).unwrap();
            let total: u128 = chain.works[..tip as usize].iter().sum();
            let hash = |height: u32| chain.openings[height as usize].header.hash();
            assert_eq!((verified.work, verified.tip_work), (total, chain.works[tip as usize]), "{context}");
            assert_eq!((verified.tip_height, verified.tip_hash), (tip, hash(tip)), "{context}");
            let expected: Vec<(u32, block::Hash)> = heights.iter().chain([&tip]).map(|&height| (height, hash(height))).collect();
            assert_eq!(verified.shown, expected, "{context}");
            saw(format!("true, {}", if heights.len() as u32 == tip - 1 { "all blocks shown" } else { "sampled" }));

            for _ in 0..50 {
                let mut changed = proof.clone();
                let at = rng.random_range(0..proof.len());
                match rng.random_range(0..4) {
                    0 => changed.truncate(at),
                    1 => changed.insert(at, rng.random()),
                    2 => {
                        changed.remove(at);
                    }
                    _ => changed[at] ^= rng.random_range(1..=255u8),
                }
                // Inserting or removing a byte beside its equal can leave the proof as it was.
                if changed == proof {
                    continue;
                }
                if let Ok(accepted) = verify(&chain.network, &changed, &mut checked) {
                    let accepted = accepted.unwrap_or_else(|| panic!("byte {at} makes it no proof: {context}"));
                    assert_ne!(accepted.tip_hash, verified.tip_hash, "byte {at} is not checked: {context}");
                    assert_eq!(accepted.work, total, "{context}");
                    saw("another tip".into());
                }
            }

            for _ in 0..20 {
                // The invented blocks are `invented..end`, and the honest chain is left at or
                // before `invented`.
                let farthest = 1u32 << rng.random_range(0..=(tip - 1).ilog2());
                let left_at = tip - rng.random_range(1..=farthest);
                let mut invented = rng.random_range(left_at..tip);
                let since: u128 = chain.works[left_at as usize..tip as usize].iter().sum();
                let mut work: u128 = 0;
                let mut end = invented;
                while work < since.div_ceil(2) {
                    if end < tip {
                        work += chain.works[end as usize];
                        end += 1;
                    } else {
                        invented -= 1;
                        work += chain.works[invented as usize];
                    }
                }
                assert!(heights.iter().any(|height| (invented..end).contains(height)), "blocks {invented}..{end} were not sampled: {context}");
                saw(format!("invented {} the suffix", if end + SUFFIX_BLOCKS > tip { "into" } else { "below" }));
            }
        }

        eprintln!("{counts:?}");
        for case in ["true, all blocks shown", "true, sampled", "LeafWork refused", "LeafTime refused", "LeafHash refused", "Commitment refused", "Difficulty refused", "another tip", "invented into the suffix", "invented below the suffix"] {
            assert!(counts.get(case).copied().unwrap_or(0) >= 5, "seed {seed}: only {:?} cases {case}", counts.get(case));
        }
    }

    /// Mainnet's first Heartwood block, proven under the block after it: real proof of work and
    /// a real header commitment.
    #[test]
    fn a_proof_of_mainnet_blocks_verifies() {
        use zebra_chain::{sapling, serialization::ZcashDeserializeInto};
        use zebra_test::vectors::{BLOCK_MAINNET_903000_BYTES, BLOCK_MAINNET_903001_BYTES, MAINNET_FINAL_SAPLING_ROOTS};

        let network = Network::Mainnet;
        let first: Arc<Block> = BLOCK_MAINNET_903000_BYTES.zcash_deserialize_into().unwrap();
        let second: Arc<Block> = BLOCK_MAINNET_903001_BYTES.zcash_deserialize_into().unwrap();
        let sapling = sapling::tree::Root::try_from(**MAINNET_FINAL_SAPLING_ROOTS.get(&903_000).unwrap()).unwrap();
        let no_root = Default::default();
        let roots = BlockCommitmentTreeRoots { sapling: &sapling, orchard: &no_root, ironwood: &no_root };
        let leaf = Node::from_block(&network, first.clone(), roots).unwrap();
        let node = |_: &Epoch, _: u32, _: u32| Some(leaf.clone());
        let open = |block: &Block| Opening { header: (*block.header).clone(), history_root: [0; 32], auth_data_root: [0; 32] };

        assert_eq!(heights_shown(&network, 903_001, &second.hash(), &node).unwrap(), [903_000]);
        let proof = write_proof(&network, 903_001, &open(&second), &[(903_000, open(&first))], &node).unwrap();
        let mut checked = HashSet::new();
        let verified = verify(&network, &proof, &mut checked).unwrap().unwrap();
        // A second reading rests on the headers remembered from the first.
        assert_eq!(verify(&network, &proof, &mut checked).unwrap().unwrap().shown, verified.shown);
        assert_eq!(verified.work, leaf.work());
        assert_eq!(verified.shown, [(903_000, first.hash()), (903_001, second.hash())]);

        // A header whose proof of work no longer holds is refused.
        let mut forged = open(&second);
        forged.header.nonce.0[0] ^= 1;
        assert!(!proof_of_work_is_valid(&network, &forged.header));
        let proof = write_proof(&network, 903_001, &forged, &[(903_000, open(&first))], &node).unwrap();
        assert_eq!(verify(&network, &proof, &mut checked).unwrap_err(), "the tip has no valid proof of work");
    }
}
