//! Known-answer tests for the BFT, `fin` and delegation column family encodings. Each constant
//! was recorded from the code as it stands: a node reads back what an earlier version wrote, so
//! any change to these bytes needs a database format upgrade, and fails here first.

use zcash_primitives::bft::{
    BftBlock, BftHeight64, BftBlockHash, BlockHeight64, FatPointerSignature, FatPointerToBftBlock, FinalizerAddress,
    PubKeyID, SlashForkConfig, TMSig,
};
use zcash_primitives::transaction::TxId;
use zcash_primitives::block::{BlockHash, BlockHeaderData as BcBlockHeader};
use zebra_chain::{
    amount::Amount,
    block::{self, Height},
};

use super::{
    bft::{BftConflictKey, BftHeight, ProposalSignatures, StoredBftBlock, StoredFatPointer, TenderlinkWalRecord},
    fin::{FinKey, FinMarker},
    AggregatedStakes, BondKey, BondStatus, DelegationBond, FromDisk, IntoDisk,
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
/// template).
fn kat_fat_pointer() -> FatPointerToBftBlock {
    let template = FatPointerToBftBlock::from_parts(BftBlockHash([0x5a; 32]), BftHeight64(9), 2, &[]);
    let signatures: Vec<FatPointerSignature> = [[7u8; 32], [8u8; 32]]
        .into_iter()
        .map(|seed| {
            let sk = ed25519_zebra::SigningKey::from(seed);
            let pub_key: [u8; 32] = ed25519_zebra::VerificationKeyBytes::from(&sk).into();
            let mut msg = pub_key.to_vec();
            msg.extend_from_slice(&template.vote_for_block_without_finalizer_public_key);
            FatPointerSignature {
                pub_key: PubKeyID(pub_key),
                vote_signature: sk.sign(&msg).into(),
            }
        })
        .collect();
    FatPointerToBftBlock::from_parts(BftBlockHash([0x5a; 32]), BftHeight64(9), 2, &signatures)
}

/// A version 2 BFT block at height 10 citing [`kat_fat_pointer`], with one fixed PoW header and
/// one slashfork.
fn kat_block() -> BftBlock {
    BftBlock {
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
            fat_pointer_to_bft_block: FatPointerToBftBlock::null(),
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

/// A stored BFT block is its network serialization, whose bytes are also its hash preimage.
#[test]
fn kat_stored_bft_block() {
    assert_disk_kat(StoredBftBlock(kat_block()), "020000000a0000005a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0900000000000000020000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c7e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93cac1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd0400000000010000000400000001010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202030303030303030303030303030303030303030303030303030303030303030300105e5fffff071f040404040404040404040404040404040404040404040404040404040404040403050505000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100510000000000000500000000000000010000000303030303030303030303030303030303030303030303030303030303030303d204000000000000");
}

/// A stored fat pointer, null and 2-signer: 44 template bytes, a u16 LE count, 96 bytes per
/// signer.
#[test]
fn kat_stored_fat_pointer() {
    assert_disk_kat(StoredFatPointer(FatPointerToBftBlock::null()), "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000");
    assert_disk_kat(StoredFatPointer(kat_fat_pointer()), "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0900000000000000020000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c7e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93cac1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04");
}

/// Proposal signatures: a u32 BE count (unlike the LE counts on the wire), then 64 bytes each,
/// then from format 32 the valid round they were made in as an i64 BE. A format 31 row ends
/// after the signatures and reads back with no valid round.
#[test]
fn kat_proposal_signatures() {
    assert_disk_kat(ProposalSignatures(Vec::new(), None), "00000000");
    assert_disk_kat(ProposalSignatures(Vec::new(), Some(-1)), "00000000ffffffffffffffff");
    assert_disk_kat(ProposalSignatures(vec![TMSig([0x33; 64])], Some(2)), "00000001333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333330000000000000002");
    assert_disk_kat(ProposalSignatures(vec![TMSig([0x33; 64]), TMSig([0x44; 64])], None), "000000023333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333333344444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444");
}

/// The tenderlink WAL record is stored verbatim.
#[test]
fn kat_tenderlink_wal_record() {
    assert_disk_kat(TenderlinkWalRecord(vec![0xde, 0xad, 0xbe, 0xef]), "deadbeef");
}

/// The single `fin` row: key `[0]`, value u32 BE height then the 32-byte hash.
#[test]
fn kat_fin_marker() {
    assert_eq!(hex::encode(FinKey.as_bytes()), "00");
    assert_disk_kat(FinMarker { height: Height(0x0102_0304), hash: block::Hash([0xab; 32]) }, "01020304abababababababababababababababababababababababababababababababab");
}

/// A bond key is the 32-byte unique pubkey, verbatim.
#[test]
fn kat_bond_key() {
    let key = BondKey(std::array::from_fn(|i| i as u8));
    assert_disk_kat(key, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
}

/// A bond: amount u64 BE, target finalizer, creation location; then its txid only once an
/// action has spent it, so records from before bond txids existed read back unchanged.
#[test]
fn kat_delegation_bond() {
    let bond = DelegationBond {
        amount: Amount::try_from(0x0102_0304_0506u64).unwrap(),
        target_finalizer: PubKeyID([0x11; 32]),
        created_at: kat_location(),
        bond_txid: None,
    };
    assert_disk_kat(bond, "000001020304050611111111111111111111111111111111111111111111111111111111111111110102030405");
    assert_disk_kat(DelegationBond { bond_txid: Some(TxId::from_bytes([6; 32])), ..bond }, "0000010203040506111111111111111111111111111111111111111111111111111111111111111101020304050606060606060606060606060606060606060606060606060606060606060606");
}

/// Each bond status: tags 0 to 3, and the location for unbonding and withdrawn.
#[test]
fn kat_bond_status() {
    assert_disk_kat(BondStatus::Active, "00");
    assert_disk_kat(BondStatus::Unbonding { unbonded_at: kat_location() }, "010102030405");
    assert_disk_kat(BondStatus::Withdrawn { withdrawn_at: kat_location() }, "020102030405");
    assert_disk_kat(BondStatus::Burned, "03");
}

/// Aggregated stakes: a u32 BE count, then key and u64 BE stake per entry. The writer fills it
/// from a `HashMap`, so entry order is not deterministic across runs; one entry pins the format
/// without depending on that order.
#[test]
fn kat_aggregated_stakes() {
    assert_disk_kat(AggregatedStakes(Vec::new()), "00000000");
    assert_disk_kat(AggregatedStakes(vec![(PubKeyID([0x22; 32]), 0x0102_0304_0506)]), "0000000122222222222222222222222222222222222222222222222222222222222222220000010203040506");
}

/// A finalizer address is its 96-byte wire form: public key, then its signature over the
/// address message. The existing round-trip test checks the layout, this pins the bytes.
#[test]
fn kat_finalizer_address() {
    let address = FinalizerAddress::create(&ed25519_zebra::SigningKey::from([7u8; 32]));
    assert!(address.verify());
    assert_disk_kat(address, "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c24c83b82f891b10281374eae19a79dfe272ebf05f8095f3e0aa597da885c9b427b44d4188c713109f191bf7a82c995a60e2bd313d7e87099b438873b25ed0a0b");
}
