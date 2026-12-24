//! Known-answer tests for the bytes BFT consensus signs, orders and sends: vote namespaces,
//! roster order and the BFT sync packets. Each constant was recorded from the code as it stands,
//! so a change to any of these encodings, however it is made, fails here first.

use std::collections::HashSet;

use zcash_primitives::bft::{
    Certificate, TFC, BftHeight, BftHeight64, TFCHash, BlockHeight64, FatPointerToTFC, PubKeyID,
    SlashForkConfig,
};
use zcash_primitives::block::{BlockHash, BlockHeaderData as BcBlockHeader};
use zcash_primitives::transaction::RosterMember;

use super::bft::{namespace_for_bft_height, tenderlink_roster_for, with_parent_certificate};
use super::bft_sync::{
    bft_decisions_packet, bft_req_packet, bft_status_packet, read_bft_decisions, read_bft_req,
    read_bft_status, WireDecision,
};

/// A slashfork activating at PoW height 20736 (written out, so a change to the staking period does
/// not move this KAT) and BFT height 5, terminating `[3; 32]`.
fn kat_slashfork() -> SlashForkConfig {
    SlashForkConfig {
        pow_activation_height: BlockHeight64(20_736),
        bft_certificate_height: BftHeight64(5),
        terminated_finalizers: vec![PubKeyID([3; 32])],
    }
}

/// A precommit certificate for block hash `[0x5a; 32]` at height 9, round 2, signed by the
/// deterministic keys `[7; 32]` and `[8; 32]` over the vote bytes (public key, then the 44-byte
/// template), at roster positions 0 and 1.
fn kat_fat_pointer() -> FatPointerToTFC {
    let template = FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, Certificate::EMPTY);
    let signed = [[7u8; 32], [8u8; 32]].into_iter().enumerate().map(|(position, seed)| {
        let sk = ed25519_zebra::SigningKey::from(seed);
        let pub_key: [u8; 32] = ed25519_zebra::VerificationKeyBytes::from(&sk).into();
        let mut msg = pub_key.to_vec();
        msg.extend_from_slice(&template.vote_for_block_without_finalizer_public_key);
        (position, zcash_primitives::bft::scheme::TaggedSignature::ed25519(sk.sign(&msg).into()))
    });
    let certificate = Certificate::from_signers(signed).expect("two increasing positions");
    FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, certificate)
}

/// A version 0 TFC at height 10 citing [`kat_fat_pointer`], with one fixed PoW header and
/// [`kat_slashfork`].
fn kat_block() -> TFC {
    with_parent_certificate(TFC {
        version: 0,
        height: BftHeight(10),
        previous_block_fat_ptr: kat_fat_pointer(),
        fat_pointer_history_root: [0; 32],
        fat_pointer_history_path: vec![[0x88; 32], [0x99; 32]],
        headers: vec![BcBlockHeader {
            version: 4,
            prev_block: BlockHash([0x01; 32]),
            merkle_root: [0x02; 32],
            final_sapling_root: [0x03; 32],
            time: 0x5f5e_1000,
            bits: 0x1f07_ffff,
            nonce: [0x04; 32],
            solution: vec![0x05; 3],
        }],
        slashforks: vec![kat_slashfork()],
        do_not_include_until_bc_height: BlockHeight64(1234),
    })
}

/// The slashfork bytes the namespace hashes: a change here moves every namespace after a
/// slashfork, splitting nodes that sign under the old one from those under the new.
#[test]
fn kat_slashfork_serialization() {
    let mut bytes = Vec::new();
    kat_slashfork().zcash_serialize(&mut bytes).unwrap();
    assert_eq!(hex::encode(bytes), "00510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303");
}

/// One slashfork in effect: the namespace every finalizer signs under once the slashfork's
/// certificate height is reached.
#[test]
fn kat_namespace_one_rule() {
    assert_eq!(hex::encode(namespace_for_bft_height(&[kat_slashfork()], BftHeight64(5))), "ce18c1c67a30df1d98d3110e8e48e1ab9e67dd77e99fc65289c01b0997d2bc21");
}

/// No slashforks: nil, which tenderlink signs with no suffix.
#[test]
fn kat_namespace_no_rules_is_nil() {
    assert_eq!(namespace_for_bft_height(&[], BftHeight64(5)).0, [0; 32]);
}

