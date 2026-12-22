use super::{PK_BYTES, SIG_BYTES};

/// Test fixture only. Reuse the computed top tree for key export and signing.
pub struct FixtureKey(reference::SigningKey);

impl FixtureKey {
    pub fn new(seed: [u8; 32]) -> Self {
        let mut expanded = [0; 64];
        blake3::Hasher::new_derive_key("crosslink-pq-blincs-fixture-v1")
            .update(&seed)
            .finalize_xof()
            .fill(&mut expanded);
        Self(reference::SigningKey::from_seed(&expanded))
    }

    pub fn public(&self) -> [u8; PK_BYTES] {
        self.0.public()
    }

    pub fn sign(&self, msg: &[u8; 32]) -> [u8; SIG_BYTES] {
        self.0.sign(msg, &[0; 32]).try_into().unwrap()
    }
}

/// Return the deterministic fixture public key. Use FixtureKey for repeated calls.
pub fn key(seed: [u8; 32]) -> [u8; PK_BYTES] {
    FixtureKey::new(seed).public()
}

/// Generate a deterministic test signature.
pub fn sign(seed: [u8; 32], msg: &[u8; 32]) -> [u8; SIG_BYTES] {
    FixtureKey::new(seed).sign(msg)
}
