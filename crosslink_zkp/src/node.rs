//! One kind of full node in two modes. A control node keeps and serves every certificate's
//! signatures. A recursive node keeps them only until a proof covers them, then keeps only the
//! bitmap and `R` that commit to them; it serves blocks as it stores them, with the proof and a
//! Merkle range proof for each batch. A proof only ever covers certificates in final blocks, so a
//! reorganization above finality never undoes one.

use std::path::Path;
use std::time::Instant;

use crate::cert::{Cert, Reject, ROSTER};
use crate::chain::{Block, ChainState, NewLeaf, Slot};
use crate::circuit::{compress, ivc_decode, ivc_encode, ivc_new, ivc_step, ivc_verify, verify_compressed, Ivc, StepWitness};
use crate::hash::{f_to_bytes, Rd, F};
use crate::tree::{range_root, CertTree, TREE_DEPTH};

pub const REQ_PROOF: u8 = 1;
pub const REQ_BLOCKS: u8 = 2;
pub const REQ_IVC: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Control,
    Recursive,
}

/// A compressed proof that the first `n` certificates each had a quorum, under the tree `root`.
#[derive(Clone)]
pub struct TipProof {
    pub n: u64,
    pub root: F,
    pub bytes: Vec<u8>,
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
    pub chain: u64,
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
    /// The chain's certificate sequence, one leaf each.
    pub tree: CertTree,
    /// The highest block this node has seen finalized. It never goes down.
    pub final_height: u64,
    pub proof: Option<TipProof>,
    /// The running proof, held only by a node that extends it.
    pub ivc: Option<Ivc>,
    pub ivc_n: u64,
}

impl Node {
    pub fn new(mode: Mode, genesis: Block) -> Self {
        Node { mode, chain: ChainState::new(genesis), tree: CertTree::default(), final_height: 0, proof: None, ivc: None, ivc_n: 0 }
    }

    fn apply(&mut self, block: Block) -> Result<Vec<NewLeaf>, Reject> {
        let new = self.chain.apply(block)?;
        for leaf in &new {
            self.tree.push(leaf.leaf);
        }
        self.final_height = self.final_height.max(self.chain.finalized_height());
        Ok(new)
    }

    /// A node holding `blocks` as given, with no stripped certificate proven.
    pub fn load_unchecked(mode: Mode, blocks: &[Block]) -> Result<Self, Reject> {
        let mut node = Node::new(mode, blocks[0].clone());
        for block in &blocks[1..] {
            node.apply(block.clone())?;
        }
        Ok(node)
    }

    /// Takes a block from the live network, where certificates always come with signatures.
    pub fn accept_live(&mut self, block: Block) -> Result<(), Reject> {
        let mark = self.chain.len();
        let mut staged = self.chain.clone();
        let new = staged.apply(block)?;
        if new.iter().any(|leaf| !leaf.checked) {
            return Err(Reject::NoCertificate);
        }
        self.chain = staged;
        for leaf in &new {
            self.tree.push(leaf.leaf);
        }
        self.final_height = self.final_height.max(self.chain.finalized_height());
        self.strip_from(mark);
        Ok(())
    }

    /// Replaces the blocks from height `fork` on with `blocks`, if that makes a longer chain and
    /// leaves every final block in place.
    pub fn reorg(&mut self, fork: u64, blocks: &[Block]) -> Result<(), Reject> {
        if fork == 0 || fork <= self.final_height {
            return Err(Reject::BelowFinality);
        }
        if fork > self.chain.len() || fork + blocks.len() as u64 <= self.chain.len() {
            return Err(Reject::NotLonger);
        }
        let mut staged = self.chain.clone();
        staged.truncate(fork);
        for block in blocks {
            let new = staged.apply(block.clone())?;
            if new.iter().any(|leaf| !leaf.checked) {
                return Err(Reject::NoCertificate);
            }
        }
        self.chain = staged;
        self.tree = CertTree::from_leaves(&self.chain.leaves);
        self.final_height = self.final_height.max(self.chain.finalized_height());
        self.strip_from(fork);
        Ok(())
    }

    /// The count of leaves a proof may cover: those from final blocks.
    pub fn provable(&self) -> u64 {
        self.chain.leaf_ends[self.final_height.min(self.chain.len() - 1) as usize]
    }

