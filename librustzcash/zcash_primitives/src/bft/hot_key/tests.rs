use std::sync::OnceLock;
use std::vec::Vec;

use super::*;
use crate::bft::identity::{intent_commitment, ColdIdentity};
use crate::bft::scheme::{test_salt, HybridPublicKey, SecretKey, BLINCS_SIGNATURE_BYTES, HYBRID_PUBLIC_KEY_BYTES};

const CHAIN: [u8; 32] = [9; 32];
const COLD_SEED: [u8; 32] = [3; 32];

fn cold() -> &'static ColdSecretKey {
    static COLD: OnceLock<ColdSecretKey> = OnceLock::new();
    COLD.get_or_init(|| ColdSecretKey::from_cold_seed(&COLD_SEED))
}

fn cold_identity() -> &'static ColdIdentity {
    static IDENTITY: OnceLock<ColdIdentity> = OnceLock::new();
    IDENTITY.get_or_init(|| ColdIdentity::derive(&COLD_SEED, &CHAIN, &cold().public_key()))
}

fn hot(version: u32) -> PublicKey {
    SecretKey::derive(Scheme::Ed25519, &[4; 32], version).unwrap().public_key()
}

fn sign(chain_id: [u8; 32], version: u64, hot_key: PublicKey, commitment: [u8; 32]) -> HotKeyCertificate {
    HotKeyCertificate::sign(chain_id, version, hot_key, cold(), commitment, test_salt()).unwrap()
}

fn certificate() -> HotKeyCertificate {
    sign(CHAIN, 2, hot(2), cold_identity().intent_commitment)
}

/// Sizes: a BLINCS cold key is 48 bytes and its signature 6,656, each with a tag byte.
#[test]
fn a_certificate_reads_back_and_checks() {
    let certificate = certificate();
    let bytes = certificate.to_bytes();
    assert_eq!(bytes.len(), 1 + 32 + 8 + 33 + 49 + 32 + 6657);
    assert_eq!(HotKeyCertificate::from_bytes(&bytes), Some(certificate.clone()));
    assert_eq!(certificate.check(&CHAIN), Ok(()));
    assert_eq!(certificate.check(&[8; 32]), Err(CertificateError::WrongChain));
    assert_eq!(HotKeyCertificate::from_bytes(&bytes[..bytes.len() - 1]), None, "short");
    let mut long = bytes.clone();
    long.push(0);
    assert_eq!(HotKeyCertificate::from_bytes(&long), None, "long");
    let mut format = bytes.clone();
    format[0] = 2;
    assert_eq!(HotKeyCertificate::from_bytes(&format), None, "unknown format");
}

/// The identity is derived, never carried: the chain, the cold key's hash and the commitment.
#[test]
fn the_identity_is_derived_from_the_chain_cold_key_and_commitment() {
    let certificate = certificate();
    assert_eq!(certificate.identity(), cold_identity().identity);
    assert_eq!(cold_identity().intent_commitment, intent_commitment(&cold_identity().intent_secret));
    let other_chain = sign([8; 32], 2, hot(2), cold_identity().intent_commitment);
    assert_ne!(other_chain.identity(), certificate.identity(), "one cold key has another identity on another chain");
}

/// Every signed field is bound by the cold signature: a certificate with any of them changed is
/// refused, the intent commitment (`BLAKE3(r)`) and the chain id included.
#[test]
fn each_signed_field_is_bound() {
    let certificate = certificate();
    let mut version = certificate.clone();
    version.key_version = 3;
    assert_eq!(version.check(&CHAIN), Err(CertificateError::BadColdSignature));
    let mut key = certificate.clone();
    key.hot_key = hot(3);
    assert_eq!(key.check(&CHAIN), Err(CertificateError::BadColdSignature));
    let mut chain = certificate.clone();
    chain.chain_id = [8; 32];
    assert_eq!(chain.check(&[8; 32]), Err(CertificateError::BadColdSignature));
    let mut commitment = certificate.clone();
    commitment.intent_commitment[0] ^= 1;
    assert_ne!(commitment.identity(), certificate.identity());
    assert_eq!(commitment.check(&CHAIN), Err(CertificateError::BadColdSignature), "a wrong BLAKE3(r)");
    let mut signature = certificate.clone();
    signature.cold_signature.body_mut()[0] ^= 1;
    assert_eq!(signature.check(&CHAIN), Err(CertificateError::BadColdSignature));
    let mut last = certificate.clone();
    last.cold_signature.body_mut()[BLINCS_SIGNATURE_BYTES - 1] ^= 1;
    assert_eq!(last.check(&CHAIN), Err(CertificateError::BadColdSignature));
    // Another cold key's signature over the same bytes speaks for another identity, and this
    // cold key's signature does not verify under it.
    let other = ColdSecretKey::from_cold_seed(&[5; 32]);
    let mut swapped = certificate.clone();
    swapped.cold_key = other.public_key();
    assert_ne!(swapped.identity(), certificate.identity());
    assert_eq!(swapped.check(&CHAIN), Err(CertificateError::BadColdSignature));
}

