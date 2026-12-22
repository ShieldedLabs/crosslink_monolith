//! FlyClient: proofs of a chain's total proof of work, sampled from its ZIP 221 history trees.
//!
//! A peer names a tip header. Every header commits to the root of the history tree of the blocks
//! before it, and every tree node carries the total work beneath it, so the roots give the work
//! the peer claims. The verifier then picks random offsets into that work, and the peer shows the
//! block at each one: its header, its leaf, and the nodes that join the leaf to the root. A block
//! that was never mined has no valid header to show, so a chain padded with invented work fails
//! in proportion to the padding. (Bünz, Kiffer, Luu, Zamani: "FlyClient: Super-Light Clients for
//! Cryptocurrencies", 2019.)
//!
//! The tree starts again at each network upgrade, so a tip sits on one tree for each upgrade
//! below it. An upgrade's first block commits to the whole tree of the upgrade before it, which
//! chains the trees together.
//!
//! The tree's shape is ZIP 221's: the leaves split into perfect subtrees ("peaks") of falling
//! size, and the root folds the peaks together from the left. The node store holds the perfect
//! subtrees only; everything else is folded from them.
//!
//! # Difficulty adjustment is not checked
//!
//! Nothing checks that a sampled block's target is the one the difficulty adjustment gives it. A
//! miner may therefore put its work into one block of very high declared difficulty. Its
//! expected work is unchanged, but its luck is not: with a third of the honest hash rate it
//! shows more work than the honest chain about 28% of the time (the difficulty-raising attack,
//! FlyClient section 6.1). More connected honest peers do not help against it, because one
//! connection is enough to show the proof.
//!
//! The check is left out on purpose. A sound one needs the 28 leaves before each sample proven
//! against the same root, which about triples a proof, and it would buy little. A proof here
//! only chooses where block downloads start; it never makes a block valid. Full validation
//! refuses the forged block and the node drops the peer that sent it. So the most a forged proof
//! can do is keep lighter peers out for a time, and `download_sources` and `fork_below_finality`
//! bound that: never the peers near this node's own tip, and never by a chain that differs from
//! what this node has finalized. What is left is a node far behind the tip, held up by a forger
//! that proves its work and then serves nothing, until the honest chain outgrows the claim.
//!
//! @Todo: Stop counting the proof of a peer that is asked for blocks and delivers none, if that
//! delay is ever seen.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use static_assertions::const_assert;
use zcash_history::{NodeData, NodeDataV2, NodeDataV3, Version, V1, V2, V3};
use zebra_chain::{
    block::{self, Block, Header, Height},
    parameters::{Network, NetworkUpgrade},
    primitives::zcash_history::{BlockCommitmentTreeRoots, Entry},
    serialization::{ZcashDeserialize, ZcashSerialize},
    work::difficulty::ParameterDifficulty,
};

use crate::{constants::MAX_BLOCK_REORG_HEIGHT, service::finalized_state::ZebraDb, HashOrHeight};

/// Random samples in one proof. A chain of `n` blocks of which only a share `c` of the work past
/// its fork point was mined gets through with probability at most `(1 - 1/k)^SAMPLES`, where
/// `k = log(n / SLACK_BLOCKS) / log(1 / c)`. At 200,000 blocks that is about 1 in 300 for
/// `c = 1/2` and 1 in 100,000 for `c = 1/4`; at 3,500,000 blocks, 1 in 60 and 1 in 4,000. A
/// failed try costs the peer its connection.
pub const SAMPLES: usize = 60;
/// The most offsets one request may name: the samples, and one forced for each tree after the
/// first. Every tree starts at a network upgrade's activation height.
pub fn max_positions(network: &Network) -> usize {
    SAMPLES + network.activation_list().len()
}
// The count of offsets, and of samples, travels as a u16. A network has at most one activation
// height for each `NetworkUpgrade`, and the enum has no more values than its size can hold.
const_assert!(SAMPLES + (1 << (8 * std::mem::size_of::<NetworkUpgrade>())) <= u16::MAX as usize);
/// Two proofs within this many blocks' work of each other are not told apart, and the sampling
/// leaves that much below the proven tip unchecked. It is the reorg limit: two chains that close
/// are ones fork choice can still decide between, so nothing is gained by choosing here, and a
/// smaller figure would turn away honest peers whose proof is a little old. The lower bound is
/// `REFRESH_BLOCKS`, how far a proof may trail its peer.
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
        let sane = v1.subtree_total_work.bits() <= 128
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

