//! A miniature of the chain rules that tie proof-of-work blocks and trailing finality certificates
//! (TFCs) together. Each block's pointer names a TFC; the roster that must sign TFC `k` is the
//! stake at the snapshot of TFC `k - 1`; the block hash commits to the hash of the pointer's
//! signatures, so they can be dropped from a stored block without changing its hash.

use ff::Field;

use crate::circuit::{leaf_of, roster_commitment, ROSTER};
use crate::hash::{f_from_hash, f_to_bytes, sha, Bytes32, Rd, F};
use crate::lms::{self, Signature};

pub const SIGMA: u64 = 3;
pub const POW_BITS: u32 = 10;
pub const TEMPLATE_BYTES: usize = 44;
const MAX_OPS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Decode,
    BadLink,
    BadPow,
    NullAfterPointer,
    PointerSkips,
    RepeatDiffers,
    UnknownSnapshot,
    SnapshotRegresses,
    BadCertificate,
    NoCertificate,
    BadProof,
    BadRange,
}

/// What a finalizer signs: the TFC's value (here its snapshot), BFT height and round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub snapshot: Bytes32,
    pub bft_height: u64,
    pub round: u32,
}

impl Template {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.snapshot);
        out.extend_from_slice(&self.bft_height.to_le_bytes());
        out.extend_from_slice(&self.round.to_le_bytes());
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        Some(Template { snapshot: rd.bytes32()?, bft_height: rd.u64()?, round: rd.u32()? })
    }

    pub fn digest(&self) -> F {
        let mut bytes = Vec::with_capacity(TEMPLATE_BYTES);
        self.encode(&mut bytes);
        f_from_hash(b"toy-tfc-vote", &bytes)
    }
}

/// A certificate's signatures, each with its signer's roster position, or only their hash and one
/// bit per roster seat that signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sigs {
    Full(Vec<(u8, Signature)>),
    Hash(Bytes32, u8),
}

impl Sigs {
    pub fn signers(&self) -> u8 {
        match self {
            Sigs::Hash(_, signers) => *signers,
            Sigs::Full(list) => list.iter().fold(0, |bits, (pos, _)| bits | 1u8.checked_shl(*pos as u32).unwrap_or(0)),
        }
    }

