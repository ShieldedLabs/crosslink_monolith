//! A miniature of the chain rules that tie proof-of-work blocks and trailing finality certificates
//! (TFCs) together.
//!
//! A TFC body names its BFT height, its snapshot block and, past the first, its parent: the
//! parent's id, round, bitmap and `R`. Its id hashes all of that and never a signature byte. A
//! block's pointer names a TFC by height and id and holds a certificate for it; the block hash
//! covers the pointer's height, id, round and certificate commitment `C`. A pointer may move up to
//! `MAX_JUMP` heights at once, and the block then carries, outside its hash, the bodies it is first
//! to name, in height order, each with its parent's signatures while they are kept.
//!
//! So each TFC is certified twice, by two authors: by the pointer of a block (the miner's choice of
//! signers) and by its child's parent link (the proposer's choice). The certificate sequence of a
//! chain is fixed by the chain: for each block, for each body it introduces, the parent-link
//! certificate, then the pointer's certificate; a certificate whose leaf equals the leaf just
//! before it is not appended again. The roster that signs TFC `k` is the stake at the snapshot of
//! TFC `k - 1`.

use crate::cert::{
    bitmap_of, cert_ok, seat_leaves, seat_root, tree_leaf, Cert, Identity, Reject, Roster, ROSTER,
};
use crate::hash::{f_to_bytes, sha, Bytes32, Rd, F};
use crate::lms::Signature;

pub const SIGMA: u64 = 3;
pub const POW_BITS: u32 = 10;
pub const MAX_JUMP: u64 = 3;
const MAX_OPS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentLink {
    pub id: Bytes32,
    pub round: u32,
    pub bitmap: u16,
    pub r: F,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TfcBody {
    pub bft_height: u64,
    pub snapshot: Bytes32,
    pub parent: Option<ParentLink>,
}

impl TfcBody {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.bft_height.to_le_bytes());
        out.extend_from_slice(&self.snapshot);
        match &self.parent {
            None => out.push(0),
            Some(link) => {
                out.push(1);
                out.extend_from_slice(&link.id);
                out.extend_from_slice(&link.round.to_le_bytes());
                out.extend_from_slice(&link.bitmap.to_le_bytes());
                out.extend_from_slice(&f_to_bytes(&link.r));
            }
        }
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        let bft_height = rd.u64()?;
        let snapshot = rd.bytes32()?;
        let parent = match rd.u8()? {
            0 => None,
            1 => Some(ParentLink { id: rd.bytes32()?, round: rd.u32()?, bitmap: rd.u16()?, r: rd.f()? }),
            _ => return None,
        };
        Some(TfcBody { bft_height, snapshot, parent })
    }

    pub fn id(&self) -> Bytes32 {
        let mut bytes = Vec::with_capacity(120);
        self.encode(&mut bytes);
        sha(&[b"toy-tfc", &bytes])
    }

    /// The decision its parent link certifies.
    pub fn parent_identity(&self) -> Option<Identity> {
        let link = self.parent.as_ref()?;
        Some(Identity { id: link.id, bft_height: self.bft_height - 1, round: link.round })
    }
}

/// A body as a block carries it, with its parent's signatures while they are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBody {
    pub body: TfcBody,
    pub parent_entries: Option<Vec<(u16, Signature)>>,
}

