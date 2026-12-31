//! A finalizer's identity and the intent secret `r` it commits to (post-quantum plan, "Keys and
//! identity" and "zfinv2 address"). Every value here is BLAKE3's key derivation ([`derive`]),
//! each under a context of its own:
//!
//! ```text
//! K        = derive_key("Crosslink cold key v1", tagged cold public key)
//! c        = derive_key("Crosslink intent v1", r)                       the intent commitment
//! identity = derive_key("Crosslink identity v1", chain id || K || c)
//! stamp    = derive_key("Crosslink zfin v2", chain id || K || r)
//! r_i      = derive_key("Crosslink intent v1 r", cold seed || chain id || i)[..16]
//! ```
//!
//! The chain id is the chain's genesis block hash and `i` a little-endian u64. `r` is the first
//! `r_i` whose stamp passes ([`stamp_passes`]), so the cold seed alone gives it again. A hot-key
//! certificate carries the cold key and `c`, from which a verifier recomputes the identity; only
//! the holder of the cold seed knows `r` until an address publishes it.

use blake3_servil_core::{convenience::hash_with, throughput::context_key, Mode};

use super::scheme::{derive, ColdPublicKey};

/// The BLAKE3 key-derivation contexts of `K`, the identity, the intent commitment, the intent
/// secret's candidates and the work stamp.
pub const COLD_KEY_CONTEXT: &str = "Crosslink cold key v1";
pub const IDENTITY_CONTEXT: &str = "Crosslink identity v1";
pub const INTENT_CONTEXT: &str = "Crosslink intent v1";
pub const INTENT_SECRET_CONTEXT: &str = "Crosslink intent v1 r";
pub const STAMP_CONTEXT: &str = "Crosslink zfin v2";

/// The length of the intent secret `r`.
pub const INTENT_SECRET_BYTES: usize = 16;

/// How many leading zero bits a stamp needs: the first two bytes zero and the high four bits of
/// the third.
pub const STAMP_ZERO_BITS: u32 = 20;

/// The intent secret `r`.
pub type IntentSecret = [u8; INTENT_SECRET_BYTES];

fn derive32(context: &str, key_material: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    derive(context, key_material, &mut out);
    out
}

/// `K`: the hash of a tagged cold public key. The scheme's tag is hashed with the key, so one key's
/// bytes under two schemes give two hashes.
pub fn cold_key_hash(cold_key: &ColdPublicKey) -> [u8; 32] {
    derive32(COLD_KEY_CONTEXT, &cold_key.to_bytes())
}

/// `c`: the commitment to an intent secret that an identity and a hot-key certificate carry.
pub fn intent_commitment(r: &IntentSecret) -> [u8; 32] {
    derive32(INTENT_CONTEXT, r)
}

/// A finalizer's identity on the chain whose genesis block hash is `chain_id`, from its cold key's
/// hash `K` and its intent commitment `c`. Rosters, bonds and votes name the identity, never a
/// signing key, so a new hot key leaves who the finalizer is unchanged; one cold key has another
/// identity on every chain.
pub fn identity_of(chain_id: &[u8; 32], cold_key_hash: &[u8; 32], intent_commitment: &[u8; 32]) -> [u8; 32] {
    let mut input = [0u8; 96];
    input[..32].copy_from_slice(chain_id);
    input[32..64].copy_from_slice(cold_key_hash);
    input[64..].copy_from_slice(intent_commitment);
    derive32(IDENTITY_CONTEXT, &input)
}

fn stamp_input(chain_id: &[u8; 32], cold_key_hash: &[u8; 32], r: &IntentSecret) -> [u8; 32 + 32 + INTENT_SECRET_BYTES] {
    let mut input = [0u8; 32 + 32 + INTENT_SECRET_BYTES];
    input[..32].copy_from_slice(chain_id);
    input[32..64].copy_from_slice(cold_key_hash);
    input[64..].copy_from_slice(r);
    input
}

/// The zfinv2 work stamp of `(chain_id, K, r)`; see [`stamp_passes`].
pub fn stamp(chain_id: &[u8; 32], cold_key_hash: &[u8; 32], r: &IntentSecret) -> [u8; 32] {
    derive32(STAMP_CONTEXT, &stamp_input(chain_id, cold_key_hash, r))
}

fn starts_with_stamp_zeros(stamp: &[u8; 32]) -> bool {
    const _: () = assert!(STAMP_ZERO_BITS == 20);
    stamp[0] == 0 && stamp[1] == 0 && stamp[2] & 0xf0 == 0
}

/// Whether the work stamp of `(chain_id, K, r)` starts with [`STAMP_ZERO_BITS`] zero bits.
///
/// **What it guarantees.** A stamp passes for about 1 in 2^20 values of `r`, so it catches
/// about all but 1 in 2^20 of: an `r` or `K` corrupted where no checksum covers it (binary
/// formats, RPC, storage), garbage given in their place, and a value made for another chain (the
/// chain id is hashed in). Checking it costs one hash.
///
/// **What it does not guarantee.** It proves work, not a key: anyone can grind a passing `r` for
/// any `K` in about 2^20 hashes, so a stamp says nothing about who made the value, whether a cold
/// key behind `K` exists, or whether its finalizer is operating; a deliberately made lookalike
/// costs more than a plain stamp but is feasible. Software that computes `K` wrongly but grinds
/// correctly passes. Its strength is BLAKE3's: were BLAKE3 weakened, the stamp, `K` and the
/// identity would need a new version.
pub fn stamp_passes(chain_id: &[u8; 32], cold_key_hash: &[u8; 32], r: &IntentSecret) -> bool {
    starts_with_stamp_zeros(&stamp(chain_id, cold_key_hash, r))
}

