use std::sync::OnceLock;

use super::*;
use crate::bft::hot_key::NODE_HOT_KEY_SCHEME;
use crate::bft::scheme::tests::{cold_key, hot_key};
use crate::bft::scheme::PublicKey;

const CHAIN: [u8; 32] = [9; 32];
const COLD_SEED: [u8; 32] = [3; 32];
const OTHER_COLD_SEED: [u8; 32] = [5; 32];

fn new_signer(cold_seed: [u8; 32]) -> SeedColdSigner {
    SeedColdSigner::with_key(cold_seed, ColdSecretKey::from_cold_seed_and_tree(&cold_seed, cold_key(cold_seed).tree()).unwrap())
}

fn signer() -> &'static SeedColdSigner {
    static SIGNER: OnceLock<SeedColdSigner> = OnceLock::new();
    SIGNER.get_or_init(|| new_signer(COLD_SEED))
}

fn hot(version: u32) -> PublicKey {
    hot_key(NODE_HOT_KEY_SCHEME, [4; 32], version).public_key()
}

/// The parts of the signer's certificate for its hot key of `version` on [`CHAIN`].
fn unsigned(version: u32) -> UnsignedHotKeyCertificate {
    UnsignedHotKeyCertificate {
        chain_id: CHAIN,
        key_version: u64::from(version),
        hot_key: hot(version),
        cold_key: signer().cold_key(),
        intent_commitment: signer().identity_on(&CHAIN).intent_commitment,
    }
}

#[test]
fn a_request_and_its_response_read_back() {
    let request = ColdSignRequest::hot_key_certificate(unsigned(2));
    assert_eq!(request.check(), Ok(()));
    assert_eq!(request.identity, signer().identity_on(&CHAIN).identity);
    assert_eq!(ColdSignRequest::from_bytes(&request.to_bytes()), Some(request.clone()));

    let response = signer().sign_request(&request).unwrap();
    assert_eq!(response.request_digest, request.digest());
    assert_eq!(ColdSignResponse::from_bytes(&response.to_bytes()), Some(response.clone()));

    let mut trailing = request.to_bytes();
    trailing.push(0);
    assert_eq!(ColdSignRequest::from_bytes(&trailing), None);
    let bytes = response.to_bytes();
    assert_eq!(ColdSignResponse::from_bytes(&bytes[..bytes.len() - 1]), None);
}

/// A signed request completes to the certificate a cold key signing in one call makes, which a
/// chain accepts.
#[test]
fn a_response_completes_its_request_to_a_certificate_the_chain_accepts() {
    let request = ColdSignRequest::hot_key_certificate(unsigned(2));
    let response = signer().sign_request(&request).unwrap();
    let ColdSigned::HotKeyCertificate(certificate) = request.complete(&response).unwrap();
    assert_eq!(certificate.check(&CHAIN), Ok(()));
    assert_eq!(certificate.unsigned(), unsigned(2));
    assert_eq!(certificate.identity(), request.identity);
}

/// A request whose carried fields disagree with its parts is refused before anything is signed,
/// whichever field is wrong.
#[test]
fn a_signer_refuses_a_tampered_request() {
    let request = ColdSignRequest::hot_key_certificate(unsigned(2));

    let mut to_sign = request.clone();
    to_sign.to_sign = unsigned(3).bytes_to_sign();
    let mut parts = request.clone();
    parts.kind = ColdSignKind::HotKeyCertificate(unsigned(3));
    let mut identity = request.clone();
    identity.identity[0] ^= 1;
    let mut chain = request.clone();
    chain.chain[0] ^= 1;

    for (tampered, expected) in [
        (to_sign, RequestError::ToSignMismatch),
        (parts, RequestError::ToSignMismatch),
        (identity, RequestError::IdentityMismatch),
        (chain, RequestError::ChainMismatch),
    ] {
        // Through its bytes too, as a file or a QR code carries it.
        let read = ColdSignRequest::from_bytes(&tampered.to_bytes()).unwrap();
        assert!(
            matches!(signer().sign_request(&read), Err(ColdSignError::Request(error)) if error == expected),
            "expected {expected:?} for {read:?}",
        );
    }
}

