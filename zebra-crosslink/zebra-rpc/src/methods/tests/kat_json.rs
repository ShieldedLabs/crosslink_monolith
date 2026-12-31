//! Known-answer tests for the JSON the Crosslink RPCs return. Wallets, the GUI and test kits
//! parse these strings, so each was recorded from the code as it stands, and a change to any of
//! them, however it is made, fails here first.

use zcash_primitives::bft::{
    BftHeight64, TFCHash, Certificate, ConflictingQuorum, FatPointerToTFC,
    FinalizerRecencyStatus, PubKeyID, ScanBond, TFLRecencyStatus,
};
use zcash_primitives::transaction::{StakeTxId, TxId};
use zebra_chain::amount::Amount;
use zebra_state::crosslink::TFLBlockFinality;

use crate::methods::{types::zec::Zec, GetBondInfoResponse, GetFinalizerRewardBalanceResponse, TFLRecencyStatusResponse, TFLRosterMember, TFLStakerZec};

/// A mainnet finalizer address's text form (`zcash_primitives::bft::address`'s known answer). JSON
/// carries the text the RPC wrote; it does not decode it.
const ADDRESS_TEXT: &str = "zfin1qflfsvq2y70yrw7smafkq7dm0nj3advmt47q5uwv4ydsjv89frvmx7tlsn5hg7vcszrqfkfeun7uflqd2cms6";

/// A 2-signer pointer with fixed placeholder signatures at positions 0 and 1; JSON does not check
/// them.
fn kat_fat_pointer() -> FatPointerToTFC {
    let signed = [
        (0, zcash_primitives::bft::scheme::TaggedSignature::ed25519([0xaa; 64])),
        (1, zcash_primitives::bft::scheme::TaggedSignature::ed25519([0xbb; 64])),
    ];
    FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, Certificate::from_signers(signed).unwrap())
}