/// The root of the tree of the first `n` leaves.
pub fn root(n: u32, get: &impl Fn(u32, u32) -> Option<Node>) -> Option<Node> {
    let mut bag: Option<Node> = None;
    for (lo, level) in peaks(n) {
        let peak = get(lo, level)?;
        bag = Some(match bag {
            Some(bag) => bag.combine(&peak)?,
            None => peak,
        });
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

/// Finds the leaf holding work offset `pos` in the tree of `n` leaves. Returns its index, the
/// leaf, and its path: the siblings inside its peak from the top down, then the fold of the
/// peaks to its left if there are any, then the peaks to its right.
fn prove(n: u32, mut pos: u128, get: &impl Fn(u32, u32) -> Option<Node>) -> Option<(u32, Node, Vec<Node>)> {
    let peaks = peaks(n);
    let mut bag: Option<Node> = None;
    let mut path = Vec::new();
    for (j, &(mut lo, level)) in peaks.iter().enumerate() {
        let peak = get(lo, level)?;
        if pos >= peak.work() && j + 1 < peaks.len() {
            pos -= peak.work();
            bag = Some(match bag {
                Some(bag) => bag.combine(&peak)?,
                None => peak,
            });
            continue;
        }
        for level in (0..level).rev() {
            let left = get(lo, level)?;
            if pos < left.work() {
                path.push(get(lo + (1 << level), level)?);
            } else {
                pos -= left.work();
                lo += 1 << level;
                path.push(left);
            }
        }
        path.extend(bag);
        for &(lo, level) in &peaks[j + 1..] {
            path.push(get(lo, level)?);
        }
        return Some((lo, get(lo, 0)?, path));
    }
    None
}

/// What a path proves about leaf `k` of a tree of `n` leaves.
struct PathResult {
    root: Node,
    /// The root of the tree of the `k` leaves before this one, which this leaf's header commits to.
    prefix: Option<Node>,
    /// The work of those `k` leaves.
    work_before: u128,
}

fn root_from_path(n: u32, k: u32, leaf: &Node, path: &[Node]) -> Option<PathResult> {
    let peaks = peaks(n);
    let j = peaks.iter().position(|&(lo, level)| k >= lo && k - lo < 1 << level)?;
    let (peak_lo, level) = peaks[j];
    let level = level as usize;
    let has_bag = j > 0;
    if path.len() != level + usize::from(has_bag) + (peaks.len() - 1 - j) {
        return None;
    }
    let (in_peak, rest) = path.split_at(level);
    let (bag, right_peaks) = rest.split_at(usize::from(has_bag));
    let bag = bag.first();
    let is_left = |l: usize| (k - peak_lo) >> l & 1 == 1;

    let mut node = leaf.clone();
    let mut work_before = bag.map_or(0, Node::work);
    for l in 0..level {
        let sibling = &in_peak[level - 1 - l];
        if is_left(l) {
            work_before += sibling.work();
            node = sibling.combine(&node)?;
        } else {
            node = node.combine(sibling)?;
        }
    }

    let mut prefix = bag.cloned();
    for l in (0..level).rev() {
        if is_left(l) {
            let sibling = &in_peak[level - 1 - l];
            prefix = Some(match prefix {
                Some(prefix) => prefix.combine(sibling)?,
                None => sibling.clone(),
            });
        }
    }

    let mut root = match bag {
        Some(bag) => bag.combine(&node)?,
        None => node,
    };
    for peak in right_peaks {
        root = root.combine(peak)?;
    }
    Some(PathResult { root, prefix, work_before })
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

/// The witness needed to open the history root in this block commitment: the opening of the
/// block's fat pointer, which leaves out the signatures, or after its activation only the
/// certificate history root.
#[derive(Clone, Debug)]
pub enum Opening {
    Legacy(block::FatPointerOpening),
    History([u8; 32]),
}

impl Opening {
    fn from_db(db: &ZebraDb, block: &Block, height: Height) -> Option<Self> {
        if block::fat_pointer_history::active(&db.network(), height) {
            Some(Self::History(db.pow_history_root(height)?))
        } else {
            Some(Self::Legacy(block::FatPointerOpening::at(&db.network(), height, &block.fat_pointer_to_tfc)))
        }
    }
}

/// A peer's claim: its tip, and the roots of the trees below it.
#[derive(Clone, Debug)]
pub struct Tip {
    pub height: u32,
    pub header: Header,
    /// Data outside the header needed to open its commitment.
    pub opening: Opening,
    pub auth_data_root: [u8; 32],
    pub roots: Vec<Node>,
}

impl Tip {
    pub fn hash(&self) -> block::Hash {
        self.header.hash()
    }

    /// The work of the trees below the tip.
    pub fn work(&self) -> u128 {
        self.roots.iter().map(Node::work).sum()
    }
}

/// One sampled block.
#[derive(Clone, Debug)]
pub struct Sample {
    pub height: u32,
    pub header: Header,
    /// Data outside the header needed to open its commitment.
    pub opening: Opening,
    pub auth_data_root: [u8; 32],
    pub leaf: Node,
    pub path: Vec<Node>,
}

// ---------------------------------------------------------------------------
// Prover.
// ---------------------------------------------------------------------------

fn db_get<'a>(db: &'a ZebraDb, epoch: &'a Epoch) -> impl Fn(u32, u32) -> Option<Node> + 'a {
    move |first_leaf, level| {
        let end_height = epoch.start + first_leaf + ((1u32 << level) - 1);
        Node::read(epoch.upgrade, &db.flyclient_node(Height(end_height), level as u8)?)
    }
}

/// The claim for the finalized block at `height`. `None` when the block or its nodes are not in
/// the database.
pub fn tip_from_db(db: &ZebraDb, height: u32) -> Option<Tip> {
    let network = db.network();
    let epochs = epochs(&network, height);
    if epochs.is_empty() || !db.flyclient_nodes_ready() {
        return None;
    }
    let block = db.block(HashOrHeight::Height(Height(height)))?;
    let roots = epochs.iter().map(|epoch| root(epoch.leaves, &db_get(db, epoch))).collect::<Option<Vec<_>>>()?;
    Some(Tip {
        height,
        header: (*block.header).clone(),
        opening: Opening::from_db(db, &block, Height(height))?,
        auth_data_root: block.auth_data_root().into(),
        roots,
    })
}

/// The blocks at work offsets `positions` below the finalized block `tip_hash`.
pub fn samples_from_db(db: &ZebraDb, tip_hash: block::Hash, positions: &[u128]) -> Option<Vec<Sample>> {
    let Height(tip_height) = db.height(tip_hash)?;
    let network = db.network();
    let epochs = epochs(&network, tip_height);
    if !db.flyclient_nodes_ready() {
        return None;
    }
    let works = epochs.iter().map(|epoch| Some(root(epoch.leaves, &db_get(db, epoch))?.work())).collect::<Option<Vec<_>>>()?;
    let mut samples = Vec::with_capacity(positions.len());
    for &position in positions {
        let (e, local) = locate(&works, position)?;
        let (k, leaf, path) = prove(epochs[e].leaves, local, &db_get(db, &epochs[e]))?;
        let height = epochs[e].start + k;
        let block = db.block(HashOrHeight::Height(Height(height)))?;
        samples.push(Sample {
            height,
            header: (*block.header).clone(),
            opening: Opening::from_db(db, &block, Height(height))?,
            auth_data_root: block.auth_data_root().into(),
            leaf,
            path,
        });
    }
    Some(samples)
}

/// The TIP answering a TIP_REQ: the claim for the finalized tip, or "no proof to offer".
pub fn serve_tip(db: &ZebraDb, packet_type: u8) -> Vec<u8> {
    let tip = db.finalized_tip_height().and_then(|height| tip_from_db(db, height.0));
    tip_packet(packet_type, tip.as_ref())
}

/// The PROOF answering the PROOF_REQ in `body`, empty when it cannot be given. `None` is a
/// malformed request.
// @Speed: Each sample reads a whole block for its header and auth data root.
pub fn serve_proof(db: &ZebraDb, packet_type: u8, body: &[u8]) -> Option<Vec<u8>> {
    let (tip_hash, positions) = read_proof_request(&db.network(), body)?;
    let samples = samples_from_db(db, tip_hash, &positions).unwrap_or_default();
    Some(proof_packet(packet_type, tip_hash, &samples))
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

/// Whether `header` commits to `root` as the history tree of the blocks before it; `None` is the
/// first block of the first tree, which has nothing to commit to.
fn commits_to(network: &Network, header: &Header, opening: &Opening, height: u32, auth_data_root: [u8; 32], root: Option<&Node>) -> bool {
    use block::Commitment::*;
    let root = root.map(Node::hash);
    match header.commitment(network, Height(height)) {
        Ok(ChainHistoryActivationReserved) => root.is_none(),
        Ok(ChainHistoryRoot(actual)) => root == Some(actual.into()),
        Ok(ChainHistoryBlockTxAuthCommitment(actual)) => root.is_some_and(|root| {
            let history_active = block::fat_pointer_history::active(network, Height(height));
            match opening {
                Opening::Legacy(pointer) => !history_active && actual == block::block_commitments_from_opening(
                    network, Height(height), &root.into(), &auth_data_root.into(), pointer,
                ),
                Opening::History(history) => block::block_commitments_at(
                    network, Height(height), &root.into(), &auth_data_root.into(),
                    &block::FatPointerToTFC::null(), Some(*history),
                ).is_ok_and(|expected| actual == expected),
            }
        }),
        _ => false,
    }
}

/// Checks what a claim can be checked for before any sample: that it names a tree for each
/// upgrade, and that its header carries valid proof of work and commits to the last tree.
pub fn tip_is_plausible(network: &Network, tip: &Tip) -> bool {
    let epochs = epochs(network, tip.height);
    !epochs.is_empty()
        && epochs.len() == tip.roots.len()
        && epochs.iter().zip(&tip.roots).all(|(epoch, root)| {
            root.v1().start_height == u64::from(epoch.start) && root.v1().end_height == u64::from(epoch.start + epoch.leaves - 1)
        })
        && proof_of_work_is_valid(network, &tip.header)
        && commits_to(network, &tip.header, &tip.opening, tip.height, tip.auth_data_root, tip.roots.last())
}

/// The work offsets to ask a peer for. Offsets crowd toward the tip (FlyClient's distribution,
/// density 1/(1-x)), because a forger's invented work must lie after its fork point, and the
/// later that is, the smaller the share of the whole it takes up. One offset per later tree is
/// forced to the tree's first block, whose header ties the tree before it to the tip.
pub fn sample_positions(tip: &Tip, mut uniform: impl FnMut() -> f64) -> Vec<u128> {
    let total = tip.work();
    let mut positions = Vec::new();
    let mut before = 0;
    for root in &tip.roots[..tip.roots.len().saturating_sub(1)] {
        before += root.work();
        positions.push(before);
    }
    let tip_work = tip.header.difficulty_threshold.to_work().map_or(0, |work| work.as_u128());
    let unsampled_tail = (tip_work.saturating_mul(u128::from(SLACK_BLOCKS)) as f64 / total.max(1) as f64).clamp(1e-9, 0.5);
    for _ in 0..SAMPLES {
        let x = 1.0 - unsampled_tail.powf(uniform());
        positions.push(((x * total as f64) as u128).min(total.saturating_sub(1)));
    }
    positions
}

/// Checks a peer's samples against its claim and the offsets it was asked for. Returns the work
/// the claim then stands for.
pub fn verify(network: &Network, tip: &Tip, positions: &[u128], samples: &[Sample]) -> Result<u128, &'static str> {
    let epochs = epochs(network, tip.height);
    if samples.len() != positions.len() || epochs.len() != tip.roots.len() {
        return Err("wrong sample count");
    }
    let works: Vec<u128> = tip.roots.iter().map(Node::work).collect();
    // Tree e is tied to the tip once tree e+1's first block is shown committing to it.
    let mut tied = vec![false; epochs.len()];
    *tied.last_mut().ok_or("no history tree")? = true;

    for (&position, sample) in positions.iter().zip(samples) {
        let (e, local) = locate(&works, position).ok_or("offset past the claimed work")?;
        let epoch = &epochs[e];
        let k = sample.height.checked_sub(epoch.start).filter(|&k| k < epoch.leaves).ok_or("sample outside its tree")?;

        let header = &sample.header;
        let leaf = sample.leaf.v1();
        let time = u32::try_from(header.time.timestamp()).map_err(|_| "bad header time")?;
        let work = header.difficulty_threshold.to_work().ok_or("bad header difficulty")?.as_u128();
        let leaf_is_header = leaf.subtree_commitment == header.hash().0
            && (leaf.start_height, leaf.end_height) == (u64::from(sample.height), u64::from(sample.height))
            && (leaf.start_time, leaf.end_time) == (time, time)
            && (leaf.start_target, leaf.end_target) == (header.difficulty_threshold.0, header.difficulty_threshold.0)
            && sample.leaf.work() == work;
        if !leaf_is_header {
            return Err("leaf does not describe its header");
        }
        if !proof_of_work_is_valid(network, header) {
            return Err("sampled header has no valid proof of work");
        }

        let path = root_from_path(epoch.leaves, k, &sample.leaf, &sample.path).ok_or("malformed path")?;
        if path.root.hash() != tip.roots[e].hash() {
            return Err("path does not lead to the claimed root");
        }
        if !(path.work_before <= local && local < path.work_before + work) {
            return Err("sample is not at the offset asked for");
        }
        let committed = match (k, e) {
            (0, 0) => None,
            (0, _) => Some(&tip.roots[e - 1]),
            _ => path.prefix.as_ref(),
        };
        if !commits_to(network, header, &sample.opening, sample.height, sample.auth_data_root, committed) {
            return Err("sampled header does not commit to the blocks before it");
        }
        if k == 0 && e > 0 {
            tied[e - 1] = true;
        }
    }

    if tied.contains(&false) {
        return Err("a history tree is not tied to the tip");
    }
    Ok(tip.work())
}

// ---------------------------------------------------------------------------
// Packets. Integers are little-endian. A header is its consensus serialization behind a u32
// length; a node is its ZIP 221 serialization behind a u16 length.
//
//   TIP_REQ    (empty)
//   TIP        height u32 (0: no proof to offer, and nothing follows), header, auth data root [32],
//              root count u8, roots
//   PROOF_REQ  tip hash [32], count u16, offsets count x u128
//   PROOF      tip hash [32], count u16 (0: cannot prove that tip), then per sample:
//              height u32, header, auth data root [32], leaf, path length u8, path nodes
// ---------------------------------------------------------------------------

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, tail) = self.0.split_at(n);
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
    fn prefix(&mut self, network: &Network, height: u32) -> Option<(Header, Opening)> {
        let len = self.u32()? as usize;
        let mut bytes = self.take(len)?;
        if block::fat_pointer_history::active(network, Height(height)) {
            let header = Header::zcash_deserialize(&mut bytes).ok()?;
            Some((header, Opening::History(bytes.try_into().ok()?)))
        } else {
            let header = Header::zcash_deserialize(&mut bytes).ok()?;
            let opening = if header.logical_version() >= 5 {
                block::FatPointerOpening::from_bytes(bytes.try_into().ok()?)
            } else {
                bytes.is_empty().then_some(block::FatPointerOpening::NULL)?
            };
            Some((header, Opening::Legacy(opening)))
        }
    }
    fn node(&mut self, upgrade: NetworkUpgrade) -> Option<Node> {
        let len = usize::from(self.u16()?);
        Node::read(upgrade, self.take(len)?)
    }
}

/// A header and the opening of its commitment, framed by one length: the certificate history
/// root, or from version 5 the opening of the block's fat pointer.
fn write_prefix(out: &mut Vec<u8>, header: &Header, opening: &Opening) {
    let mut bytes = header.zcash_serialize_to_vec().expect("writing to a Vec does not fail");
    match opening {
        Opening::History(root) => bytes.extend_from_slice(root),
        Opening::Legacy(pointer) if header.logical_version() >= 5 => bytes.extend_from_slice(&pointer.to_bytes()),
        Opening::Legacy(_) => {}
    }
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    let bytes = node.to_bytes();
    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(&bytes);
}

pub fn tip_packet(packet_type: u8, tip: Option<&Tip>) -> Vec<u8> {
    let mut out = vec![packet_type];
    let Some(tip) = tip else {
        out.extend_from_slice(&0u32.to_le_bytes());
        return out;
    };
    out.extend_from_slice(&tip.height.to_le_bytes());
    write_prefix(&mut out, &tip.header, &tip.opening);
    out.extend_from_slice(&tip.auth_data_root);
    out.push(tip.roots.len() as u8);
    for root in &tip.roots {
        write_node(&mut out, root);
    }
    out
}

/// `Some(None)` is a peer with no proof to offer; `None` is a malformed packet.
pub fn read_tip(network: &Network, body: &[u8]) -> Option<Option<Tip>> {
    let mut r = Reader(body);
    let height = r.u32()?;
    if height == 0 {
        return Some(None);
    }
    let (header, opening) = r.prefix(network, height)?;
    let auth_data_root = r.array()?;
    let epochs = epochs(network, height);
    if usize::from(r.u8()?) != epochs.len() {
        return None;
    }
    let roots = epochs.iter().map(|epoch| r.node(epoch.upgrade)).collect::<Option<Vec<_>>>()?;
    r.0.is_empty().then_some(Some(Tip { height, header, opening, auth_data_root, roots }))
}

pub fn proof_request_packet(packet_type: u8, tip_hash: block::Hash, positions: &[u128]) -> Vec<u8> {
    let mut out = vec![packet_type];
    out.extend_from_slice(&tip_hash.0);
    out.extend_from_slice(&(positions.len() as u16).to_le_bytes());
    for position in positions {
        out.extend_from_slice(&position.to_le_bytes());
    }
    out
}

pub fn read_proof_request(network: &Network, body: &[u8]) -> Option<(block::Hash, Vec<u128>)> {
    let mut r = Reader(body);
    let tip_hash = block::Hash(r.array()?);
    let count = usize::from(r.u16()?);
    if count > max_positions(network) {
        return None;
    }
    let positions = (0..count).map(|_| Some(u128::from_le_bytes(r.array()?))).collect::<Option<Vec<_>>>()?;
    r.0.is_empty().then_some((tip_hash, positions))
}

pub fn proof_packet(packet_type: u8, tip_hash: block::Hash, samples: &[Sample]) -> Vec<u8> {
    let mut out = vec![packet_type];
    out.extend_from_slice(&tip_hash.0);
    out.extend_from_slice(&(samples.len() as u16).to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.height.to_le_bytes());
        write_prefix(&mut out, &sample.header, &sample.opening);
        out.extend_from_slice(&sample.auth_data_root);
        write_node(&mut out, &sample.leaf);
        out.push(sample.path.len() as u8);
        for node in &sample.path {
            write_node(&mut out, node);
        }
    }
    out
}

