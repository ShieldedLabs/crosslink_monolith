//! Known answers for the staking-action encodings the txid, the auth digest and the block
//! commitment hash, recorded from the code as it stands. A round trip stays green under a change
//! made to both directions; these fail on any byte that moves.

use super::*;
use crate::bft::{scheme, sign_finalizer_reward_conversion};
use std::{string::String, vec::Vec};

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

/// One action per wire tag, 1 through 8, in tag order.
fn actions() -> [StakingAction; 8] {
    let a = finalizer(7);
    // A hybrid hot key, the only scheme a hot key may be; it signs deterministically.
    let hot_a = scheme::SecretKey::derive(scheme::Scheme::MlDsa44Ed25519, &[7; 32], 0).unwrap();
    let b = finalizer(8);
    let unbond = |spends| StakingAction::BeginDelegationUnbonding { unique_pubkey: BOND_KEY, signature: BOND_SIG, spends };
    let withdraw = |spends| StakingAction::WithdrawDelegationBond { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, signature: BOND_SIG, spends };
    let retarget = |spends| StakingAction::RetargetDelegationBond { unique_pubkey: BOND_KEY, signature: BOND_SIG, from_finalizer: a, to_finalizer: b, spends };
    [
        StakingAction::CreateNewDelegationBond { amount_zats: AMOUNT, unique_pubkey: BOND_KEY, bond_salt: BOND_SALT, target_finalizer: a, signature: BOND_SIG },
        unbond(None),
        withdraw(None),
        retarget(None),
        StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey: BOND_KEY,
            signature: BOND_SIG,
            bond_salt: BOND_SALT,
            this_finalizer: a.identity(&CHAIN),
            amount_zats: REWARD,
            finalizer_signature: sign_finalizer_reward_conversion(&hot_a, &[0x15; 32], a.identity(&CHAIN), &BOND_KEY, REWARD).unwrap(),
        },
        unbond(Some(SPENDS)),
        withdraw(Some(SPENDS)),
        retarget(Some(SPENDS)),
    ]
}

fn tx(version: TxVersion, branch: BranchId, staking_action: Option<StakingAction>) -> Transaction {
    TransactionData::<Authorized>::from_parts(version, branch, 0, BlockHeight::from_u32(5), None, None, None, None, staking_action)
        .freeze()
        .expect("an empty transaction freezes")
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("serializes")
}

// K6: an action's leaf hash. The txid hashes the unsigned form and the auth digest the signed one,
// so a change to either moves txids, sighashes and block commitments.
#[test]
fn kat_staking_action_tree_hashes() {
    let expected: [(u8, usize, &str, &str); 8] = [
        (1, 185, "3ff73b67ccfca052e51023a9b48041cdc0cf6bfeccdb7d727a9b3bc0e94958a7",
            "60e7edeb53eebc7ea0a55181fc0be405dae795928098f71eec7fb8ee7fe1dd7d"),
        (2, 97, "c7d5869270557e31000d005de5d38574eb55fc80c47710fd4a4727da743f14d2",
            "bd8e7750c523ef566857650c7b7a6b142d909cd675f79e8630ae8052a71d7bdb"),
        (3, 105, "1abbcd65116cfb405531e3324b29cb9d79594907518241caf55b8ad50ac5fea6",
            "f61b41294033e557842eca9ba2737d36ed9a6e5bfa008d688bb85b778f342160"),
        (4, 193, "ed13c6000e5c20192659a87a316cd86eaf4534c5d3ae1345d7d786ba3e65b3b1",
            "bd8610e5b4b366191087a959804a6f68d55bbcc541f9b17d91175c21f45da328"),
        (5, 2654, "ef3f96757f73fbe2a5dc13a91ccd45193e78832f1ea43b3defbb3598e2f8922e",
            "ada6a246cf7e2c81e84c9b2396b93cfc2d5d7837e7c694650377b03200c51b01"),
        (6, 129, "afcb31fc5abafac50d50827d586939aba8db24d6eb519a3d24e48afc394106f2",
            "58f88f87565abfada8f1e19df00acf4cc3c464b8856d0bd5848f996a3f4ab114"),
        (7, 137, "c7e7d6c5b4895f513ea2dbac62b804bdd3f8af0ace1ab4cad066b429e2926a74",
            "0e0e227e77e76007bb957c3f1653c6a0a38e16105fd4dcc7092d5bd07957741f"),
        (8, 225, "fc3b717916d4e0008dfe6c187af1bec69dc5ca0b612f1bea993a01add21c29ea",
            "53e4e780f85af6fe4388c2922c4cf629ff8d375e89ffece54b5bf5b4731e1489"),
    ];
    for (action, (tag, len, signed, unsigned)) in actions().iter().zip(expected) {
        let mut wire = Vec::new();
        StakingAction::write(&Some(action.clone()), &mut wire).expect("writing to a Vec never fails");
        assert_eq!(action.wire_tag(), tag);
        assert_eq!(wire[0], tag);
        assert_eq!(wire.len(), len);
        assert_eq!(hex::encode(action.tree_hash().as_bytes()), signed);
        assert_eq!(hex::encode(action.unsigned().tree_hash().as_bytes()), unsigned);
        assert_eq!(StakingAction::read(&wire[..]).expect("parses"), Some(action.clone()));
    }
}

