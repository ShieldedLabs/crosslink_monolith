//! Known-answer tests for the bytes a block commits to: the fat pointer digest and the
//! `hashBlockCommitments` it feeds. Each constant was recorded from the code as it stands, so a
//! change to any of these encodings, however it is made, fails here first.

use crate::block::{
    fat_pointer_commitment, fat_pointer_digest, fat_pointer_signatures_digest,
    merkle::AuthDataRoot, ChainHistoryBlockTxAuthCommitmentHash, ChainHistoryMmrRootHash,
    FatPointerSignature, FatPointerToTFC, PubKeyID,
};
use zcash_primitives::bft::{BftHeight64, TFCHash};

/// A precommit certificate for block hash `[0x5a; 32]` at height 9, round 2, signed by the
/// deterministic keys `[7; 32]` and `[8; 32]` over the vote bytes (public key, then the 44-byte
/// template).
fn kat_fat_pointer() -> FatPointerToTFC {
    let template = FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, &[]);
    let signatures: Vec<FatPointerSignature> = [[7u8; 32], [8u8; 32]]
        .into_iter()
        .map(|seed| {
            let sk = ed25519_zebra::SigningKey::from(seed);
            let pub_key: [u8; 32] = ed25519_zebra::VerificationKeyBytes::from(&sk).into();
            let mut msg = pub_key.to_vec();
            msg.extend_from_slice(&template.vote_for_block_without_finalizer_public_key);
            FatPointerSignature {
                pub_key: PubKeyID(pub_key),
                vote_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519(sk.sign(&msg).into()),
            }
        })
        .collect();
    FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, &signatures)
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
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0900000000000000020000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04"
    );
    assert_eq!(
        hex::encode(fat_pointer_digest(&fat_pointer)),
        "37f51f7c0d941658b252c3438f9793c9bd7ea0b01f0f936196a60bfe220e4bc8"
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
        "a3b2811823787d5643906ae39c5bdbad5623e009f83e165d7ae7fb499a29ec3a"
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
        "5b9f1c3cb7d3dd9084f68875a82ea499143e6884a04e78263520018879c2dcac"
    );
    assert_eq!(
        hex::encode(fat_pointer_commitment(&fat_pointer)),
        "46ac2c1d04a903e7800635accd803658c83bc78cf62aa2de60351753e7e9e364"
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(
            ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
                &zip_244,
                &fat_pointer_commitment(&fat_pointer),
            )
        )),
        "1f1783a5ad4d16c94c01417441eebeebb2ecfefd808829d429ef2399e730ff7e"
    );
}
