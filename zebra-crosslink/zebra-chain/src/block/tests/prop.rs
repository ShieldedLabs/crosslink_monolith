//! Randomised property tests for Zcash blocks.

use std::{
    env,
    io::{ErrorKind, Write as _},
};

use proptest::{prelude::*, test_runner::Config};

use hex::{FromHex, ToHex};

use zebra_test::prelude::*;

use crate::{
    parameters::{
        testnet::{ConfiguredActivationHeights, RegtestParameters},
        GENESIS_PREVIOUS_BLOCK_HASH,
    },
    serialization::{sha256d, SerializationError, ZcashDeserializeInto, ZcashSerialize},
    work::equihash::Solution,
};

use super::super::{
    arbitrary::{allow_all_transparent_coinbase_spends, any_fat_pointer, PREVOUTS_CHAIN_HEIGHT},
    *,
};

const DEFAULT_BLOCK_ROUNDTRIP_PROPTEST_CASES: u32 = 16;

fn blake2b(personal: &[u8; 16], input: &[u8]) -> [u8; 32] {
    blake2b_simd::Params::new()
        .hash_length(32)
        .personal(personal)
        .hash(input)
        .as_bytes()
        .try_into()
        .expect("32 byte array")
}

/// `(K, S, H(bft_info ‖ K ‖ S))` for `pointer`, composed from its serialized bytes (`bft_info`,
/// the 16-byte signer bitmap, then the tagged signatures) apart from the code under test.
fn composed_fat_pointer_commitment(pointer: &FatPointerToTFC) -> ([u8; 32], [u8; 32], [u8; 32]) {
    let serialized = pointer.to_bytes();
    let (bft_info, rest) = serialized.split_at(BFT_INFO_SIZE);
    let (bitmap, signatures) = rest.split_at(zcash_primitives::bft::SIGNER_BITMAP_LEN);
    let signers_digest = blake2b(b"ZcashCLFatPtrKey", bitmap);
    let signatures_digest = blake2b(b"ZcashCLFatPtrSig", signatures);
    let commitment = blake2b(
        b"ZcashCLFatPtrCmt",
        &[bft_info, &signers_digest[..], &signatures_digest[..]].concat(),
    );
    (signers_digest, signatures_digest, commitment)
}

/// `(K, S, commitment)` of `pointer` as the code computes them.
fn fat_pointer_parts(pointer: &FatPointerToTFC) -> ([u8; 32], [u8; 32], [u8; 32]) {
    (
        fat_pointer_signers_digest(pointer.certificate.signer_bitmap()),
        fat_pointer_signatures_digest(pointer),
        fat_pointer_commitment(pointer),
    )
}