#[test]
fn a_signer_refuses_a_request_for_another_key_or_identity() {
    let other = new_signer(OTHER_COLD_SEED);
    let mut for_other_key = unsigned(2);
    for_other_key.cold_key = other.cold_key();
    assert!(matches!(signer().sign_request(&ColdSignRequest::hot_key_certificate(for_other_key)), Err(ColdSignError::WrongColdKey)));

    // The signer's cold key with an intent commitment its seed does not give: an identity it
    // does not hold, which a preparer could otherwise have it certify a hot key for.
    let mut for_other_identity = unsigned(2);
    for_other_identity.intent_commitment[0] ^= 1;
    assert!(matches!(signer().sign_request(&ColdSignRequest::hot_key_certificate(for_other_identity)), Err(ColdSignError::WrongIdentity)));
}

#[test]
fn a_response_completes_only_its_own_request() {
    let request = ColdSignRequest::hot_key_certificate(unsigned(2));
    let other_request = ColdSignRequest::hot_key_certificate(unsigned(3));
    let response = signer().sign_request(&request).unwrap();

    assert_eq!(other_request.complete(&response), Err(ResponseError::WrongRequest));

    let mut bad_signature = response.clone();
    bad_signature.sig.body_mut()[7] ^= 1;
    assert_eq!(request.complete(&bad_signature), Err(ResponseError::BadSignature));

    // A response naming the request's digest but carrying another key's signature over it.
    let other = new_signer(OTHER_COLD_SEED);
    let mut other_key = response.clone();
    other_key.cold = other.cold_key();
    assert_eq!(request.complete(&other_key), Err(ResponseError::WrongColdKey));
}

#[test]
fn a_request_with_an_unknown_format_or_kind_or_an_oversized_to_sign_is_refused() {
    let bytes = ColdSignRequest::hot_key_certificate(unsigned(2)).to_bytes();
    let mut format = bytes.clone();
    format[0] = REQUEST_FORMAT + 1;
    assert_eq!(ColdSignRequest::from_bytes(&format), None);
    let mut kind = bytes.clone();
    kind[1] = HOT_KEY_CERTIFICATE_KIND + 1;
    assert_eq!(ColdSignRequest::from_bytes(&kind), None);

    let mut oversized = ColdSignRequest::hot_key_certificate(unsigned(2));
    oversized.to_sign = std::vec![0; MAX_TO_SIGN_BYTES + 1];
    assert!(oversized.write(&mut Vec::new()).is_err());
    // Its length field alone, past the bound, is refused before anything is allocated.
    let len_at = bytes.len() - ColdSignRequest::hot_key_certificate(unsigned(2)).to_sign.len() - 4;
    let mut long = bytes[..len_at].to_vec();
    long.extend_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(ColdSignRequest::from_bytes(&long), None);
}

/// The summary names what the signature covers: the network, the identity, the version, the hot
/// key's fingerprint and the digest.
#[test]
fn a_summary_names_the_identity_version_hot_key_and_request() {
    let request = ColdSignRequest::hot_key_certificate(unsigned(7));
    let summary = request.summary();
    assert!(summary.contains("chain     an unknown network, "), "{summary}");
    let mut on_regtest = unsigned(7);
    on_regtest.chain_id = hex::decode("27e30134d620e9fe61f719938320bab63e7e72c91b5e23025676f90ed8119f02").unwrap().try_into().unwrap();
    let regtest = ColdSignRequest::hot_key_certificate(on_regtest).summary();
    assert!(regtest.contains("chain     regtest, 27e30134"), "{regtest}");
    assert!(summary.contains(&std::format!("{}", PubKeyID(request.identity))), "{summary}");
    assert!(summary.contains("version   7"), "{summary}");
    assert!(summary.contains(&hex::encode(hot_key_fingerprint(&hot(7)))), "{summary}");
    assert!(summary.contains(&hex::encode(request.digest())), "{summary}");
}

/// An identity given with a later counter that also passes the stamp replaces the one the signer
/// ground, so it signs for the identity it was given, and refuses the one it held before.
#[test]
fn a_known_identity_replaces_the_one_the_signer_ground() {
    let signer = new_signer(COLD_SEED);
    let ground = signer.identity_on(&CHAIN);
    let later = (ground.intent_counter + 1..)
        .find_map(|counter| ColdIdentity::from_intent_counter(&COLD_SEED, &CHAIN, &signer.cold_key(), counter))
        .unwrap();
    assert!(signer.knows_identity(CHAIN, later));
    assert_eq!(signer.identity_on(&CHAIN), later);

    let mut for_later = unsigned(2);
    for_later.intent_commitment = later.intent_commitment;
    assert!(signer.sign_request(&ColdSignRequest::hot_key_certificate(for_later)).is_ok());
    assert!(matches!(signer.sign_request(&ColdSignRequest::hot_key_certificate(unsigned(2))), Err(ColdSignError::WrongIdentity)));
}
