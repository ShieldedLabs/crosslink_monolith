use std::sync::OnceLock;
use std::vec::Vec;

use super::*;
use crate::bft::identity::{intent_commitment, ColdIdentity};
use crate::bft::scheme::{test_salt, SecretKey, BLINCS_SIGNATURE_BYTES, HYBRID_PUBLIC_KEY_BYTES};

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
    SecretKey::derive(NODE_HOT_KEY_SCHEME, &[4; 32], version).unwrap().public_key()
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
    assert_eq!(bytes.len(), 1 + 32 + 8 + (1 + NODE_HOT_KEY_SCHEME.public_key_len()) + 49 + 32 + 6657);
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

/// A hot key of any scheme but the build's is refused, however sound the key: Ed25519 in every
/// build, and of BLINCS and the hybrid the one the build does not use. Each still parses.
#[test]
fn only_the_builds_scheme_is_a_hot_key() {
    let mut accepted = 0;
    for (scheme, bytes) in [(Scheme::Ed25519, 6812), (Scheme::MlDsa44Ed25519, 8124), (Scheme::Blincs, 6828)] {
        let hot = SecretKey::derive(scheme, &[4; 32], 1).unwrap().public_key();
        let certificate = sign(CHAIN, 1, hot.clone(), cold_identity().intent_commitment);
        assert_eq!(certificate.to_bytes().len(), bytes, "{scheme:?}");
        assert_eq!(HotKeyCertificate::from_bytes(&certificate.to_bytes()), Some(certificate.clone()), "{scheme:?} parses");
        let expected = if scheme == NODE_HOT_KEY_SCHEME { Ok(()) } else { Err(CertificateError::UnusableHotKey) };
        assert_eq!(certificate.check(&CHAIN), expected, "{scheme:?}");
        assert_eq!(hot_key_is_usable(&hot), expected.is_ok(), "{scheme:?}");
        accepted += usize::from(expected.is_ok());
    }
    assert_eq!(accepted, 1);
}

/// A hybrid hot key's Ed25519 half must be a usable key: the identity point, small order, is
/// refused.
#[cfg(feature = "expensive-signatures")]
#[test]
fn a_hybrid_hot_keys_ed25519_half_must_be_usable() {
    let PublicKey::MlDsa44Ed25519(key) = hot(1) else { unreachable!() };
    let mut bytes = *key.as_bytes();
    bytes[HYBRID_PUBLIC_KEY_BYTES - 32..].fill(0);
    bytes[HYBRID_PUBLIC_KEY_BYTES - 32] = 1;
    let small = PublicKey::MlDsa44Ed25519(crate::bft::scheme::HybridPublicKey::from_bytes(bytes));
    let small = sign(CHAIN, 1, small, cold_identity().intent_commitment);
    assert_eq!(small.check(&CHAIN), Err(CertificateError::UnusableHotKey));
}

/// The cold field reads BLINCS keys alone: a hybrid key there does not parse. The hot field reads
/// a key of any scheme, so a cold key put there parses, and the cold signature fails over it.
#[test]
fn the_cold_field_takes_only_a_cold_scheme() {
    let certificate = certificate();
    let cold_bytes = certificate.cold_key.to_bytes();
    let hot_bytes = certificate.hot_key.to_bytes();
    let hybrid_bytes = SecretKey::derive(Scheme::MlDsa44Ed25519, &[4; 32], 2).unwrap().public_key().to_bytes();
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
    let cold_as_hot = HotKeyCertificate::from_bytes(&rest(&cold_bytes, &cold_bytes)).expect("a cold key parses as a hot key");
    assert!(cold_as_hot.check(&CHAIN).is_err());
    assert_eq!(HotKeyCertificate::from_bytes(&rest(&hot_bytes, &hybrid_bytes)), None, "a hybrid cold key");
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
/// The hot key is a hybrid one in every build: the layout is the same for each scheme.
#[test]
fn signed_bytes_are_pinned() {
    let hybrid = SecretKey::derive(Scheme::MlDsa44Ed25519, &[4; 32], 2).unwrap().public_key();
    let certificate = sign(CHAIN, 2, hybrid, cold_identity().intent_commitment);
    // The format, chain and version, then the tagged hybrid hot key (1,345 bytes, pinned by its
    // BLAKE3 hash), then the tagged cold key and the intent commitment.
    let signed = certificate.signed_bytes();
    let (head, rest) = signed.split_at(1 + 32 + 8);
    let (hot_key, tail) = rest.split_at(1 + HYBRID_PUBLIC_KEY_BYTES);
    assert_eq!(hex::encode(head), "0109090909090909090909090909090909090909090909090909090909090909090200000000000000");
    assert_eq!(hot_key[0], Scheme::MlDsa44Ed25519 as u8);
    assert_eq!(hex::encode(crate::bft::scheme::hash(hot_key)), "babd86e26cd44e2f596147fabd5b50a4c54b297a4b441a05180544b267eab523");
    assert_eq!(
        hex::encode(tail),
        "04b79770193fb4c444a4794a8ff1ed3268ef69952fb20a5144c019a8c4e176b939aa0d6f9619649d8559633eed868913efdc6fe39570544f6ae81f143858578a5efd9850fcdc87a6b9242644affe435887"
    );
    assert_eq!(hex::encode(certificate.identity()), "e7e10ba297201c6411216aae69516ff090fab87a11162ad450cefdb6f6781c2e");
    // With given randomness the cold signature repeats, so the whole certificate is pinned (by
    // its BLAKE3 hash: it is 8,124 bytes).
    let cold_signature = cold().sign_with_randomness(&[0x7c; 32], CONTEXT, &certificate.signed_bytes()).unwrap();
    let pinned = HotKeyCertificate { cold_signature, ..certificate };
    assert!(pinned.cold_key.verify(CONTEXT, &pinned.signed_bytes(), &pinned.cold_signature));
    assert_eq!(hex::encode(crate::bft::scheme::hash(&pinned.to_bytes())), "1c3037c069beee15473fdae2a62e6c9cd8b6d594a5d0415b6d61f9887f3b9ed2");
}
