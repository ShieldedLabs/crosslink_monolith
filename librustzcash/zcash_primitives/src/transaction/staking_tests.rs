//! Tests of the staking actions: random ones through ZIP 248's bundles and digests, and known
//! answers for the bytes, digests and JSON, which a round trip cannot pin.

use super::bytes::{V7AuthBundleBytes, V7EffectBundleBytes};
use super::zip248::{BundleId, BundleVariant, ValuePoolDeltas};
use super::*;
use crate::bft::{
    BondKey, BondSalt, BondSignature, FinalizerAddress, PubKeyID,
    hot_key::HotKeyCertificate,
    scheme::{self, ColdPublicKey, ColdSignature, Scheme, TaggedSignature},
    sign_finalizer_reward_conversion,
};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use serde::Serialize;
use std::{boxed::Box, eprintln, string::String, sync::Arc, vec, vec::Vec};
use zcash_protocol::value::MAX_MONEY;

const BOND_KEY: BondKey = BondKey([0x11; 32]);
const BOND_SIG: BondSignature = BondSignature([0x13; 64]);
const BOND_SALT: BondSalt = BondSalt([0x12; 32]);
const SPENDS: TxId = TxId::from_bytes([0x14; 32]);
const AMOUNT: u64 = 1_000_000;
const REWARD: u64 = 123_456_789;

/// The chain the identities below are derived on.
const CHAIN: [u8; 32] = [0x16; 32];

/// A finalizer address from fixed bytes; encodings do not check its stamp.
fn finalizer(seed: u8) -> FinalizerAddress {
    FinalizerAddress { cold_key_hash: [seed; 32], intent_secret: [seed ^ 0x80; 16] }
}

/// One action per wire tag, in tag order.
fn actions() -> [StakingAction; 5] {
    let a = finalizer(7);
    // A hybrid hot key in every build: the encodings pinned here read the scheme from the tag.
    let hot_a = scheme::SecretKey::derive(scheme::Scheme::MlDsa44Ed25519, &[7; 32], 0).unwrap();
    let b = finalizer(8);
    let unbond = StakingAction::Unbond { unique_pubkey: BOND_KEY, signature: BOND_SIG, spends: SPENDS };
    let withdraw = StakingAction::Withdraw { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, signature: BOND_SIG, spends: SPENDS };
    let redelegate = StakingAction::Redelegate { unique_pubkey: BOND_KEY, signature: BOND_SIG, from_finalizer: a, to_finalizer: b, spends: SPENDS };
    [
        StakingAction::Create { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, bond_salt: BOND_SALT, target_finalizer: a, signature: BOND_SIG },
        StakingAction::ConvertFinalizerReward {
            unique_pubkey: BOND_KEY,
            signature: BOND_SIG,
            bond_salt: BOND_SALT,
            this_finalizer: a.identity(&CHAIN),
            amount_zats: REWARD,
            last_conversion: SPENDS,
            finalizer_signature: sign_finalizer_reward_conversion(&hot_a, &[0x15; 32], a.identity(&CHAIN), &BOND_KEY, REWARD, SPENDS).unwrap(),
        },
        unbond,
        withdraw,
        redelegate,
    ]
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("serializes")
}

/// A generator seeded at random, and the seed printed so that a failure can be repeated.
fn random_rng() -> StdRng {
    let seed: u64 = rand::random();
    eprintln!("seed {seed}");
    StdRng::seed_from_u64(seed)
}

