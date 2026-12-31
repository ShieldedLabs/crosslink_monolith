// CREDIT: the duplex challenger of https://github.com/Plonky3/Plonky3 (`challenger`), MIT OR Apache-2.0.
//! BLAKE3 Fiat-Shamir transcript and proof transport for Crosslink.
//! Each public scalar occupies three limbs and a nonzero type tag.

pub mod merkle;
mod transcript;

pub use transcript::ProverState;
pub use verifier::{RATE_SCALARS, SECURITY_BITS};

use primitives::field::F192;
use verifier::Digest;

// Domain tags, the fourth lane of an absorbed scalar. Nonzero, so a scalar never reads as the zeroed rate past the last
// one, and distinct, so a grinding nonce never reads as a sent scalar.
const DS_OBSERVE: u64 = 1;
const DS_POW_NONCE: u64 = 4;

/// The shared Fiat-Shamir state (see the module docs). Protocol functions take
/// `&mut FiatShamirState`; all proof DATA travels on separate transport channels (the
/// callers'), so the state only ever absorbs and squeezes.
#[derive(Clone)]
pub struct FiatShamirState {
    state: proof_hash::Transcript,
    /// The challenge a grind's XOF drew, which the next [`Self::sample`] returns.
    ground: Option<F192>,
}

impl FiatShamirState {
    /// Bind the protocol identifier and public statement before any challenge.
    pub fn new(iv: [u64; 4], public_input: [u64; 4]) -> Self {
        let bytes = |a: [u64; 4]| -> [u8; 32] { a.map(u64::to_le_bytes).as_flattened().try_into().unwrap() };
        Self {
            state: proof_hash::Transcript::new(&bytes(iv), &bytes(public_input)),
            ground: None,
        }
    }

    /// Seed a protocol that has no public input of its own from `label`, whose hash
    /// is all a domain separator has to be.
    pub fn from_label(label: &[u8]) -> Self {
        Self::new(Digest(proof_hash::label(label)).words(), [0; 4])
    }

    fn duplex(&mut self) -> F192 {
        let [a, b, c, d] = self.state.squeeze();
        F192::from_limbs([a ^ d, b ^ d, c])
    }

    fn absorb(&mut self, x: F192, tag: u64) {
        assert!(self.ground.is_none(), "a grind is followed by a challenge");
        self.state.absorb(x.to_limbs(), tag);
    }

    /// Absorb one scalar.
    pub fn observe(&mut self, x: F192) {
        self.absorb(x, DS_OBSERVE);
    }

    /// Squeeze a challenge: a permutation of its own, taking whatever waits, whose
    /// output gives the challenge. In Fiat-Shamir everything is
    /// public; soundness comes from each challenge being a random-oracle image of
    /// the entire prior transcript.
    pub fn sample(&mut self) -> F192 {
        self.ground.take().unwrap_or_else(|| self.duplex())
    }

    /// Squeeze `n` challenges, in order.
    pub fn sample_vec(&mut self, n: usize) -> Vec<F192> {
        (0..n).map(|_| self.sample()).collect()
    }

