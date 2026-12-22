//! A miniature of the chain rules that tie proof-of-work blocks and trailing finality certificates
//! (TFCs) together.
//!
//! A TFC body names its BFT height, its snapshot block and, past the first, its parent: the
//! parent's id, round, bitmap and `R`. Its id hashes all of that and never a signature byte. TFCs
//! reach the chain state on their own, one call each, in height order, each with its parent's
//! signatures while they are kept, and only once their snapshot block is held. A TFC also comes
//! with its own decision certificate while it is the newest; that certificate is in no hash and
//! no tree. A TFC is authenticated by a valid own certificate, by a child whose parent link
//! names it, or by a block whose new pointer names it, since that pointer carries a certificate
//! for the same decision. Finality is the snapshot of the newest authenticated TFC, and only that
//! snapshot is kept from reorganization; a TFC stays authenticated if the block that vouched for
//! it is reorganized away. A body that nothing vouches for yet is held as tentative: it locks
//! nothing, and another body for its height may replace it. A block's pointer names a TFC by
//! height and id and holds a certificate for it; the block hash covers the pointer's height, id,
//! round and certificate commitment `C`. A pointer repeats its parent's exactly, or moves up to
//! any authenticated TFC or to the tentative body for the next BFT height.
//!
//! So each TFC is certified twice, by two authors, and each author's certificates go in a tree of
//! their own. Leaf `k - 1` of the TFC tree is the certificate for TFC `k` as TFC `k + 1`'s parent
//! link carries it, appended when TFC `k + 1` is authenticated; no block's pointer touches it. The PoW tree
//! has one leaf per block whose pointer moves, in block order; a block that repeats its parent's
//! pointer adds none. The roster that signs TFC `k` is the stake at the snapshot of TFC `k - 1`.

use crate::cert::{
    bitmap_of, cert_ok, seat_leaves, seat_root, tree_leaf, Cert, Identity, Reject, Roster, ROSTER,
};
use crate::hash::{f_to_bytes, sha, Bytes32, Rd, F};
use crate::lms::Signature;

pub const SIGMA: u64 = 3;
pub const POW_BITS: u32 = 10;
const MAX_OPS: usize = 64;
const MAX_TENTATIVE: usize = 4;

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

/// A TFC as it reaches a node, with its parent's signatures while they are kept, and its own
/// decision certificate while it is the newest. The own certificate is in no hash and no tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBody {
    pub body: TfcBody,
    pub parent_entries: Option<Vec<(u16, Signature)>>,
    pub own: Option<Cert>,
}

impl NewBody {
    pub fn identity(&self, round: u32) -> Identity {
        Identity { id: self.body.id(), bft_height: self.body.bft_height, round }
    }

    pub fn parent_cert(&self) -> Option<Cert> {
        let link = self.body.parent.as_ref()?;
        Some(match &self.parent_entries {
            Some(entries) => Cert::Full { round: link.round, entries: entries.clone() },
            None => Cert::Stripped { round: link.round, bitmap: link.bitmap, r: link.r },
        })
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        self.body.encode(out);
        match &self.parent_entries {
            None => out.push(0),
            Some(entries) => {
                out.push(1);
                encode_entries(entries, out);
            }
        }
        match &self.own {
            None => out.push(0),
            Some(cert) => {
                out.push(1);
                cert.encode(out);
            }
        }
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        let body = TfcBody::decode(rd)?;
        let parent_entries = match rd.u8()? {
            0 => None,
            1 => Some(decode_entries(rd)?),
            _ => return None,
        };
        let own = match rd.u8()? {
            0 => None,
            1 => Some(Cert::decode(rd)?),
            _ => return None,
        };
        Some(NewBody { body, parent_entries, own })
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
}

/// One arrival at a node, in the order a history delivers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Block(Block),
    Tfc(NewBody),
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
        Some(Block { height, prev, nonce, ops, pointer })
    }

    pub fn encoded_len(&self) -> usize {
        let mut out = Vec::new();
        self.encode(&mut out);
        out.len()
    }

    /// Drops the pointer's signatures. No hash changes.
    pub fn strip(&mut self) {
        if let Some(p) = &mut self.pointer {
            p.cert = p.cert.stripped();
        }
    }
}