#[test]
fn an_unusable_hot_key_is_refused() {
    // The identity point is small order: anyone can sign for it.
    let mut identity_point = [0u8; 32];
    identity_point[0] = 1;
    let small = sign(CHAIN, 1, PublicKey::Ed25519(identity_point), cold_identity().intent_commitment);
    assert_eq!(small.check(&CHAIN), Err(CertificateError::UnusableHotKey));
}

/// A hybrid hot key is certified like any other, and its Ed25519 half is held to the rule an
/// Ed25519 hot key is: the identity point, small order, is refused.
#[test]
fn a_hybrid_hot_key_is_certified_and_its_ed25519_half_must_be_usable() {
    let hot = SecretKey::derive(Scheme::MlDsa44Ed25519, &[4; 32], 1).unwrap().public_key();
    let certificate = sign(CHAIN, 1, hot.clone(), cold_identity().intent_commitment);
    assert_eq!(certificate.check(&CHAIN), Ok(()));
    assert_eq!(certificate.to_bytes().len(), 1 + 32 + 8 + (1 + HYBRID_PUBLIC_KEY_BYTES) + 49 + 32 + 6657);
    assert_eq!(certificate.to_bytes().len(), 8124);
    assert_eq!(HotKeyCertificate::from_bytes(&certificate.to_bytes()), Some(certificate));
    let PublicKey::MlDsa44Ed25519(key) = hot else { unreachable!() };
    let mut bytes = *key.as_bytes();
    bytes[HYBRID_PUBLIC_KEY_BYTES - 32..].fill(0);
    bytes[HYBRID_PUBLIC_KEY_BYTES - 32] = 1;
    let small = PublicKey::MlDsa44Ed25519(HybridPublicKey::from_bytes(bytes));
    let small = sign(CHAIN, 1, small, cold_identity().intent_commitment);
    assert_eq!(small.check(&CHAIN), Err(CertificateError::UnusableHotKey));
}

/// The hot and cold fields each read only their own schemes: a BLINCS key where the hot key
/// goes, or an Ed25519 key where the cold key goes, does not parse.
#[test]
fn hot_and_cold_fields_take_only_their_schemes() {
    let certificate = certificate();
    let cold_bytes = certificate.cold_key.to_bytes();
    let hot_bytes = certificate.hot_key.to_bytes();
    let rest = |hot: &[u8], cold: &[u8]| {
        let mut bytes = Vec::new();
        bytes.push(FORMAT);
        bytes.extend_from_slice(&CHAIN);
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(hot);
        bytes.extend_from_slice(cold);
        bytes.extend_from_slice(&certificate.intent_commitment);
        bytes.extend_from_slice(&certificate.cold_signature.to_bytes());
        bytes
    };
    assert_eq!(rest(&hot_bytes, &cold_bytes), certificate.to_bytes());
    assert_eq!(HotKeyCertificate::from_bytes(&rest(&cold_bytes, &cold_bytes)), None, "a BLINCS hot key");
    assert_eq!(HotKeyCertificate::from_bytes(&rest(&hot_bytes, &hot_bytes)), None, "an Ed25519 cold key");
}

#[test]
fn a_published_key_reads_back() {
    let published = certificate().published();
    assert_eq!(PublishedHotKey::from_bytes(&published.to_bytes()), Some(published.clone()));
    assert_eq!(&published.to_bytes()[..8], &2u64.to_be_bytes());
    assert_eq!(PublishedHotKey::from_bytes(&published.to_bytes()[..40]), None);
}

/// Known answer: the bytes a cold key signs for a certificate are consensus data. BLINCS signs
/// with fresh randomness, so a certificate is pinned whole only when signed with given
/// randomness (BLINCS's own known answers hold that path). Recorded from the code: the
/// cold key comes from BLINCS's key generation, which `scheme`'s tests hold to BLINCS's published
/// vectors, and the commitment from the derivations `identity`'s tests hold to Python's `blake3`.
#[test]
fn signed_bytes_are_pinned() {
    let certificate = certificate();
    assert_eq!(
        hex::encode(certificate.signed_bytes()),
        "010909090909090909090909090909090909090909090909090909090909090909020000000000000001c4d6166b8e2e58f1e04a826016bf1bf9d13812c8c8b9c0223c28f8b2f826fd5904b79770193fb4c444a4794a8ff1ed3268ef69952fb20a5144c019a8c4e176b939aa0d6f9619649d8559633eed868913efdc6fe39570544f6ae81f143858578a5efd9850fcdc87a6b9242644affe435887"
    );
    assert_eq!(hex::encode(certificate.identity()), "e7e10ba297201c6411216aae69516ff090fab87a11162ad450cefdb6f6781c2e");
    // With given randomness the cold signature repeats, so the whole certificate is pinned (by
    // its BLAKE3 hash: it is 6,812 bytes).
    let cold_signature = cold().sign_with_randomness(&[0x7c; 32], CONTEXT, &certificate.signed_bytes()).unwrap();
    let pinned = HotKeyCertificate { cold_signature, ..certificate };
    assert_eq!(pinned.check(&CHAIN), Ok(()));
    assert_eq!(hex::encode(crate::bft::scheme::hash(&pinned.to_bytes())), "6b39caf9e7c7264072f05d7a6e5f19cf9c9dfa9424c37e2d0d0c43dcca075fb4");
}