/// A PoW-only slashfork (`NEVER`) is excluded at any reachable height, alone or after a
/// real one, so adding one to the schedule never moves a namespace.
#[test]
fn kat_namespace_never_rule_is_excluded() {
    let never = SlashForkConfig {
        pow_activation_height: BlockHeight64(41_472),
        bft_certificate_height: SlashForkConfig::NEVER,
        terminated_finalizers: vec![PubKeyID([4; 32])],
    };
    assert_eq!(
        hex::encode(namespace_for_bft_height(&[never.clone()], BftHeight64(1_000_000))),
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
    assert_eq!(
        namespace_for_bft_height(&[kat_slashfork(), never], BftHeight64(1_000_000)),
        namespace_for_bft_height(&[kat_slashfork()], BftHeight64(5))
    );
}

/// Below its certificate height a slashfork is not in the namespace: nil, as with no slashforks.
#[test]
fn kat_namespace_below_certificate_height() {
    assert_eq!(namespace_for_bft_height(&[kat_slashfork()], BftHeight64(4)).0, [0; 32]);
}

/// Roster order: stake descending, ties by public key descending, with cumulative stake. Votes
/// travel by roster index and the proposer is picked by cumulative stake, so every node must
/// build exactly this order. A terminated finalizer drops out without reordering the rest.
#[test]
fn kat_tenderlink_roster_order() {
    // The order follows from stakes and identities alone, so every member names one hot key.
    let hot_key = zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &[0; 32], 0)
        .expect("a hot key derives from any seed")
        .public_key();
    let member = |key: u8, stake: u64| RosterMember {
        pub_key: PubKeyID([key; 32]),
        voting_power: stake,
        hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key: hot_key.clone() }),
        ..Default::default()
    };
    // Learned in an order unlike the sorted one, with ties at 200 and at 100.
    let stakes = [member(2, 100), member(1, 200), member(5, 300), member(4, 100), member(9, 200)];
    let show = |terminated: &HashSet<PubKeyID>| -> Vec<String> {
        tenderlink_roster_for(&stakes, terminated)
            .iter()
            .map(|m| format!("{} {} {}", hex::encode(m.pub_key.0), m.stake, m.cumulative_stake))
            .collect()
    };
    // `pub_key stake cumulative_stake`, the key written as 32 copies of one byte.
    let row = |key: u8, stake: u64, cumulative: u64| format!("{} {stake} {cumulative}", hex::encode([key; 32]));
    assert_eq!(
        show(&HashSet::new()),
        [row(5, 300, 300), row(9, 200, 500), row(1, 200, 700), row(4, 100, 800), row(2, 100, 900)]
    );
    // One entry, so the set's iteration order cannot matter.
    assert_eq!(
        show(&HashSet::from([PubKeyID([9; 32])])),
        [row(5, 300, 300), row(1, 200, 500), row(4, 100, 600), row(2, 100, 700)]
    );
}

/// BFT_STATUS: type 0x40 then the decided length as u64 LE. Peers of every version parse it.
#[test]
fn kat_bft_status_packet() {
    let packet = bft_status_packet(0x0102_0304_0506_0708);
    assert_eq!(hex::encode(&packet), "400807060504030201");
    assert_eq!(read_bft_status(&packet[1..]), Some(0x0102_0304_0506_0708));
}

/// BFT_REQ: type 0x41, start height u64 LE, count u16 LE capped at 64.
#[test]
fn kat_bft_req_packet() {
    let packet = bft_req_packet(0x0102_0304_0506_0708, 10);
    assert_eq!(hex::encode(&packet), "4108070605040302010a00");
    assert_eq!(read_bft_req(&packet[1..]), Some((0x0102_0304_0506_0708, 10)));
    assert_eq!(hex::encode(bft_req_packet(7, 1000)), "4107000000000000004000");
}

/// BFT_DECISIONS with no decisions: type 0x42 and a zero u16 LE count.
#[test]
fn kat_bft_decisions_packet_empty() {
    let packet = bft_decisions_packet(std::iter::empty());
    assert_eq!(hex::encode(&packet), "420000");
    assert_eq!(read_bft_decisions(&packet[1..]), Some(Vec::new()));
}

/// BFT_DECISIONS with one decision: height u64 LE, the block (u32 LE length-prefixed), its parent's
/// certificate, and the fat pointer (u32 LE length-prefixed). The block and pointer serializations
/// are pinned with it.
///
/// The block is 374 bytes (`76010000`): what its hash covers, then the rest of its parent's
/// pointer with an all-zero signer bitmap, and the history path. The parent's certificate is an
/// all-zero bitmap, since there is no decision before to repeat signatures of, then its own bitmap
/// and two signatures. The pointer is 60 bytes (`3c000000`), ending in an all-zero signer bitmap.
#[test]
fn kat_bft_decisions_packet_one() {
    let block = kat_block();
    let fat_pointer = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(10), 0, Certificate::EMPTY);
    let packet = bft_decisions_packet([(BftHeight64(10), &block, &fat_pointer)]);
    let root = hex::encode(block.fat_pointer_history_root);
    let hash = hex::encode(block.blake3_hash().0);
    let expected = [
        "4201000a0000000000000076010000",
        "000000000a0000005a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
        &root,
        "010000000400000001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030300105e5fffff071f0404040404040404040404040404040404040404040404040404040404040404030505050100510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303d204000000000000",
        "09000000000000000200008000000000000000000000000000000000",
        &format!("02{}{}", "88".repeat(32), "99".repeat(32)),
        "00000000000000000000000000000000",
        "03000000000000000000000000000000017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04",
        "3c000000",
        &hash,
        "0a000000000000000000008000000000000000000000000000000000",
    ]
    .concat();
    assert_eq!(hex::encode(&packet), expected);
    assert_eq!(root, "b1c60a0c18bf1f2c6152ea689bef5e2c6137c940eadaee91a39dc07da33a2ea3");
    assert_eq!(hash, "1c64f8e19e977a86f6842107b499517dacfaa859a03f30eff06629335242b626");
    assert_eq!(
        read_bft_decisions(&packet[1..]),
        Some(vec![WireDecision { height: BftHeight64(10), block, fat_pointer }])
    );
}
