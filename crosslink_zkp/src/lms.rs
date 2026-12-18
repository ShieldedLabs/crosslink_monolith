//! A toy of LMS: a Merkle tree of Winternitz one-time keys, with Poseidon in place of SHA-256 and a
//! 64-bit message digest. The public key is the tree's root.

use ff::Field;
use rayon::prelude::*;

use crate::hash::{f_from_hash, f_to_bytes, h2, Bytes32, Rd, F};

pub const KEY_TREE_HEIGHT: usize = 7;
pub const MSG_DIGITS: usize = 16;
pub const CHAINS: usize = 18;
pub const CHAIN_STEPS: usize = 15;
pub const SIGNATURE_BYTES: usize = 4 + 32 * (CHAINS + KEY_TREE_HEIGHT);

pub fn chain_tweak(chain: usize, step: usize) -> F {
    F::from((0x1000 + chain * 16 + step) as u64)
}

/// Sixteen base-16 digits of the message's low 64 bits, then the two digits of their checksum.
pub fn digits_of(t: &F) -> [u8; CHAINS] {
    let bytes = f_to_bytes(t);
    let mut d = [0u8; CHAINS];
    let mut sum = 0u32;
    for c in 0..MSG_DIGITS {
        let b = bytes[c / 2];
        d[c] = if c % 2 == 0 { b & 15 } else { b >> 4 };
        sum += 15 - d[c] as u32;
    }
    d[16] = (sum & 15) as u8;
    d[17] = (sum >> 4) as u8;
    d
}

fn chain_run(mut x: F, chain: usize, from: usize, to: usize) -> F {
    for step in from..to {
        x = h2(x, chain_tweak(chain, step));
    }
    x
}

fn leaf_of(ends: &[F; CHAINS]) -> F {
    let mut acc = ends[0];
    for end in &ends[1..] {
        acc = h2(acc, *end);
    }
    acc
}

fn secret(seed: &Bytes32, q: u32, chain: usize) -> F {
    let mut data = Vec::with_capacity(37);
    data.extend_from_slice(seed);
    data.extend_from_slice(&q.to_le_bytes());
    data.push(chain as u8);
    f_from_hash(b"toy-lms-secret", &data)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub q: u32,
    pub chain: [F; CHAINS],
    pub path: [F; KEY_TREE_HEIGHT],
}

impl Signature {
    pub fn zero() -> Self {
        Signature { q: 0, chain: [F::ZERO; CHAINS], path: [F::ZERO; KEY_TREE_HEIGHT] }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.q.to_le_bytes());
        for x in self.chain.iter().chain(self.path.iter()) {
            out.extend_from_slice(&f_to_bytes(x));
        }
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        let mut sig = Signature::zero();
        sig.q = rd.u32()?;
        for x in sig.chain.iter_mut() {
            *x = rd.f()?;
        }
        for x in sig.path.iter_mut() {
            *x = rd.f()?;
        }
        Some(sig)
    }
}

#[derive(Clone)]
pub struct SecretKey {
    seed: Bytes32,
    pub public: F,
    levels: Vec<Vec<F>>,
    pub used: u32,
}

pub fn keygen(seed: Bytes32) -> SecretKey {
    let leaves: Vec<F> = (0..1u32 << KEY_TREE_HEIGHT)
        .into_par_iter()
        .map(|q| {
            let mut ends = [F::ZERO; CHAINS];
            for c in 0..CHAINS {
                ends[c] = chain_run(secret(&seed, q, c), c, 0, CHAIN_STEPS);
            }
            leaf_of(&ends)
        })
        .collect();
    let mut levels = vec![leaves];
    for l in 0..KEY_TREE_HEIGHT {
        let next: Vec<F> = levels[l].chunks(2).map(|pair| h2(pair[0], pair[1])).collect();
        levels.push(next);
    }
    let public = levels[KEY_TREE_HEIGHT][0];
    SecretKey { seed, public, levels, used: 0 }
}

impl SecretKey {
    pub fn remaining(&self) -> u32 {
        (1u32 << KEY_TREE_HEIGHT) - self.used
    }

    /// Signs with the next unused one-time key. The counter is the whole of the signer's state.
    pub fn sign(&mut self, t: &F) -> Signature {
        assert!(self.remaining() > 0, "one-time keys exhausted");
        let q = self.used;
        self.used += 1;
        let digits = digits_of(t);
        let mut sig = Signature::zero();
        sig.q = q;
        for c in 0..CHAINS {
            sig.chain[c] = chain_run(secret(&self.seed, q, c), c, 0, digits[c] as usize);
        }
        for l in 0..KEY_TREE_HEIGHT {
            sig.path[l] = self.levels[l][((q >> l) ^ 1) as usize];
        }
        sig
    }
}

pub fn verify(public: &F, t: &F, sig: &Signature) -> bool {
    if sig.q >> KEY_TREE_HEIGHT != 0 {
        return false;
    }
    let digits = digits_of(t);
    let mut ends = [F::ZERO; CHAINS];
    for c in 0..CHAINS {
        ends[c] = chain_run(sig.chain[c], c, digits[c] as usize, CHAIN_STEPS);
    }
    let mut cur = leaf_of(&ends);
    for l in 0..KEY_TREE_HEIGHT {
        cur = if (sig.q >> l) & 1 == 1 { h2(sig.path[l], cur) } else { h2(cur, sig.path[l]) };
    }
    cur == *public
}