/// An action of any kind with random fields and an amount up to `max_zats`, signed if a bond key
/// signs its kind.
fn random_action(rng: &mut StdRng, hot_keys: &[scheme::PublicKey], max_zats: u64) -> StakingAction {
    let amount_zats = rng.random_range(0..=max_zats) >> rng.random_range(0..64);
    let unique_pubkey = BondKey(rng.random());
    let bond_salt = BondSalt(rng.random());
    let spends = TxId::from_bytes(rng.random());
    let signature = random_signature(rng);
    let address = |rng: &mut StdRng| FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
    match rng.random_range(0..6) {
        0 => StakingAction::Create { amount_zats, unique_pubkey, bond_salt, target_finalizer: address(rng), signature },
        1 => StakingAction::Unbond { unique_pubkey, signature, spends },
        2 => StakingAction::Withdraw { amount_zats, unique_pubkey, signature, spends },
        3 => StakingAction::Redelegate { unique_pubkey, signature, from_finalizer: address(rng), to_finalizer: address(rng), spends },
        4 => {
            let tag = [Scheme::Ed25519, Scheme::MlDsa44Ed25519, Scheme::Blincs][rng.random_range(0..3usize)] as u8;
            let mut bytes = vec![0; Scheme::tagged_signature_len(tag).unwrap()];
            rng.fill(&mut bytes[..]);
            bytes[0] = tag;
            StakingAction::ConvertFinalizerReward {
                unique_pubkey,
                signature,
                bond_salt,
                this_finalizer: PubKeyID(rng.random()),
                amount_zats,
                last_conversion: spends,
                finalizer_signature: TaggedSignature::from_bytes(&bytes).unwrap(),
            }
        }
        _ => {
            let mut cold_signature = Box::new([0; scheme::BLINCS_SIGNATURE_BYTES]);
            rng.fill(&mut cold_signature[..]);
            let mut cold_key = [0; scheme::BLINCS_PUBLIC_KEY_BYTES];
            rng.fill(&mut cold_key[..]);
            StakingAction::PublishHotKey(Arc::new(HotKeyCertificate {
                chain_id: rng.random(),
                key_version: rng.random(),
                hot_key: hot_keys[rng.random_range(0..hot_keys.len())].clone(),
                cold_key: ColdPublicKey::Blincs(cold_key),
                intent_commitment: rng.random(),
                cold_signature: ColdSignature::Blincs(cold_signature),
            }))
        }
    }
}

fn random_signature(rng: &mut StdRng) -> BondSignature {
    let mut bytes = [0; 64];
    rng.fill(&mut bytes[..]);
    BondSignature(bytes)
}

fn random_hot_keys(rng: &mut StdRng) -> Vec<scheme::PublicKey> {
    [Scheme::Ed25519, Scheme::MlDsa44Ed25519]
        .map(|scheme| scheme::SecretKey::derive(scheme, &rng.random(), 0).unwrap().public_key())
        .to_vec()
}

/// The bundle that carries `action`, with its signature if a bond key signs it.
fn bundle(action: &StakingAction) -> uninterpreted::Bundle {
    let auth = action.is_bond_signed().then(|| V7AuthBundleBytes::Staking {
        bundle_type: action.bundle_type(),
        signature: action.signature(),
    });
    uninterpreted::Bundle::from_parts(V7EffectBundleBytes::Staking(action.unsigned()), auth).unwrap()
}

fn transaction_data(
    branch: BranchId,
    deltas: Vec<(BundleType, ZatBalance)>,
    bundles: Vec<uninterpreted::Bundle>,
) -> TransactionData<Authorized> {
    let deltas = deltas.into_iter().map(|(ty, value)| (BundleId::new(ty, BundleVariant::DEFAULT), value));
    TransactionData::from_parts_with_value_pool_deltas(
        TxVersion::V7,
        branch,
        0,
        BlockHeight::from_u32(5),
        ValuePoolDeltas::from_entries(deltas).unwrap(),
        None,
        None,
        None,
        None,
        None,
        None,
        bundles.into_iter().map(|bundle| (bundle.id().bundle_type(), bundle)).collect(),
    )
    .unwrap()
}

/// A transaction of `action` alone, its fee whatever balances it.
fn transaction(action: &StakingAction) -> Transaction {
    let mut deltas = action.value_pool_deltas().unwrap();
    let paid_in: Option<ZatBalance> = deltas.iter().map(|&(_, value)| value).sum();
    deltas.push((BundleType::FEE, -paid_in.unwrap()));
    transaction_data(BranchId::Crosslink, deltas, vec![bundle(action)]).freeze().unwrap()
}

fn to_bytes(tx: &Transaction) -> Vec<u8> {
    let mut bytes = Vec::new();
    tx.write(&mut bytes).unwrap();
    bytes
}

/// A transaction's txid and its commitment to its authorizing data.
fn digests(tx: &Transaction) -> (TxId, Vec<u8>) {
    (tx.txid(), tx.auth_commitment(&()).unwrap().as_bytes().to_vec())
}

