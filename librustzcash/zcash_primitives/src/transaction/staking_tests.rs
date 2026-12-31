//! Tests of the staking actions: random ones through ZIP 248's bundles and digests, and known
//! answers for the bytes, digests and JSON, which a round trip cannot pin.

use super::bytes::{V7AuthBundleBytes, V7EffectBundleBytes, parse_effect};
use super::zip248::{BundleId, BundleVariant, ValuePoolDeltas};
use super::*;
use crate::bft::{
    BondKey, BondSalt, BondSignature, BondTag, FinalizerAddress, PubKeyID,
    hot_key::HotKeyCertificate,
    scheme::{self, ColdPublicKey, ColdSignature, Scheme, TaggedSignature},
    sign_finalizer_reward_conversion,
};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use serde::Serialize;
use std::{boxed::Box, eprintln, string::String, sync::Arc, vec, vec::Vec};
use zcash_protocol::value::MAX_MONEY;

const BOND_KEY: BondKey = BondKey::from_blincs([0x11; 24]);
const BOND_SALT: BondSalt = BondSalt([0x12; 32]);
const BOND_TAG: BondTag = BondTag([0x17; 32]);

/// A bond signature of fixed bytes; encodings do not verify it.
fn bond_sig() -> Option<BondSignature> {
    Some(BondSignature::from_blincs(&[0x13; scheme::BLINCS_BOND_SIGNATURE_BYTES]))
}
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
    let unbond = StakingAction::Unbond { unique_pubkey: BOND_KEY, signature: bond_sig(), spends: SPENDS };
    let withdraw = StakingAction::Withdraw { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, signature: bond_sig(), spends: SPENDS };
    let redelegate = StakingAction::Redelegate { unique_pubkey: BOND_KEY, signature: bond_sig(), from_finalizer: a, to_finalizer: b, spends: SPENDS };
    [
        StakingAction::Create { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, bond_salt: BOND_SALT, tag: BOND_TAG, target_finalizer: a, signature: bond_sig() },
        StakingAction::ConvertFinalizerReward {
            unique_pubkey: BOND_KEY,
            signature: bond_sig(),
            bond_salt: BOND_SALT,
            tag: BOND_TAG,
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
    let unique_pubkey = BondKey::from_blincs(rng.random());
    let bond_salt = BondSalt(rng.random());
    let tag = BondTag(rng.random());
    let spends = TxId::from_bytes(rng.random());
    let signature = random_signature(rng);
    let address = |rng: &mut StdRng| FinalizerAddress { cold_key_hash: rng.random(), intent_secret: rng.random() };
    match rng.random_range(0..6) {
        0 => StakingAction::Create { amount_zats, unique_pubkey, bond_salt, tag, target_finalizer: address(rng), signature },
        1 => StakingAction::Unbond { unique_pubkey, signature, spends },
        2 => StakingAction::Withdraw { amount_zats, unique_pubkey, signature, spends },
        3 => StakingAction::Redelegate { unique_pubkey, signature, from_finalizer: address(rng), to_finalizer: address(rng), spends },
        4 => {
            let scheme_tag = [Scheme::Ed25519, Scheme::MlDsa44Ed25519, Scheme::Blincs][rng.random_range(0..3usize)] as u8;
            let mut bytes = vec![0; Scheme::tagged_signature_len(scheme_tag).unwrap()];
            rng.fill(&mut bytes[..]);
            bytes[0] = scheme_tag;
            StakingAction::ConvertFinalizerReward {
                unique_pubkey,
                signature,
                bond_salt,
                tag,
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

fn random_signature(rng: &mut StdRng) -> Option<BondSignature> {
    let mut bytes = [0; scheme::BLINCS_BOND_SIGNATURE_BYTES];
    rng.fill(&mut bytes[..]);
    Some(BondSignature::from_blincs(&bytes))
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
        signature: action.signature().expect("a bond-signed action here is signed").clone(),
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
            resigned.set_signature(random_signature(&mut rng).unwrap());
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
// digest, and the authorizing payload's digest. The lengths are counted by hand from the fields:
// the wire tag (1), the tagged bond key (25), then Create's salt, detection tag, finalizer address
// and amount (32 + 32 + 48 + 8), Unbond's spent txid (32), Withdraw's amount and txid (8 + 32),
// Redelegate's two addresses and txid (48 + 48 + 32). The digests were recorded from this code.
#[test]
fn kat_staking_bundle_digests() {
    let [create, _, unbond, withdraw, redelegate] = actions();
    for (action, tag, len, digest) in [
        (create, 1, 146, "21cc949eacca0146b1379746e8cbb8b882f2f4c0176f1ada6199a342bf572fa5"),
        (unbond, 6, 58, "94c6dd38d2dec1e9815d576345cff13e907fd7496f08e23d7b1509e885f257ac"),
        (withdraw, 7, 66, "c0fa1d74b2de9e16f809e1c1ebc07fa07e314b2abf7621e55b636b0db40c140d"),
        (redelegate, 8, 154, "b886e410799e4f8b562bb8d9114147a78c611fa9bc2912253f8b487e26781cbb"),
    ] {
        let mut wire = Vec::new();
        action.write_effects(&mut wire).unwrap();
        assert_eq!((wire[0], wire.len()), (tag, len));
        assert_eq!(hex::encode(txid::hash_v7_staking_effects_bytes(&action).as_bytes()), digest);
    }
    assert_eq!(
        hex::encode(txid::hash_v7_staking_auth_bytes(&bond_sig().unwrap()).as_bytes()),
        "8470069b000d3958d8334c45b45732f6443a231ceb828225ff1eff14b6cf5d1c"
    );
}

/// Stands in [`kat_staking_json`]'s table for the conversion's JSON, which is pinned apart.
const CONVERSION_JSON_PINNED_BELOW: &str = "pinned below";

// The JSON of staking actions and roster members, which RPC clients and the GUI read. Each action
// is pinned unsigned, its signature `null`; a signed action's JSON has the signature's bytes as an
// array in its place.
#[test]
fn kat_staking_json() {
    let signed = format!("[{}{}]", BondKey::BLINCS_TAG, ",19".repeat(scheme::BLINCS_BOND_SIGNATURE_BYTES));
    for (action, expected) in actions().iter().zip([
        r#"{"Create":{"amount_zats":1000000,"unique_pubkey":"05111111111111111111111111111111111111111111111111","bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","tag":"1717171717171717171717171717171717171717171717171717171717171717","target_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","signature":null}}"#,
        CONVERSION_JSON_PINNED_BELOW,
        r#"{"Unbond":{"unique_pubkey":"05111111111111111111111111111111111111111111111111","signature":null,"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"Withdraw":{"amount_zats":1000000,"unique_pubkey":"05111111111111111111111111111111111111111111111111","signature":null,"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"Redelegate":{"unique_pubkey":"05111111111111111111111111111111111111111111111111","signature":null,"from_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","to_finalizer":"080808080808080808080808080808080808080808080808080808080808080888888888888888888888888888888888","spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
    ]) {
        if expected == CONVERSION_JSON_PINNED_BELOW {
            // Its hybrid signature is 2,485 bytes, written as a JSON array: pinned by its fields
            // up to the signature, then by the BLAKE3 hash of the whole.
            let json = json(&action.unsigned());
            assert!(json.starts_with(r#"{"ConvertFinalizerReward":{"unique_pubkey":"05111111111111111111111111111111111111111111111111","signature":null,"bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","tag":"1717171717171717171717171717171717171717171717171717171717171717","this_finalizer":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","amount_zats":123456789,"last_conversion":"1414141414141414141414141414141414141414141414141414141414141414","finalizer_signature":[3,"#), "{json}");
            assert_eq!(hex::encode(crate::bft::scheme::hash(json.as_bytes())), "e7eb81364f323096f8b4168df584f487cfa655d0ff91237ca828d2aed195e771");
            continue;
        }
        assert_eq!(json(&action.unsigned()), expected);
        assert_eq!(json(action), expected.replace("null", &signed));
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

/// Each action's effecting data with its bond key's scheme tag set to `tag`.
fn effects_with_key_tag(action: &StakingAction, tag: u8) -> Vec<u8> {
    let mut wire = Vec::new();
    action.write_effects(&mut wire).unwrap();
    // The wire tag, then the tagged bond key.
    assert_eq!(wire[1], BondKey::BLINCS_TAG);
    wire[1] = tag;
    wire
}

/// A staking action whose bond key is tagged with any scheme but the bonds' BLINCS does not read:
/// a finalizer-shaped BLINCS key's tag included.
#[test]
fn staking_action_whose_bond_key_is_not_blincs_is_refused() {
    for action in actions() {
        for tag in [0, Scheme::Ed25519 as u8, Scheme::MlDsa44Ed25519 as u8, Scheme::Blincs as u8, 0xff] {
            let wire = effects_with_key_tag(&action, tag);
            assert!(parse_effect(action.bundle_type(), BundleVariant::DEFAULT, &wire).is_err(), "{:?} tag {tag}", action.kind());
        }
    }
}

#[test]
fn staking_action_whose_bond_key_is_not_blincs_is_refused_control() {
    for action in actions() {
        let wire = effects_with_key_tag(&action, BondKey::BLINCS_TAG);
        let read = parse_effect(action.bundle_type(), BundleVariant::DEFAULT, &wire).unwrap();
        assert_eq!(read, V7EffectBundleBytes::Staking(action.unsigned()));
    }
}

/// Where a creating action's detection tag starts: after the wire tag, the bond key and the salt.
const DETECTION_TAG_AT: usize = 1 + BondKey::BYTES + 32;

/// A creating action whose detection tag is a byte short or long does not read.
#[test]
fn detection_tag_of_another_length_is_refused() {
    let [create, convert, ..] = actions();
    for action in [create, convert] {
        let mut wire = Vec::new();
        action.write_effects(&mut wire).unwrap();
        assert_eq!(wire[DETECTION_TAG_AT..DETECTION_TAG_AT + 32], BOND_TAG.0);
        let mut short = wire.clone();
        short.remove(DETECTION_TAG_AT);
        let mut long = wire.clone();
        long.insert(DETECTION_TAG_AT, 0x17);
        for changed in [short, long] {
            assert!(parse_effect(action.bundle_type(), BundleVariant::DEFAULT, &changed).is_err(), "{:?}", action.kind());
        }
    }
}

#[test]
fn detection_tag_of_another_length_is_refused_control() {
    let [create, convert, ..] = actions();
    for action in [create, convert] {
        let mut wire = Vec::new();
        action.write_effects(&mut wire).unwrap();
        // Any 32 bytes are a tag to consensus.
        wire[DETECTION_TAG_AT..DETECTION_TAG_AT + 32].copy_from_slice(&[0xee; 32]);
        let read = parse_effect(action.bundle_type(), BundleVariant::DEFAULT, &wire).unwrap();
        let V7EffectBundleBytes::Staking(read) = read else { panic!("a staking action") };
        assert_eq!(read.bond_tag(), Some(BondTag([0xee; 32])));
    }
}

/// The authorizing data of a staking bundle: its sighash info, then the signature's bytes.
fn authorization(signature: &[u8]) -> Vec<u8> {
    [&[1, 0][..], signature].concat()
}

/// A staking bundle's authorizing data reads only as a whole tagged BLINCS signature.
#[test]
fn bond_authorization_of_another_scheme_or_length_is_refused() {
    let whole = bond_sig().unwrap();
    let hybrid = scheme::SecretKey::derive(Scheme::MlDsa44Ed25519, &[7; 32], 0).unwrap();
    let hybrid = TaggedSignature::from(&hybrid.sign(crate::bft::BOND_SIGNATURE_CONTEXT, &[0x42; 32]).unwrap());
    let ed25519 = TaggedSignature::ed25519([0x13; 64]);
    for signature in [
        hybrid.as_bytes().to_vec(),
        ed25519.as_bytes().to_vec(),
        whole.as_bytes()[..crate::bft::BOND_SIGNATURE_BYTES - 1].to_vec(),
        [&whole.as_bytes()[..], &[0][..]].concat(),
        Vec::new(),
    ] {
        assert!(super::staking::read_bond_authorization(&authorization(&signature)).is_err(), "{} bytes", signature.len());
    }
    let mut ed25519_tag = *whole.as_bytes();
    ed25519_tag[0] = Scheme::Ed25519 as u8;
    assert!(super::staking::read_bond_authorization(&authorization(&ed25519_tag)).is_err());
}

#[test]
fn bond_authorization_of_another_scheme_or_length_is_refused_control() {
    let whole = bond_sig().unwrap();
    assert_eq!(super::staking::read_bond_authorization(&authorization(whole.as_bytes())).unwrap(), whole);
}

/// The staking signature hash of a transaction of `action` alone.
fn staking_sighash(action: &StakingAction) -> [u8; 32] {
    let tx = transaction(action);
    let context = ::transparent::sighash::TransparentSigningContext::<zcash_protocol::value::Zatoshis>::new(vec![], vec![]);
    let cache = sighash::V7SighashData::from_transaction(&tx, &(), &context).unwrap();
    *cache
        .signature_hash(&sighash::V7SignatureContext::Staking { bundle_type: action.bundle_type() })
        .unwrap()
        .as_ref()
}

/// A bond signature over one transaction's staking sighash does not authorize another
/// transaction's action on the same bond.
#[test]
fn bond_signature_over_another_transaction_is_refused() {
    let key = crate::bft::tests::bond_signing_key([0x21; 32]);
    let [_, _, unbond, ..] = actions();
    let mut unbond = unbond.clone();
    let StakingAction::Unbond { unique_pubkey, .. } = &mut unbond else { unreachable!() };
    *unique_pubkey = key.public_key();
    let signature = key.sign(&staking_sighash(&unbond)).unwrap();
    let StakingAction::Unbond { spends, .. } = &mut unbond else { unreachable!() };
    *spends = TxId::from_bytes([0x15; 32]);
    assert!(!crate::bft::verify_bond_signature(&key.public_key(), &staking_sighash(&unbond), &signature));
}

/// The bond key's signature over a transaction's staking sighash, which excludes the signature
/// itself, verifies on the transaction that carries it.
#[test]
fn bond_signature_over_another_transaction_is_refused_control() {
    let key = crate::bft::tests::bond_signing_key([0x21; 32]);
    let [_, _, unbond, ..] = actions();
    let mut unbond = unbond.clone();
    let StakingAction::Unbond { unique_pubkey, .. } = &mut unbond else { unreachable!() };
    *unique_pubkey = key.public_key();
    let sighash = staking_sighash(&unbond);
    unbond.set_signature(key.sign(&sighash).unwrap());
    let read = Transaction::read(&to_bytes(&transaction(&unbond))[..], BranchId::Crosslink).unwrap();
    let read = read.staking_action().unwrap();
    assert_eq!(staking_sighash(&read), sighash);
    assert!(crate::bft::verify_bond_signature(&read.bond_key().unwrap(), &sighash, read.signature().unwrap()));
}
