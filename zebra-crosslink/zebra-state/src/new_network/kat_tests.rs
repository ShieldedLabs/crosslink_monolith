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

use super::bft::{namespace_for_bft_height, tenderlink_roster_for};
use super::bft_sync::{
    bft_decisions_packet, bft_req_packet, bft_status_packet, read_bft_decisions, read_bft_req,
    read_bft_status, WireDecision,
};

/// A slashfork activating at PoW height 20736 (twice the featurenet staking period, written out
/// so a change to the period does not move this KAT) and BFT height 5, terminating `[3; 32]`.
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

/// A version 2 TFC at height 10 citing [`kat_fat_pointer`], with one fixed PoW header and
/// [`kat_slashfork`].
fn kat_block() -> TFC {
    TFC {
        version: 2,
        height: BftHeight(10),
        previous_block_fat_ptr: kat_fat_pointer(),
        headers: vec![BcBlockHeader {
            version: 4,
            prev_block: BlockHash([0x01; 32]),
            merkle_root: [0x02; 32],
            final_sapling_root: [0x03; 32],
            time: 0x5f5e_1000,
            bits: 0x1f07_ffff,
            nonce: [0x04; 32],
            solution: vec![0x05; 3],
            bft_info: zcash_primitives::bft::BftInfo::NULL,
        }],
        slashforks: vec![kat_slashfork()],
        do_not_include_until_bc_height: BlockHeight64(1234),
    }
}

/// The slashfork bytes the namespace hashes: a change here moves every namespace after a
/// slashfork, splitting nodes that sign under the old one from those under the new.
#[test]
fn kat_slashfork_serialization() {
    let mut bytes = Vec::new();
    kat_slashfork().zcash_serialize(&mut bytes).unwrap();
    assert_eq!(hex::encode(bytes), "00510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303");
}

/// (a) One slashfork in effect, lenient quorum: the namespace every finalizer signs under once
/// the slashfork's certificate height is reached.
#[test]
fn kat_namespace_one_rule_lenient() {
    assert_eq!(hex::encode(namespace_for_bft_height(&[kat_slashfork()], BftHeight64(5), false)), "ce18c1c67a30df1d98d3110e8e48e1ab9e67dd77e99fc65289c01b0997d2bc21");
}

/// (b) One slashfork in effect, strict quorum: the slashfork bytes then FeaturenetUpgrade2's
/// branch ID.
#[test]
fn kat_namespace_one_rule_strict() {
    assert_eq!(hex::encode(namespace_for_bft_height(&[kat_slashfork()], BftHeight64(5), true)), "55021f0f72eb4165cb5606a88662025472087dbef91ac8bb1b5cae60b7b15a89");
}

/// (c) No slashforks, strict quorum: the namespace of every FeaturenetUpgrade2 height without a
/// slashfork, which is the branch ID alone.
#[test]
fn kat_namespace_no_rules_strict() {
    assert_eq!(hex::encode(namespace_for_bft_height(&[], BftHeight64(5), true)), "9932d22c5895e73c1b19160ea0a0836fe967c8d7004342cb15cc501625a150a5");
}

