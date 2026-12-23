use std::time::Instant;

use super::*;
use crate::bft::scheme::{ColdSecretKey, BLINCS_PUBLIC_KEY_BYTES};

/// BLINCS's published known-answer key (`test_vectors/blincs_v2_kat.json`, `pk`).
const BLINCS_KAT_PUBLIC_KEY: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf6f0a0da6f408a013220ab7bbba9c00bb";
const CHAIN: [u8; 32] = [0x11; 32];
const R: IntentSecret = [0x22; 16];
const COLD_SEED: [u8; 32] = [0x33; 32];

fn kat_cold_key() -> ColdPublicKey {
    let bytes: [u8; BLINCS_PUBLIC_KEY_BYTES] = hex::decode(BLINCS_KAT_PUBLIC_KEY).unwrap().try_into().unwrap();
    ColdPublicKey::Blincs(bytes)
}

/// Known answers computed independently with Python's `blake3` 1.0.12 (the BLAKE3 team's
/// bindings), by `blake3.blake3(material, derive_key_context=context).digest(length=n)` over the
/// inputs the module documentation gives: K of BLINCS's published KAT key tagged 0x04, `c` of
/// `r` = 0x22 x 16, the identity and the stamp on the chain 0x11 x 32.
#[test]
fn derivations_match_python_blake3() {
    let k = cold_key_hash(&kat_cold_key());
    assert_eq!(hex::encode(k), "16a7385b16a7a10804d79dbbf258126e2f541545319275d60678ec5d58236eb4");
    let c = intent_commitment(&R);
    assert_eq!(hex::encode(c), "e43dffa9c2cc9b5589199b75ef0cdaf89f070354df3119d393ddd6b23e838488");
    assert_eq!(hex::encode(identity_of(&CHAIN, &k, &c)), "9244291bda7c43ce3fb774be107b2e9a841442600547e8d068ff90fd971cbad9");
    assert_eq!(hex::encode(stamp(&CHAIN, &k, &R)), "dee3188a5f0b15f82d0ee4d32ac5b001662d6c98e5e2ff7272f98d45d28c7894");
    assert!(!stamp_passes(&CHAIN, &k, &R));
}

/// Grinding takes the first passing candidate, and the seed gives it again. Independent known
/// answer, from the same Python script's search (the cold seed 0x33 x 32 and the KAT key): the
/// first candidate whose stamp starts with 20 zero bits is `i` = 1,786,774.
#[test]
fn grinding_finds_the_first_passing_intent_secret_and_reproduces_it() {
    let k = cold_key_hash(&kat_cold_key());
    let started = Instant::now();
    let (i, r) = grind_intent_secret(&COLD_SEED, &CHAIN, &k);
    std::eprintln!("ground {} candidates in {:?}", i + 1, started.elapsed());
    assert_eq!(i, 1_786_774);
    assert_eq!(hex::encode(r), "f19dcdc3923a90100fb96021b737c547");
    assert_eq!(r, intent_secret_candidate(&COLD_SEED, &CHAIN, i));
    assert!(stamp_passes(&CHAIN, &k, &r));
    assert_eq!(hex::encode(stamp(&CHAIN, &k, &r)), "00000e9486cd601a77c088c2a16fdb1858cfb0b9941309f34bd1884f54af022c");
    assert_eq!(
        hex::encode(identity_of(&CHAIN, &k, &intent_commitment(&r))),
        "352950c0f6f2b7b91627a7a3344ecb988771a5630c142a479ef979d301fd03a7"
    );
    // Reproducible: the same inputs give the same answer.
    assert_eq!(grind_intent_secret(&COLD_SEED, &CHAIN, &k), (i, r));
    // The first: a sample of the earlier candidates fails, as all of them must.
    for earlier in (0..i).step_by(4099).chain([i - 1]) {
        assert!(!stamp_passes(&CHAIN, &k, &intent_secret_candidate(&COLD_SEED, &CHAIN, earlier)), "candidate {earlier}");
    }
    // Another chain grinds another secret.
    assert_ne!(grind_intent_secret(&COLD_SEED, &[0x12; 32], &k).1, r);
}

/// The stamp's bit order: 20 leading zero bits are two zero bytes and a third whose high four
/// bits are zero.
#[test]
fn the_stamp_counts_leading_bits_from_the_first_byte() {
    let mut stamp = [0xff; 32];
    stamp[..2].fill(0);
    stamp[2] = 0x0f;
    assert!(starts_with_stamp_zeros(&stamp));
    stamp[2] = 0x10;
    assert!(!starts_with_stamp_zeros(&stamp));
    stamp[2] = 0;
    stamp[1] = 1;
    assert!(!starts_with_stamp_zeros(&stamp));
}

/// A cold seed gives its BLINCS key (the 64-byte keypair seed checked against Python's `blake3`,
/// as above) and, on a chain, the identity of that key.
#[test]
fn a_cold_seed_gives_its_key_and_identity() {
    let mut keypair_seed = [0u8; 64];
    derive(crate::bft::scheme::BLINCS_SEED_CONTEXT, &COLD_SEED, &mut keypair_seed);
    assert_eq!(
        hex::encode(keypair_seed),
        "cf0266b8ac7b022ce33e4ab8969e61f82a63b9a6e64cdce9bc91fba167839f82cae4c39b0f7b8d81fc73c3bfa926315493c05bbb23ed7c59c704f322eb7f3699"
    );
    let cold = ColdSecretKey::from_cold_seed(&COLD_SEED);
    assert_eq!(cold.public_key(), ColdPublicKey::Blincs(*blincs::Signet::from_seed(&keypair_seed).id().as_bytes()));
    let identity = ColdIdentity::derive(&COLD_SEED, &CHAIN, &cold.public_key());
    assert_eq!(identity.cold_key_hash, cold_key_hash(&cold.public_key()));
    assert_eq!(identity.intent_secret, intent_secret_candidate(&COLD_SEED, &CHAIN, identity.intent_counter));
    assert!(stamp_passes(&CHAIN, &identity.cold_key_hash, &identity.intent_secret));
    assert_eq!(identity.intent_commitment, intent_commitment(&identity.intent_secret));
    assert_eq!(identity.identity, identity_of(&CHAIN, &identity.cold_key_hash, &identity.intent_commitment));
    // A kept counter gives the same identity without grinding; one whose candidate fails the
    // stamp gives none.
    let public = cold.public_key();
    assert_eq!(ColdIdentity::from_intent_counter(&COLD_SEED, &CHAIN, &public, identity.intent_counter), Some(identity));
    // Every candidate before the first passing one fails.
    let earlier = identity.intent_counter.checked_sub(1).expect("this seed's first candidate fails");
    assert_eq!(ColdIdentity::from_intent_counter(&COLD_SEED, &CHAIN, &public, earlier), None);
}