proptest! {
    #[test]
    fn block_hash_roundtrip(hash in any::<Hash>()) {
        let _init_guard = zebra_test::init();

        let bytes = hash.zcash_serialize_to_vec()?;
        let other_hash: Hash = bytes.zcash_deserialize_into()?;

        prop_assert_eq![&hash, &other_hash];

        let bytes2 = other_hash
            .zcash_serialize_to_vec()
            .expect("vec serialization is infallible");
        prop_assert_eq![bytes, bytes2, "bytes must be equal if structs are equal"];
    }

    #[test]
    fn block_hash_display_fromstr_roundtrip(hash in any::<Hash>()) {
        let _init_guard = zebra_test::init();

        let display = format!("{hash}");
        let parsed = display.parse::<Hash>().expect("hash should parse");
        prop_assert_eq!(hash, parsed);
    }

    #[test]
    fn block_hash_hex_roundtrip(hash in any::<Hash>()) {
        let _init_guard = zebra_test::init();

        let hex_hash: String = hash.encode_hex();
        let new_hash = Hash::from_hex(hex_hash).expect("hex hash should parse");
        prop_assert_eq!(hash, new_hash);
    }

    #[test]
    fn blockheader_roundtrip(header in any::<Header>()) {
        let _init_guard = zebra_test::init();

        let bytes = header.zcash_serialize_to_vec()?;
        let other_header = bytes.zcash_deserialize_into()?;

        prop_assert_eq![&header, &other_header];

        let bytes2 = other_header
            .zcash_serialize_to_vec()
            .expect("vec serialization is infallible");
        prop_assert_eq![bytes, bytes2, "bytes must be equal if structs are equal"];
    }

    #[test]
    fn commitment_roundtrip(
        bytes in any::<[u8; 32]>(),
        network in any::<Network>(),
        block_height in any::<Height>()
    ) {
        let _init_guard = zebra_test::init();

        // just skip the test if the bytes don't parse, because there's nothing
        // to compare with
        if let Ok(commitment) = Commitment::from_bytes(bytes, &network, block_height) {
            let other_bytes = commitment.to_bytes();

            prop_assert_eq![bytes, other_bytes];
        }
    }

    /// Header-only decoding must never consume a following citation.
    #[test]
    fn block_hash_omits_the_fat_pointer(
        mut header in any::<Header>(),
        version in prop_oneof![Just(4u32), 5u32..0x1_0000, Just(6u32.reverse_bits())],
        pointer in any_fat_pointer(),
    ) {
        let _init_guard = zebra_test::init();

        header.version = version;
        let bytes = header.zcash_serialize_to_vec()?;
        prop_assert_eq!(bytes.len(), Solution::INPUT_LENGTH + 32 + Solution::SERIALIZED_SIZE);
        let mut writer = sha256d::Writer::default();
        writer.write_all(&bytes)?;
        prop_assert_eq!(header.hash(), Hash(writer.finish()));

        let mut prefix = bytes.clone();
        if header.logical_version() >= 5 {
            pointer.zcash_serialize(&mut prefix)?;
            prop_assert!(Block::zcash_deserialize_prefix(&bytes[..]).is_err());
        }
        let mut reader = &prefix[..];
        let wallet = zcash_primitives::block::BlockHeader::read(&mut reader)?;
        prop_assert_eq!(wallet.hash().0, header.hash().0);
        prop_assert_eq!(reader, &prefix[bytes.len()..]);
        let mut reader = &prefix[..];
        let read_back: Header = (&mut reader).zcash_deserialize_into()?;
        prop_assert_eq!(read_back.hash(), header.hash());
        prop_assert_eq!(reader, &prefix[bytes.len()..]);
        let (stored, stored_pointer) = Block::zcash_deserialize_prefix(&prefix[..])?;
        prop_assert_eq!(stored.as_ref(), &header);
        let expected = if header.logical_version() >= 5 { pointer } else { FatPointerToTFC::null() };
        prop_assert_eq!(stored_pointer, expected);
    }

    /// From FeaturenetUpgrade5 a non-null pointer's commitment is a two-level tree: ZIP 244's
    /// commitment, zero terminator and all, on the left, and `H(bft_info ‖ K ‖ S)` on the right.
    /// From FeaturenetUpgrade2 until then the whole pointer's digest is ZIP 244's terminator, and
    /// a null pointer keeps ZIP 244's commitment at every height. Changing a root, `bft_info` or
    /// a signature changes the commitment wherever the commitment covers it.
    ///
    /// A header carrying the commitment is written and read back, and its parsed commitment
    /// matches the one recomputed from the pointer it was read with, as the state's check
    /// recomputes it. From FeaturenetUpgrade5 that pointer stripped of its signatures, kept as
    /// `bft_info`, its signer bitmap and `S`, rebuilds the same commitment.
    #[test]
    fn block_commitments_pair_zip_244_with_the_fat_pointer(
        history in any::<[u8; 32]>(),
        auth in any::<[u8; 32]>(),
        pointer in prop_oneof![1 => Just(FatPointerToTFC::null()), 9 => any_fat_pointer()],
        other_pointer in any_fat_pointer(),
        upgrade_2 in 2u32..20,
        upgrade_5_gap in 1u32..20,
        height in 1u32..60,
        changed_byte in any::<prop::sample::Index>(),
        changed_bit in 0u8..8,
        header in any::<Header>(),
    ) {
        let _init_guard = zebra_test::init();

        let upgrade_5 = upgrade_2 + upgrade_5_gap;
        let network = Network::new_regtest(RegtestParameters::from(ConfiguredActivationHeights {
            nu5: Some(1),
            featurenet_upgrade_2: Some(upgrade_2),
            featurenet_upgrade_5: Some(upgrade_5),
            ..Default::default()
        }));
        let commitment = |history: [u8; 32], auth: [u8; 32], pointer: &FatPointerToTFC| {
            <[u8; 32]>::from(block_commitments_at(
                &network,
                Height(height),
                &ChainHistoryMmrRootHash::from(history),
                &merkle::AuthDataRoot::from(auth),
                pointer,
                None,
            ).unwrap())
        };

        let serialized = pointer.to_bytes();
        let zip_244 = |terminator: [u8; 32]| {
            blake2b(b"ZcashBlockCommit", &[history, auth, terminator].concat())
        };
        let expected = if pointer == FatPointerToTFC::null() || height < upgrade_2 {
            zip_244([0; 32])
        } else if height < upgrade_5 {
            zip_244(blake2b(b"ZcashCLFatPtrHsh", &serialized))
        } else {
            let (_, _, fat_pointer) = composed_fat_pointer_commitment(&pointer);
            blake2b(b"ZcashCLBlkCommit", &[zip_244([0; 32]), fat_pointer].concat())
        };
        prop_assert_eq!(commitment(history, auth, &pointer), expected);

        let mut header = header;
        header.version = 5;
        header.commitment_bytes = expected.into();
        let mut prefix = header.zcash_serialize_to_vec()?;
        pointer.zcash_serialize(&mut prefix)?;
        let (read_back, citation) = Block::zcash_deserialize_prefix(&prefix[..])?;
        prop_assert_eq!(read_back.as_ref(), &header);
        prop_assert_eq!(&citation, &pointer);
        match read_back.commitment(&network, Height(height)) {
            Ok(Commitment::ChainHistoryBlockTxAuthCommitment(actual)) => {
                prop_assert_eq!(<[u8; 32]>::from(actual), expected);
                prop_assert_eq!(commitment(history, auth, &citation), expected);
            }
            other => prop_assert!(
                NetworkUpgrade::Heartwood.activation_height(&network) == Some(Height(height)),
                "a block commitment at height {} parsed as {:?}",
                height,
                other,
            ),
        }
        if uses_bft_info_commitment(&network, Height(height), &citation) {
            let received = &citation;
            let signatures_digest = fat_pointer_signatures_digest(received);
            let stripped = fat_pointer_commitment_from_parts(
                &received.bft_info(),
                received.certificate.signer_bitmap(),
                &signatures_digest,
            );
            let zip_244 = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
                &ChainHistoryMmrRootHash::from(history),
                &merkle::AuthDataRoot::from(auth),
                &[0; 32],
            );
            prop_assert_eq!(
                <[u8; 32]>::from(ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
                    &zip_244,
                    &stripped,
                )),
                expected
            );
        }

        let mut changed_history = history;
        changed_history[changed_byte.index(32)] ^= 1 << changed_bit;
        prop_assert_ne!(commitment(changed_history, auth, &pointer), expected);
        let mut changed_auth = auth;
        changed_auth[changed_byte.index(32)] ^= 1 << changed_bit;
        prop_assert_ne!(commitment(history, changed_auth, &pointer), expected);

        let mut changed_info = pointer.clone();
        changed_info.vote_for_block_without_finalizer_public_key
            [changed_byte.index(BFT_INFO_SIZE)] ^= 1 << changed_bit;
        let mut changed_signatures = pointer.clone();
        let mut signatures = pointer.certificate.signatures().to_vec();
        changed_signatures.certificate = match signatures.first_mut() {
            Some(signature) => {
                let body = signature.body_mut();
                body[changed_byte.index(body.len())] ^= 1 << changed_bit;
                Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures)
                    .expect("the same bitmap and count")
            }
            None => Certificate::from_signers([(0, zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]))])
                .expect("position 0"),
        };
        for changed in [changed_info, changed_signatures, other_pointer] {
            prop_assert_eq!(
                commitment(history, auth, &changed) == expected,
                changed == pointer || height < upgrade_2,
            );
        }
    }

    /// `K` binds who signed and `S` what they signed. A changed signature byte changes `S` and
    /// the commitment and leaves `K`; a signer moved, added or removed changes `K` and the
    /// commitment. The commitment from a pointer's stripped parts is its full commitment, and
    /// both match a composition of the hashes written out apart from the code.
    #[test]
    fn fat_pointer_commitment_binds_signers_apart_from_signatures(
        pointer in any_fat_pointer(),
        signer in any::<prop::sample::Index>(),
        seat in any::<prop::sample::Index>(),
        changed_byte in any::<prop::sample::Index>(),
        changed_bit in 0u8..8,
        added_signature in any::<([u8; 32], [u8; 32])>(),
    ) {
        use zcash_primitives::bft::{scheme::TaggedSignature, CERTIFICATE_SEATS};

        let _init_guard = zebra_test::init();

        let (signers_digest, signatures_digest, commitment) = fat_pointer_parts(&pointer);
        prop_assert_eq!(
            (signers_digest, signatures_digest, commitment),
            composed_fat_pointer_commitment(&pointer)
        );
        prop_assert_eq!(
            fat_pointer_commitment_from_parts(
                &pointer.bft_info(),
                pointer.certificate.signer_bitmap(),
                &signatures_digest,
            ),
            commitment
        );

        // The pointer with these signers, in seat order.
        let signed_by = |mut signed: Vec<(usize, TaggedSignature)>| {
            signed.sort_by_key(|(position, _)| *position);
            let certificate = Certificate::from_signers(signed).expect("distinct seats inside the bitmap");
            pointer.bft_info().with_certificate(certificate)
        };
        let signed: Vec<(usize, TaggedSignature)> =
            pointer.certificate.iter().map(|(position, signature)| (position, signature.clone())).collect();
        let free: Vec<usize> = (0..CERTIFICATE_SEATS)
            .filter(|position| signed.iter().all(|(taken, _)| taken != position))
            .collect();
        let n = signed.len();
        if n > 0 {
            let i = signer.index(n);

            let mut changed = signed.clone();
            let body = changed[i].1.body_mut();
            body[changed_byte.index(body.len())] ^= 1 << changed_bit;
            let (changed_signers, changed_signatures, changed_commitment) = fat_pointer_parts(&signed_by(changed));
            prop_assert_eq!(changed_signers, signers_digest);
            prop_assert_ne!(changed_signatures, signatures_digest);
            prop_assert_ne!(changed_commitment, commitment);

            if !free.is_empty() {
                let mut moved = signed.clone();
                moved[i].0 = free[seat.index(free.len())];
                let (moved_signers, _, moved_commitment) = fat_pointer_parts(&signed_by(moved));
                prop_assert_ne!(moved_signers, signers_digest);
                prop_assert_ne!(moved_commitment, commitment);
            }

            let mut removed = signed.clone();
            removed.remove(i);
            let (removed_signers, _, removed_commitment) = fat_pointer_parts(&signed_by(removed));
            prop_assert_ne!(removed_signers, signers_digest);
            prop_assert_ne!(removed_commitment, commitment);
        }

        if !free.is_empty() {
            let mut signature = [0; 64];
            signature[..32].copy_from_slice(&added_signature.0);
            signature[32..].copy_from_slice(&added_signature.1);
            let mut added = signed.clone();
            added.push((free[seat.index(free.len())], TaggedSignature::ed25519(signature)));
            let added = signed_by(added);
            let (added_signers, _, added_commitment) = fat_pointer_parts(&added);
            prop_assert_ne!(added_signers, signers_digest);
            prop_assert_ne!(added_commitment, commitment);
            prop_assert_eq!(added_commitment, composed_fat_pointer_commitment(&added).2);
        }
    }
}

