//! A toy of LMS: a Merkle tree of Winternitz one-time keys in base 4, with Poseidon in place of
//! SHA-256 and a 64-bit message digest. The public key is the root of a tree of height
//! `KEY_TREE_HEIGHT`; a key of lower height pads its path with zero siblings above its own tree, so
//! every signature has one shape and tests can use small keys.

use std::sync::atomic::{AtomicU32, Ordering};

use ff::Field;
use rayon::prelude::*;

use crate::hash::{f_from_hash, f_to_bytes, h2, Bytes32, Rd, F};

pub const KEY_TREE_HEIGHT: usize = 16;
pub const MSG_DIGITS: usize = 32;
pub const CHECK_DIGITS: usize = 4;
pub const CHAINS: usize = MSG_DIGITS + CHECK_DIGITS;
pub const CHAIN_STEPS: usize = 3;
pub const SIGNATURE_BYTES: usize = 4 + 32 * (CHAINS + KEY_TREE_HEIGHT);

pub fn chain_tweak(chain: usize, step: usize) -> F {
    F::from((0x1000 + 4 * chain + step) as u64)
}

/// Thirty-two base-4 digits of the message's low 64 bits, then the four base-4 digits of their
/// checksum, the sum of `3 - digit`.
pub fn digits_of(m: &F) -> [u8; CHAINS] {
    let bytes = f_to_bytes(m);
    let low = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let mut d = [0u8; CHAINS];
    let mut sum = 0u32;
    for c in 0..MSG_DIGITS {
        d[c] = ((low >> (2 * c)) & 3) as u8;
        sum += 3 - d[c] as u32;
    }
    for c in 0..CHECK_DIGITS {
        d[MSG_DIGITS + c] = ((sum >> (2 * c)) & 3) as u8;
    }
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

    /// What a certificate commits to for this signature: `h2` folded from `q` over the chain values,
    /// then the path.
    pub fn hash(&self) -> F {
        let mut acc = F::from(self.q as u64);
        for x in self.chain.iter().chain(self.path.iter()) {
            acc = h2(acc, *x);
        }
        acc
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

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(SIGNATURE_BYTES);
        self.encode(&mut out);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut rd = Rd::new(bytes);
        let sig = Signature::decode(&mut rd)?;
        rd.done().then_some(sig)
    }
}

pub struct SecretKey {
    seed: Bytes32,
    pub height: usize,
    pub public: F,
    levels: Vec<Vec<F>>,
    used: AtomicU32,
}

impl Clone for SecretKey {
    fn clone(&self) -> Self {
        SecretKey {
            seed: self.seed,
            height: self.height,
            public: self.public,
            levels: self.levels.clone(),
            used: AtomicU32::new(self.used.load(Ordering::SeqCst)),
        }
    }
}

/// A key of `2^height` one-time keys, `height` at most `KEY_TREE_HEIGHT`.
pub fn keygen(seed: Bytes32, height: usize) -> SecretKey {
    assert!(height <= KEY_TREE_HEIGHT);
    let leaves: Vec<F> = (0..1u32 << height)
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
    for l in 0..height {
        let next: Vec<F> = levels[l].chunks(2).map(|pair| h2(pair[0], pair[1])).collect();
        levels.push(next);
    }
    let mut public = levels[height][0];
    for _ in height..KEY_TREE_HEIGHT {
        public = h2(public, F::ZERO);
    }
    SecretKey { seed, height, public, levels, used: AtomicU32::new(0) }
}

impl SecretKey {
    pub fn capacity(&self) -> u32 {
        1u32 << self.height
    }

    pub fn used(&self) -> u32 {
        self.used.load(Ordering::SeqCst)
    }

    pub fn remaining(&self) -> u32 {
        self.capacity().saturating_sub(self.used())
    }

    /// Never signs with a one-time key below `q` again, as after restoring a backup.
    pub fn skip_to(&self, q: u32) {
        self.used.fetch_max(q, Ordering::SeqCst);
    }

    /// Signs with the next unused one-time key, or `None` when none is left. The counter is the
    /// whole of the signer's state.
    pub fn try_sign(&self, m: &F) -> Option<Signature> {
        let cap = self.capacity();
        let q = self.used.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |u| (u < cap).then_some(u + 1)).ok()?;
        let digits = digits_of(m);
        let mut sig = Signature::zero();
        sig.q = q;
        for c in 0..CHAINS {
            sig.chain[c] = chain_run(secret(&self.seed, q, c), c, 0, digits[c] as usize);
        }
        for l in 0..self.height {
            sig.path[l] = self.levels[l][((q >> l) ^ 1) as usize];
        }
        Some(sig)
    }

    pub fn sign(&self, m: &F) -> Signature {
        self.try_sign(m).expect("one-time keys exhausted")
    }

    pub fn sign_bytes(&self, m: &F) -> Option<Vec<u8>> {
        Some(self.try_sign(m)?.to_bytes())
    }
}

pub fn verify(public: &F, m: &F, sig: &Signature) -> bool {
    if sig.q >> KEY_TREE_HEIGHT != 0 {
        return false;
    }
    let digits = digits_of(m);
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

pub fn verify_bytes(public: &F, m: &F, bytes: &[u8]) -> bool {
    Signature::from_bytes(bytes).is_some_and(|sig| verify(public, m, &sig))
}