/// The samples of a proof for the tip at `tip_height`, with the tip hash the peer answered for.
pub fn read_proof(network: &Network, tip_height: u32, body: &[u8]) -> Option<(block::Hash, Vec<Sample>)> {
    let mut r = Reader(body);
    let tip_hash = block::Hash(r.array()?);
    let count = usize::from(r.u16()?);
    let epochs = epochs(network, tip_height);
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        let height = r.u32()?;
        let upgrade = epochs.iter().rev().find(|epoch| epoch.start <= height)?.upgrade;
        let (header, opening) = r.prefix(network, height)?;
        let auth_data_root = r.array()?;
        let leaf = r.node(upgrade)?;
        let path_len = usize::from(r.u8()?);
        let path = (0..path_len).map(|_| r.node(upgrade)).collect::<Option<Vec<_>>>()?;
        samples.push(Sample { height, header, opening, auth_data_root, leaf, path });
    }
    r.0.is_empty().then_some((tip_hash, samples))
}

// ---------------------------------------------------------------------------
// Which peers to download from. Nothing here is a mode of the node: each pass over the peers
// decides afresh from what each peer has proven and what its STATUS says.
// ---------------------------------------------------------------------------

/// A peer's tip must be more than this many blocks past our finalized tip before a proof is
/// asked of it. Up to the reorg limit a peer's blocks cannot finalize anything here, and the
/// margin beyond it keeps proofs out of the way of ordinary block relay.
pub const NEEDS_PROOF_BLOCKS: u32 = MAX_BLOCK_REORG_HEIGHT + MAX_BLOCK_REORG_HEIGHT / 10;
/// A proof stands for its peer until the peer's finalized tip is this far past the proven one.
/// Half the slack, so two honest peers at one tip, each with a proof this old, still compare
/// as equal.
pub const REFRESH_BLOCKS: u32 = SLACK_BLOCKS / 2;
/// The wait before asking a peer again, doubled for each ask it has left unanswered.
const ASK_INTERVAL: Duration = Duration::from_secs(5);
/// A peer that has left more asks than this unanswered counts as having no proof to give.
const ASKS_BEFORE_GIVING_UP: u32 = 2;
/// A peer is served one proof in this long; an honest one asks far less often.
const SERVE_INTERVAL: Duration = Duration::from_secs(1);

