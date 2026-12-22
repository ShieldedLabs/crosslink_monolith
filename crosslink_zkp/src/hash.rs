use std::sync::OnceLock;

use ff::{FromUniformBytes, PrimeField};
use generic_array::typenum::U2;
use nova_snark::frontend::gadgets::poseidon::{
    IOPattern, PoseidonConstants, Simplex, Sponge, SpongeAPI, SpongeOp, SpongeTrait, Strength,
};
use nova_snark::provider::{PallasEngine, VestaEngine};
use nova_snark::traits::Engine;
use rand_core::{OsRng, RngCore};
use sha3::{Digest, Sha3_256, Sha3_512};

pub type E1 = PallasEngine;
pub type E2 = VestaEngine;
pub type F = <E1 as Engine>::Scalar;
pub type Bytes32 = [u8; 32];

pub fn poseidon_constants() -> &'static PoseidonConstants<F, U2> {
    static PC: OnceLock<PoseidonConstants<F, U2>> = OnceLock::new();
    PC.get_or_init(|| Sponge::<F, U2>::api_constants(Strength::Standard))
}

/// The one hash used inside the proof. `circuit::h2c` is the same sponge over circuit variables.
pub fn h2(a: F, b: F) -> F {
    let mut sponge = Sponge::<F, U2>::new_with_constants(poseidon_constants(), Simplex);
    let acc = &mut ();
    sponge.start(IOPattern(vec![SpongeOp::Absorb(2), SpongeOp::Squeeze(1)]), None, acc);
    SpongeAPI::absorb(&mut sponge, 2, &[a, b], acc);
    let out = SpongeAPI::squeeze(&mut sponge, 1, acc);
    sponge.finish(acc).unwrap();
    out[0]
}

pub fn sha(parts: &[&[u8]]) -> Bytes32 {
    let mut h = Sha3_256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub fn f_from_hash(domain: &[u8], data: &[u8]) -> F {
    let mut h = Sha3_512::new();
    h.update(domain);
    h.update(data);
    let mut wide = [0u8; 64];
    wide.copy_from_slice(&h.finalize());
    F::from_uniform_bytes(&wide)
}

pub fn f_to_bytes(x: &F) -> Bytes32 {
    let mut out = [0u8; 32];
    out.copy_from_slice(x.to_repr().as_ref());
    out
}

pub fn f_from_bytes(b: &[u8]) -> Option<F> {
    if b.len() != 32 {
        return None;
    }
    let mut repr = <F as PrimeField>::Repr::default();
    repr.as_mut().copy_from_slice(b);
    Option::from(F::from_repr(repr))
}

pub fn low_u64(x: &F) -> u64 {
    let b = f_to_bytes(x);
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

/// xoshiro256**, seeded through splitmix64.
#[derive(Clone)]
pub struct Rng([u64; 4]);

impl Rng {
    pub fn from_seed(seed: u64) -> Self {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Rng([next(), next(), next(), next()])
    }

    pub fn next(&mut self) -> u64 {
        let s = &mut self.0;
        let out = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        out
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

/// A new seed each run, or `TFC_SEED` to replay one.
pub fn fresh_seed() -> u64 {
    match std::env::var("TFC_SEED").ok().and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(seed) => seed,
        None => OsRng.next_u64(),
    }
}

pub struct Rd<'a> {
    pub b: &'a [u8],
    pub at: usize,
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Rd { b, at: 0 }
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        if end > self.b.len() {
            return None;
        }
        let out = &self.b[self.at..end];
        self.at = end;
        Some(out)
    }

    pub fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub fn bytes32(&mut self) -> Option<Bytes32> {
        self.take(32)?.try_into().ok()
    }

    pub fn f(&mut self) -> Option<F> {
        f_from_bytes(self.take(32)?)
    }

    pub fn done(&self) -> bool {
        self.at == self.b.len()
    }
}
