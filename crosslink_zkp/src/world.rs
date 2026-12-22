//! Stands in for the miners and finalizers: builds a random valid history, with stake that moves,
//! TFCs decided on their own schedule, and miners whose pointers lag, jump several TFC heights,
//! or repeat for a stretch whatever the finalizers decide. Each TFC is certified twice from one
//! set of precommits, by its child's proposer and by the miner of a block whose pointer reaches
//! it, each picking its own minimal quorum.

use std::ops::Range;

use crate::cert::{bitmap_of, seat_leaves, seat_message, seat_root, Cert, Identity, Roster, ROSTER};
use crate::chain::{Block, ChainState, Item, NewBody, ParentLink, Pointer, StakeOp, TfcBody, SIGMA};
use crate::hash::{sha, Rng};
use crate::lms::{keygen, SecretKey, Signature};

pub const KEY_HEIGHT: usize = 7;

#[derive(Clone)]
pub struct World {
    pub rng: Rng,
    pub keys: Vec<SecretKey>,
    pub chain: ChainState,
    /// The chance, in percent, that a TFC is decided before a block.
    pub tfc_percent: u64,
    /// Heights of blocks whose miners repeat their parent's pointer.
    pub stall: Range<u64>,
    /// For each TFC, its round and every precommit signed for it, by seat.
    pub rounds: Vec<u32>,
    pub precommits: Vec<Vec<Option<Signature>>>,
}

impl World {
    pub fn make_keys(seed: u64, n: usize) -> Vec<SecretKey> {
        (0..n).map(|i| keygen(sha(&[b"toy-key", &seed.to_le_bytes(), &[i as u8]]), KEY_HEIGHT)).collect()
    }

