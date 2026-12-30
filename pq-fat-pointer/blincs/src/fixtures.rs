use super::{CONTEXT, PK_BYTES, SIG_BYTES};

/// A key for tests and timing only, made in milliseconds. See `reference::Fixture`.
pub struct FixtureKey(reference::Fixture);

impl FixtureKey {
    pub fn new(seed: [u8; 32]) -> Self {
        Self(reference::Fixture::new(&seed))
    }

    pub fn public(&self) -> [u8; PK_BYTES] {
        self.0.public()
    }

    pub fn sign(&self, msg: &[u8; 32]) -> [u8; SIG_BYTES] {
        self.0.sign(CONTEXT, msg).try_into().unwrap()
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