/// `r_i`: the `i`-th candidate intent secret of `cold_seed` on the chain `chain_id`.
pub fn intent_secret_candidate(cold_seed: &[u8; 32], chain_id: &[u8; 32], i: u64) -> IntentSecret {
    let mut input = [0u8; 32 + 32 + 8];
    input[..32].copy_from_slice(cold_seed);
    input[32..64].copy_from_slice(chain_id);
    input[64..].copy_from_slice(&i.to_le_bytes());
    let mut r = [0u8; INTENT_SECRET_BYTES];
    derive(INTENT_SECRET_CONTEXT, &input, &mut r);
    r
}

/// The intent secret of `cold_seed` on the chain `chain_id` for the cold key whose hash is
/// `cold_key_hash`: the first candidate `r_i` ([`intent_secret_candidate`]) whose stamp passes
/// ([`stamp_passes`]), with its counter `i`.
///
/// **Existence and reproducibility.** Each candidate is a fresh 16-byte output of the seed, the
/// chain and `i`, and passes independently with probability 2^-20, so a passing one exists
/// unless BLAKE3 is badly broken: the chance that no `i` below 2^64 passes is about
/// e^(-2^44). The search is deterministic, so the seed, the chain and the cold key always give
/// the same `r`.
///
/// **Time.** About 2^20 candidates on average, each two hashes: a fraction of a second on a
/// desktop, done once per cold key and chain. The tail is geometric: more than the average 37% of
/// the time, 3 times it 5%, 10 times it 0.005%. Verifying is one hash.
pub fn grind_intent_secret(cold_seed: &[u8; 32], chain_id: &[u8; 32], cold_key_hash: &[u8; 32]) -> (u64, IntentSecret) {
    // The two contexts are hashed once here, not once per candidate.
    blake3_servil_core::initialize();
    let candidate_context = context_key(INTENT_SECRET_CONTEXT);
    let stamp_context = context_key(STAMP_CONTEXT);
    let mut candidate_input = [0u8; 32 + 32 + 8];
    candidate_input[..32].copy_from_slice(cold_seed);
    candidate_input[32..64].copy_from_slice(chain_id);
    let mut stamped = stamp_input(chain_id, cold_key_hash, &[0; INTENT_SECRET_BYTES]);
    for i in 0..=u64::MAX {
        candidate_input[64..].copy_from_slice(&i.to_le_bytes());
        let candidate = hash_with(Mode::DeriveKeyWith(&candidate_context), &candidate_input);
        stamped[64..].copy_from_slice(&candidate.as_bytes()[..INTENT_SECRET_BYTES]);
        if starts_with_stamp_zeros(hash_with(Mode::DeriveKeyWith(&stamp_context), &stamped).as_bytes()) {
            return (i, stamped[64..].try_into().expect("16 bytes"));
        }
    }
    unreachable!("some candidate below 2^64 passes unless BLAKE3 is broken")
}

/// What a cold seed and its cold key give on one chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColdIdentity {
    /// `K`.
    pub cold_key_hash: [u8; 32],
    /// The counter of the intent secret's candidate.
    pub intent_counter: u64,
    /// `r`.
    pub intent_secret: IntentSecret,
    /// `c`, which hot-key certificates carry.
    pub intent_commitment: [u8; 32],
    pub identity: [u8; 32],
}

impl ColdIdentity {
    /// The identity of `cold_key`, whose seed is `cold_seed`, on the chain `chain_id`: grinds its
    /// intent secret ([`grind_intent_secret`]), then derives the commitment and the identity.
    pub fn derive(cold_seed: &[u8; 32], chain_id: &[u8; 32], cold_key: &ColdPublicKey) -> ColdIdentity {
        let cold_key_hash = cold_key_hash(cold_key);
        let (intent_counter, intent_secret) = grind_intent_secret(cold_seed, chain_id, &cold_key_hash);
        ColdIdentity::from_parts(chain_id, cold_key_hash, intent_counter, intent_secret)
    }

    /// [`ColdIdentity::derive`] with the counter a grind found before, kept so as not to grind
    /// again: `None` when that counter's candidate does not pass the stamp. It checks one
    /// candidate, not that no earlier one passes, so a counter must come from a grind.
    pub fn from_intent_counter(cold_seed: &[u8; 32], chain_id: &[u8; 32], cold_key: &ColdPublicKey, intent_counter: u64) -> Option<ColdIdentity> {
        let cold_key_hash = cold_key_hash(cold_key);
        let intent_secret = intent_secret_candidate(cold_seed, chain_id, intent_counter);
        stamp_passes(chain_id, &cold_key_hash, &intent_secret)
            .then(|| ColdIdentity::from_parts(chain_id, cold_key_hash, intent_counter, intent_secret))
    }

    fn from_parts(chain_id: &[u8; 32], cold_key_hash: [u8; 32], intent_counter: u64, intent_secret: IntentSecret) -> ColdIdentity {
        let intent_commitment = intent_commitment(&intent_secret);
        ColdIdentity {
            cold_key_hash,
            intent_counter,
            intent_secret,
            intent_commitment,
            identity: identity_of(chain_id, &cold_key_hash, &intent_commitment),
        }
    }
}

#[cfg(test)]
mod tests;
