//! Known-answer tests for the BFT, `fin` and bond column family encodings. Each constant
//! was recorded from the code as it stands: a node reads back what an earlier version wrote, so
//! any change to these bytes needs a database format upgrade, and fails here first.

use zcash_primitives::bft::{
    Certificate, TFC, BftHeight64, TFCHash, BlockHeight64, FatPointerToTFC, FinalizerAddress,
    PubKeyID, SlashForkConfig,
};
use zcash_primitives::transaction::TxId;
use zcash_primitives::block::{BlockHash, BlockHeaderData as BcBlockHeader};
use zebra_chain::{
    amount::Amount,
    block::{self, Height},
};

use super::{
    bft::{BftConflictKey, BftHeight, StoredProposal, StoredFatPointer},
    fin::{FinKey, FinMarker},
    AggregatedStakes, BondKey, BondStatus, Bond, FromDisk, IntoDisk, SnapshotHotKey,
    TransactionLocation,
};

/// Asserts `value`'s disk bytes are `expected` (hex) and that they read back as `value`.
#[track_caller]
fn assert_disk_kat<T>(value: T, expected: &str)
where
    T: IntoDisk + FromDisk + PartialEq + std::fmt::Debug,
{
    let bytes = value.as_bytes();
    assert_eq!(hex::encode(bytes.as_ref()), expected);
    assert_eq!(T::from_bytes(bytes), value);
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
/// one slashfork.
fn kat_block() -> TFC {
    TFC {
        version: 0,
        height: BftHeight(10),
        previous_block_fat_ptr: kat_fat_pointer(),
        fat_pointer_history_root: [0x77; 32],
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
        slashforks: vec![SlashForkConfig {
            pow_activation_height: BlockHeight64(20_736),
            bft_certificate_height: BftHeight64(5),
            terminated_finalizers: vec![PubKeyID([3; 32])],
        }],
        do_not_include_until_bc_height: BlockHeight64(1234),
    }
}

/// Height `0x010203`, transaction index `0x0405`: 3 bytes BE height, 2 bytes BE index.
fn kat_location() -> TransactionLocation {
    TransactionLocation::from_index(Height(0x01_0203), 0x0405)
}

/// The key of every BFT column family is a big-endian u32, so a range scan walks the chain in
/// height order.
#[test]
fn kat_bft_height_key() {
    assert_disk_kat(BftHeight(0x0102_0304), "01020304");
}

/// A kept conflicting certificate's key is the BFT height big-endian, then the other block's
/// hash: 36 bytes, so a range scan walks conflicts by height. Stored keys outlive a restart.
#[test]
fn kat_bft_conflict_key() {
    assert_disk_kat(
        BftConflictKey { height: 0x0102_0304, other: [0x5a; 32] },
        "010203045a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
    );
}

/// A stored proposal is the TFC's encoding, whose parent pointer ends with the digest of the
/// signatures, then the parent's two signatures. The block is the one of
/// `new_network::kat_tests::kat_bft_decisions_packet_one`.
#[test]
fn kat_stored_proposal() {
    let before = "000000000a0000005a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";
    let parent = "09000000000000000200008003000000000000000000000000000000aeb4e76404379881d0c139e779d85a6125c4199ca5f5db9a1c5480a19151e154";
    let after = "7777777777777777777777777777777777777777777777777777777777777777010000000400000001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030300105e5fffff071f0404040404040404040404040404040404040404040404040404040404040404030505050100510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303d204000000000000";
    let signatures = "017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04";
    assert_eq!(hex::encode(kat_block().zcash_serialize_to_vec().unwrap()), [before, parent, after].concat());
    assert_disk_kat(StoredProposal(kat_block()), &[before, parent, after, signatures].concat());
}

/// A stored fat pointer, null and 2-signer: 44 template bytes, the 16-byte signer bitmap (all
/// zero for the null pointer; 0b11, positions 0 and 1, in the first byte), then each signer's
/// tagged signature (65 bytes for Ed25519).
#[test]
fn kat_stored_fat_pointer() {
    assert_disk_kat(StoredFatPointer(FatPointerToTFC::null()), "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000");
    assert_disk_kat(StoredFatPointer(kat_fat_pointer()), "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a09000000000000000200008003000000000000000000000000000000017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04");
}

/// The single `fin` row: key `[0]`, value u32 BE height then the 32-byte hash.
#[test]
fn kat_fin_marker() {
    assert_eq!(hex::encode(FinKey.as_bytes()), "00");
    assert_disk_kat(FinMarker { height: Height(0x0102_0304), hash: block::Hash([0xab; 32]) }, "01020304abababababababababababababababababababababababababababababababab");
}

/// A bond key is its 25 tagged bytes, verbatim: the BLINCS tag 4, then the key.
#[test]
fn kat_bond_key() {
    let key = BondKey::from_blincs(std::array::from_fn(|i| i as u8));
    let expected = format!("{:02x}{}", BondKey::BLINCS_TAG, "000102030405060708090a0b0c0d0e0f1011121314151617");
    assert_disk_kat(key, &expected);
}

/// Stored bytes tagged with any scheme but BLINCS were never written as a bond key: reading them
/// as one is corruption, not a key. `kat_bond_key` is the control.
#[test]
#[should_panic(expected = "the database is corrupt")]
fn a_stored_bond_key_of_another_scheme_is_corruption() {
    let mut bytes = *BondKey::from_blincs([7; BondKey::BLINCS_KEY_BYTES]).as_bytes();
    bytes[0] = 1;
    let _ = <BondKey as FromDisk>::from_bytes(bytes);
}

/// A bond: amount u64 BE, target finalizer, creation location, then its txid.
#[test]
fn kat_bond() {
    let bond = Bond {
        amount: Amount::try_from(0x0102_0304_0506u64).unwrap(),
        target_finalizer: PubKeyID([0x11; 32]),
        created_at: kat_location(),
        bond_txid: TxId::from_bytes([6; 32]),
    };
    assert_disk_kat(bond, "0000010203040506111111111111111111111111111111111111111111111111111111111111111101020304050606060606060606060606060606060606060606060606060606060606060606");
}

/// Each bond status: tags 0 and 1, and the location for unbonding.
#[test]
fn kat_bond_status() {
    assert_disk_kat(BondStatus::Active, "00");
    assert_disk_kat(BondStatus::Unbonding { unbonded_at: kat_location() }, "010102030405");
}

/// Aggregated stakes: a u32 BE count, then key and u64 BE stake per entry. The writer fills it
/// from a `HashMap`, so entry order is not deterministic across runs; one entry pins the format
/// without depending on that order.
#[test]
fn kat_aggregated_stakes() {
    assert_disk_kat(AggregatedStakes(Vec::new(), Vec::new()), "00000000");
    assert_disk_kat(AggregatedStakes(vec![(PubKeyID([0x22; 32]), 0x0102_0304_0506)], Vec::new()), "0000000122222222222222222222222222222222222222222222222222222222222222220000010203040506");
    // With a hot key, a section follows: its count, then each finalizer, its entry's length and
    // the entry. A kept key's entry is its key's version (big-endian) and tagged bytes (an
    // Ed25519 key here, to keep the row short: the format takes any tagged key); any other's
    // is the version alone.
    let hot_key = zcash_primitives::bft::hot_key::PublishedHotKey {
        key_version: 3,
        hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519([0x33; 32]),
    };
    assert_disk_kat(
        AggregatedStakes(
            vec![(PubKeyID([0x22; 32]), 0x0102_0304_0506), (PubKeyID([0x44; 32]), 7)],
            vec![(PubKeyID([0x22; 32]), SnapshotHotKey::Kept(hot_key.clone())), (PubKeyID([0x44; 32]), SnapshotHotKey::VersionOnly { key_version: 5 })],
        ),
        "00000002222222222222222222222222222222222222222222222222222222222222222200000102030405064444444444444444444444444444444444444444444444444444444444444444000000000000000700000002222222222222222222222222222222222222222222222222222222222222222200290000000000000003013333333333333333333333333333333333333333333333333333333333333333444444444444444444444444444444444444444444444444444444444444444400080000000000000005",
    );
    assert_disk_kat(hot_key, "0000000000000003013333333333333333333333333333333333333333333333333333333333333333");
}

/// A finalizer address is its 48-byte wire form: `K`, then `r`. The existing round-trip test
/// checks the layout, this pins the bytes (written by hand from the fields).
#[test]
fn kat_finalizer_address() {
    let address = FinalizerAddress { cold_key_hash: [7; 32], intent_secret: [8; 16] };
    assert_disk_kat(address, "070707070707070707070707070707070707070707070707070707070707070708080808080808080808080808080808");
}