    /// The first valid nonce binds the next challenge. Check the low bits of XOF word three.
    pub fn grind(&mut self, bits: u32) -> Option<u64> {
        assert!(bits < 64, "the grinding window fits a lane");
        if bits == 0 {
            return None;
        }
        // Every candidate's input is the state with a zero nonce absorbed, its nonce written into that scalar's
        // first lane.
        let mut base = self.clone();
        base.absorb(F192::ZERO, DS_POW_NONCE);
        let search = base.state.nonce_search();
        // The smallest passing nonce of batch `b`, the nonces `b * BATCH..(b + 1) * BATCH`.
        const BATCH: u64 = 64;
        let batch = |b: u64| search.first(b * BATCH, (1 << bits) - 1);
        // A short search, a few batches, is not worth a dispatch to the pool.
        let nonce = if bits < 10 {
            (0..).find_map(batch)
        } else {
            // Windows of a quarter of the expected search; the first window holding a hit holds the smallest.
            let window = (1u64 << (bits.min(26) - 2)).div_ceil(BATCH);
            (0..).step_by(window as usize).find_map(|w: u64| {
                parallel::find_first(window as usize, |i| batch(w + i as u64).is_some())
                    .and_then(|i| batch(w + i as u64))
            })
        };
        let nonce = nonce.expect("a nonce exists");
        self.absorb(F192::new(nonce, 0, 0), DS_POW_NONCE);
        self.ground = Some(self.duplex());
        Some(nonce)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type State = FiatShamirState;

    fn f(k: u64) -> F192 {
        F192::new(k, k ^ 0x1234, k ^ 0x5678)
    }

    fn pi(k: u64) -> [u64; 4] {
        std::array::from_fn(|i| k + i as u64)
    }

    #[test]
    fn fs_binds_the_public_input() {
        let iv = Digest(proof_hash::label(b"t")).words();
        let mut a = State::new(iv, pi(1));
        let mut b = State::new(iv, pi(2));
        assert_ne!(a.sample(), b.sample());
    }

    #[test]
    fn fs_binds_the_iv() {
        let mut a = State::new(Digest(proof_hash::label(b"t")).words(), pi(1));
        let mut b = State::new(Digest(proof_hash::label(b"u")).words(), pi(1));
        assert_ne!(a.sample(), b.sample());
    }

    #[test]
    fn fs_binds_order() {
        let mut a = State::from_label(b"t");
        a.observe(f(1));
        a.observe(f(2));
        let mut b = State::from_label(b"t");
        b.observe(f(2));
        b.observe(f(1));
        assert_ne!(a.sample(), b.sample());
    }

    /// The tags keep a sent zero apart from the zeroed rate, at every fill.
    #[test]
    fn fs_binds_length() {
        for n in 0..9u64 {
            let mut a = State::from_label(b"t");
            let mut b = State::from_label(b"t");
            for k in 0..n {
                a.observe(f(k + 1));
                b.observe(f(k + 1));
            }
            b.observe(F192::ZERO);
            assert_ne!(a.sample(), b.sample(), "{n} scalars");
        }
    }

    /// Whether `nonce` passes a `bits` grind from `state`, one hash at a time.
    fn pow_bits_ok(state: &State, nonce: u64, bits: u32) -> bool {
        let mut probe = state.clone();
        probe.absorb(F192::new(nonce, 0, 0), DS_POW_NONCE);
        probe.state.squeeze()[3] & ((1u64 << bits) - 1) == 0
    }

    #[test]
    fn pow_predicate() {
        let mut sp = State::new(Digest(proof_hash::label(b"t")).words(), pi(1));
        sp.observe(f(7));
        for bits in [2, 8, 10, 13, 17] {
            let mut clone = sp.clone();
            let good = clone.grind(bits).unwrap();
            let expected = (0..=good).find(|&n| pow_bits_ok(&sp, n, bits)).unwrap();
            assert_eq!(good, expected, "smallest nonce at {bits} bits");
            // The grind's own XOF draws the next challenge, and the one after is fresh.
            let mut expected_state = sp.clone();
            expected_state.absorb(F192::new(good, 0, 0), DS_POW_NONCE);
            assert_eq!(clone.sample(), expected_state.sample());
            assert_eq!(clone.sample(), expected_state.sample());
        }
    }

    /// A grind of no bits is nothing: no nonce sent, the next challenge unchanged.
    #[test]
    fn a_zero_bit_grind_is_nothing() {
        let mut ground = ProverState::from_label(b"t");
        let mut plain = ProverState::from_label(b"t");
        ground.grind(0);
        assert_eq!(ground.sample(), plain.sample());
        assert!(ground.into_proof().is_empty());
    }
}