/// The work a peer has shown.
#[derive(Clone, Copy, Debug)]
pub struct Proven {
    pub work: u128,
    pub tip_height: u32,
    /// `SLACK_BLOCKS` blocks' work at the proven tip's difficulty.
    pub slack: u128,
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
    /// Set when the peer's last proof showed a chain that leaves ours below our finalized tip.
    pub fork: Option<Fork>,
    /// The claim the peer made and the offsets it was then asked for.
    pending: Option<(Tip, Vec<u128>)>,
    asked_at: Option<Instant>,
    unanswered: u32,
    served_at: Option<Instant>,
}

/// What a peer's STATUS and HELLO say, for one pass.
#[derive(Clone, Copy, Debug)]
pub struct PeerView {
    pub offers_proofs: bool,
    pub tip_height: u32,
    pub finalized_height: u32,
}

impl PeerView {
    fn needs_proof(&self, our_finalized_height: u32) -> bool {
        self.tip_height > our_finalized_height.saturating_add(NEEDS_PROOF_BLOCKS)
    }
}

impl PeerState {
    fn current_proof(&self, view: &PeerView) -> Option<Proven> {
        self.proven.filter(|proven| view.finalized_height < proven.tip_height.saturating_add(REFRESH_BLOCKS))
    }

    fn gave_up(&self) -> bool {
        self.unanswered > ASKS_BEFORE_GIVING_UP
    }

