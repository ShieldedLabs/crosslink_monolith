//! Known answers for the staking-action encodings the txid, the auth digest and the block
//! commitment hash, recorded from the code as it stands. A round trip stays green under a change
//! made to both directions; these fail on any byte that moves.

use super::*;
use crate::bft::{scheme, sign_finalizer_reward_conversion};
use ed25519_zebra::SigningKey;
use std::{string::String, vec::Vec};

const BOND_KEY: BondKey = BondKey([0x11; 32]);
const BOND_SIG: BondSignature = BondSignature([0x13; 64]);
const BOND_SALT: BondSalt = BondSalt([0x12; 32]);
const SPENDS: TxId = TxId::from_bytes([0x14; 32]);
const AMOUNT: u64 = 1_000_000;
const REWARD: u64 = 123_456_789;

fn finalizer(seed: u8) -> (SigningKey, FinalizerAddress) {
    let key = SigningKey::from([seed; 32]);
    (key, FinalizerAddress::create(&key))
}

/// One action per wire tag, 1 through 8, in tag order.
fn actions() -> [StakingAction; 8] {
    let (_, a) = finalizer(7);
    // An Ed25519 hot key keeps the action short; the signature's scheme is the key's.
    let hot_a = scheme::SecretKey::derive(scheme::Scheme::Ed25519, &[7; 32], 0).unwrap();
    let (_, b) = finalizer(8);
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
            this_finalizer: a.pub_key,
            amount_zats: REWARD,
            finalizer_signature: sign_finalizer_reward_conversion(&hot_a, &[0x15; 32], a.pub_key, &BOND_KEY, REWARD).unwrap(),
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
        (1, 233, "cd3739f2ed82d214726f8d72b86e32c941f77279fce84a400fd91b926456efe1",
            "2e31e5e855a25b42b79980052a856f94e3127d849013c94893d73ac36b330b07"),
        (2, 97, "c7d5869270557e31000d005de5d38574eb55fc80c47710fd4a4727da743f14d2",
            "bd8e7750c523ef566857650c7b7a6b142d909cd675f79e8630ae8052a71d7bdb"),
        (3, 105, "1abbcd65116cfb405531e3324b29cb9d79594907518241caf55b8ad50ac5fea6",
            "f61b41294033e557842eca9ba2737d36ed9a6e5bfa008d688bb85b778f342160"),
        (4, 289, "fdca44a86b439f0e4bf47ffe97360c41470a5e96453bdb133e0714d3a8045543",
            "577df866f7a15e5300dbf95c3f9d88e855a8aaeedefc555c6cce10383cdd050d"),
        (5, 234, "d45079adc28f9bf669b73fd59b7f54fa1c5e9e3ecc6ae7419da28fe4bf61dc1e",
            "867b5df68a68de078902aec266d41f3e38dabacb6b915183deba913d1c224290"),
        (6, 129, "afcb31fc5abafac50d50827d586939aba8db24d6eb519a3d24e48afc394106f2",
            "58f88f87565abfada8f1e19df00acf4cc3c464b8856d0bd5848f996a3f4ab114"),
        (7, 137, "c7e7d6c5b4895f513ea2dbac62b804bdd3f8af0ace1ab4cad066b429e2926a74",
            "0e0e227e77e76007bb957c3f1653c6a0a38e16105fd4dcc7092d5bd07957741f"),
        (8, 321, "36d83f426a31d856fd88e6e5deaabf596f5aeb3fc95f6ea1a49bb0aa795e5e19",
            "d1d34ff52a7179a84977db253cf58c260304e6690129b93b5a0ecfa5063477b4"),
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
    let hot = SecretKey::derive(Scheme::Ed25519, &[0x22; 32], 1).expect("an Ed25519 key derives").public_key();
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
    assert_eq!(wire.len(), 1 + 6812);
    assert_eq!(hex::encode(action.tree_hash().as_bytes()), "380514919342834f198d4841bc7b42641a365ecb016936160be5e19a23dc6426");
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
        (Some(create.clone()), "c74e22f33fb139fe95dd1aa242d137610124941584023ed68ccb07eb4663a7f5",
            "09a665c1c8d35e40a5fbe199aab82965b47149816034b8e19aba6b15049d178e",
            "07000080feffffff5b16a5370000000005000000000000000000011111111111111111111111111111111111111111111111111111111111111111131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131313131212121212121212121212121212121212121212121212121212121212121212ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c24c83b82f891b10281374eae19a79dfe272ebf05f8095f3e0aa597da885c9b427b44d4188c713109f191bf7a82c995a60e2bd313d7e87099b438873b25ed0a0b40420f0000000000"),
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

// K11: the JSON of staking actions and roster members, which RPC clients and the GUI read.
#[test]
fn kat_staking_json() {
    for (action, expected) in actions().iter().zip([
        r#"{"CreateNewDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","target_finalizer":"zfinv16kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iwkyDuC-JGxAoE3Tq4Zp53-Jy6_BfgJXz4KpZfaiFybQntE1BiMcTEJ8ZG_eoLJlaYOK9MT1-hwmbQ4hzsl7QoL","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19]}}"#,
        r#"{"BeginDelegationUnbonding":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":null}}"#,
        r#"{"WithdrawDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":null}}"#,
        r#"{"RetargetDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"from_finalizer":"zfinv16kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iwkyDuC-JGxAoE3Tq4Zp53-Jy6_BfgJXz4KpZfaiFybQntE1BiMcTEJ8ZG_eoLJlaYOK9MT1-hwmbQ4hzsl7QoL","to_finalizer":"zfinv1E5j2LG0aRXxRumpLXz29L2n8qTIWIY3ImX5Ba9F9k8quK3-XpX3mDNjLGSus5OjhEgsLo0q_7HEDqUhW65mnJr9n0JcIRuVtjSo893dfBBekEvGjSqHnRJoKSmF5L1QB","spends":null}}"#,
        r#"{"ConvertFinalizerRewardToDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"bond_salt":"1212121212121212121212121212121212121212121212121212121212121212","this_finalizer":"2cd2461469ea1e42927bbebeae764795f9c52e137b50f5be0a529ce2636c4aea","amount_zats":123456789,"finalizer_signature":[1,249,131,85,56,161,105,244,101,141,176,149,7,10,100,228,46,229,139,140,9,69,168,187,109,45,24,160,157,173,50,73,188,228,223,24,252,64,94,52,148,152,211,34,112,102,147,37,123,65,110,255,19,27,242,64,40,68,148,43,12,36,105,220,0]}}"#,
        r#"{"BeginDelegationUnbonding":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"WithdrawDelegationBond":{"amount_zats":1000000,"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
        r#"{"RetargetDelegationBond":{"unique_pubkey":"1111111111111111111111111111111111111111111111111111111111111111","signature":[19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19,19],"from_finalizer":"zfinv16kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iwkyDuC-JGxAoE3Tq4Zp53-Jy6_BfgJXz4KpZfaiFybQntE1BiMcTEJ8ZG_eoLJlaYOK9MT1-hwmbQ4hzsl7QoL","to_finalizer":"zfinv1E5j2LG0aRXxRumpLXz29L2n8qTIWIY3ImX5Ba9F9k8quK3-XpX3mDNjLGSus5OjhEgsLo0q_7HEDqUhW65mnJr9n0JcIRuVtjSo893dfBBekEvGjSqHnRJoKSmF5L1QB","spends":"1414141414141414141414141414141414141414141414141414141414141414"}}"#,
    ]) {
        assert_eq!(json(action), expected);
    }

    let (_, address) = finalizer(7);
    let member = |txids, finalizer_address| RosterMember { pub_key: address.pub_key, voting_power: AMOUNT, txids, finalizer_address, hot_key: None };
    let stake = StakeTxId { txid: TxId::from_bytes([0x15; 32]), zats: AMOUNT };
    assert_eq!(json(&member(vec![], None)), r#"{"pub_key":"2cd2461469ea1e42927bbebeae764795f9c52e137b50f5be0a529ce2636c4aea","voting_power":1000000,"txids":[],"finalizer_address":null}"#);
    assert_eq!(json(&member(vec![stake.clone()], None)), r#"{"pub_key":"2cd2461469ea1e42927bbebeae764795f9c52e137b50f5be0a529ce2636c4aea","voting_power":1000000,"txids":[{"txid":"1515151515151515151515151515151515151515151515151515151515151515","zats":1000000}],"finalizer_address":null}"#);
    assert_eq!(json(&member(vec![stake.clone()], Some(address))), r#"{"pub_key":"2cd2461469ea1e42927bbebeae764795f9c52e137b50f5be0a529ce2636c4aea","voting_power":1000000,"txids":[{"txid":"1515151515151515151515151515151515151515151515151515151515151515","zats":1000000}],"finalizer_address":"zfinv16kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iwkyDuC-JGxAoE3Tq4Zp53-Jy6_BfgJXz4KpZfaiFybQntE1BiMcTEJ8ZG_eoLJlaYOK9MT1-hwmbQ4hzsl7QoL"}"#);
}

// The roster record codec, which persists rosters across restarts.
#[test]
fn kat_roster_member_bytes() {
    let (_, address) = finalizer(7);
    let member = RosterMember { pub_key: address.pub_key, voting_power: AMOUNT, txids: vec![StakeTxId { txid: TxId::from_bytes([0x15; 32]), zats: AMOUNT }], finalizer_address: Some(address), hot_key: None };
    let mut bytes = Vec::new();
    member.write_to_vec(&mut bytes);
    assert_eq!(hex::encode(&bytes), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c40420f00000000000100000000000000151515151515151515151515151515151515151515151515151515151515151540420f00000000000124c83b82f891b10281374eae19a79dfe272ebf05f8095f3e0aa597da885c9b427b44d4188c713109f191bf7a82c995a60e2bd313d7e87099b438873b25ed0a0b");
    assert_eq!(RosterMember::read_from(&mut &bytes[..]).expect("parses"), member);
}