/// `getbondinfo` for each status code the state sends: 0 active, 1 unbonding. Callers branch on
/// the number.
#[test]
fn kat_json_get_bond_info() {
    let json = |status| serde_json::to_string(&GetBondInfoResponse::new(1_000_000_000, status, 1234)).unwrap();
    assert_eq!(json(0), r#"{"amount":1000000000,"status":0,"last_action_height":1234}"#);
    assert_eq!(json(1), r#"{"amount":1000000000,"status":1,"last_action_height":1234}"#);
}

/// `getfinalizerrewardbalance`, after a conversion and before the first. The txid is reversed hex,
/// as every RPC shows one, and a finalizer with no conversion has zeros.
#[test]
fn kat_json_get_finalizer_reward_balance() {
    let json = |last_conversion| serde_json::to_string(&GetFinalizerRewardBalanceResponse::new(123_456_789, last_conversion)).unwrap();
    assert_eq!(json(TxId::from_bytes(std::array::from_fn(|i| i as u8))), r#"{"balance":123456789,"last_conversion":"1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100"}"#);
    assert_eq!(json(TxId::NULL), r#"{"balance":123456789,"last_conversion":"0000000000000000000000000000000000000000000000000000000000000000"}"#);
}

/// `get_tfl_roster_zec`: a two-element array of the key in reversed hex, as every RPC shows a key,
/// and the stake as a ZEC float.
#[test]
fn kat_json_tfl_staker_zec() {
    let staker = TFLStakerZec(PubKeyID(std::array::from_fn(|i| i as u8)), Zec::from(Amount::try_from(1_000_000_000u64).unwrap()));
    assert_eq!(serde_json::to_string(&staker).unwrap(), r#"["1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100",10.0]"#);
}

/// `get_tfl_roster_zats` and `get_tfl_roster_with_addresses`: one member without and one with a
/// finalizer address, in its network's text form. Identities and txids are reversed hex.
#[test]
fn kat_json_roster_members() {
    let roster = vec![
        TFLRosterMember {
            pub_key: PubKeyID(std::array::from_fn(|i| i as u8)),
            voting_power: 1_000_000_000,
            txids: vec![StakeTxId { txid: TxId::from_bytes(std::array::from_fn(|i| 0x20 + i as u8)), zats: 1_000_000_000 }],
            finalizer_address: None,
        },
        TFLRosterMember {
            pub_key: PubKeyID([0x2d; 32]),
            voting_power: 500_000_000,
            txids: Vec::new(),
            finalizer_address: Some(ADDRESS_TEXT.to_string()),
        },
    ];
    assert_eq!(serde_json::to_string(&roster).unwrap(), r#"[{"pub_key":"1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100","voting_power":1000000000,"txids":[{"txid":"3f3e3d3c3b3a393837363534333231302f2e2d2c2b2a29282726252423222120","zats":1000000000}],"finalizer_address":null},{"pub_key":"2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d","voting_power":500000000,"txids":[],"finalizer_address":"zfin1qflfsvq2y70yrw7smafkq7dm0nj3advmt47q5uwv4ydsjv89frvmx7tlsn5hg7vcszrqfkfeun7uflqd2cms6"}]"#);
}

/// `get_tfl_fat_pointer_to_bft_chain_tip`, null and 2-signer: the template as a byte array and
/// each signer's key as a reversed-hex string.
#[test]
fn kat_json_fat_pointer() {
    assert_eq!(serde_json::to_string(&FatPointerToTFC::null()).unwrap(), r#"{"vote_for_block_without_finalizer_public_key":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"certificate":{"signers":"00000000000000000000000000000000","signatures":[]}}"#);
    assert_eq!(serde_json::to_string(&kat_fat_pointer()).unwrap(), r#"{"vote_for_block_without_finalizer_public_key":[90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,90,9,0,0,0,0,0,0,0,2,0,0,128],"certificate":{"signers":"03000000000000000000000000000000","signatures":[[1,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170,170],[1,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187,187]]}}"#);
}

/// `get_tfl_block_finality_from_hash` and `get_tfl_tx_finality_from_hash`: the variant name as a
/// string.
#[test]
fn kat_json_tfl_block_finality() {
    let json = |finality| serde_json::to_string(&finality).unwrap();
    assert_eq!(json(TFLBlockFinality::NotYetFinalized), r#""NotYetFinalized""#);
    assert_eq!(json(TFLBlockFinality::Finalized), r#""Finalized""#);
    assert_eq!(json(TFLBlockFinality::CantBeFinalized), r#""CantBeFinalized""#);
}

/// `get_tfl_recency_status` with one finalizer, which is keyed by its reversed-hex public key,
/// and one conflicting quorum. `finalizer_addresses`, last, maps that identity to its address text
/// or to null; every other field is the snapshot's own.
#[test]
fn kat_json_tfl_recency_status() {
    let status = TFLRecencyStatus {
        now_utc: 1_700_000_000,
        my_height: BftHeight64(42),
        my_round: 1,
        my_step: 2,
        my_locked_round: -1,
        my_valid_round: 0,
        finalizer_statuses: vec![(
            PubKeyID([0x01; 32]),
            FinalizerRecencyStatus {
                no_yes_votes_in_my_height: [[1, 2], [3, 4]],
                highest_round_vote: 1,
                last_seen_new_info_utc: 1_699_999_999,
                last_direct_connection_utc: Some(1_699_999_998),
            },
        )],
        parked_decision_height: Some(BftHeight64(41)),
        bft_restores: 1,
        tenderlink_held: false,
        conflicting_quorums: 1,
        conflicts: vec![ConflictingQuorum {
            height: BftHeight64(9),
            stored: TFCHash([0x22; 32]),
            other: TFCHash([0x33; 32]),
            seen_as: "a fetched decision is for".to_string(),
            other_signers: vec![PubKeyID([0x44; 32])],
        }],
    };
    let address = ADDRESS_TEXT.to_string();
    let response = |address| TFLRecencyStatusResponse {
        status: status.clone(),
        finalizer_addresses: [(PubKeyID([0x01; 32]), address)].into_iter().collect(),
    };
    assert_eq!(serde_json::to_string(&response(Some(address))).unwrap(), r#"{"now_utc":1700000000,"my_height":42,"my_round":1,"my_step":2,"my_locked_round":-1,"my_valid_round":0,"finalizer_statuses":[["0101010101010101010101010101010101010101010101010101010101010101",{"no_yes_votes_in_my_height":[[1,2],[3,4]],"highest_round_vote":1,"last_seen_new_info_utc":1699999999,"last_direct_connection_utc":1699999998}]],"parked_decision_height":41,"bft_restores":1,"tenderlink_held":false,"conflicting_quorums":1,"conflicts":[{"height":9,"stored":"2222222222222222222222222222222222222222222222222222222222222222","other":"3333333333333333333333333333333333333333333333333333333333333333","seen_as":"a fetched decision is for","other_signers":["4444444444444444444444444444444444444444444444444444444444444444"]}],"finalizer_addresses":{"0101010101010101010101010101010101010101010101010101010101010101":"zfin1qflfsvq2y70yrw7smafkq7dm0nj3advmt47q5uwv4ydsjv89frvmx7tlsn5hg7vcszrqfkfeun7uflqd2cms6"}}"#);
    // An address the chain has not revealed is null.
    let unrevealed = serde_json::to_value(response(None)).unwrap();
    assert_eq!(unrevealed["finalizer_addresses"], serde_json::json!({ "0101010101010101010101010101010101010101010101010101010101010101": null }));
}

/// `wallet_staking_action` and `wallet_basic_send`: JSON objects, the txid byte-reversed as txids
/// are shown, the kind by name, and the bond key as `wallet_staking_positions` shows its `pk`.
#[test]
fn kat_json_wallet_replies() {
    use zcash_primitives::bft::{BondKey, WalletSendReply, WalletStakingActionReply};
    use zcash_primitives::transaction::StakingAction;

    let txid = TxId::from_bytes(std::array::from_fn(|i| 0x20 + i as u8));
    let bond_key = BondKey::from_blincs(std::array::from_fn(|i| i as u8));
    let unbond = StakingAction::Unbond { unique_pubkey: bond_key, signature: None, spends: TxId::from_bytes([0x44; 32]) };
    assert_eq!(
        serde_json::to_string(&WalletStakingActionReply::new(txid, &unbond)).unwrap(),
        format!(r#"{{"txid":"3f3e3d3c3b3a393837363534333231302f2e2d2c2b2a29282726252423222120","kind":"Unbond","bond_key":"{:02x}000102030405060708090a0b0c0d0e0f1011121314151617"}}"#, BondKey::BLINCS_TAG),
        "the bond key's tagged bytes in stored order",
    );
    assert_eq!(serde_json::to_string(&WalletSendReply { txid }).unwrap(), r#"{"txid":"3f3e3d3c3b3a393837363534333231302f2e2d2c2b2a29282726252423222120"}"#);

    // The bond key reads back as the key `wallet_staking_positions` would list.
    let reply = serde_json::to_value(WalletStakingActionReply::new(txid, &unbond)).unwrap();
    let position = serde_json::to_value(ScanBond { pk: bond_key, initial_val: 1, create_height: 1, create_txid: txid }).unwrap();
    assert_eq!(reply["bond_key"], position["pk"]);
    assert_eq!(reply["txid"], position["create_txid"]);

    // Every kind the wallet can send, by name.
    use zcash_primitives::transaction::StakingActionKind::*;
    for (kind, name) in [
        (Create, "Create"),
        (Unbond, "Unbond"),
        (Withdraw, "Withdraw"),
        (Redelegate, "Redelegate"),
        (ConvertFinalizerReward, "ConvertFinalizerReward"),
    ] {
        let reply = WalletStakingActionReply { txid, kind: Some(kind), bond_key: Some(bond_key) };
        assert_eq!(serde_json::to_value(reply).unwrap()["kind"], name);
    }
    // A sent transaction that somehow carries no action still answers with its txid alone.
    let txid_only = serde_json::to_value(WalletStakingActionReply::without_action(txid)).unwrap();
    assert_eq!(txid_only, serde_json::json!({ "txid": serde_json::to_value(WalletSendReply { txid }).unwrap()["txid"] }));
}

/// The bond object each `wallet_staking_positions` entry is built from (before it adds
/// `latest_val`): the bond key as hex in stored order, the txid reversed.
#[test]
fn kat_json_scan_bond() {
    let bond = ScanBond {
        pk: zcash_primitives::bft::BondKey::from_blincs(std::array::from_fn(|i| i as u8)),
        initial_val: 1_000_000_000,
        create_height: 1234,
        create_txid: TxId::from_bytes([0x77; 32]),
    };
    assert_eq!(
        serde_json::to_string(&bond).unwrap(),
        format!(r#"{{"pk":"{:02x}000102030405060708090a0b0c0d0e0f1011121314151617","initial_val":1000000000,"create_height":1234,"create_txid":"7777777777777777777777777777777777777777777777777777777777777777"}}"#, zcash_primitives::bft::BondKey::BLINCS_TAG),
    );
}