    /// Forgets the peer's proof and counts the peer as having none to give.
    pub fn disown(&mut self) {
        self.proven = None;
        self.pending = None;
        self.unanswered = ASKS_BEFORE_GIVING_UP + 1;
    }

    /// Whether to send the peer a TIP_REQ now. Counts the ask when it says yes.
    pub fn ask(&mut self, view: &PeerView, our_finalized_height: u32, now: Instant) -> bool {
        let wait = ASK_INTERVAL * (1 << self.unanswered.min(4));
        let due = self.asked_at.is_none_or(|asked_at| now.duration_since(asked_at) >= wait);
        if !(view.offers_proofs && view.needs_proof(our_finalized_height) && self.current_proof(view).is_none() && due) {
            return false;
        }
        self.asked_at = Some(now);
        self.unanswered += 1;
        self.pending = None;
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
        self.pending = None;
        self.unanswered = self.unanswered.max(ASKS_BEFORE_GIVING_UP + 1);
    }

    /// Takes the peer's TIP. Returns the PROOF_REQ to send back, nothing when there is nothing
    /// to ask, or an error when the peer should be dropped.
    pub fn on_tip(&mut self, network: &Network, proof_req_type: u8, body: &[u8], uniform: impl FnMut() -> f64) -> Result<Option<Vec<u8>>, &'static str> {
        let tip = read_tip(network, body).ok_or("malformed FLY_TIP")?;
        if self.asked_at.is_none() || self.pending.is_some() {
            return Ok(None);
        }
        let Some(tip) = tip else {
            self.no_proof_offered();
            return Ok(None);
        };
        if !tip_is_plausible(network, &tip) {
            return Err("FLY_TIP does not hold together");
        }
        let positions = sample_positions(&tip, uniform);
        let packet = proof_request_packet(proof_req_type, tip.hash(), &positions);
        self.pending = Some((tip, positions));
        Ok(Some(packet))
    }

    /// Takes the peer's PROOF. Returns the work it proves and the blocks it showed, nothing when
    /// it answers no open request, or an error when the peer should be dropped.
    pub fn on_proof(&mut self, network: &Network, body: &[u8]) -> Result<Option<(Proven, Vec<(u32, block::Hash)>)>, &'static str> {
        let Some((tip, positions)) = &self.pending else {
            return Ok(None);
        };
        let (tip_hash, samples) = read_proof(network, tip.height, body).ok_or("malformed FLY_PROOF")?;
        if tip_hash != tip.hash() {
            return Ok(None);
        }
        if samples.is_empty() {
            self.no_proof_offered();
            return Ok(None);
        }
        let work = verify(network, tip, positions, &samples)?;
        let tip_work = tip.header.difficulty_threshold.to_work().map_or(0, |work| work.as_u128());
        let proven = Proven { work, tip_height: tip.height, slack: tip_work.saturating_mul(u128::from(SLACK_BLOCKS)) };
        self.proven = Some(proven);
        self.fork = None;
        self.pending = None;
        self.unanswered = 0;
        Ok(Some((proven, samples.iter().map(|sample| (sample.height, sample.header.hash())).collect())))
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