// K6 for tag 9: a hot-key certificate, which carries no bond signature, so its signed and unsigned
// forms hash alike. BLINCS signs with fresh randomness, so the certificate is assembled from fixed
// parts: the leaf hashes bytes, whether or not the cold signature verifies. Recorded from the code.
#[test]
fn kat_publish_hot_key_tree_hash() {
    use crate::bft::{hot_key::HotKeyCertificate, scheme::{ColdPublicKey, ColdSignature, Scheme, SecretKey}};
    let hot = SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x22; 32], 1).expect("a hybrid key derives").public_key();
    let certificate = HotKeyCertificate {
        chain_id: [0x23; 32],
        key_version: 1,
        hot_key: hot,
        cold_key: ColdPublicKey::Blincs([0x21; 48]),
        intent_commitment: [0x25; 32],
        cold_signature: ColdSignature::Blincs(std::boxed::Box::new([0x24; 6656])),
    };
    let action = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
    let mut wire = Vec::new();
    StakingAction::write(&Some(action.clone()), &mut wire).expect("writing to a Vec never fails");
    assert_eq!(action.wire_tag(), PUBLISH_HOT_KEY_TAG);
    assert_eq!(wire[0], 9);
    assert_eq!(wire.len(), 1 + 8124);
    assert_eq!(hex::encode(action.tree_hash().as_bytes()), "cba7e6b74c7822975f00f9c37175803c6ec9e9b55933f9f56c5654a1957ac586");
    assert_eq!(action.unsigned().tree_hash(), action.tree_hash());
    assert_eq!(StakingAction::read(&wire[..]).expect("parses"), Some(action.clone()));
    assert!(!action.is_bond_signed());
}

// K6: the leaf a transaction without a staking action contributes to every auth digest, v5
// coinbases included; changing it rejects every block already on a Crosslink chain.
#[test]
fn kat_empty_crosslink_hash() {
    let empty = blake2b_simd::Params::new().hash_length(32).personal(ZCASH_CROSSLINK_HASH_PERSONALIZATION).hash(&[]);
    assert_eq!(hex::encode(empty.as_bytes()), "bc2fdafb1ca5e12a5b3f817d08697c4cbe7fa8e645eb4d3cebfcb8a261e85a49");
    assert_eq!(<BlockTxCommitmentDigester as TransactionDigest<Authorized>>::digest_crosslink(&BlockTxCommitmentDigester, &None), empty);
    assert_eq!(<TxIdDigester as TransactionDigest<Authorized>>::digest_crosslink(&TxIdDigester, &None), None);
}

