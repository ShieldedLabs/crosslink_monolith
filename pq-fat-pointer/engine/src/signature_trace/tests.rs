use super::*;
use std::hash::{BuildHasher, RandomState};

/// Draws from a seed of the operating system's, printed so that a failure
/// can be repeated with CROSSLINK_FUZZ_SEED.
pub(crate) struct Random(blake3::OutputReader);

impl Random {
    pub fn new(name: &str) -> Self {
        let seed = match std::env::var("CROSSLINK_FUZZ_SEED") {
            Ok(seed) => seed.parse().unwrap(),
            Err(_) => RandomState::new().hash_one(name),
        };
        println!("{name} CROSSLINK_FUZZ_SEED={seed}");
        let mut hasher = blake3::Hasher::new();
        hasher.update(&seed.to_le_bytes());
        Self(hasher.finalize_xof())
    }

    pub fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0; N];
        self.0.fill(&mut out);
        out
    }

    pub fn word(&mut self) -> u64 {
        u64::from_le_bytes(self.bytes())
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.word() % n as u64) as usize
    }

    /// Random nodes under the right shape. It leads to a random key, and
    /// reaches every position a selector can name.
    pub fn signature(&mut self) -> [u8; SIGNATURE] {
        let mut signature: [u8; SIGNATURE] = self.bytes();
        signature[..4].copy_from_slice(&SHAPE.to_le_bytes());
        signature
    }
}

fn message(identity: &[u8; 32], finalizer: &[u8; 32]) -> [u8; 32] {
    *blake3::keyed_hash(identity, finalizer).as_bytes()
}

#[test]
fn every_hash_is_the_reference_verifiers() {
    let mut random = Random::new("reference trace");
    let mut high = 0u64;
    for _ in 0..512 {
        let (key, identity, finalizer) = (random.bytes::<24>(), random.bytes(), random.bytes());
        let signature = random.signature();
        let message = message(&identity, &finalizer);
        let expected =
            reference::trace(&key, pq_blincs::CONTEXT, &message, &signature).unwrap();
        let (trace, signer) = calls(&words(&key), identity, &finalizer, &signature).unwrap();
        high |= expected.position;

        assert_eq!(trace.len(), CALLS);
        assert_eq!(trace.len(), 1 + expected.calls.len());
        assert_eq!(trace[0][..8], words::<8>(&identity));
        assert_eq!(trace[0][8..16], words::<8>(&finalizer));
        assert_eq!(trace[0][16..28], [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 27]);
        assert_eq!(trace[0][28..], words::<8>(&message));
        for (i, (got, want)) in trace[1..].iter().zip(&expected.calls).enumerate() {
            assert_eq!(got[..8], want.key, "key of hash {i}");
            assert_eq!(got[8..24], want.block, "block of hash {i}");
            let counter = u64::from(got[24]) | (u64::from(got[25]) << 32);
            assert_eq!(counter, want.counter, "counter of hash {i}");
            assert_eq!(got[26..28], [want.len, want.flags], "length of hash {i}");
            assert_eq!(got[28..], words::<8>(&want.out), "output of hash {i}");
        }
        assert_eq!(signer, words::<6>(&expected.key));
        assert!(finalizer_calls(&key, identity, &finalizer, &signature).is_err());
    }
    // Every position bit was set at least once across the campaign.
    assert_eq!(high, (1 << 34) - 1);
}

#[test]
fn a_changed_vote_has_no_trace() {
    let mut random = Random::new("changed vote");
    for _ in 0..16 {
        let secret = pq_blincs::FixtureKey::new(random.bytes());
        let (key, identity, finalizer) = (secret.public(), random.bytes(), random.bytes());
        let signature = secret.sign(&message(&identity, &finalizer));
        let check = |key: &[u8], identity, finalizer, signature: &[u8]| {
            finalizer_calls(key, identity, &finalizer, signature).is_ok()
        };
        assert!(check(&key, identity, finalizer, &signature));
        for _ in 0..256 {
            // Half of the changes land in the header, key or message.
            let (mut k, mut v, mut f, mut s) = (key, identity, finalizer, signature);
            let bit = 1 << random.below(8);
            match random.below(8) {
                0 => k[random.below(KEY)] ^= bit,
                1 => v[random.below(32)] ^= bit,
                2 => f[random.below(32)] ^= bit,
                3 => s[random.below(HEADER)] ^= bit,
                _ => s[random.below(SIGNATURE)] ^= bit,
            }
            assert!(!check(&k, v, f, &s));
        }
        let cut = random.below(SIGNATURE);
        assert!(!check(&key, identity, finalizer, &signature[..cut]));
        assert!(!check(&key[..random.below(KEY)], identity, finalizer, &signature));
    }
}
