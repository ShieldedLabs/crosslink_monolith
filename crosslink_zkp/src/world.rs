//! Stands in for the miners and finalizers: builds a random valid chain, with stake that moves, a
//! pointer that sometimes jumps several TFC heights, and each TFC certified twice from one set of
//! precommits, by the miner of the block whose pointer reaches it and by the proposer of its child,
//! each picking its own minimal quorum.

use crate::cert::{bitmap_of, seat_leaves, seat_message, seat_root, Cert, Identity, Roster, ROSTER};
use crate::chain::{Block, ChainState, NewBody, ParentLink, Pointer, StakeOp, TfcBody, MAX_JUMP, SIGMA};
use crate::hash::{sha, Rng, F};
use crate::lms::{keygen, SecretKey, Signature};

pub const KEY_HEIGHT: usize = 7;

#[derive(Clone)]
pub struct World {
    pub rng: Rng,
    pub keys: Vec<SecretKey>,
    pub chain: ChainState,
    pub tfc_percent: u64,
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
        let genesis = Block { height: 0, prev: [0; 32], nonce: 0, ops, pointer: None, bodies: Vec::new() };
        World { rng, keys, chain: ChainState::new(genesis), tfc_percent, rounds: Vec::new(), precommits: Vec::new() }
    }

    pub fn genesis(&self) -> Block {
        self.chain.blocks[0].clone()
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
        let mut bodies = Vec::new();
        if height > SIGMA + MAX_JUMP && self.rng.chance(self.tfc_percent) {
            let jump = if self.rng.chance(70) { 1 } else { 2 + self.rng.below(MAX_JUMP - 1) };
            if let Some((p, b)) = self.advance(jump, height) {
                pointer = Some(p);
                bodies = b;
            }
        }
        let prev = self.chain.hashes[self.chain.hashes.len() - 1];
        let mut block = Block { height, prev, nonce: self.rng.next(), ops, pointer, bodies };
        block.mine();
        self.chain.apply(block.clone()).expect("the builder makes valid blocks");
        block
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

    /// The next `jump` TFCs and the pointer to the last of them, or `None` if a roster cannot sign.
    fn advance(&mut self, jump: u64, height: u64) -> Option<(Pointer, Vec<NewBody>)> {
        let k0 = self.chain.tfc_count();
        let mut prev_snap = self.chain.finalized_height();
        let mut roster = self.chain.rosters[k0 as usize].clone();
        let mut ids = Vec::new();
        let mut rounds = Vec::new();
        let mut rosters: Vec<Roster> = Vec::new();
        let mut precommits: Vec<Vec<Option<Signature>>> = Vec::new();
        let mut bodies = Vec::new();
        for i in 0..jump {
            let h = k0 + 1 + i;
            let snap = prev_snap.max(height - SIGMA - (jump - 1 - i));
            let (parent, parent_entries) = if h == 1 {
                (None, None)
            } else {
                let at = (h - 2) as usize;
                let (id, round, parent_roster, pcs) = if at < self.chain.tfc_ids.len() {
                    (self.chain.tfc_ids[at], self.rounds[at], self.chain.rosters[at].clone(), self.precommits[at].clone())
                } else {
                    let a = at - self.chain.tfc_ids.len();
                    (ids[a], rounds[a], rosters[a].clone(), precommits[a].clone())
                };
                let entries = Self::choose(&mut self.rng, &parent_roster, &pcs)?;
                let link = ParentLink { id, round, bitmap: bitmap_of(&entries), r: seat_root(&seat_leaves(ROSTER, &entries)) };
                (Some(link), Some(entries))
            };
            let body = TfcBody { bft_height: h, snapshot: self.chain.hashes[snap as usize], parent };
            let identity = Identity { id: body.id(), bft_height: h, round: self.rng.below(4) as u32 };
            let pcs = self.precommit(&roster, &identity);
            ids.push(identity.id);
            rounds.push(identity.round);
            rosters.push(roster.clone());
            precommits.push(pcs);
            bodies.push(NewBody { body, parent_entries });
            roster = Roster::from_stakes(&self.chain.stakes[snap as usize]);
            prev_snap = snap;
        }
        let last = rosters.len() - 1;
        let entries = Self::choose(&mut self.rng, &rosters[last], &precommits[last])?;
        let pointer = Pointer { bft_height: k0 + jump, id: ids[last], cert: Cert::Full { round: rounds[last], entries } };
        self.rounds.extend(rounds);
        self.precommits.extend(precommits);
        Some((pointer, bodies))
    }
}