/// (d) No slashforks, lenient quorum: nil, which tenderlink signs with no suffix, so the
/// pre-slashfork network keeps its signatures.
#[test]
fn kat_namespace_no_rules_lenient_is_nil() {
    assert_eq!(
        hex::encode(namespace_for_bft_height(&[], BftHeight64(5), false)),
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
}

/// (e) A PoW-only slashfork (`NEVER`) is excluded at any reachable height, alone or after a
/// real one, so adding one to the schedule never moves a namespace.
#[test]
fn kat_namespace_never_rule_is_excluded() {
    let never = SlashForkConfig {
        pow_activation_height: BlockHeight64(41_472),
        bft_certificate_height: SlashForkConfig::NEVER,
        terminated_finalizers: vec![PubKeyID([4; 32])],
    };
    assert_eq!(
        hex::encode(namespace_for_bft_height(&[never.clone()], BftHeight64(1_000_000), false)),
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
    assert_eq!(
        namespace_for_bft_height(&[kat_slashfork(), never], BftHeight64(1_000_000), false),
        namespace_for_bft_height(&[kat_slashfork()], BftHeight64(5), false)
    );
}

/// (f) Below its certificate height a slashfork is not in the namespace: lenient stays nil and
/// strict is the branch ID alone, as with no slashforks.
#[test]
fn kat_namespace_below_certificate_height() {
    assert_eq!(
        hex::encode(namespace_for_bft_height(&[kat_slashfork()], BftHeight64(4), false)),
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
    assert_eq!(
        namespace_for_bft_height(&[kat_slashfork()], BftHeight64(4), true),
        namespace_for_bft_height(&[], BftHeight64(4), true)
    );
}

/// The two namespaces a height has, (a) without and (b) with the strict quorum.
#[test]
fn kat_namespace_pair() {
    let slashforks = [kat_slashfork()];
    let namespaces = [false, true].map(|strict| namespace_for_bft_height(&slashforks, BftHeight64(5), strict));
    assert_eq!(
        namespaces,
        [
            namespace_for_bft_height(&slashforks, BftHeight64(5), false),
            namespace_for_bft_height(&slashforks, BftHeight64(5), true),
        ]
    );
    assert_eq!(
        namespaces.map(hex::encode),
        [
            "ce18c1c67a30df1d98d3110e8e48e1ab9e67dd77e99fc65289c01b0997d2bc21",
            "55021f0f72eb4165cb5606a88662025472087dbef91ac8bb1b5cae60b7b15a89",
        ]
    );
}

/// Roster order: stake descending, ties by public key descending, with cumulative stake. Votes
/// travel by roster index and the proposer is picked by cumulative stake, so every node must
/// build exactly this order. A terminated finalizer drops out without reordering the rest.
#[test]
fn kat_tenderlink_roster_order() {
    // The order follows from stakes and identities alone, so every member names one hot key.
    let hot_key = zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &[0; 32], 0)
        .expect("hybrid keys derive from any seed")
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

/// BFT_DECISIONS with one decision: height u64 LE, then block and fat pointer each u32 LE
/// length-prefixed. This is also the order the block's own bytes hash in, so the block and
/// pointer serializations are pinned with it.
///
/// For the fixed 16-byte signer bitmap the bytes were derived from the previous encoding's by
/// hand: the block's parent pointer drops the bitmap's length byte `02` and pads the bitmap
/// `03 00` with zeros to 16 bytes (so the block is 411 bytes, `9b010000`, not 398), and the
/// pointer to it ends in the all-zero bitmap, not the length byte `00` (60 bytes, `3c000000`, not
/// 45). The block's keyed BLAKE3 hash over them was recorded from the code.
#[test]
fn kat_bft_decisions_packet_one() {
    let block = kat_block();
    let fat_pointer = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(10), 0, Certificate::EMPTY);
    let packet = bft_decisions_packet([(10, &block, &fat_pointer)]);
    assert_eq!(hex::encode(&packet), "4201000a000000000000009b010000020000000a0000005a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a09000000000000000200008003000000000000000000000000000000017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd0400000000010000000400000001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030300105e5fffff071f0404040404040404040404040404040404040404040404040404040404040404030505050100510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303d2040000000000003c0000003b2b74a0a00e7e3aea183b6123792fc91dcc50c53393c7b1cdcaa5b23f31695a0a000000000000000000008000000000000000000000000000000000");
    assert_eq!(hex::encode(block.blake3_hash().0), "3b2b74a0a00e7e3aea183b6123792fc91dcc50c53393c7b1cdcaa5b23f31695a");
    assert_eq!(
        read_bft_decisions(&packet[1..]),
        Some(vec![WireDecision { height: 10, block, fat_pointer }])
    );
}
