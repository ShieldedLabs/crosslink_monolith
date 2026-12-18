//! Randomised property tests for Zcash blocks.

use std::{
    env,
    io::{ErrorKind, Write as _},
    sync::Arc,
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

    /// The header bytes before the fat pointer are a standard Zcash header, what a standard
    /// Equihash miner hashes, and the block hash is their `sha256d` at every version. A swapped
    /// pointer therefore keeps the hash, and the wallet's hash agrees with the node's.
    #[test]
    fn block_hash_omits_the_fat_pointer(
        header in any::<Header>(),
        version in prop_oneof![Just(4u32), 5u32..0x1_0000],
        pointer in any_fat_pointer(),
        other_pointer in any_fat_pointer(),
    ) {
        let _init_guard = zebra_test::init();

        let mut header = header;
        header.version = version;
        header.bft_info = pointer.bft_info();
        let mut swapped = header.clone();
        swapped.bft_info = other_pointer.bft_info();

        let mut prefix = Vec::new();
        header.zcash_serialize_without_fat_pointer(&mut prefix)?;
        let bytes = header.zcash_serialize_to_vec()?;
        prop_assert_eq!(prefix.len(), Solution::INPUT_LENGTH + 32 + Solution::SERIALIZED_SIZE);
        prop_assert!(bytes.starts_with(&prefix));
        prop_assert_eq!(bytes.len() == prefix.len(), version == 4);

        let mut writer = sha256d::Writer::default();
        writer.write_all(&prefix)?;
        prop_assert_eq!(header.hash(), Hash(writer.finish()));
        prop_assert_eq!(header.hash(), swapped.hash());

        // A header keeps its pointer's bft_info from version 5. Its block carries the pointer's
        // signatures in the certificate section after it, and reads back with both.
        let alone: Header = bytes.zcash_deserialize_into()?;
        let block = Block {
            header: Arc::new(header.clone()),
            certificate: pointer.certificate.clone(),
            transactions: Vec::new(),
        };
        let block_bytes = block.zcash_serialize_to_vec()?;
        let whole: Block = block_bytes.zcash_deserialize_into()?;
        prop_assert!(block_bytes.starts_with(&bytes));
        if version == 4 {
            prop_assert_eq!(alone.bft_info, BftInfo::NULL);
            prop_assert_eq!(block_bytes.len(), bytes.len() + 1);
            prop_assert!(whole.certificate.is_empty());
        } else {
            prop_assert_eq!(&alone, &header);
            prop_assert_eq!(block_bytes.len(), bytes.len() + pointer.certificate.serialized_size() + 1);
            prop_assert_eq!(&whole, &block);
            prop_assert_eq!(whole.fat_pointer(), pointer);
        }

        // A version 4 header is written without a pointer, which the wallet's reader requires.
        if version != 4 {
            let wallet_header = zcash_primitives::block::BlockHeader::read(&bytes[..])
                .expect("the wallet reads a header the node wrote");
            prop_assert_eq!(wallet_header.hash().0, header.hash().0);
        }
    }

    /// From FeaturenetUpgrade5 a non-null pointer's commitment is a two-level tree: ZIP 244's
    /// commitment, zero terminator and all, on the left, and `H(bft_info ‖ S)` on the right.
    /// From FeaturenetUpgrade2 until then the whole pointer's digest is ZIP 244's terminator, and
    /// a null pointer keeps ZIP 244's commitment at every height. Changing a root, `bft_info` or
    /// a signature changes the commitment wherever the commitment covers it.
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
    ) {
        let _init_guard = zebra_test::init();

        let blake2b = |personal: &[u8; 16], input: &[u8]| -> [u8; 32] {
            blake2b_simd::Params::new()
                .hash_length(32)
                .personal(personal)
                .hash(input)
                .as_bytes()
                .try_into()
                .expect("32 byte array")
        };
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
            ))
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
            let signatures = blake2b(b"ZcashCLFatPtrSig", &serialized[BFT_INFO_SIZE..]);
            let fat_pointer = blake2b(
                b"ZcashCLFatPtrCmt",
                &[&serialized[..BFT_INFO_SIZE], &signatures[..]].concat(),
            );
            blake2b(b"ZcashCLBlkCommit", &[zip_244([0; 32]), fat_pointer].concat())
        };
        prop_assert_eq!(commitment(history, auth, &pointer), expected);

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
                Certificate::from_parts(pointer.certificate.signer_bitmap().to_vec(), signatures)
                    .expect("the same bitmap and count")
            }
            None => Certificate::from_signers(1, [(0, zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]))])
                .expect("position 0 of eight"),
        };
        for changed in [changed_info, changed_signatures, other_pointer] {
            prop_assert_eq!(
                commitment(history, auth, &changed) == expected,
                changed == pointer || height < upgrade_2,
            );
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
