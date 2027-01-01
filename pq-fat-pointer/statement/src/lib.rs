//! What a certificate proof says, and the encodings of it and of the input it is made from.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};

pub mod compact;

pub type Hash = [u8; 32];
pub const MAX: u16 = 1024;
pub const PRECOMMIT: u32 = 1 << 31;
type Check<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vote {
    pub namespace: Hash,
    pub tfc_hash: Hash,
    pub height: u64,
    /// Encoded round with the precommit bit set.
    pub round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub vote: Vote,
    pub seats: u16,
    pub bitmap: [u32; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub context: Context,
    pub roster: Hash,
}

pub fn quorum(signed: u64, total: u64) -> bool {
    signed <= total && 3 * u128::from(signed) > 2 * u128::from(total)
}

fn derive(context: &str, parts: &[&[u8]]) -> Hash {
    let mut h = blake3::Hasher::new_derive_key(context);
    for part in parts {
        h.update(part);
    }
    *h.finalize().as_bytes()
}

impl Vote {
    pub fn identity(&self) -> Hash {
        derive(
            "crosslink_zkp_epoch 2026-12-18 identity v1",
            &[
                &self.namespace,
                &self.tfc_hash,
                &self.height.to_le_bytes(),
                &self.round.to_le_bytes(),
            ],
        )
    }

    /// A finalizer signs its own name, so one signature is one finalizer's
    /// vote even where two finalizers registered the same key. BLINCS hashes
    /// the message under the public key, so the message leaves the key out.
    pub fn finalizer_message(&self, finalizer: &[u8; 32]) -> Hash {
        *blake3::keyed_hash(&self.identity(), finalizer).as_bytes()
    }
}

impl Context {
    pub fn selected(&self, i: u16) -> bool {
        i < MAX && (self.bitmap[usize::from(i / 32)] >> (i % 32)) & 1 == 1
    }

    pub fn check(&self) -> Check<()> {
        let full = usize::from(self.seats / 32);
        if !(1..=MAX).contains(&self.seats)
            || (full < self.bitmap.len()
                && (self.bitmap[full] >> (self.seats % 32) != 0
                    || self.bitmap[full + 1..].iter().any(|&word| word != 0)))
        {
            return Err("invalid roster length or high bitmap bits");
        }
        if self.vote.round & PRECOMMIT == 0 || self.vote.height == 0 {
            return Err("expected a non-genesis precommit");
        }
        Ok(())
    }
}

fn parent(left: &Hash, right: &Hash) -> Hash {
    derive(
        "crosslink_zkp_epoch 2026-12-18 roster node v1",
        &[left, right],
    )
}
