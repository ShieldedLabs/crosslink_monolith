//! Known-answer tests for the bytes a block commits to: the fat pointer and the
//! `hashBlockCommitments` it feeds. Each constant was recorded from the code as it stands, so a
//! change to any of these encodings, however it is made, fails here first.
//!
//! The fat pointer's digest was computed outside the code, with Python's `hashlib.blake2b`
//! (32 bytes, the personalization named in the test) over the pointer's first 60 bytes.

use crate::block::{
    fat_pointer_digest, fat_pointer_history,
    merkle::AuthDataRoot, ChainHistoryBlockTxAuthCommitmentHash, ChainHistoryMmrRootHash,
    Certificate, FatPointerToTFC,
};
use zcash_primitives::bft::{BftHeight64, TFCHash};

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

/// The serialized 2-signer pointer.
#[test]
fn kat_fat_pointer_two_signers() {
    let fat_pointer = kat_fat_pointer();
    let mut bytes = Vec::new();
    fat_pointer.zcash_serialize(&mut bytes).unwrap();
    assert_eq!(
        hex::encode(&bytes),
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a09000000000000000200008003000000000000000000000000000000017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04"
    );
}

/// `hashBlockCommitments` over fixed roots: it is in the Equihash input and the block header, so
/// its formula is consensus. The constants come from a separate BLAKE2b implementation.
#[test]
fn kat_hash_block_commitments() {
    let extension = fat_pointer_history::crosslink(&[0x33; 32]);
    assert_eq!(
        hex::encode(extension),
        "1f7555fa3b28757d9e2b343e762d103f2abdaed23ff0f30ee97162db9ebc4044"
    );
    let commitment = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
        &ChainHistoryMmrRootHash::from([0x11; 32]),
        &AuthDataRoot::from([0x22; 32]),
        &extension,
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(commitment)),
        "12541921efce3cafdf3e97a6b974f34a98a1ecf8d392cac703405bd63d22f4cd"
    );
}

/// The 2-signer pointer's digest, over its serialized bytes up to its signatures.
#[test]
fn kat_fat_pointer_digest() {
    assert_eq!(
        hex::encode(fat_pointer_digest(&kat_fat_pointer())),
        "dca1d093b27fdb98116e888b8def1b2bf90b1c0bbb4310dd6887e55178088ebf"
    );
}
