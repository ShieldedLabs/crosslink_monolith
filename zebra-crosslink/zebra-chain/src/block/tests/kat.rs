//! Known-answer tests for the bytes a block commits to: the fat pointer digest and the
//! `hashBlockCommitments` it feeds. Each constant was recorded from the code as it stands, so a
//! change to any of these encodings, however it is made, fails here first.
//!
//! The values for the signer-bitmap encoding were derived outside the code: the pointer's bytes
//! are the previous encoding's with each signer's 32-byte identity dropped and the 2-byte count
//! replaced by the bitmap (`02 03 00`), and every digest below is Python's `hashlib.blake2b`
//! (32 bytes, the personalization named in its test) over those bytes, which reproduces the
//! previous encoding's recorded values from its bytes too.

use crate::block::{
    fat_pointer_commitment, fat_pointer_digest, fat_pointer_signatures_digest,
    merkle::AuthDataRoot, ChainHistoryBlockTxAuthCommitmentHash, ChainHistoryMmrRootHash,
    Certificate, FatPointerToTFC,
};
use zcash_primitives::bft::{signer_bitmap_len, BftHeight64, TFCHash, PROTOTYPE_PARAMETERS};

/// A precommit certificate for block hash `[0x5a; 32]` at height 9, round 2, signed by the
/// deterministic keys `[7; 32]` and `[8; 32]` over the vote bytes (public key, then the 44-byte
/// template), at roster positions 0 and 1 of the prototype's twelve seats: a two-byte bitmap.
fn kat_fat_pointer() -> FatPointerToTFC {
    let template = FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, Certificate::EMPTY);
    let signed = [[7u8; 32], [8u8; 32]].into_iter().enumerate().map(|(position, seed)| {
        let sk = ed25519_zebra::SigningKey::from(seed);
        let pub_key: [u8; 32] = ed25519_zebra::VerificationKeyBytes::from(&sk).into();
        let mut msg = pub_key.to_vec();
        msg.extend_from_slice(&template.vote_for_block_without_finalizer_public_key);
        (position, zcash_primitives::bft::scheme::TaggedSignature::ed25519(sk.sign(&msg).into()))
    });
    let certificate = Certificate::from_signers(signer_bitmap_len(PROTOTYPE_PARAMETERS.active_roster_max_n), signed)
        .expect("two increasing positions in twelve seats");
    FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, certificate)
}

/// The null pointer's digest is ZIP 244's zero terminator; a non-zero value would change the
/// commitment, and so the hash, of every block without a pointer.
#[test]
fn kat_fat_pointer_digest_null() {
    assert_eq!(
        hex::encode(fat_pointer_digest(&FatPointerToTFC::null())),
        "0000000000000000000000000000000000000000000000000000000000000000"
    );
}

/// The serialized 2-signer pointer and its digest: the digest is bound into
/// `hashBlockCommitments` from FeaturenetUpgrade2, so any change to the pointer's encoding or
/// personalization changes the hash of every such block.
#[test]
fn kat_fat_pointer_digest_two_signers() {
    let fat_pointer = kat_fat_pointer();
    let mut bytes = Vec::new();
    fat_pointer.zcash_serialize(&mut bytes).unwrap();
    assert_eq!(
        hex::encode(&bytes),
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a090000000000000002000080020300017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04"
    );
    assert_eq!(
        hex::encode(fat_pointer_digest(&fat_pointer)),
        "9e8990b18dde5f5f9a0048cd8b67c92f873cc86ab89b8107739cbcc4a134039a"
    );
}

/// `hashBlockCommitments` over fixed roots, with the null and the 2-signer pointer: it is in the
/// Equihash input and the block header, so its formula is consensus.
#[test]
fn kat_hash_block_commitments() {
    let history_root = ChainHistoryMmrRootHash::from([0x11; 32]);
    let auth_data_root = AuthDataRoot::from([0x22; 32]);
    let null = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
        &history_root,
        &auth_data_root,
        &fat_pointer_digest(&FatPointerToTFC::null()),
    );
    let two_signers = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
        &history_root,
        &auth_data_root,
        &fat_pointer_digest(&kat_fat_pointer()),
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(null)),
        "60748d43366be7975a10514381796e144d2f7cf6c7b611e09d7e6fd46ac1de3d"
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(two_signers)),
        "9db11ea2a6a192d43069a6294ab6365b9bf43d547e7f842742afab6589cfa00b"
    );
}

/// The 2-signer pointer's `S`, its half of the commitment, and the `hashBlockCommitments` that
/// pairs that half with ZIP 244's commitment over the same roots.
#[test]
fn kat_hash_block_commitments_beside_zip_244() {
    let fat_pointer = kat_fat_pointer();
    let zip_244 = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
        &ChainHistoryMmrRootHash::from([0x11; 32]),
        &AuthDataRoot::from([0x22; 32]),
        &[0; 32],
    );
    assert_eq!(
        hex::encode(fat_pointer_signatures_digest(&fat_pointer)),
        "fe4fd76592cd7308c3f82166ec2a22df95f76aeaccea5e7c824c6e1dc74693a8"
    );
    assert_eq!(
        hex::encode(fat_pointer_commitment(&fat_pointer)),
        "f63c257934834e7c7b1b4ba6980985e147d470e8d91c052dfbd45df7d3f2e30a"
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(
            ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
                &zip_244,
                &fat_pointer_commitment(&fat_pointer),
            )
        )),
        "7026667a8966bf59ae3156d2f0140621273f9cb6f3465af61955979120320d36"
    );
}