pub fn pow_ok(hash: &Bytes32) -> bool {
    let head = u32::from_be_bytes(hash[..4].try_into().unwrap());
    head >> (32 - POW_BITS) == 0
}

/// The two certificate trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tree {
    /// Proposers' certificates, from TFC parent links, by BFT height.
    Tfc,
    /// Miners' certificates, from block pointers that move, by block height.
    Pow,
}

/// A leaf a TFC or block just added to one of the trees.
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
    /// The authenticated TFCs: `tfcs[k - 1]` is the TFC at BFT height `k`. Only the newest keeps
    /// its own certificate.
    pub tfcs: Vec<NewBody>,
    /// Bodies for the next BFT height that nothing has vouched for yet, with their snapshot
    /// heights. They lock nothing, until a child, an own certificate or a block's pointer vouches
    /// for one.
    pub tentative: Vec<(NewBody, u64)>,
    pub tfc_ids: Vec<Bytes32>,
    pub snapshot_heights: Vec<u64>,
    /// `rosters[k - 1]` votes at BFT height `k`; the last entry is the next height's.
    pub rosters: Vec<Roster>,
    /// The TFC tree's leaves: `tfc_leaves[k - 1]` certifies TFC `k`, from TFC `k + 1`'s parent link.
    pub tfc_leaves: Vec<F>,
    /// The PoW tree's leaves for this chain, final or not, and the block that gave each.
    pub pow_leaves: Vec<F>,
    pub pow_blocks: Vec<u64>,
    /// The count of PoW leaves after each block.
    pub pow_ends: Vec<u64>,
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
            tentative: Vec::new(),
            tfc_ids: Vec::new(),
            snapshot_heights: Vec::new(),
            rosters: vec![roster],
            tfc_leaves: Vec::new(),
            pow_leaves: Vec::new(),
            pow_blocks: Vec::new(),
            pow_ends: vec![0],
        }
    }

    pub fn len(&self) -> u64 {
        self.blocks.len() as u64
    }

    pub fn tfc_count(&self) -> u64 {
        self.tfcs.len() as u64
    }

    pub fn leaves(&self, tree: Tree) -> &[F] {
        match tree {
            Tree::Tfc => &self.tfc_leaves,
            Tree::Pow => &self.pow_leaves,
        }
    }

    /// The snapshot of the newest authenticated TFC.
    pub fn finalized_height(&self) -> u64 {
        self.snapshot_heights.last().copied().unwrap_or(0)
    }

    /// The count of PoW leaves from blocks at or below `height`.
    pub fn pow_leaves_to(&self, height: u64) -> u64 {
        self.pow_ends[height.min(self.len() - 1) as usize]
    }

    /// The PoW leaf that block `height`'s pointer, new or repeated, maps to.
    pub fn pointer_leaf(&self, height: u64) -> Option<u64> {
        self.blocks[height as usize].pointer.as_ref()?;
        Some(self.pow_ends[height as usize] - 1)
    }

    /// The decision, certificate and roster behind a leaf, as the chain now stores them.
    pub fn cert_at(&self, tree: Tree, index: u64) -> (Identity, Cert, &Roster) {
        match tree {
            Tree::Tfc => {
                let nb = &self.tfcs[index as usize + 1];
                (nb.body.parent_identity().unwrap(), nb.parent_cert().unwrap(), &self.rosters[index as usize])
            }
            Tree::Pow => {
                let p = self.blocks[self.pow_blocks[index as usize] as usize].pointer.as_ref().unwrap();
                (p.identity(), p.cert.clone(), &self.rosters[(p.bft_height - 1) as usize])
            }
        }
    }

    /// Checks a TFC body for the next BFT height, or for the one after a tentative body it names,
    /// and takes it: as authenticated if it brings a valid own certificate, else as tentative. A
    /// child authenticates the tentative body it names. The parent link's certificate, if its
    /// signatures are present, is checked here; one that carries only its commitment is taken
    /// unchecked. Either way its leaf is returned, though it joins the TFC tree only once this
    /// body is authenticated. Nothing changes on a refusal.
    pub fn accept_tfc(&mut self, nb: NewBody) -> Result<Option<NewLeaf>, Reject> {
        let n = self.tfc_count();
        let h = nb.body.bft_height;
        let via = if h == n + 1 {
            None
        } else if h == n + 2 && !self.tentative.is_empty() {
            let id = nb.body.parent.as_ref().ok_or(Reject::BadParent)?.id;
            Some(self.tentative.iter().position(|(c, _)| c.body.id() == id).ok_or(Reject::BadParent)?)
        } else {
            return Err(Reject::TfcOutOfOrder);
        };
        let (parent_id, floor) = match via {
            None => (n.checked_sub(1).map(|i| self.tfc_ids[i as usize]), self.finalized_height()),
            Some(i) => (Some(self.tentative[i].0.body.id()), self.tentative[i].1),
        };
        let new = match &nb.body.parent {
            None => {
                if parent_id.is_some() || nb.parent_entries.is_some() {
                    return Err(Reject::BadParent);
                }
                None
            }
            Some(link) => {
                if Some(link.id) != parent_id {
                    return Err(Reject::BadParent);
                }
                let cert = nb.parent_cert().unwrap();
                if let Cert::Full { entries, .. } = &cert {
                    if bitmap_of(entries) != link.bitmap || seat_root(&seat_leaves(ROSTER, entries)) != link.r {
                        return Err(Reject::BadParent);
                    }
                }
                let roster = &self.rosters[(h - 2) as usize];
                let t = nb.body.parent_identity().unwrap().digest();
                cert_ok(roster, t, &cert)?;
                let leaf = tree_leaf(cert.commitment(t), roster.commitment());
                Some(NewLeaf { index: h - 2, leaf, checked: cert.is_full() })
            }
        };
        let snap = self.hashes.iter().rposition(|x| *x == nb.body.snapshot).ok_or(Reject::UnknownSnapshot)? as u64;
        if snap < floor {
            return Err(Reject::SnapshotRegresses);
        }
        let own_ok = match &nb.own {
            None => false,
            Some(cert) => {
                if !cert.is_full() {
                    return Err(Reject::NoCertificate);
                }
                let t = nb.identity(cert.round()).digest();
                match via {
                    None => cert_ok(&self.rosters[(h - 1) as usize], t, cert)?,
                    Some(i) => cert_ok(&Roster::from_stakes(&self.stakes[self.tentative[i].1 as usize]), t, cert)?,
                }
                true
            }
        };
        if let Some(i) = via {
            let (c, c_snap) = self.tentative.swap_remove(i);
            self.authenticate(c, c_snap);
        }
        if own_ok {
            self.authenticate(nb, snap);
        } else {
            let id = nb.body.id();
            self.tentative.retain(|(c, _)| c.body.id() != id);
            if self.tentative.len() == MAX_TENTATIVE {
                self.tentative.remove(0);
            }
            self.tentative.push((nb, snap));
        }
        Ok(new)
    }

    /// Makes a checked body the newest authenticated TFC.
    fn authenticate(&mut self, nb: NewBody, snap: u64) {
        let h = nb.body.bft_height;
        if let Some(cert) = nb.parent_cert() {
            let roster = &self.rosters[(h - 2) as usize];
            let t = nb.body.parent_identity().unwrap().digest();
            self.tfc_leaves.push(tree_leaf(cert.commitment(t), roster.commitment()));
        }
        if let Some(prev) = self.tfcs.last_mut() {
            prev.own = None;
        }
        self.tentative.clear();
        self.tfc_ids.push(nb.body.id());
        self.tfcs.push(nb);
        self.snapshot_heights.push(snap);
        self.rosters.push(Roster::from_stakes(&self.stakes[snap as usize]));
    }

    /// Checks `block` against the tip and appends it. A new pointer's certificate, if its
    /// signatures are present, is checked here; one that carries only its commitment is appended
    /// unchecked and reported. A new pointer to the tentative body for the next BFT height
    /// authenticates that body. A repeated pointer adds no leaf. Nothing changes on a refusal.
    pub fn apply(&mut self, block: Block) -> Result<Option<NewLeaf>, Reject> {
        let height = self.len();
        if block.height != height || block.prev != self.hashes[self.hashes.len() - 1] {
            return Err(Reject::BadLink);
        }
        let hash = block.hash();
        if !pow_ok(&hash) {
            return Err(Reject::BadPow);
        }
        let parent = self.blocks[self.blocks.len() - 1].pointer.as_ref();
        let mut vouches = None;
        let new = match &block.pointer {
            None => {
                if parent.is_some() {
                    return Err(Reject::NullAfterPointer);
                }
                None
            }
            Some(p) if parent.is_some_and(|pp| pp.bft_height == p.bft_height) => {
                let pp = parent.unwrap();
                if pp.id != p.id || pp.commitment() != p.commitment() {
                    return Err(Reject::RepeatDiffers);
                }
                None
            }
            Some(p) => {
                let k = p.bft_height;
                if k <= parent.map_or(0, |pp| pp.bft_height) {
                    return Err(Reject::PointerRegresses);
                }
                let n = self.tfc_count();
                if k == n + 1 {
                    let i = self.tentative.iter().position(|(c, _)| c.body.id() == p.id).ok_or(Reject::UnknownTfc)?;
                    vouches = Some(i);
                } else if k > n || p.id != self.tfc_ids[(k - 1) as usize] {
                    return Err(Reject::UnknownTfc);
                }
                let roster = &self.rosters[(k - 1) as usize];
                let t = p.identity().digest();
                cert_ok(roster, t, &p.cert)?;
                let leaf = tree_leaf(p.cert.commitment(t), roster.commitment());
                Some(NewLeaf { index: self.pow_leaves.len() as u64, leaf, checked: p.cert.is_full() })
            }
        };
        if let Some(i) = vouches {
            let (c, snap) = self.tentative.swap_remove(i);
            self.authenticate(c, snap);
        }
        if let Some(l) = &new {
            self.pow_leaves.push(l.leaf);
            self.pow_blocks.push(height);
        }
        self.pow_ends.push(self.pow_leaves.len() as u64);
        let mut table = self.stakes[self.stakes.len() - 1].clone();
        apply_ops(&mut table, &block.ops);
        self.stakes.push(table);
        self.hashes.push(hash);
        self.blocks.push(block);
        Ok(new)
    }

    /// Keeps the first `len` blocks, and the TFCs whose snapshots they still hold.
    pub fn truncate(&mut self, len: u64) {
        let len = len.max(1) as usize;
        if len >= self.blocks.len() {
            return;
        }
        self.blocks.truncate(len);
        self.hashes.truncate(len);
        self.stakes.truncate(len);
        self.pow_ends.truncate(len);
        let leaves = self.pow_ends[len - 1] as usize;
        self.pow_leaves.truncate(leaves);
        self.pow_blocks.truncate(leaves);
        self.tentative.retain(|(_, s)| (*s as usize) < len);
        while self.snapshot_heights.last().is_some_and(|h| *h as usize >= len) {
            self.snapshot_heights.pop();
            self.tfcs.pop();
            self.tfc_ids.pop();
            self.rosters.pop();
        }
        self.tfc_leaves.truncate(self.tfcs.len().saturating_sub(1));
    }
}