    pub fn witness_for(&self, index: u64) -> Option<StepWitness> {
        let src = self.chain.sources[index as usize];
        let (identity, cert) = self.chain.cert_at(&src);
        let Cert::Full { entries, .. } = cert else { return None };
        let roster = &self.chain.rosters[(src.bft_height - 1) as usize];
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

    /// Extends the running proof to cover the first `target` leaves, as far as finality allows,
    /// compresses it, and drops the signatures it now covers.
    pub fn prove_to(&mut self, target: u64) -> Result<ProveStats, String> {
        let mut stats = ProveStats::default();
        let target = target.min(self.provable());
        let start = Instant::now();
        for i in self.ivc_n..target {
            let w = self.witness_for(i).ok_or("the signatures are already dropped")?;
            if let Some(ivc) = self.ivc.as_mut() {
                ivc_step(ivc, &w)?;
            } else {
                self.ivc = Some(ivc_new(&w)?);
            }
            self.ivc_n = i + 1;
            stats.steps += 1;
        }
        stats.step_secs = start.elapsed().as_secs_f64();
        let Some(ivc) = &self.ivc else { return Ok(stats) };
        if stats.steps == 0 && self.proof.as_ref().is_some_and(|p| p.n == self.ivc_n) {
            return Ok(stats);
        }
        let start = Instant::now();
        let bytes = compress(ivc, ROSTER)?;
        stats.compress_secs = start.elapsed().as_secs_f64();
        let root = self.tree.root_as_of(self.ivc_n);
        if verify_compressed(&bytes, ROSTER, self.ivc_n) != Some(root) {
            return Err("the proof does not match this node's certificate tree".into());
        }
        self.proof = Some(TipProof { n: self.ivc_n, root, bytes });
        self.strip();
        Ok(stats)
    }

    /// Takes over another node's running proof, after checking it against this node's own tree.
    pub fn adopt_ivc(&mut self, bytes: &[u8]) -> Result<(), Reject> {
        let ivc = ivc_decode(bytes).ok_or(Reject::Decode)?;
        let n = ivc.num_steps() as u64;
        if n == 0 || n > self.provable() {
            return Err(Reject::BadProof);
        }
        if ivc_verify(&ivc, ROSTER, n) != Some(self.tree.root_as_of(n)) {
            return Err(Reject::BadProof);
        }
        self.ivc = Some(ivc);
        self.ivc_n = n;
        Ok(())
    }

    /// Replaces the signatures the proof covers by the bitmap and `R`. No block's hash changes.
    pub fn strip(&mut self) {
        self.strip_from(0);
    }

    fn strip_from(&mut self, height: u64) {
        let Some(n) = self.proof.as_ref().map(|p| p.n) else { return };
        let top = self.final_height.min(self.chain.len() - 1);
        for h in height..=top {
            let block = &mut self.chain.blocks[h as usize];
            let slots = ChainState::cert_slots(block);
            for (slot, index) in slots.iter().zip(&self.chain.cert_leaves[h as usize]) {
                if *index >= n {
                    continue;
                }
                match slot {
                    Slot::Pointer => {
                        let p = block.pointer.as_mut().unwrap();
                        p.cert = p.cert.stripped();
                    }
                    Slot::Parent(i) => block.bodies[*i].parent_entries = None,
                }
            }
        }
    }

    pub fn serve(&self, req: &[u8]) -> Vec<u8> {
        let mut rd = Rd::new(req);
        let mut out = Vec::new();
        match rd.u8() {
            Some(REQ_PROOF) => match &self.proof {
                Some(proof) => {
                    out.push(1);
                    out.extend_from_slice(&proof.n.to_le_bytes());
                    out.extend_from_slice(&(proof.bytes.len() as u32).to_le_bytes());
                    out.extend_from_slice(&proof.bytes);
                }
                None => out.push(0),
            },
            Some(REQ_BLOCKS) => {
                let (Some(from), Some(max), Some(as_of)) = (rd.u64(), rd.u32(), rd.u64()) else { return out };
                let end = from.saturating_add(max as u64).min(self.chain.len());
                let from = from.max(1).min(end);
                out.extend_from_slice(&((end - from) as u32).to_le_bytes());
                for height in from..end {
                    self.chain.blocks[height as usize].encode(&mut out);
                }
                let mut range: Option<(u64, u64)> = None;
                if end > from {
                    let first = self.chain.leaf_ends[(from - 1) as usize];
                    let last = self.chain.leaf_ends[(end - 1) as usize];
                    for i in first..last.min(as_of) {
                        if !self.chain.cert_at(&self.chain.sources[i as usize]).1.is_full() {
                            range = Some((range.map_or(i, |r| r.0), i + 1));
                        }
                    }
                }
                let proof = match range {
                    Some((a, b)) if as_of <= self.tree.len() => self.tree.range_proof(a, b, as_of),
                    _ => Vec::new(),
                };
                out.extend_from_slice(&(proof.len() as u32).to_le_bytes());
                for node in &proof {
                    out.extend_from_slice(&f_to_bytes(node));
                }
            }
            Some(REQ_IVC) => {
                if let Some(ivc) = &self.ivc {
                    out = ivc_encode(ivc);
                }
            }
            _ => {}
        }
        out
    }

    /// Syncs from `peer`, `batch` blocks at a time. A batch is kept only once every block and
    /// every certificate in it has been checked, so a block waits on at most `batch - 1` later ones.
    pub fn sync(&mut self, peer: &mut dyn FnMut(&[u8]) -> Vec<u8>, batch: u32, stats: &mut SyncStats) -> Result<(), Reject> {
        let mut ask = |req: Vec<u8>, stats: &mut SyncStats| {
            stats.up += req.len() as u64;
            stats.requests += 1;
            let resp = peer(&req);
            stats.down += resp.len() as u64;
            resp
        };
        let mut pinned: Option<TipProof> = None;
        if self.mode == Mode::Recursive {
            let resp = ask(vec![REQ_PROOF], &mut *stats);
            let mut rd = Rd::new(&resp);
            match rd.u8().ok_or(Reject::Decode)? {
                0 => {}
                1 => {
                    let n = rd.u64().ok_or(Reject::Decode)?;
                    let len = rd.u32().ok_or(Reject::Decode)? as usize;
                    let bytes = rd.take(len).ok_or(Reject::Decode)?;
                    if !rd.done() {
                        return Err(Reject::Decode);
                    }
                    let root = verify_compressed(bytes, ROSTER, n).ok_or(Reject::BadProof)?;
                    pinned = Some(TipProof { n, root, bytes: bytes.to_vec() });
                }
                _ => return Err(Reject::Decode),
            }
        }
        loop {
            let mut req = vec![REQ_BLOCKS];
            req.extend_from_slice(&self.chain.len().to_le_bytes());
            req.extend_from_slice(&batch.to_le_bytes());
            req.extend_from_slice(&pinned.as_ref().map_or(0, |p| p.n).to_le_bytes());
            let resp = ask(req, &mut *stats);
            let mut rd = Rd::new(&resp);
            let count = rd.u32().ok_or(Reject::Decode)?;
            if count == 0 {
                break;
            }
            if count > batch {
                return Err(Reject::Decode);
            }
            stats.batches += 1;
            let saved = (self.chain.clone(), self.tree.len() as usize, self.final_height);
            if let Err(reject) = self.stage_batch(&mut rd, count, pinned.as_ref()) {
                self.chain = saved.0;
                self.tree = CertTree::from_leaves(&self.tree.leaves()[..saved.1]);
                self.final_height = saved.2;
                return Err(reject);
            }
        }
        if let Some(proof) = pinned {
            let newer = self.proof.as_ref().map_or(true, |mine| proof.n > mine.n);
            if newer && self.provable() >= proof.n && self.tree.root_as_of(proof.n) == proof.root {
                self.proof = Some(proof);
                self.strip();
            }
        }
        Ok(())
    }

    fn stage_batch(&mut self, rd: &mut Rd, count: u32, pinned: Option<&TipProof>) -> Result<(), Reject> {
        let mut owed: Vec<F> = Vec::new();
        let mut owed_from = 0u64;
        for _ in 0..count {
            let block = Block::decode(rd).ok_or(Reject::Decode)?;
            for new in self.apply(block)? {
                if new.checked {
                    continue;
                }
                let covered = self.mode == Mode::Recursive && pinned.is_some_and(|p| new.index < p.n);
                if !covered {
                    return Err(Reject::NoCertificate);
                }
                if owed.is_empty() {
                    owed_from = new.index;
                } else if owed_from + owed.len() as u64 != new.index {
                    return Err(Reject::BadRange);
                }
                owed.push(new.leaf);
            }
        }
        let n_proof = rd.u32().ok_or(Reject::Decode)? as usize;
        if n_proof > 2 * TREE_DEPTH {
            return Err(Reject::Decode);
        }
        let mut proof = Vec::with_capacity(n_proof);
        for _ in 0..n_proof {
            proof.push(rd.f().ok_or(Reject::Decode)?);
        }
        if !rd.done() {
            return Err(Reject::Decode);
        }
        if owed.is_empty() {
            return if proof.is_empty() { Ok(()) } else { Err(Reject::BadRange) };
        }
        let root = pinned.ok_or(Reject::NoCertificate)?.root;
        if range_root(&owed, owed_from, &proof) != Some(root) {
            return Err(Reject::BadRange);
        }
        Ok(())
    }

    /// Writes what this node keeps to `dir` and says how many bytes each part takes.
    pub fn flush(&self, dir: &Path) -> std::io::Result<Disk> {
        std::fs::create_dir_all(dir)?;
        let mut chain = Vec::new();
        for block in &self.chain.blocks {
            block.encode(&mut chain);
        }
        std::fs::write(dir.join("blocks.dat"), &chain)?;
        let mut disk = Disk { chain: std::fs::metadata(dir.join("blocks.dat"))?.len(), ..Disk::default() };
        if let Some(proof) = &self.proof {
            std::fs::write(dir.join("proof.bin"), &proof.bytes)?;
            disk.proof = std::fs::metadata(dir.join("proof.bin"))?.len();
        }
        if self.mode == Mode::Recursive {
            let mut tree = Vec::new();
            self.tree.encode(&mut tree);
            std::fs::write(dir.join("tree.bin"), &tree)?;
            disk.tree = std::fs::metadata(dir.join("tree.bin"))?.len();
        }
        if let Some(ivc) = &self.ivc {
            std::fs::write(dir.join("prover.bin"), ivc_encode(ivc))?;
            disk.prover = std::fs::metadata(dir.join("prover.bin"))?.len();
        }
        Ok(disk)
    }
}