    pub fn new(seed: u64, keys: Vec<SecretKey>, tfc_percent: u64) -> Self {
        let mut rng = Rng::from_seed(seed);
        let mut ops = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let stake = if i == 0 || rng.chance(75) { 1 + rng.below(1000) } else { 0 };
            ops.push(StakeOp { key: key.public, stake });
        }
        let genesis = Block { height: 0, prev: [0; 32], nonce: 0, ops, pointer: None };
        World { rng, keys, chain: ChainState::new(genesis), tfc_percent, stall: 0..0, rounds: Vec::new(), precommits: Vec::new() }
    }

    pub fn genesis(&self) -> Block {
        self.chain.blocks[0].clone()
    }

    /// Up to two TFCs decided, then one block, in the order they reach a node.
    pub fn step(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        if self.rng.chance(self.tfc_percent) {
            items.extend(self.next_tfc().map(Item::Tfc));
            if self.rng.chance(20) {
                items.extend(self.next_tfc().map(Item::Tfc));
            }
        }
        items.push(Item::Block(self.next_block()));
        items
    }

    pub fn next_block(&mut self) -> Block {
        let height = self.chain.len();
        let mut ops = Vec::new();
        if self.rng.chance(40) {
            let i = self.rng.below(self.keys.len() as u64) as usize;
            let stake = if i != 0 && self.rng.chance(20) { 0 } else { 1 + self.rng.below(1000) };
            ops.push(StakeOp { key: self.keys[i].public, stake });
        }
        let mut pointer = self.chain.blocks[self.chain.blocks.len() - 1].pointer.clone();
        let k0 = pointer.as_ref().map_or(0, |p| p.bft_height);
        let held = self.chain.tfc_count();
        if !self.stall.contains(&height) && held > k0 && self.rng.chance(80) {
            let k = if self.rng.chance(70) { held } else { k0 + 1 + self.rng.below(held - k0) };
            let at = (k - 1) as usize;
            let entries = Self::choose(&mut self.rng, &self.chain.rosters[at], &self.precommits[at]).expect("a decided TFC has a quorum");
            pointer = Some(Pointer { bft_height: k, id: self.chain.tfc_ids[at], cert: Cert::Full { round: self.rounds[at], entries } });
        }
        let prev = self.chain.hashes[self.chain.hashes.len() - 1];
        let mut block = Block { height, prev, nonce: self.rng.next(), ops, pointer };
        block.mine();
        self.chain.apply(block.clone()).expect("the builder makes valid blocks");
        block
    }

    /// The next TFC, decided on the snapshot `SIGMA - 1` blocks below the tip, or `None` if the
    /// tip is too low or its roster's precommits fall short of a quorum.
    pub fn next_tfc(&mut self) -> Option<NewBody> {
        let len = self.chain.len();
        if len <= SIGMA {
            return None;
        }
        let k0 = self.chain.tfc_count();
        let h = k0 + 1;
        let snap = self.chain.finalized_height().max(len - SIGMA);
        let (parent, parent_entries) = if h == 1 {
            (None, None)
        } else {
            let at = (h - 2) as usize;
            let entries = Self::choose(&mut self.rng, &self.chain.rosters[at], &self.precommits[at])?;
            let link = ParentLink { id: self.chain.tfc_ids[at], round: self.rounds[at], bitmap: bitmap_of(&entries), r: seat_root(&seat_leaves(ROSTER, &entries)) };
            (Some(link), Some(entries))
        };
        let body = TfcBody { bft_height: h, snapshot: self.chain.hashes[snap as usize], parent };
        let identity = Identity { id: body.id(), bft_height: h, round: self.rng.below(4) as u32 };
        let roster = self.chain.rosters[k0 as usize].clone();
        let pcs = self.precommit(&roster, &identity);
        let signed: u128 = (0..ROSTER).filter(|j| pcs[*j].is_some()).map(|j| roster.stakes[j] as u128).sum();
        if !roster.is_quorum(signed) {
            return None;
        }
        let own = Self::choose(&mut self.rng, &roster, &pcs).map(|entries| Cert::Full { round: identity.round, entries });
        let nb = NewBody { body, parent_entries, own };
        self.chain.accept_tfc(nb.clone()).expect("the builder makes valid TFCs");
        self.rounds.push(identity.round);
        self.precommits.push(pcs);
        Some(nb)
    }

    /// A minimal quorum picked at random from the precommits a roster signed.
    pub fn choose(rng: &mut Rng, roster: &Roster, precommits: &[Option<Signature>]) -> Option<Vec<(u16, Signature)>> {
        let mut seats: Vec<usize> = (0..ROSTER).filter(|j| roster.stakes[*j] > 0 && precommits[*j].is_some()).collect();
        for i in (1..seats.len()).rev() {
            seats.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let mut chosen = Vec::new();
        let mut signed = 0u128;
        for seat in seats {
            if roster.is_quorum(signed) {
                break;
            }
            chosen.push(seat);
            signed += roster.stakes[seat] as u128;
        }
        if !roster.is_quorum(signed) {
            return None;
        }
        for i in (1..chosen.len()).rev() {
            let at = rng.below(i as u64 + 1) as usize;
            chosen.swap(i, at);
        }
        let mut kept = Vec::new();
        for (i, seat) in chosen.iter().enumerate() {
            let rest: u128 = kept.iter().chain(chosen[i + 1..].iter()).map(|j: &usize| roster.stakes[*j] as u128).sum();
            if !roster.is_quorum(rest) {
                kept.push(*seat);
            }
        }
        kept.sort();
        Some(kept.into_iter().map(|j| (j as u16, precommits[j].clone().unwrap())).collect())
    }

    /// Signs every precommit a roster's keys still can for `identity`.
    fn precommit(&mut self, roster: &Roster, identity: &Identity) -> Vec<Option<Signature>> {
        let t = identity.digest();
        let mut out = vec![None; ROSTER];
        for j in 0..ROSTER {
            if roster.stakes[j] == 0 || !self.rng.chance(90) {
                continue;
            }
            if let Some(key) = self.keys.iter().find(|key| key.public == roster.pks[j]) {
                out[j] = key.try_sign(&seat_message(t, roster.pks[j]));
            }
        }
        out
    }
}