proptest! {
    // The block roundtrip test can be really slow, so we use fewer cases by
    // default. Set the PROPTEST_CASES env var to override this default.
    #![proptest_config(Config::with_cases(env::var("PROPTEST_CASES")
                                          .ok()
                                          .and_then(|v| v.parse().ok())
                                          .unwrap_or(DEFAULT_BLOCK_ROUNDTRIP_PROPTEST_CASES)))]

    #[test]
    fn block_roundtrip(block in any::<Block>(), network in any::<Network>()) {
        let _init_guard = zebra_test::init();

        let has_coinbase_sapling_spends = block.transactions.iter().any(|tx| {
            tx.is_coinbase() && tx.sapling_spends_per_anchor().count() > 0
        });

        let bytes = block.zcash_serialize_to_vec()?;

        // Check the block commitment
        let commitment = block.commitment(&network);
        if let Ok(commitment) = commitment {
            let commitment_bytes = commitment.to_bytes();
            prop_assert_eq![block.header.commitment_bytes.0, commitment_bytes];
        }

        if has_coinbase_sapling_spends {
            // GHSA-rgwx-8r98-p34c fix: the parser now rejects coinbase
            // transactions with Sapling spends before allocating.
            bytes.zcash_deserialize_into::<Block>()
                .expect_err("block with coinbase Sapling spends must be rejected");
        } else if bytes.len() <= MAX_BLOCK_BYTES as _ {
            // Check deserialization
            let other_block = bytes.zcash_deserialize_into()?;

            prop_assert_eq![&block, &other_block];

            let bytes2 = other_block
                .zcash_serialize_to_vec()
                .expect("vec serialization is infallible");
            prop_assert_eq![bytes, bytes2, "bytes must be equal if structs are equal"];
        } else {
            let serialization_err = bytes.zcash_deserialize_into::<Block>()
                .expect_err("blocks larger than the maximum size should fail");
            match serialization_err {
                SerializationError::Io(io_err) => {
                    prop_assert_eq![io_err.kind(), ErrorKind::UnexpectedEof];
                }
                _ => {
                    prop_assert!(false,
                                 "blocks larger than the maximum size should fail with an io::Error");
                }
            }
        }
    }
}

