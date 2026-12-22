//! One kind of full node in two modes. A control node keeps and serves every certificate's
//! signatures. A recursive node keeps them only until a proof covers them, then keeps only the
//! bitmap and `R` that commit to them; it serves blocks and TFCs as it stores them, with its two
//! proofs and, for each batch, a Merkle range proof into each tree.
//!
//! Each tree has its own running proof. The TFC tree takes a leaf as soon as the TFC that carries
//! it is authenticated: such TFCs are final, so no reorganization reaches it. A tentative TFC's
//! parent link is checked on arrival, by signatures or by a range proof, but adds no leaf. The PoW tree takes a leaf only
//! once its block is final, so a reorganization above finality never undoes a leaf or a proof.

use std::path::Path;
use std::time::Instant;

use crate::cert::{Cert, Reject, ROSTER};
use crate::chain::{Block, ChainState, Item, NewBody, NewLeaf, Tree};
use crate::circuit::{compress, ivc_decode, ivc_encode, ivc_new, ivc_step, ivc_verify, verify_compressed, Ivc, StepWitness};
use crate::hash::{f_to_bytes, Rd, F};
use crate::tree::{range_root, CertTree, TREE_DEPTH};

pub const REQ_PROOF: u8 = 1;
pub const REQ_BLOCKS: u8 = 2;
/// Followed by the tree: 0 for the TFC tree, 1 for the PoW tree.
pub const REQ_IVC: u8 = 3;
pub const TREES: [Tree; 2] = [Tree::Tfc, Tree::Pow];
const MAX_TFCS_A_BATCH: u32 = 1 << 12;