// K6: the txid, auth digest and wire bytes of VCrosslink transactions with and without an action;
// txids name bonds, and auth digests feed the block commitment.
#[test]
fn kat_vcrosslink_transaction_digests() {
    let create = actions()[0].clone();
    for (staking_action, expected_txid, expected_auth, expected_bytes) in [
        (Some(create.clone()), "e29465f1069bde9ed20ad5e7b1981061cfcb988e7329568c2c699d0c9feffb65",
            "b70396cbbf902f27344df6ac6b37ba084e2db6ae7dfd53298fd3af525d17f63c",
            "07000080feffffff5b16a537000000000500000000000000000001111111111111111111111111111111111111111111111111111111111111111113131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313121212121212121212121212121212121212121212121212121212121212121207070707070707070707070707070707070707070707070707070707070707078787878787878787878787878787878740420f0000000000"),
        (None, "c51ab551e5b4d58dc750ef7118077e709b824dd3a94bd183b6814ec8b7c30305",
            "d5b876fa0fa74143674e8fe6b343c9d61672c10798bda81addd81ceeacab95fb",
            "07000080feffffff5b16a537000000000500000000000000000000"),
    ] {
        let tx = tx(TxVersion::VCrosslink, BranchId::Nu6_3, staking_action);
        assert_eq!(hex::encode(tx.txid().as_ref()), expected_txid);
        assert_eq!(hex::encode(tx.auth_commitment().as_bytes()), expected_auth);
        let mut bytes = Vec::new();
        tx.write(&mut bytes).expect("writing to a Vec never fails");
        assert_eq!(hex::encode(&bytes), expected_bytes);
    }

    // Signing the action moves the auth digest but not the txid.
    let mut signed = create.clone();
    signed.set_signature(BondSignature([0x5c; 64]));
    let (unsigned_tx, signed_tx) = (tx(TxVersion::VCrosslink, BranchId::Nu6_3, Some(create)), tx(TxVersion::VCrosslink, BranchId::Nu6_3, Some(signed)));
    assert_eq!(unsigned_tx.txid(), signed_tx.txid());
    assert_ne!(unsigned_tx.auth_commitment(), signed_tx.auth_commitment());
}

// K6: a v5 transaction's auth digest carries the empty Crosslink leaf, unlike upstream ZIP 244;
// every v5 coinbase on a Crosslink chain was committed this way.
#[test]
fn kat_v5_transaction_digests() {
    let tx = tx(TxVersion::V5, BranchId::Nu5, None);
    assert_eq!(hex::encode(tx.txid().as_ref()), "f78b8377cf84e160b19365d4688a5a37356515f5fdca6debaafba8e9d2b51b60");
    assert_eq!(hex::encode(tx.auth_commitment().as_bytes()), "9edc2e145c212cb4c335df9630586bb32fd76b359b385549552492607d8df17a");
}

/// Stands in [`kat_staking_json`]'s table for the conversion's JSON, which is pinned apart.
const CONVERSION_JSON_PINNED_BELOW: &str = "pinned below";

// K11: the JSON of staking actions and roster members, which RPC clients and the GUI read.
#[test]
fn kat_staking_json() {
    for (action, expected) in actions().iter().zip([
        r#"{"CreateNewDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","target_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19]}}"#,
        r#"{"BeginDelegationUnbonding":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":null}}"#,
        r#"{"WithdrawDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":null}}"#,
        r#"{"RetargetDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"from_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","to_finalizer":"080808080808080808080808080808080808080808080808080808080808080888888888888888888888888888888888","spends":null}}"#,
        CONVERSION_JSON_PINNED_BELOW,
        r#"{"BeginDelegationUnbonding":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"WithdrawDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"RetargetDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"from_finalizer":"070707070707070707070707070707070707070707070707070707070707070787878787878787878787878787878787","to_finalizer":"080808080808080808080808080808080808080808080808080808080808080888888888888888888888888888888888","spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
    ]) {
        if expected == CONVERSION_JSON_PINNED_BELOW {
            // Its hybrid signature is 2,485 bytes, written as a JSON array: pinned by its fields
            // up to the signature, then by the BLAKE3 hash of the whole.
            let json = json(action);
            assert!(json.starts_with(r#"{"ConvertFinalizerRewardToDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","this_finalizer":"49a2b1a729c0bd34f67b485e0b59058f802ae0b96a0591c49bd781dfa6f8f4d8","amount_zats":123456789,"finalizer_signature":[3,"#), "{json}");
            assert_eq!(hex::encode(crate::bft::scheme::hash(json.as_bytes())), "45ee53e2b00df9cd2763a0c06cd56ebc3d3ff21194ff5b3dbe8f965cfc156cc7");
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