/// Whether a proof shows clearly more work than our chain has at its finalized tip.
///
/// @Todo: With a fork below our finalized tip this is Crosslink's open case, not an error in the
/// peer. The canonical chain is the one with trailing finality certificates, which need not be
/// the one with the most work, and the download filter ranks by work alone: a node syncing from
/// scratch beside both chains downloads the heavier one. Rank peers by finalized chain first
/// once a certificate chain can be proven as cheaply as work can.
pub fn outweighs_ours(db: &ZebraDb, proven: &Proven) -> bool {
    let Some(ours) = db.finalized_tip_height().and_then(|height| tip_from_db(db, height.0)) else {
        return false;
    };
    let tip_work = ours.header.difficulty_threshold.to_work().map_or(0, |work| work.as_u128());
    proven.work > ours.work().saturating_add(tip_work.saturating_mul(u128::from(SLACK_BLOCKS)))
}

/// Our chain's work up to `tip_height`, counted as a proof counts it: the history trees below our
/// finalized tip, and each block past that at the finalized tip's difficulty. `None` while the
/// trees' nodes are not all in the database.
pub fn our_work(db: &ZebraDb, tip_height: u32) -> Option<u128> {
    let finalized_height = db.finalized_tip_height()?.0;
    let network = db.network();
    let epochs = epochs(&network, finalized_height);
    if epochs.is_empty() {
        return Some(0);
    }
    if !db.flyclient_nodes_ready() {
        return None;
    }
    let header = db.block_header(HashOrHeight::Height(Height(finalized_height)))?;
    let trees = epochs.iter().map(|epoch| Some(root(epoch.leaves, &db_get(db, epoch))?.work())).sum::<Option<u128>>()?;
    let tip_work = header.difficulty_threshold.to_work().map_or(0, |work| work.as_u128());
    Some(trees.saturating_add(tip_work.saturating_mul(u128::from(tip_height.saturating_sub(finalized_height)))))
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
    /// The peer is close enough to our finalized tip that no proof is asked of it.
    Near,
    /// The peer proved its chain's work, but no more than ours, or ours is not known yet.
    NoMoreThanOurs,
    /// No peer ahead can give a proof, so downloads go to the peers that cannot.
    Unprovable,
    /// The peer has been asked for a proof and has not given one.
    Asking,
}

/// What the sync loop shows a person about its peers' tips and proofs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSignal {
    pub our_tip_height: u32,
    pub target: SyncTarget,
    /// What `heavier_fork_height` gives.
    pub heavier_fork_height: Option<u32>,
}