/// A transaction of a random action reads back as it was written. A new bond signature changes the
/// authorizing-data commitment and leaves the txid. Bytes with a random change are refused, or
/// read as a transaction that writes back to just those bytes and has other digests.
#[test]
fn random_staking_transactions_round_trip_and_every_byte_is_committed_to() {
    let mut rng = random_rng();
    let hot_keys = random_hot_keys(&mut rng);
    let mut reread = 0;
    for _ in 0..4_000 {
        let mut action = random_action(&mut rng, &hot_keys, MAX_MONEY);
        // Nothing here pays for a bond, so one is created empty.
        if let StakingAction::Create { amount_zats, .. } = &mut action {
            *amount_zats = 0;
        }
        let tx = transaction(&action);
        let bytes = to_bytes(&tx);
        let read = Transaction::read(&bytes[..], BranchId::Crosslink).unwrap();
        assert_eq!(read.staking_action().as_ref(), Some(&action));
        assert_eq!(to_bytes(&read), bytes);
        assert_eq!(digests(&read), digests(&tx));

        if action.is_bond_signed() {
            let mut resigned = action.clone();
            resigned.set_signature(random_signature(&mut rng));
            let resigned = transaction(&resigned);
            assert_eq!(resigned.txid(), tx.txid());
            assert_ne!(digests(&resigned).1, digests(&tx).1);
        }

        for _ in 0..8 {
            let mut changed = bytes.clone();
            let at = rng.random_range(0..changed.len());
            match rng.random_range(0..4) {
                0 => changed.truncate(at),
                1 => changed.insert(at, rng.random()),
                2 => changed[at] = rng.random(),
                _ => changed[at] ^= 1 << rng.random_range(0..8),
            }
            let mut rest = &changed[..];
            let Ok(other) = Transaction::read(&mut rest, BranchId::Crosslink) else {
                continue;
            };
            let consumed = &changed[..changed.len() - rest.len()];
            assert_eq!(to_bytes(&other), consumed);
            if consumed != &bytes[..] {
                // No digest is defined for the authorizing data of a bundle of an unknown type.
                if let Ok(auth) = other.auth_commitment(&()) {
                    assert_ne!((other.txid(), auth.as_bytes().to_vec()), digests(&tx));
                }
                reread += 1;
            }
        }
    }
    assert!(reread > 1_000, "only {reread} changed transactions still read as one");
}

/// The staking rules accept a random action beside exactly the deltas it moves, and name the fault
/// of a transaction with one.
#[test]
fn random_staking_faults_break_the_rule_they_should() {
    let mut rng = random_rng();
    let hot_keys = random_hot_keys(&mut rng);
    for _ in 0..20_000 {
        let action = random_action(&mut rng, &hot_keys, MAX_MONEY);
        let expected = action.value_pool_deltas().unwrap();
        let check = |branch, deltas, bundles| transaction_data(branch, deltas, bundles).check_v7_staking_rules();
        let own = || vec![bundle(&action)];

        check(BranchId::Crosslink, expected.clone(), own()).unwrap();
        assert!(matches!(
            check(BranchId::Nu8, expected.clone(), own()),
            Err(V7ConsensusError::UnregisteredBundleType { bundle_type }) if bundle_type == action.bundle_type()
        ));

        let ty = BundleType::STAKING[rng.random_range(0..BundleType::STAKING.len())];
        let wrong = ZatBalance::from_i64(rng.random_range(-(MAX_MONEY as i64)..=MAX_MONEY as i64) >> rng.random_range(0..64)).unwrap();
        let right = expected.iter().find(|(t, _)| *t == ty).map_or(ZatBalance::zero(), |&(_, value)| value);
        if wrong != right {
            let mut deltas = expected.clone();
            deltas.retain(|(t, _)| *t != ty);
            deltas.push((ty, wrong));
            assert!(matches!(
                check(BranchId::Crosslink, deltas, own()),
                Err(V7ConsensusError::StakingValueMismatch { bundle_type, expected, actual })
                    if bundle_type == ty && expected == right && actual == wrong
            ));
        }

        let second = random_action(&mut rng, &hot_keys, MAX_MONEY);
        if second.bundle_type() != action.bundle_type() {
            assert!(matches!(
                check(BranchId::Crosslink, expected.clone(), vec![bundle(&action), bundle(&second)]),
                Err(V7ConsensusError::MultipleStakingBundles)
            ));
        }

        let mut excessive = action.clone();
        if let StakingAction::Create { amount_zats, .. }
        | StakingAction::Withdraw { amount_zats, .. }
        | StakingAction::ConvertFinalizerReward { amount_zats, .. } = &mut excessive
        {
            *amount_zats = rng.random_range(MAX_MONEY + 1..=u64::MAX);
            assert!(matches!(
                check(BranchId::Crosslink, expected, vec![bundle(&excessive)]),
                Err(V7ConsensusError::StakingAmountOutOfRange)
            ));
        }
    }
}