/// Test [`Block::coinbase_height`].
///
/// Also makes sure our coinbase strategy correctly generates blocks with
/// coinbase transactions.
#[test]
fn blocks_have_coinbase() -> Result<()> {
    let _init_guard = zebra_test::init();

    let strategy =
        LedgerState::coinbase_strategy(None, None, false).prop_flat_map(Block::arbitrary_with);

    proptest!(|(block in strategy)| {
        let has_coinbase = block.coinbase_height().is_some();
        prop_assert!(has_coinbase);
    });

    Ok(())
}

/// Make sure our genesis strategy generates blocks with the correct coinbase
/// height and previous block hash.
#[test]
fn block_genesis_strategy() -> Result<()> {
    let _init_guard = zebra_test::init();

    let strategy =
        LedgerState::genesis_strategy(None, None, None, false).prop_flat_map(Block::arbitrary_with);

    proptest!(|(block in strategy)| {
        prop_assert_eq!(block.coinbase_height(), Some(Height(0)));
        prop_assert_eq!(block.header.previous_block_hash, GENESIS_PREVIOUS_BLOCK_HASH);
    });

    Ok(())
}

/// Make sure our genesis partial chain strategy generates a chain with:
/// - correct coinbase heights
/// - correct previous block hashes
/// - no transparent spends in the genesis block, because genesis transparent outputs are ignored
#[test]
fn genesis_partial_chain_strategy() -> Result<()> {
    let _init_guard = zebra_test::init();

    let strategy = LedgerState::genesis_strategy(None, None, None, false).prop_flat_map(|init| {
        Block::partial_chain_strategy(
            init,
            PREVOUTS_CHAIN_HEIGHT,
            allow_all_transparent_coinbase_spends,
            false,
        )
    });

    proptest!(|(chain in strategy)| {
        let mut height = Height(0);
        let mut previous_block_hash = GENESIS_PREVIOUS_BLOCK_HASH;

        for block in chain {
            prop_assert_eq!(block.coinbase_height(), Some(height));
            prop_assert_eq!(block.header.previous_block_hash, previous_block_hash);

            // block 1 can have spends of transparent outputs
            // of previous transactions in the same block
            if height == Height(0) {
                prop_assert_eq!(
                    block
                        .transactions
                        .iter()
                        .flat_map(|t| t.inputs())
                        .filter_map(|i| i.outpoint())
                        .count(),
                    0,
                    "unexpected transparent prevout inputs at height {:?}: genesis transparent outputs are ignored",
                    height,
                );
            }

            height = Height(height.0 + 1);
            previous_block_hash = block.hash();
        }
    });

    Ok(())
}

/// Make sure our block height strategy generates a chain with:
/// - correct coinbase heights
/// - correct previous block hashes
#[test]
fn arbitrary_height_partial_chain_strategy() -> Result<()> {
    let _init_guard = zebra_test::init();

    let strategy = any::<Height>()
        .prop_flat_map(|height| LedgerState::height_strategy(height, None, None, false))
        .prop_flat_map(|init| {
            Block::partial_chain_strategy(
                init,
                PREVOUTS_CHAIN_HEIGHT,
                allow_all_transparent_coinbase_spends,
                false,
            )
        });

    proptest!(|(chain in strategy)| {
        let mut height = None;
        let mut previous_block_hash = None;

        for block in chain {
            if height.is_none() {
                prop_assert!(block.coinbase_height().is_some());
                height = block.coinbase_height();
            } else {
                height = Some(Height(height.unwrap().0 + 1));
                prop_assert_eq!(block.coinbase_height(), height);
                prop_assert_eq!(Some(block.header.previous_block_hash), previous_block_hash);
            }

            previous_block_hash = Some(block.hash());
        }
    });

    Ok(())
}
