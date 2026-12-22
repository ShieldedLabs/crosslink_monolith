//! Known-answer tests for the bytes a block commits to: the fat pointer digest and the
//! `hashBlockCommitments` it feeds. Each constant was recorded from the code as it stands, so a
//! change to any of these encodings, however it is made, fails here first.

use crate::block::{
    fat_pointer_commitment, fat_pointer_digest, fat_pointer_signatures_digest,
    fat_pointer_signers_digest,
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
                vote_signature: sk.sign(&msg).into(),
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

/// Hash-based pointers have an empty explicit signer list. The committed payload after the
/// vote is 0x8000 and bitmap 0x0005 (both little-endian), then the two roots, in every form.
#[test]
fn kat_hash_based_fat_pointer_commitment() {
    use zcash_primitives::bft::{
        ZkCertificate, ZkEntry, ZK_BLINCS_SIGNATURE_BYTES, ZK_SIGNATURE_BYTES,
    };

    let mut full = FatPointerToTFC::from_parts(TFCHash([0x5a; 32]), BftHeight64(9), 2, &[]);
    let entries = [0, 2]
        .into_iter()
        .map(|index| ZkEntry {
            index,
            signature: vec![0x33; ZK_SIGNATURE_BYTES],
            blincs: vec![0x44; ZK_BLINCS_SIGNATURE_BYTES],
        })
        .collect();
    full.zk = Some(ZkCertificate {
        bitmap: 0x0005,
        r: [0x11; 32],
        r_b: [0x22; 32],
        entries: Some(entries),
        aggregate: None,
    });
    let stripped = full.stripped();
    let mut aggregate = stripped.clone();
    aggregate.zk.as_mut().unwrap().aggregate = Some(vec![0x55; 32]);

    for pointer in [&full, &stripped, &aggregate] {
        assert_eq!(
            hex::encode(fat_pointer_signatures_digest(pointer)),
            "6e55561f6e19afe0c8fe11ec9c3ec52b202fcc5e91d76d64ee94b8f65c7b5bc6"
        );
        assert_eq!(
            hex::encode(fat_pointer_commitment(pointer)),
            "b5a7168ce0fac2260fbc89d9636a6a3fa0b3bd770e0153888d29d1dc57495475"
        );
    }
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
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0900000000000000020000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c7e4c80648642b87cd2faf835db28626eaff5047b574d416e1fb22bd19b9297bb7a8ee764fa4fba0963dcf162ffa3904204919d1189f89d319cbc4c1d34bd160b1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93cac1b5eb59f37051761888666f417028fa560553dee2c63a36a18eaab28d7e6d132659483bf5b4976108dadfdacaa92ad1cbb772d0d684b70db192171884e6bd04"
    );
    assert_eq!(
        hex::encode(fat_pointer_digest(&fat_pointer)),
        "f4c0ba2343b3ccb320c9c89de3da692a7804ec2861a8fd6888af1eeb6b507011"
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
        "d7cf4a7fe197960485428a0ce8d59066950c542f7d29602116aebc7fd96560fb"
    );
}

/// The 2-signer pointer's `K` and `S`, its half of the commitment, and the
/// `hashBlockCommitments` that pairs that half with ZIP 244's commitment over the same roots.
/// Each digest is also composed here by hand from the serialized pointer, so the constants and
/// the code check each other.
#[test]
fn kat_hash_block_commitments_beside_zip_244() {
    let blake2b = |personal: &[u8; 16], input: &[u8]| -> [u8; 32] {
        blake2b_simd::Params::new()
            .hash_length(32)
            .personal(personal)
            .hash(input)
            .as_bytes()
            .try_into()
            .expect("32 byte array")
    };
    let fat_pointer = kat_fat_pointer();
    let serialized = fat_pointer.to_bytes();
    let (bft_info, rest) = serialized.split_at(44);
    let (count, pairs) = rest.split_at(2);
    let keys: Vec<u8> = pairs.chunks(96).flat_map(|pair| pair[..32].to_vec()).collect();
    let signatures: Vec<u8> = pairs.chunks(96).flat_map(|pair| pair[32..].to_vec()).collect();
    let signers_digest = blake2b(b"ZcashCLFatPtrKey", &[count, &keys[..]].concat());
    let signatures_digest = blake2b(b"ZcashCLFatPtrSig", &signatures);
    let commitment = blake2b(
        b"ZcashCLFatPtrCmt",
        &[bft_info, &signers_digest[..], &signatures_digest[..]].concat(),
    );

    let signers: Vec<PubKeyID> = fat_pointer.signatures.iter().map(|s| s.pub_key).collect();
    assert_eq!(fat_pointer_signers_digest(&signers), signers_digest);
    assert_eq!(fat_pointer_signatures_digest(&fat_pointer), signatures_digest);
    assert_eq!(fat_pointer_commitment(&fat_pointer), commitment);

    let zip_244 = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
        &ChainHistoryMmrRootHash::from([0x11; 32]),
        &AuthDataRoot::from([0x22; 32]),
        &[0; 32],
    );
    assert_eq!(
        hex::encode(fat_pointer_signers_digest(&signers)),
        "0caee64dfa8c82ec0a6ddd137d040aa2b7c0f66c550e6b987d1dfbf671fa3eb1"
    );
    assert_eq!(
        hex::encode(fat_pointer_signatures_digest(&fat_pointer)),
        "b580d33fc10508c2e3b2584998d6a8d54255eeeef30f4b1526749e9ad4302d59"
    );
    assert_eq!(
        hex::encode(fat_pointer_commitment(&fat_pointer)),
        "3272e72e0974797e2dd12a23e831751f6a777e6da6cba90007803eda9bdf1673"
    );
    assert_eq!(
        <[u8; 32]>::from(ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
            &zip_244,
            &commitment,
        )),
        blake2b(b"ZcashCLBlkCommit", &[<[u8; 32]>::from(zip_244), commitment].concat())
    );
    assert_eq!(
        hex::encode(<[u8; 32]>::from(
            ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
                &zip_244,
                &fat_pointer_commitment(&fat_pointer),
            )
        )),
        "76d6ca6619377999823b6144886a329cbfc41b2a84f268b551948d5669bde8c7"
    );
}