/// Where block downloads are headed: the highest tip among the peers that downloads go to or wait
/// on, and whether a proof of more work than ours stands behind it. A proven tip is told over a
/// higher claimed one, since downloads wait for a proof before they go past it. `our_work` is
/// `our_work` at `our_tip_height`. A peer whose chain leaves ours below our finalized tip is
/// never the target.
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
    use std::{cell::RefCell, collections::HashMap};

    use rand::{Rng, SeedableRng};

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
        let proven = |work, tip_height| PeerState { proven: Some(Proven { work, tip_height, slack: 100 }), ..Default::default() };
        let view = |offers_proofs, tip_height| PeerView { offers_proofs, tip_height, finalized_height: tip_height.saturating_sub(99) };
        let (long, short, unasked, silent) = (proven(201, 201), proven(51, 51), PeerState::default(), PeerState { unanswered: 3, ..Default::default() });

        // A short fork beside a long chain is left out; alone, it is all there is.
        assert_eq!(download_sources(0, &[(Some(&long), view(true, 300)), (Some(&short), view(true, 150))]), [true, false]);
        assert_eq!(download_sources(0, &[(Some(&short), view(true, 150))]), [true]);
        // A peer near our finalized tip is used whatever the proofs say.
        assert_eq!(download_sources(120, &[(Some(&long), view(true, 300)), (Some(&short), view(true, 150)), (None, view(true, 225))]), [true, true, true]);
        assert_eq!(download_sources(41, &[(Some(&long), view(true, 300)), (Some(&short), view(true, 150))]), [true, false]);
        // A proof that was disowned stands for nothing, and its peer is not waited on.
        let mut disowned = proven(9000, 300);
        disowned.disown();
        assert_eq!(download_sources(0, &[(Some(&disowned), view(true, 300)), (Some(&short), view(true, 150))]), [false, true]);
        // A peer far ahead waits for its proof; one that cannot give any is used only while
        // nobody can.
        assert_eq!(download_sources(0, &[(Some(&unasked), view(true, 300)), (None, view(false, 300))]), [false, false]);
        assert_eq!(download_sources(0, &[(Some(&silent), view(true, 300)), (None, view(false, 300))]), [true, true]);
        assert_eq!(download_sources(0, &[(Some(&long), view(true, 300)), (None, view(false, 300))]), [true, false]);
        // A proof that its peer has outgrown no longer stands for it.
        assert_eq!(download_sources(0, &[(Some(&long), view(true, 300)), (Some(&short), view(true, 400))]), [true, false]);
        assert_eq!(download_sources(0, &[(Some(&short), view(false, 400))]), [true]);
    }

    /// `sync_target` and `heavier_fork_height` against a plain reading of their contracts, on
    /// random peers. Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one): our
    /// heights and work, and each peer's tip, finalized tip, proof, unanswered asks and fork.
    #[test]
    fn sync_target_is_the_highest_tip_downloads_go_to_and_proven_only_past_our_work() {
        use rand::{seq::SliceRandom, RngCore};

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        const WORK: u128 = 1000;
        let mut counts: HashMap<&str, u32> = HashMap::new();

        for _ in 0..20_000 {
            let our_finalized_height: u32 = rng.gen_range(0..2_000);
            let our_tip_height = our_finalized_height + rng.gen_range(0..=MAX_BLOCK_REORG_HEIGHT + 1);
            let our_work = rng.gen_bool(0.85).then(|| u128::from(our_tip_height) * WORK + rng.gen_range(0..WORK * 50));
            let n = rng.gen_range(0..=6);
            let owned: Vec<(Option<PeerState>, PeerView)> = (0..n)
                .map(|_| {
                    let tip_height = (our_tip_height + rng.gen_range(0..450)).saturating_sub(50);
                    let view = PeerView { offers_proofs: rng.gen_bool(0.8), tip_height, finalized_height: tip_height.saturating_sub(rng.gen_range(0..=120)) };
                    if rng.gen_bool(0.1) {
                        return (None, view);
                    }
                    let mut state = PeerState { unanswered: rng.gen_range(0..=4), ..Default::default() };
                    if rng.gen_bool(0.6) {
                        let tip = view.finalized_height.saturating_sub(rng.gen_range(0..90));
                        state.proven = Some(Proven { work: u128::from(tip) * WORK + rng.gen_range(0..WORK * 50), tip_height: tip, slack: u128::from(SLACK_BLOCKS) * WORK });
                    }
                    if rng.gen_bool(0.12) {
                        state.disown();
                        state.fork = Some(Fork { height: rng.gen_range(0..=our_finalized_height), heavier: rng.gen_bool(0.5) });
                    }
                    (Some(state), view)
                })
                .collect();
            let peers: Vec<(Option<&PeerState>, PeerView)> = owned.iter().map(|(state, view)| (state.as_ref(), *view)).collect();

            let target = sync_target(our_tip_height, our_finalized_height, our_work, &peers);
            let fork = heavier_fork_height(&peers);

            // The contract, read plainly.
            let sources = download_sources(our_finalized_height, &peers);
            let current = |i: usize| peers[i].0.and_then(|state| state.proven).filter(|proven| peers[i].1.finalized_height < proven.tip_height + REFRESH_BLOCKS);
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

    #[test]
    fn random_paths_prove_their_leaf_and_nothing_else() {
        let seed: u64 = rand::thread_rng().gen();
        println!("seed {seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let works: Vec<u64> = (0..3000).map(|_| rng.gen_range(1..1000)).collect();
        let store = store(&works);
        let get = |lo, level| store.get(&(lo, level)).cloned();

        for _ in 0..3000 {
            let n = if rng.gen_bool(0.2) { rng.gen_range(1..=40) } else { rng.gen_range(1..=works.len() as u32) };
            let total: u128 = works[..n as usize].iter().map(|&w| u128::from(w)).sum();
            let pos = rng.gen_range(0..total);
            let (k, leaf, mut path) = prove(n, pos, &get).unwrap();
            let before: u128 = works[..k as usize].iter().map(|&w| u128::from(w)).sum();
            assert!(before <= pos && pos < before + u128::from(works[k as usize]), "n {n} pos {pos} k {k}");

            let result = root_from_path(n, k, &leaf, &path).unwrap();
            let expected_root = root(n, &get).unwrap();
            assert_eq!(result.root.hash(), expected_root.hash(), "n {n} k {k}");
            assert_eq!(result.root.work(), total);
            assert_eq!(result.work_before, before);
            assert_eq!(result.prefix.map(|p| p.hash()), root(k, &get).map(|p| p.hash()), "n {n} k {k}");

            // Any change to the path or the index loses the root. A wrong tree size may not: two
            // sizes can fold a path the same way, and it is the header's commitment to the root,
            // which holds its own block range, that fixes the size.
            let differs = |result: Option<PathResult>| result.is_none_or(|r| r.root.hash() != expected_root.hash());
            if !path.is_empty() {
                let i = rng.gen_range(0..path.len());
                let Node::V1(data) = &mut path[i] else { unreachable!() };
                data.subtree_total_work = data.subtree_total_work + 1;
                assert!(differs(root_from_path(n, k, &leaf, &path)));
                let Node::V1(data) = &mut path[i] else { unreachable!() };
                data.subtree_total_work = data.subtree_total_work - 1;
            }
            let other_k = rng.gen_range(0..n);
            if other_k != k {
                assert!(differs(root_from_path(n, other_k, &leaf, &path)));
            }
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

        let tip = Tip { height: 903_001, header: (*second.header).clone(), opening: Opening::Legacy(block::FatPointerOpening::at(&network, Height(903_001), &second.fat_pointer_to_tfc)), auth_data_root: second.auth_data_root().into(), roots: vec![leaf.clone()] };
        assert!(tip_is_plausible(&network, &tip));
        let sample = Sample { height: 903_000, header: (*first.header).clone(), opening: Opening::Legacy(block::FatPointerOpening::at(&network, Height(903_000), &first.fat_pointer_to_tfc)), auth_data_root: first.auth_data_root().into(), leaf, path: vec![] };
        assert_eq!(verify(&network, &tip, &[0], &[sample.clone()]), Ok(tip.work()));

        // A header whose proof of work no longer holds is refused, as the sample and as the tip.
        let mut forged = sample.clone();
        forged.header.nonce.0[0] ^= 1;
        let Node::V1(data) = &mut forged.leaf else { unreachable!() };
        data.subtree_commitment = forged.header.hash().0;
        let forged_tip = Tip { roots: vec![forged.leaf.clone()], ..tip.clone() };
        assert_eq!(verify(&network, &forged_tip, &[0], &[forged]), Err("sampled header has no valid proof of work"));
        let mut forged_tip = tip.clone();
        forged_tip.header.nonce.0[0] ^= 1;
        assert!(!tip_is_plausible(&network, &forged_tip));
        // A sample from another chain's tree is refused too.
        assert!(verify(&network, &tip, &[0], &[Sample { height: 903_000, header: (*second.header).clone(), ..sample }]).is_err());
    }

    /// A tip's header travels with the opening of its block's fat pointer, not with the
    /// signatures: the packet is as long whatever the certificate.
    #[test]
    fn a_tip_header_travels_with_its_pointer_opening() {
        use zebra_chain::serialization::ZcashDeserializeInto;
        use zebra_test::vectors::{BLOCK_MAINNET_903000_BYTES, BLOCK_MAINNET_903001_BYTES};

        let network = Network::Mainnet;
        let first: Arc<Block> = BLOCK_MAINNET_903000_BYTES.zcash_deserialize_into().unwrap();
        let second: Arc<Block> = BLOCK_MAINNET_903001_BYTES.zcash_deserialize_into().unwrap();
        let no_root = Default::default();
        let sapling = zebra_chain::sapling::tree::Root::try_from(**zebra_test::vectors::MAINNET_FINAL_SAPLING_ROOTS.get(&903_000).unwrap()).unwrap();
        let roots = BlockCommitmentTreeRoots { sapling: &sapling, orchard: &no_root, ironwood: &no_root };
        let leaf = Node::from_block(&network, first, roots).unwrap();

        let fat_pointer = zebra_chain::block::arbitrary::fat_pointer_with_signatures(3);
        let mut header = (*second.header).clone();
        header.version = 6;
        let opening = block::FatPointerOpening::at(&network, Height(903_001), &fat_pointer);
        let tip = Tip { height: 903_001, header, opening: Opening::Legacy(opening.clone()), auth_data_root: second.auth_data_root().into(), roots: vec![leaf] };
        let packet = tip_packet(0, Some(&tip));
        let read = read_tip(&network, &packet[1..]).expect("a well-formed tip").expect("a tip");
        assert_eq!(read.header, tip.header);
        let Opening::Legacy(read_opening) = &read.opening else { panic!("a legacy opening") };
        assert_eq!(read_opening, &opening);
        let unsigned = Tip { opening: Opening::Legacy(block::FatPointerOpening { digest: [0; 32], ..opening }), ..tip.clone() };
        assert_eq!(tip_packet(0, Some(&unsigned)).len(), packet.len(), "the signatures do not travel");
    }
}
