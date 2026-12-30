use std::time::Instant;

use super::*;
use crate::bft::scheme::tests::cold_key;
use crate::bft::scheme::BLINCS_PUBLIC_KEY_BYTES;

/// The key of the known answers in `pq-fat-pointer/blincs/tests/vote.json`.
const BLINCS_KAT_PUBLIC_KEY: &str = "65d46666a8ad6c70a1c7ce4b5c6b73e449a743113374af6f";
const CHAIN: [u8; 32] = [0x11; 32];
const R: IntentSecret = [0x22; 16];
const COLD_SEED: [u8; 32] = [0x33; 32];

fn kat_cold_key() -> ColdPublicKey {
    let bytes: [u8; BLINCS_PUBLIC_KEY_BYTES] = hex::decode(BLINCS_KAT_PUBLIC_KEY).unwrap().try_into().unwrap();
    ColdPublicKey::Blincs(bytes)
}

/// Known answers computed independently in Python, over the inputs the module documentation gives:
/// K of the KAT key tagged 0x04, `c` of `r` = 0x22 x 16, the identity and the stamp on the chain
/// 0x11 x 32.
#[test]
fn derivations_match_python_blake3() {
    let k = cold_key_hash(&kat_cold_key());
    assert_eq!(hex::encode(k), "7e98300a279e41bbd0df536079bb7ce51eb59b5d7c0a71cca91b0930e548d9b3");
    let c = intent_commitment(&R);
    assert_eq!(hex::encode(c), "e43dffa9c2cc9b5589199b75ef0cdaf89f070354df3119d393ddd6b23e838488");
    assert_eq!(hex::encode(identity_of(&CHAIN, &k, &c)), "a07250659ec14ccb5ef365e136acc606427cd845188c8360e41bef0597d5f0b4");
    assert_eq!(hex::encode(stamp(&CHAIN, &k, &R)), "b401b67e89ba6176fc7bcde92ed39d29829041a6c16c1ee24f40d323e25c549a");
    assert!(!stamp_passes(&CHAIN, &k, &R));
}

/// Grinding takes the first passing candidate, and the seed gives it again. Independent known
/// answer, from a search in Python (the cold seed 0x33 x 32 and the KAT key): the first candidate
/// whose stamp starts with 20 zero bits is `i` = 1,753,091.
#[test]
fn grinding_finds_the_first_passing_intent_secret_and_reproduces_it() {
    let k = cold_key_hash(&kat_cold_key());
    let started = Instant::now();
    let (i, r) = grind_intent_secret(&COLD_SEED, &CHAIN, &k);
    std::eprintln!("ground {} candidates in {:?}", i + 1, started.elapsed());
    assert_eq!(i, 1_753_091);
    assert_eq!(hex::encode(r), "797f84e9747998808604d939e4fdc4fc");
    assert_eq!(r, intent_secret_candidate(&COLD_SEED, &CHAIN, i));
    assert!(stamp_passes(&CHAIN, &k, &r));
    assert_eq!(hex::encode(stamp(&CHAIN, &k, &r)), "0000054ca37c1a255170973a23f17ad42d65a948980621622a7ac4297c3911ca");
    assert_eq!(
        hex::encode(identity_of(&CHAIN, &k, &intent_commitment(&r))),
        "f1f77bbcf78cb9b4aa9b220b846deae987c1112e103e86ee9d5c2f16b739daee"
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

/// A cold seed gives its BLINCS seed (checked against Python, as above) and, on a chain, the
/// identity of its key.
#[test]
fn a_cold_seed_gives_its_key_and_identity() {
    let mut blincs_seed = [0u8; 32];
    derive(crate::bft::scheme::BLINCS_SEED_CONTEXT, &COLD_SEED, &mut blincs_seed);
    assert_eq!(hex::encode(blincs_seed), "cf0266b8ac7b022ce33e4ab8969e61f82a63b9a6e64cdce9bc91fba167839f82");
    let cold = cold_key(COLD_SEED);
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
    let earlier = identity.intent_counter.checked_sub(1).expect("a first candidate passes once in 2^20 seeds");
    assert_eq!(ColdIdentity::from_intent_counter(&COLD_SEED, &CHAIN, &public, earlier), None);
}
