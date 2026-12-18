//! Stands in for the miners and finalizers: builds a random valid chain, with stake that moves and
//! certificates signed by a random quorum of the roster each one needs.

use crate::chain::{Block, ChainState, Pointer, Sigs, StakeOp, Template, SIGMA};
use crate::circuit::ROSTER;
use crate::hash::{sha, Rng};
use crate::lms::{keygen, SecretKey};

#[derive(Clone)]
pub struct World {
    pub rng: Rng,
    pub keys: Vec<SecretKey>,
    pub chain: ChainState,
    pub tfc_percent: u64,
}

impl World {
    pub fn make_keys(seed: u64, n: usize) -> Vec<SecretKey> {
        (0..n).map(|i| keygen(sha(&[b"toy-key", &seed.to_le_bytes(), &[i as u8]]))).collect()
    }

    pub fn new(seed: u64, keys: Vec<SecretKey>, tfc_percent: u64) -> Self {
        let mut rng = Rng::from_seed(seed);
        let mut ops = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            let stake = if i == 0 || rng.chance(75) { 1 + rng.below(1000) } else { 0 };
            ops.push(StakeOp { key: key.public, stake });
        }
        let genesis = Block { height: 0, prev: [0; 32], nonce: 0, ops, pointer: None };
        World { rng, keys, chain: ChainState::new(genesis), tfc_percent }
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
        if height > SIGMA && self.rng.chance(self.tfc_percent) {
            if let Some(next) = self.certify(self.chain.tfc_count() + 1, height - SIGMA) {
                pointer = Some(next);
            }
        }
        let prev = self.chain.hashes[self.chain.hashes.len() - 1];
        let mut block = Block { height, prev, nonce: self.rng.next(), ops, pointer };
        block.mine();
        self.chain.apply(block.clone()).expect("the builder makes valid blocks");
        block
    }

    /// A certificate for the TFC at `bft_height`, or `None` if its roster cannot sign one.
    fn certify(&mut self, bft_height: u64, snapshot_height: u64) -> Option<Pointer> {
        let roster = self.chain.rosters[(bft_height - 1) as usize].clone();
        let template = Template {
            snapshot: self.chain.hashes[snapshot_height as usize],
            bft_height,
            round: self.rng.below(4) as u32,
        };
        let t = template.digest();
        let mut seats: Vec<usize> = (0..ROSTER).filter(|j| roster.stakes[*j] > 0).collect();
        for i in (1..seats.len()).rev() {
            seats.swap(i, self.rng.below(i as u64 + 1) as usize);
        }
        let mut chosen = Vec::new();
        let mut signed = 0u128;
        for seat in seats {
            if roster.is_quorum(signed) && !self.rng.chance(30) {
                continue;
            }
            chosen.push(seat);
            signed += roster.stakes[seat] as u128;
        }
        if !roster.is_quorum(signed) {
            return None;
        }
        chosen.sort();
        if chosen.iter().any(|seat| self.key_of(&roster.pks[*seat]).map_or(true, |key| key.remaining() == 0)) {
            return None;
        }
        let mut sigs = Vec::new();
        for seat in chosen {
            let key = self.key_of(&roster.pks[seat])?;
            sigs.push((seat as u8, key.sign(&t)));
        }
        Some(Pointer { template, sigs: Sigs::Full(sigs) })
    }

    fn key_of(&mut self, public: &crate::hash::F) -> Option<&mut SecretKey> {
        self.keys.iter_mut().find(|key| key.public == *public)
    }
}