pub fn tree_code(tree: Tree) -> u8 {
    match tree {
        Tree::Tfc => 0,
        Tree::Pow => 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Control,
    Recursive,
}

/// A compressed proof that the first `n` leaves of one tree each had a quorum, under `root`.
#[derive(Clone)]
pub struct TipProof {
    pub n: u64,
    pub root: F,
    pub bytes: Vec<u8>,
}

/// One tree as a node holds it, with the proof of it.
#[derive(Clone, Default)]
pub struct Track {
    /// The leaves this node has fixed for good.
    pub tree: CertTree,
    pub proof: Option<TipProof>,
    /// The running proof, held only by a node that extends it.
    pub ivc: Option<Ivc>,
    pub ivc_n: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SyncStats {
    pub down: u64,
    pub up: u64,
    pub requests: u64,
    pub batches: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Disk {
    /// Blocks and TFCs.
    pub chain: u64,
    /// The rest are both trees' together.
    pub proof: u64,
    pub tree: u64,
    pub prover: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProveStats {
    pub steps: u64,
    pub step_secs: f64,
    pub compress_secs: f64,
}

#[derive(Clone)]
pub struct Node {
    pub mode: Mode,
    pub chain: ChainState,
    /// The highest block this node has seen finalized. It never goes down.
    pub final_height: u64,
    pub tfc: Track,
    pub pow: Track,
}

/// Whether a block brings a new pointer certificate without its signatures.
fn owes_proof(chain: &ChainState, block: &Block) -> bool {
    let parent = chain.blocks[chain.blocks.len() - 1].pointer.as_ref();
    block.pointer.as_ref().is_some_and(|p| !p.cert.is_full() && !parent.is_some_and(|pp| pp.bft_height == p.bft_height))
}

fn widen(range: &mut Option<(u64, u64)>, i: u64) {
    *range = Some((range.map_or(i, |r| r.0), i + 1));
}

impl Node {
    pub fn new(mode: Mode, genesis: Block) -> Self {
        Node { mode, chain: ChainState::new(genesis), final_height: 0, tfc: Track::default(), pow: Track::default() }
    }

    pub fn track(&self, tree: Tree) -> &Track {
        match tree {
            Tree::Tfc => &self.tfc,
            Tree::Pow => &self.pow,
        }
    }

    pub fn track_mut(&mut self, tree: Tree) -> &mut Track {
        match tree {
            Tree::Tfc => &mut self.tfc,
            Tree::Pow => &mut self.pow,
        }
    }

    fn take_tfc(&mut self, nb: NewBody) -> Result<Option<NewLeaf>, Reject> {
        let new = self.chain.accept_tfc(nb)?;
        self.settle();
        Ok(new)
    }

    /// Appends a block. Its pointer may authenticate a tentative TFC, which moves finality.
    fn take_block(&mut self, block: Block) -> Result<Option<NewLeaf>, Reject> {
        let new = self.chain.apply(block)?;
        self.settle();
        Ok(new)
    }

    /// Fixes the TFC tree leaves of newly authenticated TFCs, raises the final height to what the
    /// TFCs held say, and fixes the PoW leaves of the blocks that just became final.
    fn settle(&mut self) {
        for i in self.tfc.tree.len()..self.chain.tfc_leaves.len() as u64 {
            self.tfc.tree.push(self.chain.tfc_leaves[i as usize]);
        }
        self.final_height = self.final_height.max(self.chain.finalized_height());
        let end = self.chain.pow_leaves_to(self.final_height);
        for i in self.pow.tree.len()..end {
            self.pow.tree.push(self.chain.pow_leaves[i as usize]);
        }
    }

    /// Takes blocks in order and each TFC as soon as its snapshot block is held.
    fn feed(&mut self, blocks: Vec<Block>, tfcs: Vec<NewBody>, on_leaf: &mut dyn FnMut(Tree, &NewLeaf) -> Result<(), Reject>) -> Result<(), Reject> {
        let mut tfcs = tfcs.into_iter().peekable();
        for block in blocks {
            while let Some(nb) = tfcs.next_if(|nb| self.chain.hashes.contains(&nb.body.snapshot)) {
                if let Some(new) = self.take_tfc(nb)? {
                    on_leaf(Tree::Tfc, &new)?;
                }
            }
            if let Some(new) = self.take_block(block)? {
                on_leaf(Tree::Pow, &new)?;
            }
        }
        for nb in tfcs {
            if let Some(new) = self.take_tfc(nb)? {
                on_leaf(Tree::Tfc, &new)?;
            }
        }
        Ok(())
    }

    /// A node holding `items` as given, with no stripped certificate proven.
    pub fn load_unchecked(mode: Mode, genesis: Block, items: &[Item]) -> Result<Self, Reject> {
        let mut node = Node::new(mode, genesis);
        for item in items {
            match item {
                Item::Block(block) => {
                    node.take_block(block.clone())?;
                }
                Item::Tfc(nb) => {
                    node.take_tfc(nb.clone())?;
                }
            }
        }
        Ok(node)
    }

    /// Takes a block from the live network, where certificates always come with signatures.
    pub fn accept_live(&mut self, block: Block) -> Result<(), Reject> {
        if owes_proof(&self.chain, &block) {
            return Err(Reject::NoCertificate);
        }
        self.take_block(block)?;
        self.strip();
        Ok(())
    }

    /// Takes a TFC from the live network, where its parent's signatures always come with it.
    pub fn accept_tfc_live(&mut self, nb: NewBody) -> Result<(), Reject> {
        if nb.body.parent.is_some() && nb.parent_entries.is_none() {
            return Err(Reject::NoCertificate);
        }
        self.take_tfc(nb)?;
        self.strip();
        Ok(())
    }

    pub fn accept_item_live(&mut self, item: Item) -> Result<(), Reject> {
        match item {
            Item::Block(block) => self.accept_live(block),
            Item::Tfc(nb) => self.accept_tfc_live(nb),
        }
    }

    /// Replaces the blocks from height `fork` on with `blocks`, if that makes a longer chain and
    /// leaves every final block in place. No authenticated TFC and no leaf of either tree is lost,
    /// even one a removed block's pointer vouched for; a tentative TFC whose snapshot goes is
    /// dropped.
    pub fn reorg(&mut self, fork: u64, blocks: &[Block]) -> Result<(), Reject> {
        if fork == 0 || fork <= self.final_height {
            return Err(Reject::BelowFinality);
        }
        if fork > self.chain.len() || fork + blocks.len() as u64 <= self.chain.len() {
            return Err(Reject::NotLonger);
        }
        let mut staged = self.chain.clone();
        staged.truncate(fork);
        assert_eq!(staged.tfc_count(), self.chain.tfc_count(), "a TFC's snapshot sits above finality");
        for block in blocks {
            if owes_proof(&staged, block) {
                return Err(Reject::NoCertificate);
            }
            staged.apply(block.clone())?;
        }
        self.chain = staged;
        self.settle();
        self.strip();
        Ok(())
    }

    /// The count of leaves a proof of `tree` may cover: every TFC tree leaf, and the PoW tree
    /// leaves of final blocks.
    pub fn provable(&self, tree: Tree) -> u64 {
        self.track(tree).tree.len()
    }

    pub fn witness_for(&self, tree: Tree, index: u64) -> Option<StepWitness> {
        let (identity, cert, roster) = self.chain.cert_at(tree, index);
        let Cert::Full { entries, .. } = cert else { return None };
        let mut w = StepWitness::dummy(ROSTER);
        w.t = identity.digest();
        w.pks = roster.pks.to_vec();
        w.stakes = roster.stakes.to_vec();
        for (j, sig) in entries {
            w.signed[j as usize] = true;
            w.sigs[j as usize] = sig;
        }
        Some(w)
    }

    /// Extends `tree`'s running proof to cover its first `target` leaves, as far as it holds
    /// them, compresses it, and drops the signatures it now covers.
    pub fn prove_to(&mut self, tree: Tree, target: u64) -> Result<ProveStats, String> {
        let mut stats = ProveStats::default();
        let target = target.min(self.provable(tree));
        let start = Instant::now();
        for i in self.track(tree).ivc_n..target {
            let w = self.witness_for(tree, i).ok_or("the signatures are already dropped")?;
            let track = self.track_mut(tree);
            match track.ivc.as_mut() {
                Some(ivc) => ivc_step(ivc, &w)?,
                None => track.ivc = Some(ivc_new(&w)?),
            }
            track.ivc_n = i + 1;
            stats.steps += 1;
        }
        stats.step_secs = start.elapsed().as_secs_f64();
        let track = self.track_mut(tree);
        let Some(ivc) = &track.ivc else { return Ok(stats) };
        if stats.steps == 0 && track.proof.as_ref().is_some_and(|p| p.n == track.ivc_n) {
            return Ok(stats);
        }
        let start = Instant::now();
        let bytes = compress(ivc, ROSTER)?;
        stats.compress_secs = start.elapsed().as_secs_f64();
        let root = track.tree.root_as_of(track.ivc_n);
        if verify_compressed(&bytes, ROSTER, track.ivc_n) != Some(root) {
            return Err("the proof does not match this node's certificate tree".into());
        }
        track.proof = Some(TipProof { n: track.ivc_n, root, bytes });
        self.strip();
        Ok(stats)
    }

    /// Takes over another node's running proof of `tree`, after checking it against this node's
    /// own tree.
    pub fn adopt_ivc(&mut self, tree: Tree, bytes: &[u8]) -> Result<(), Reject> {
        let ivc = ivc_decode(bytes).ok_or(Reject::Decode)?;
        let n = ivc.num_steps() as u64;
        let track = self.track_mut(tree);
        if n == 0 || n > track.tree.len() {
            return Err(Reject::BadProof);
        }
        if ivc_verify(&ivc, ROSTER, n) != Some(track.tree.root_as_of(n)) {
            return Err(Reject::BadProof);
        }
        track.ivc = Some(ivc);
        track.ivc_n = n;
        Ok(())
    }

    /// Replaces the signatures each proof covers by the bitmap and `R`. No hash or id changes. A
    /// block that repeats a covered pointer is stripped with it.
    pub fn strip(&mut self) {
        if let Some(n) = self.tfc.proof.as_ref().map(|p| p.n) {
            for nb in &mut self.chain.tfcs[1..=n as usize] {
                nb.parent_entries = None;
            }
        }
        if let Some(n) = self.pow.proof.as_ref().map(|p| p.n) {
            let top = self.final_height.min(self.chain.len() - 1);
            for h in 1..=top {
                if self.chain.pointer_leaf(h).is_some_and(|i| i < n) {
                    self.chain.blocks[h as usize].strip();
                }
            }
        }
    }

    pub fn serve(&self, req: &[u8]) -> Vec<u8> {
        let mut rd = Rd::new(req);
        let mut out = Vec::new();
        match rd.u8() {
            Some(REQ_PROOF) => {
                for tree in TREES {
                    match &self.track(tree).proof {
                        Some(proof) => {
                            out.push(1);
                            out.extend_from_slice(&proof.n.to_le_bytes());
                            out.extend_from_slice(&(proof.bytes.len() as u32).to_le_bytes());
                            out.extend_from_slice(&proof.bytes);
                        }
                        None => out.push(0),
                    }
                }
            }
            Some(REQ_BLOCKS) => {
                let (Some(from), Some(max), Some(from_tfc), Some(as_of_tfc), Some(as_of_pow)) = (rd.u64(), rd.u32(), rd.u64(), rd.u64(), rd.u64()) else {
                    return out;
                };
                let end = from.saturating_add(max as u64).min(self.chain.len());
                let from = from.max(1).min(end);
                out.extend_from_slice(&((end - from) as u32).to_le_bytes());
                let mut pow_range: Option<(u64, u64)> = None;
                for height in from..end {
                    let block = &self.chain.blocks[height as usize];
                    block.encode(&mut out);
                    let new = self.chain.pow_ends[height as usize] > self.chain.pow_ends[(height - 1) as usize];
                    if new && !block.pointer.as_ref().unwrap().cert.is_full() {
                        let i = self.chain.pow_ends[height as usize] - 1;
                        if i < as_of_pow {
                            widen(&mut pow_range, i);
                        }
                    }
                }
                // Every TFC whose snapshot the receiver holds once it has this batch.
                let tfc_from = from_tfc.min(self.chain.tfc_count()) as usize;
                let tfc_to = self.chain.snapshot_heights.partition_point(|s| *s < end).max(tfc_from);
                let tfc_to = tfc_to.min(tfc_from + MAX_TFCS_A_BATCH as usize);
                out.extend_from_slice(&((tfc_to - tfc_from) as u32).to_le_bytes());
                let mut tfc_range: Option<(u64, u64)> = None;
                for at in tfc_from..tfc_to {
                    let nb = &self.chain.tfcs[at];
                    nb.encode(&mut out);
                    if at >= 1 && nb.parent_entries.is_none() && (at as u64 - 1) < as_of_tfc {
                        widen(&mut tfc_range, at as u64 - 1);
                    }
                }
                for (tree, range, as_of) in [(Tree::Tfc, tfc_range, as_of_tfc), (Tree::Pow, pow_range, as_of_pow)] {
                    let track = self.track(tree);
                    let proof = match range {
                        Some((a, b)) if as_of <= track.tree.len() => track.tree.range_proof(a, b, as_of),
                        _ => Vec::new(),
                    };
                    out.extend_from_slice(&(proof.len() as u32).to_le_bytes());
                    for node in &proof {
                        out.extend_from_slice(&f_to_bytes(node));
                    }
                }
            }
            Some(REQ_IVC) => {
                let ivc = match rd.u8() {
                    Some(0) => self.tfc.ivc.as_ref(),
                    Some(1) => self.pow.ivc.as_ref(),
                    _ => None,
                };
                if let Some(ivc) = ivc {
                    out = ivc_encode(ivc);
                }
            }
            _ => {}
        }
        out
    }

    /// Syncs from `peer`, `batch` blocks at a time, each batch with the TFCs whose snapshots it
    /// brings. A batch is kept only once every block, every TFC and every certificate in it has
    /// been checked, so a block waits on at most `batch - 1` later ones.
    pub fn sync(&mut self, peer: &mut dyn FnMut(&[u8]) -> Vec<u8>, batch: u32, stats: &mut SyncStats) -> Result<(), Reject> {
        let mut ask = |req: Vec<u8>, stats: &mut SyncStats| {
            stats.up += req.len() as u64;
            stats.requests += 1;
            let resp = peer(&req);
            stats.down += resp.len() as u64;
            resp
        };
        let mut pinned: [Option<TipProof>; 2] = [None, None];
        if self.mode == Mode::Recursive {
            let resp = ask(vec![REQ_PROOF], &mut *stats);
            let mut rd = Rd::new(&resp);
            for slot in &mut pinned {
                match rd.u8().ok_or(Reject::Decode)? {
                    0 => {}
                    1 => {
                        let n = rd.u64().ok_or(Reject::Decode)?;
                        let len = rd.u32().ok_or(Reject::Decode)? as usize;
                        let bytes = rd.take(len).ok_or(Reject::Decode)?;
                        let root = verify_compressed(bytes, ROSTER, n).ok_or(Reject::BadProof)?;
                        *slot = Some(TipProof { n, root, bytes: bytes.to_vec() });
                    }
                    _ => return Err(Reject::Decode),
                }
            }
            if !rd.done() {
                return Err(Reject::Decode);
            }
        }
        loop {
            let mut req = vec![REQ_BLOCKS];
            req.extend_from_slice(&self.chain.len().to_le_bytes());
            req.extend_from_slice(&batch.to_le_bytes());
            req.extend_from_slice(&self.chain.tfc_count().to_le_bytes());
            for slot in &pinned {
                req.extend_from_slice(&slot.as_ref().map_or(0, |p| p.n).to_le_bytes());
            }
            let resp = ask(req, &mut *stats);
            let mut rd = Rd::new(&resp);
            let saved = (self.chain.clone(), self.tfc.tree.len() as usize, self.pow.tree.len() as usize, self.final_height);
            match self.stage_batch(&mut rd, batch, &pinned) {
                Ok(false) => break,
                Ok(true) => {
                    stats.batches += 1;
                    // A peer whose newest TFC lacks its own certificate sends it again each time.
                    if self.chain.len() == saved.0.len() && self.chain.tfc_count() == saved.0.tfc_count() {
                        break;
                    }
                }
                Err(reject) => {
                    self.chain = saved.0;
                    self.tfc.tree = CertTree::from_leaves(&self.tfc.tree.leaves()[..saved.1]);
                    self.pow.tree = CertTree::from_leaves(&self.pow.tree.leaves()[..saved.2]);
                    self.final_height = saved.3;
                    return Err(reject);
                }
            }
        }
        for (tree, slot) in TREES.into_iter().zip(pinned) {
            let Some(proof) = slot else { continue };
            let track = self.track_mut(tree);
            let newer = track.proof.as_ref().map_or(true, |mine| proof.n > mine.n);
            if newer && track.tree.len() >= proof.n && track.tree.root_as_of(proof.n) == proof.root {
                track.proof = Some(proof);
            }
        }
        self.strip();
        Ok(())
    }

    /// Takes one batch. `false` if the peer had nothing more.
    fn stage_batch(&mut self, rd: &mut Rd, batch: u32, pinned: &[Option<TipProof>; 2]) -> Result<bool, Reject> {
        let count = rd.u32().ok_or(Reject::Decode)?;
        if count > batch {
            return Err(Reject::Decode);
        }
        let mut blocks = Vec::with_capacity(count as usize);
        for _ in 0..count {
            blocks.push(Block::decode(rd).ok_or(Reject::Decode)?);
        }
        let n_tfcs = rd.u32().ok_or(Reject::Decode)?;
        if n_tfcs > MAX_TFCS_A_BATCH {
            return Err(Reject::Decode);
        }
        let mut tfcs = Vec::with_capacity(n_tfcs as usize);
        for _ in 0..n_tfcs {
            tfcs.push(NewBody::decode(rd).ok_or(Reject::Decode)?);
        }
        let mut proofs: [Vec<F>; 2] = [Vec::new(), Vec::new()];
        for proof in &mut proofs {
            let n = rd.u32().ok_or(Reject::Decode)? as usize;
            if n > 2 * TREE_DEPTH {
                return Err(Reject::Decode);
            }
            for _ in 0..n {
                proof.push(rd.f().ok_or(Reject::Decode)?);
            }
        }
        if !rd.done() {
            return Err(Reject::Decode);
        }
        if count == 0 && n_tfcs == 0 {
            return if proofs.iter().all(|p| p.is_empty()) { Ok(false) } else { Err(Reject::BadRange) };
        }
        let recursive = self.mode == Mode::Recursive;
        let mut owed: [(u64, Vec<F>); 2] = [(0, Vec::new()), (0, Vec::new())];
        self.feed(blocks, tfcs, &mut |tree, new| {
            if new.checked {
                return Ok(());
            }
            let t = tree_code(tree) as usize;
            if !recursive || !pinned[t].as_ref().is_some_and(|p| new.index < p.n) {
                return Err(Reject::NoCertificate);
            }
            let (from, leaves) = &mut owed[t];
            if leaves.is_empty() {
                *from = new.index;
            } else if *from + leaves.len() as u64 != new.index {
                return Err(Reject::BadRange);
            }
            leaves.push(new.leaf);
            Ok(())
        })?;
        for t in 0..2 {
            let (from, leaves) = &owed[t];
            if leaves.is_empty() {
                if !proofs[t].is_empty() {
                    return Err(Reject::BadRange);
                }
                continue;
            }
            let root = pinned[t].as_ref().ok_or(Reject::NoCertificate)?.root;
            if range_root(leaves, *from, &proofs[t]) != Some(root) {
                return Err(Reject::BadRange);
            }
        }
        Ok(true)
    }

    /// Writes what this node keeps to `dir` and says how many bytes each part takes.
    pub fn flush(&self, dir: &Path) -> std::io::Result<Disk> {
        std::fs::create_dir_all(dir)?;
        let mut disk = Disk::default();
        let write = |name: &str, bytes: &[u8]| -> std::io::Result<u64> {
            std::fs::write(dir.join(name), bytes)?;
            Ok(std::fs::metadata(dir.join(name))?.len())
        };
        let mut bytes = Vec::new();
        for block in &self.chain.blocks {
            block.encode(&mut bytes);
        }
        disk.chain += write("blocks.dat", &bytes)?;
        bytes.clear();
        for nb in &self.chain.tfcs {
            nb.encode(&mut bytes);
        }
        disk.chain += write("tfcs.dat", &bytes)?;
        for (tree, name) in [(Tree::Tfc, "tfc"), (Tree::Pow, "pow")] {
            let track = self.track(tree);
            if let Some(proof) = &track.proof {
                disk.proof += write(&format!("{name}_proof.bin"), &proof.bytes)?;
            }
            if self.mode == Mode::Recursive {
                bytes.clear();
                track.tree.encode(&mut bytes);
                disk.tree += write(&format!("{name}_tree.bin"), &bytes)?;
            }
            if let Some(ivc) = &track.ivc {
                disk.prover += write(&format!("{name}_prover.bin"), &ivc_encode(ivc))?;
            }
        }
        Ok(disk)
    }
}