    pub fn hash(&self) -> Bytes32 {
        match self {
            Sigs::Hash(h, _) => *h,
            Sigs::Full(list) => {
                let mut bytes = vec![list.len() as u8];
                for (pos, sig) in list {
                    bytes.push(*pos);
                    sig.encode(&mut bytes);
                }
                sha(&[b"toy-sigs", &bytes])
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub template: Template,
    pub sigs: Sigs,
}

impl Pointer {
    pub fn commitment(&self) -> Bytes32 {
        let mut bytes = Vec::with_capacity(TEMPLATE_BYTES);
        self.template.encode(&mut bytes);
        sha(&[b"toy-pointer", &bytes, &self.sigs.hash()])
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
}

impl Block {
    pub fn hash(&self) -> Bytes32 {
        let mut ops = Vec::with_capacity(self.ops.len() * 40);
        for op in &self.ops {
            ops.extend_from_slice(&f_to_bytes(&op.key));
            ops.extend_from_slice(&op.stake.to_le_bytes());
        }
        let commitment = self.pointer.as_ref().map_or([0u8; 32], |p| p.commitment());
        sha(&[b"toy-block", &self.height.to_le_bytes(), &self.prev, &self.nonce.to_le_bytes(), &ops, &commitment])
    }

    pub fn mine(&mut self) {
        while !pow_ok(&self.hash()) {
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
                match &p.sigs {
                    Sigs::Full(_) => out.push(1),
                    Sigs::Hash(..) => out.push(2),
                }
                p.template.encode(out);
                match &p.sigs {
                    Sigs::Full(list) => {
                        out.push(list.len() as u8);
                        for (pos, sig) in list {
                            out.push(*pos);
                            sig.encode(out);
                        }
                    }
                    Sigs::Hash(h, signers) => {
                        out.extend_from_slice(h);
                        out.push(*signers);
                    }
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
            tag @ (1 | 2) => {
                let template = Template::decode(rd)?;
                let sigs = if tag == 1 {
                    let n = rd.u8()? as usize;
                    if n > ROSTER {
                        return None;
                    }
                    let mut list = Vec::with_capacity(n);
                    for _ in 0..n {
                        list.push((rd.u8()?, Signature::decode(rd)?));
                    }
                    Sigs::Full(list)
                } else {
                    Sigs::Hash(rd.bytes32()?, rd.u8()?)
                };
                Some(Pointer { template, sigs })
            }
            _ => return None,
        };
        Some(Block { height, prev, nonce, ops, pointer })
    }

    pub fn encoded_len(&self) -> usize {
        let mut out = Vec::new();
        self.encode(&mut out);
        out.len()
    }
}

pub fn pow_ok(hash: &Bytes32) -> bool {
    let head = u32::from_be_bytes(hash[..4].try_into().unwrap());
    head >> (32 - POW_BITS) == 0
}

/// The finalizers that vote at one BFT height, by stake, padded with empty seats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roster {
    pub pks: [F; ROSTER],
    pub stakes: [u64; ROSTER],
}

impl Roster {
    pub fn from_stakes(table: &[(F, u64)]) -> Self {
        let mut members: Vec<(u64, Bytes32, F)> =
            table.iter().filter(|(_, s)| *s > 0).map(|(k, s)| (*s, f_to_bytes(k), *k)).collect();
        members.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let mut roster = Roster { pks: [F::ZERO; ROSTER], stakes: [0; ROSTER] };
        for (j, (stake, _, key)) in members.into_iter().take(ROSTER).enumerate() {
            roster.pks[j] = key;
            roster.stakes[j] = stake;
        }
        roster
    }

    pub fn commitment(&self) -> F {
        roster_commitment(&self.pks, &self.stakes)
    }

    pub fn total(&self) -> u128 {
        self.stakes.iter().map(|s| *s as u128).sum()
    }

    pub fn is_quorum(&self, signed: u128) -> bool {
        3 * signed > 2 * self.total()
    }
}

pub fn certificate_ok(roster: &Roster, t: &F, sigs: &[(u8, Signature)]) -> bool {
    let mut signed = 0u128;
    let mut next = 0usize;
    for (pos, sig) in sigs {
        let pos = *pos as usize;
        if pos < next || pos >= ROSTER || roster.stakes[pos] == 0 {
            return false;
        }
        if !lms::verify(&roster.pks[pos], t, sig) {
            return false;
        }
        signed += roster.stakes[pos] as u128;
        next = pos + 1;
    }
    roster.is_quorum(signed)
}

/// A TFC the block just applied is the first to name.
#[derive(Clone, Copy, Debug)]
pub struct NewTfc {
    pub bft_height: u64,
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
    pub tfcs: Vec<Template>,
    pub snapshot_heights: Vec<u64>,
    pub first_block: Vec<u64>,
    /// `rosters[k - 1]` votes at BFT height `k`; the last entry is the next height's.
    pub rosters: Vec<Roster>,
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
            snapshot_heights: Vec::new(),
            first_block: Vec::new(),
            rosters: vec![roster],
        }
    }

    pub fn len(&self) -> u64 {
        self.blocks.len() as u64
    }

    pub fn tfc_count(&self) -> u64 {
        self.tfcs.len() as u64
    }

    pub fn finalized_height(&self) -> u64 {
        self.snapshot_heights.last().copied().unwrap_or(0)
    }

    /// Checks `block` against the tip and appends it. A new TFC whose signatures are present is
    /// checked here; one that carries only their hash is appended unchecked and reported.
    pub fn apply(&mut self, block: Block) -> Result<Option<NewTfc>, Reject> {
        let height = self.len();
        if block.height != height || block.prev != self.hashes[self.hashes.len() - 1] {
            return Err(Reject::BadLink);
        }
        let hash = block.hash();
        if !pow_ok(&hash) {
            return Err(Reject::BadPow);
        }
        let parent = self.blocks[self.blocks.len() - 1].pointer.as_ref();
        let parent_k = parent.map_or(0, |p| p.template.bft_height);
        let mut new_tfc = None;
        let mut new_roster = None;
        match &block.pointer {
            None => {
                if parent.is_some() {
                    return Err(Reject::NullAfterPointer);
                }
            }
            Some(child) => {
                let k = child.template.bft_height;
                if k == parent_k && k > 0 {
                    let parent = parent.unwrap();
                    if parent.template != child.template || parent.commitment() != child.commitment() {
                        return Err(Reject::RepeatDiffers);
                    }
                } else if k == parent_k + 1 {
                    let snapshot = self
                        .hashes
                        .iter()
                        .rposition(|h| *h == child.template.snapshot)
                        .ok_or(Reject::UnknownSnapshot)? as u64;
                    if snapshot < self.finalized_height() {
                        return Err(Reject::SnapshotRegresses);
                    }
                    let roster = &self.rosters[(k - 1) as usize];
                    let t = child.template.digest();
                    let checked = match &child.sigs {
                        Sigs::Full(list) => {
                            if !certificate_ok(roster, &t, list) {
                                return Err(Reject::BadCertificate);
                            }
                            true
                        }
                        Sigs::Hash(..) => false,
                    };
                    let leaf = leaf_of(t, roster.commitment(), child.sigs.signers());
                    new_tfc = Some(NewTfc { bft_height: k, leaf, checked });
                    new_roster = Some((snapshot, Roster::from_stakes(&self.stakes[snapshot as usize])));
                } else {
                    return Err(Reject::PointerSkips);
                }
            }
        }
        if let Some((snapshot, roster)) = new_roster {
            self.tfcs.push(block.pointer.as_ref().unwrap().template.clone());
            self.snapshot_heights.push(snapshot);
            self.first_block.push(height);
            self.rosters.push(roster);
        }
        let mut table = self.stakes[self.stakes.len() - 1].clone();
        apply_ops(&mut table, &block.ops);
        self.stakes.push(table);
        self.hashes.push(hash);
        self.blocks.push(block);
        Ok(new_tfc)
    }

    pub fn truncate(&mut self, len: u64) {
        let len = len.max(1) as usize;
        self.blocks.truncate(len);
        self.hashes.truncate(len);
        self.stakes.truncate(len);
        while self.first_block.last().is_some_and(|h| *h as usize >= len) {
            self.first_block.pop();
            self.tfcs.pop();
            self.snapshot_heights.pop();
            self.rosters.pop();
        }
    }
}