impl NewBody {
    pub fn parent_cert(&self) -> Option<Cert> {
        let link = self.body.parent.as_ref()?;
        Some(match &self.parent_entries {
            Some(entries) => Cert::Full { round: link.round, entries: entries.clone() },
            None => Cert::Stripped { round: link.round, bitmap: link.bitmap, r: link.r },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub bft_height: u64,
    pub id: Bytes32,
    pub cert: Cert,
}

impl Pointer {
    pub fn identity(&self) -> Identity {
        Identity { id: self.id, bft_height: self.bft_height, round: self.cert.round() }
    }

    pub fn commitment(&self) -> Bytes32 {
        let identity = self.identity();
        let mut bytes = Vec::with_capacity(44);
        identity.encode(&mut bytes);
        sha(&[b"toy-pointer", &bytes, &f_to_bytes(&self.cert.commitment(identity.digest()))])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StakeOp {
    pub key: F,
    pub stake: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub height: u64,
    pub prev: Bytes32,
    pub nonce: u64,
    pub ops: Vec<StakeOp>,
    pub pointer: Option<Pointer>,
    pub bodies: Vec<NewBody>,
}

fn encode_entries(entries: &[(u16, Signature)], out: &mut Vec<u8>) {
    out.push(entries.len() as u8);
    for (j, sig) in entries {
        out.extend_from_slice(&j.to_le_bytes());
        sig.encode(out);
    }
}

fn decode_entries(rd: &mut Rd) -> Option<Vec<(u16, Signature)>> {
    let n = rd.u8()? as usize;
    if n > ROSTER {
        return None;
    }
    let mut entries = Vec::with_capacity(n);
    for _ in 0..n {
        entries.push((rd.u16()?, Signature::decode(rd)?));
    }
    Some(entries)
}

impl Block {
    fn hash_parts(&self) -> (Vec<u8>, Bytes32) {
        let mut ops = Vec::with_capacity(self.ops.len() * 40);
        for op in &self.ops {
            ops.extend_from_slice(&f_to_bytes(&op.key));
            ops.extend_from_slice(&op.stake.to_le_bytes());
        }
        (ops, self.pointer.as_ref().map_or([0u8; 32], |p| p.commitment()))
    }

    fn hash_with(&self, nonce: u64, ops: &[u8], commitment: &Bytes32) -> Bytes32 {
        sha(&[b"toy-block", &self.height.to_le_bytes(), &self.prev, &nonce.to_le_bytes(), ops, commitment])
    }

    pub fn hash(&self) -> Bytes32 {
        let (ops, commitment) = self.hash_parts();
        self.hash_with(self.nonce, &ops, &commitment)
    }

    /// The pointer's commitment costs hundreds of Poseidon hashes, so it is made once for all nonces.
    pub fn mine(&mut self) {
        let (ops, commitment) = self.hash_parts();
        while !pow_ok(&self.hash_with(self.nonce, &ops, &commitment)) {
            self.nonce = self.nonce.wrapping_add(1);
        }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.prev);
        out.extend_from_slice(&self.nonce.to_le_bytes());
        out.extend_from_slice(&(self.ops.len() as u16).to_le_bytes());
        for op in &self.ops {
            out.extend_from_slice(&f_to_bytes(&op.key));
            out.extend_from_slice(&op.stake.to_le_bytes());
        }
        match &self.pointer {
            None => out.push(0),
            Some(p) => {
                out.push(1);
                out.extend_from_slice(&p.bft_height.to_le_bytes());
                out.extend_from_slice(&p.id);
                p.cert.encode(out);
            }
        }
        out.push(self.bodies.len() as u8);
        for nb in &self.bodies {
            nb.body.encode(out);
            match &nb.parent_entries {
                None => out.push(0),
                Some(entries) => {
                    out.push(1);
                    encode_entries(entries, out);
                }
            }
        }
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        let height = rd.u64()?;
        let prev = rd.bytes32()?;
        let nonce = rd.u64()?;
        let n_ops = rd.u16()? as usize;
        if n_ops > MAX_OPS {
            return None;
        }
        let mut ops = Vec::with_capacity(n_ops);
        for _ in 0..n_ops {
            ops.push(StakeOp { key: rd.f()?, stake: rd.u64()? });
        }
        let pointer = match rd.u8()? {
            0 => None,
            1 => Some(Pointer { bft_height: rd.u64()?, id: rd.bytes32()?, cert: Cert::decode(rd)? }),
            _ => return None,
        };
        let n_bodies = rd.u8()? as u64;
        if n_bodies > MAX_JUMP {
            return None;
        }
        let mut bodies = Vec::with_capacity(n_bodies as usize);
        for _ in 0..n_bodies {
            let body = TfcBody::decode(rd)?;
            let parent_entries = match rd.u8()? {
                0 => None,
                1 => Some(decode_entries(rd)?),
                _ => return None,
            };
            bodies.push(NewBody { body, parent_entries });
        }
        Some(Block { height, prev, nonce, ops, pointer, bodies })
    }

    pub fn encoded_len(&self) -> usize {
        let mut out = Vec::new();
        self.encode(&mut out);
        out.len()
    }

    /// Drops every signature the block carries. No hash changes.
    pub fn strip(&mut self) {
        if let Some(p) = &mut self.pointer {
            p.cert = p.cert.stripped();
        }
        for nb in &mut self.bodies {
            nb.parent_entries = None;
        }
    }
}

pub fn pow_ok(hash: &Bytes32) -> bool {
    let head = u32::from_be_bytes(hash[..4].try_into().unwrap());
    head >> (32 - POW_BITS) == 0
}

/// Where a certificate sits in a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The parent link of the block's body at this index.
    Parent(usize),
    Pointer,
}

/// The certificate that first gave a leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CertRef {
    pub block: u64,
    pub slot: Slot,
    pub bft_height: u64,
}

/// A leaf the block just applied appended to the certificate sequence.
#[derive(Clone, Copy, Debug)]
pub struct NewLeaf {
    pub index: u64,
    pub leaf: F,
    /// Whether its signatures were present and checked. If not, the caller owes a proof.
    pub checked: bool,
}

#[derive(Clone)]
pub struct ChainState {
    pub blocks: Vec<Block>,
    pub hashes: Vec<Bytes32>,
    /// The stake table after each block.
    pub stakes: Vec<Vec<(F, u64)>>,
    /// `tfcs[k - 1]` is the TFC at BFT height `k`.
    pub tfcs: Vec<TfcBody>,
    pub tfc_ids: Vec<Bytes32>,
    pub snapshot_heights: Vec<u64>,
    /// The block that introduced each TFC.
    pub first_block: Vec<u64>,
    /// `rosters[k - 1]` votes at BFT height `k`; the last entry is the next height's.
    pub rosters: Vec<Roster>,
    /// The certificate sequence's leaves, and the certificate that first gave each.
    pub leaves: Vec<F>,
    pub sources: Vec<CertRef>,
    /// For each block, the leaf each of its certificates maps to, in sequence order.
    pub cert_leaves: Vec<Vec<u64>>,
    /// The count of leaves after each block.
    pub leaf_ends: Vec<u64>,
}

fn apply_ops(table: &mut Vec<(F, u64)>, ops: &[StakeOp]) {
    for op in ops {
        match table.iter_mut().find(|(k, _)| *k == op.key) {
            Some(entry) => entry.1 = op.stake,
            None => table.push((op.key, op.stake)),
        }
    }
}

impl ChainState {
    pub fn new(genesis: Block) -> Self {
        let mut table = Vec::new();
        apply_ops(&mut table, &genesis.ops);
        let roster = Roster::from_stakes(&table);
        ChainState {
            hashes: vec![genesis.hash()],
            blocks: vec![genesis],
            stakes: vec![table],
            tfcs: Vec::new(),
            tfc_ids: Vec::new(),
            snapshot_heights: Vec::new(),
            first_block: Vec::new(),
            rosters: vec![roster],
            leaves: Vec::new(),
            sources: Vec::new(),
            cert_leaves: vec![Vec::new()],
            leaf_ends: vec![0],
        }
    }

    pub fn len(&self) -> u64 {
        self.blocks.len() as u64
    }

    pub fn tfc_count(&self) -> u64 {
        self.tfcs.len() as u64
    }

    pub fn leaf_count(&self) -> u64 {
        self.leaves.len() as u64
    }

    pub fn finalized_height(&self) -> u64 {
        self.snapshot_heights.last().copied().unwrap_or(0)
    }

    /// The decision and certificate a reference points at, as the block now stores it.
    pub fn cert_at(&self, src: &CertRef) -> (Identity, Cert) {
        let block = &self.blocks[src.block as usize];
        match src.slot {
            Slot::Pointer => {
                let p = block.pointer.as_ref().unwrap();
                (p.identity(), p.cert.clone())
            }
            Slot::Parent(i) => {
                let nb = &block.bodies[i];
                (nb.body.parent_identity().unwrap(), nb.parent_cert().unwrap())
            }
        }
    }

    /// The block's certificates in sequence order, matching `cert_leaves`.
    pub fn cert_slots(block: &Block) -> Vec<Slot> {
        let mut slots: Vec<Slot> =
            block.bodies.iter().enumerate().filter(|(_, nb)| nb.body.parent.is_some()).map(|(i, _)| Slot::Parent(i)).collect();
        if block.pointer.is_some() {
            slots.push(Slot::Pointer);
        }
        slots
    }

    /// Checks `block` against the tip and appends it. A certificate whose signatures are present is
    /// checked here; one that carries only its commitment is appended unchecked and reported.
    pub fn apply(&mut self, block: Block) -> Result<Vec<NewLeaf>, Reject> {
        let height = self.len();
        if block.height != height || block.prev != self.hashes[self.hashes.len() - 1] {
            return Err(Reject::BadLink);
        }
        let hash = block.hash();
        if !pow_ok(&hash) {
            return Err(Reject::BadPow);
        }
        let parent = self.blocks[self.blocks.len() - 1].pointer.as_ref();
        let k0 = parent.map_or(0, |p| p.bft_height);
        let mut ids: Vec<Bytes32> = Vec::new();
        let mut snaps: Vec<u64> = Vec::new();
        let mut new_rosters: Vec<Roster> = Vec::new();
        // (slot, BFT height certified, leaf, signatures present)
        let mut certs: Vec<(Slot, u64, F, bool)> = Vec::new();
        match &block.pointer {
            None => {
                if parent.is_some() {
                    return Err(Reject::NullAfterPointer);
                }
                if !block.bodies.is_empty() {
                    return Err(Reject::BadBodies);
                }
            }
            Some(p) => {
                let k = p.bft_height;
                if k == k0 && k > 0 {
                    let pp = parent.unwrap();
                    if pp.id != p.id || pp.commitment() != p.commitment() {
                        return Err(Reject::RepeatDiffers);
                    }
                    if !block.bodies.is_empty() {
                        return Err(Reject::BadBodies);
                    }
                    let roster = &self.rosters[(k - 1) as usize];
                    let identity = p.identity();
                    let leaf = tree_leaf(p.cert.commitment(identity.digest()), roster.commitment());
                    certs.push((Slot::Pointer, k, leaf, p.cert.is_full()));
                } else if k > k0 && k <= k0 + MAX_JUMP {
                    if block.bodies.len() as u64 != k - k0 {
                        return Err(Reject::BadBodies);
                    }
                    let mut finalized = self.finalized_height();
                    for (i, nb) in block.bodies.iter().enumerate() {
                        let h = k0 + 1 + i as u64;
                        if nb.body.bft_height != h {
                            return Err(Reject::BadBodies);
                        }
                        match &nb.body.parent {
                            None => {
                                if h != 1 || nb.parent_entries.is_some() {
                                    return Err(Reject::BadParent);
                                }
                            }
                            Some(link) => {
                                if h == 1 {
                                    return Err(Reject::BadParent);
                                }
                                let at = (h - 2) as usize;
                                let parent_id = if at < self.tfc_ids.len() { self.tfc_ids[at] } else { ids[at - self.tfc_ids.len()] };
                                if link.id != parent_id {
                                    return Err(Reject::BadParent);
                                }
                                let cert = nb.parent_cert().unwrap();
                                if let Cert::Full { entries, .. } = &cert {
                                    if bitmap_of(entries) != link.bitmap || seat_root(&seat_leaves(ROSTER, entries)) != link.r {
                                        return Err(Reject::BadParent);
                                    }
                                }
                                let at = (h - 2) as usize;
                                let roster = if at < self.rosters.len() { &self.rosters[at] } else { &new_rosters[at - self.rosters.len()] };
                                let t = nb.body.parent_identity().unwrap().digest();
                                cert_ok(roster, t, &cert)?;
                                certs.push((Slot::Parent(i), h - 1, tree_leaf(cert.commitment(t), roster.commitment()), cert.is_full()));
                            }
                        }
                        let snap = self.hashes.iter().rposition(|x| *x == nb.body.snapshot).ok_or(Reject::UnknownSnapshot)? as u64;
                        if snap < finalized {
                            return Err(Reject::SnapshotRegresses);
                        }
                        finalized = snap;
                        ids.push(nb.body.id());
                        snaps.push(snap);
                        new_rosters.push(Roster::from_stakes(&self.stakes[snap as usize]));
                    }
                    if p.id != ids[ids.len() - 1] {
                        return Err(Reject::BadBodies);
                    }
                    let at = (k - 1) as usize;
                    let roster = if at < self.rosters.len() { &self.rosters[at] } else { &new_rosters[at - self.rosters.len()] };
                    let t = p.identity().digest();
                    cert_ok(roster, t, &p.cert)?;
                    certs.push((Slot::Pointer, k, tree_leaf(p.cert.commitment(t), roster.commitment()), p.cert.is_full()));
                } else {
                    return Err(Reject::PointerSkips);
                }
            }
        }

        let mut new_leaves: Vec<NewLeaf> = Vec::new();
        let mut cert_leaves = Vec::with_capacity(certs.len());
        let mut last = self.leaves.last().copied();
        for (slot, bft_height, leaf, checked) in certs {
            let next = self.leaves.len() as u64 + new_leaves.len() as u64;
            if last == Some(leaf) {
                cert_leaves.push(next - 1);
                continue;
            }
            new_leaves.push(NewLeaf { index: next, leaf, checked });
            self.sources.push(CertRef { block: height, slot, bft_height });
            cert_leaves.push(next);
            last = Some(leaf);
        }
        for (i, nb) in block.bodies.iter().enumerate() {
            self.tfcs.push(nb.body.clone());
            self.tfc_ids.push(ids[i]);
            self.snapshot_heights.push(snaps[i]);
            self.first_block.push(height);
        }
        self.rosters.extend(new_rosters);
        self.leaves.extend(new_leaves.iter().map(|l| l.leaf));
        self.cert_leaves.push(cert_leaves);
        self.leaf_ends.push(self.leaves.len() as u64);
        let mut table = self.stakes[self.stakes.len() - 1].clone();
        apply_ops(&mut table, &block.ops);
        self.stakes.push(table);
        self.hashes.push(hash);
        self.blocks.push(block);
        Ok(new_leaves)
    }

    pub fn truncate(&mut self, len: u64) {
        let len = len.max(1) as usize;
        if len >= self.blocks.len() {
            return;
        }
        self.blocks.truncate(len);
        self.hashes.truncate(len);
        self.stakes.truncate(len);
        self.cert_leaves.truncate(len);
        self.leaf_ends.truncate(len);
        let leaves = self.leaf_ends[len - 1] as usize;
        self.leaves.truncate(leaves);
        self.sources.truncate(leaves);
        while self.first_block.last().is_some_and(|h| *h as usize >= len) {
            self.first_block.pop();
            self.tfcs.pop();
            self.tfc_ids.pop();
            self.snapshot_heights.pop();
            self.rosters.pop();
        }
    }
}
