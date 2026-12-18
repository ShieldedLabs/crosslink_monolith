//! Known-answer tests for the bytes a block commits to: the fat pointer digest and the
//! `hashBlockCommitments` it feeds. Each constant was recorded from the code as it stands, so a
//! change to any of these encodings, however it is made, fails here first.
//!
//! The values for the fixed 16-byte signer bitmap were derived outside the code: the pointer's
//! bytes are the previous encoding's with the bitmap's length byte (`02`) dropped and the bitmap
//! (`03 00`) padded with zeros to 16 bytes, and every digest below is Python's `hashlib.blake2b`
//! (32 bytes, the personalization named in its test) over those bytes, which reproduces the
//! previous encoding's recorded values from its bytes too. The null pointer's digest and the
//! commitment over it are ZIP 244's and do not move.

use crate::block::{
    fat_pointer_commitment, fat_pointer_digest, fat_pointer_signatures_digest,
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
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a09000000000000000200008003000000000000000000000000000000017e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b01c1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04"
    );
    assert_eq!(
        hex::encode(fat_pointer_digest(&fat_pointer)),
        "e257945fa0de2354cb51c2f7ce90d7f109ece7b33285a20f289831210c412ea4"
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
        "d9a634552e9f5512a3c8ece0453f78b416260fd2b2c5d0752d22c5d6d9ee1b3f"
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
        "9644bfca92a3b99f10b453da937e88014e5ef18de840fc73e82838744303d633"
    );
    assert_eq!(
        hex::encode(fat_pointer_commitment(&fat_pointer)),
        "5ad8713c9539b8474e9e027438fbcecdd58eb540108f775c89236e8b629f1248"
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(
            ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
                &zip_244,
                &fat_pointer_commitment(&fat_pointer),
            )
        )),
        "b6c50df2fa677e9e977afae31963228bb706e202aefb1a1807049a23ae44de6c"
    );
}