// The effecting payloads of the four actions whose fields are all fixed-size, by length and
// digest, and the authorizing payload's digest. Computed apart from this code, with Python's
// `hashlib.blake2b` over the fields in their documented order.
#[test]
fn kat_staking_bundle_digests() {
    let [create, _, unbond, withdraw, redelegate] = actions();
    for (action, tag, len, digest) in [
        (create, 1, 121, "3e0c0dfe72b1021115ccc356bd9e9142be4712cca031fa789d65f8e9ede91959"),
        (unbond, 6, 65, "466bfe5c1bc07b0e7792bbe76354647e7fae83170e4dd945284730678eb4adfc"),
        (withdraw, 7, 73, "4b473be80a822bd81d81a2173471cfb675dc55ed4c1f02343ee109b3c2e13f29"),
        (redelegate, 8, 161, "59f2d35f31a4577c5be3146a47957efd282b1121cf73d3a1900800781cf8f3d3"),
    ] {
        let mut wire = Vec::new();
        action.write_effects(&mut wire).unwrap();
        assert_eq!((wire[0], wire.len()), (tag, len));
        assert_eq!(hex::encode(txid::hash_v7_staking_effects_bytes(&action).as_bytes()), digest);
    }
    assert_eq!(
        hex::encode(txid::hash_v7_staking_auth_bytes(&BOND_SIG).as_bytes()),
        "61c20d5a4edc23f108bd41b9bebf4fb6a4f28b987c2a1d1583919d67869660dc"
    );
}

/// Stands in [`kat_staking_json`]'s table for the conversion's JSON, which is pinned apart.
const CONVERSION_JSON_PINNED_BELOW: &str = "pinned below";

// The JSON of staking actions and roster members, which RPC clients and the GUI read.
#[test]
fn kat_staking_json() {
    for (action, expected) in actions().iter().zip([
        r#"{"Create":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","target_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19]}}"#,
        CONVERSION_JSON_PINNED_BELOW,
        r#"{"Unbond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"Withdraw":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"Redelegate":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"from_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","to_finalizer":"080808080808080808080808080808080808080808080808080808080808080888888888888888888888888888888888","spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
    ]) {
        if expected == CONVERSION_JSON_PINNED_BELOW {
            // Its hybrid signature is 2,485 bytes, written as a JSON array: pinned by its fields
            // up to the signature, then by the BLAKE3 hash of the whole.
            let json = json(action);
            assert!(json.starts_with(r#"{"ConvertFinalizerReward":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","this_finalizer":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","amount_zats":123456789,"last_conversion":"1414141414141414141414141414141414141414141414141414141414141414","finalizer_signature":[3,"#), "{json}");
            assert_eq!(hex::encode(crate::bft::scheme::hash(json.as_bytes())), "6f004c2e2d1c8da36f3146717e84d0e0166e2e296db132c0103ced9cce7af7b5");
            continue;
        }
        assert_eq!(json(action), expected);
    }

    let address = finalizer(7);
    let member = |txids, finalizer_address| RosterMember { pub_key: address.identity(&CHAIN), voting_power: AMOUNT, txids, finalizer_address, hot_key: None };
    let stake = StakeTxId { txid: TxId::from_bytes([0x15; 32]), zats: AMOUNT };
    assert_eq!(json(&member(vec![], None)), r#"{"pub_key":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","voting_power":1000000,"txids":[],"finalizer_address":null}"#);
    assert_eq!(json(&member(vec![stake.clone()], None)), r#"{"pub_key":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","voting_power":1000000,"txids":[{"txid":"1515151515151515151515151515151515151515151515151515151515151515","zats":1000000}],"finalizer_address":null}"#);
    assert_eq!(json(&member(vec![stake.clone()], Some(address))), r#"{"pub_key":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","voting_power":1000000,"txids":[{"txid":"1515151515151515151515151515151515151515151515151515151515151515","zats":1000000}],"finalizer_address":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787"}"#);
}

// The roster record codec, which persists rosters across restarts.
#[test]
fn kat_roster_member_bytes() {
    let address = finalizer(7);
    let member = RosterMember { pub_key: address.identity(&CHAIN), voting_power: AMOUNT, txids: vec![StakeTxId { txid: TxId::from_bytes([0x15; 32]), zats: AMOUNT }], finalizer_address: Some(address), hot_key: None };
    let mut bytes = Vec::new();
    member.write_to_vec(&mut bytes);
    assert_eq!(hex::encode(&bytes), "d8f4f8a6df81d79bc491056ab9e02a808f05590b5e487bf634bdc029a7b1a24940420f00000000000100000000000000151515151515151515151515151515151515151515151515151515151515151540420f000000000001070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787");
    assert_eq!(RosterMember::read_from(&mut &bytes[..]).expect("parses"), member);
}
