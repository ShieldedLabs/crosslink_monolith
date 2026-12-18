//! Tests for ZIP-317 transaction selection for block template production

#![allow(clippy::unwrap_in_result)]

use zcash_keys::address::Address;
use zcash_transparent::address::TransparentAddress;

use zebra_chain::{
    amount::Amount,
    block::{max_block_bytes_at, FatPointerSignature, FatPointerToTFC, Height, PubKeyID},
    parameters::Network,
    transaction,
    transparent::OutPoint,
};
use zebra_node_services::mempool::TransactionDependencies;

use crate::methods::types::{get_block_template::MinerParams, transaction::TransactionTemplate};

use super::{non_transaction_block_bytes, select_mempool_transactions};

/// The bytes reserved for the header and transaction count must cover what
/// `Block::zcash_serialize` writes around the transactions, otherwise a full template
/// produces a block that no node can deserialize.
#[test]
fn reserves_header_and_transaction_count_bytes() {
    // 140 bytes of fixed-size header fields, a 1344-byte solution behind its 3-byte
    // length, the 44-byte bft_info, an empty certificate section, and the transaction count.
    let empty = non_transaction_block_bytes(&FatPointerToTFC::null());
    assert_eq!(empty, 140 + 3 + 1344 + 44 + 2 + 3);

    // Each signature adds a 32-byte identity and a tagged signature: 65 bytes for Ed25519.
    let signed = FatPointerToTFC {
        vote_for_block_without_finalizer_public_key: [0; zcash_primitives::bft::BFT_INFO_SIZE],
        signatures: vec![
            FatPointerSignature {
                pub_key: PubKeyID([0; 32]),
                vote_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
            };
            12
        ],
    };
    assert_eq!(non_transaction_block_bytes(&signed), empty + 12 * 97);
}

#[test]
fn excludes_tx_with_unselected_dependencies() {
    let network = Network::Mainnet;
    let mut mempool_tx_deps = TransactionDependencies::default();

    let unmined_tx = network
        .unmined_transactions_in_blocks(..)
        .next()
        .expect("should not be empty");

    mempool_tx_deps.add(
        unmined_tx.transaction.id.mined_id(),
        vec![OutPoint::from_usize(transaction::Hash([0; 32]), 0)],
    );

    assert_eq!(
        select_mempool_transactions(
            &network,
            Height(1_000_000),
            &MinerParams::from(Address::from(TransparentAddress::PublicKeyHash([0x7e; 20]))),
            vec![unmined_tx],
            mempool_tx_deps,
            None,
            &FatPointerToTFC::null(),
        ),
        vec![],
        "should not select any transactions when dependencies are unavailable"
    );
}

#[test]
fn includes_tx_with_selected_dependencies() {
    let network = Network::Mainnet;
    let unmined_txs: Vec<_> = network.unmined_transactions_in_blocks(..).take(3).collect();

    let dependent_tx1 = unmined_txs.first().expect("should have 3 txns");
    let dependent_tx2 = unmined_txs.get(1).expect("should have 3 txns");
    let independent_tx_id = unmined_txs
        .get(2)
        .expect("should have 3 txns")
        .transaction
        .id
        .mined_id();

    let mut mempool_tx_deps = TransactionDependencies::default();
    mempool_tx_deps.add(
        dependent_tx1.transaction.id.mined_id(),
        vec![OutPoint::from_usize(independent_tx_id, 0)],
    );
    mempool_tx_deps.add(
        dependent_tx2.transaction.id.mined_id(),
        vec![
            OutPoint::from_usize(independent_tx_id, 0),
            OutPoint::from_usize(transaction::Hash([0; 32]), 0),
        ],
    );

    let selected_txs = select_mempool_transactions(
        &network,
        Height(1_000_000),
        &MinerParams::from(Address::from(TransparentAddress::PublicKeyHash([0x7e; 20]))),
        unmined_txs.clone(),
        mempool_tx_deps.clone(),
        None,
        &FatPointerToTFC::null(),
    );

    assert_eq!(
        selected_txs.len(),
        2,
        "should select the independent transaction and 1 of the dependent txs, selected: {selected_txs:?}"
    );

    let selected_tx_by_id = |id| {
        selected_txs
            .iter()
            .find(|(_, tx)| tx.transaction.id.mined_id() == id)
    };

    let (dependency_depth, _) =
        selected_tx_by_id(independent_tx_id).expect("should select the independent tx");

    assert_eq!(
        *dependency_depth, 0,
        "should return a dependency depth of 0 for the independent tx"
    );

    let (dependency_depth, _) = selected_tx_by_id(dependent_tx1.transaction.id.mined_id())
        .expect("should select dependent_tx1");

    assert_eq!(
        *dependency_depth, 1,
        "should return a dependency depth of 1 for the dependent tx"
    );
}

/// A block with a 12-signer Bonsai certificate, the most seats a featurenet roster has, fits
/// with room for transactions from FeaturenetUpgrade3, where blocks may be 2 MB. Below it, the
/// 100,000-byte limit would leave under 5,000 bytes for the coinbase and every transaction. The
/// template reserves the certificate, and the block parses whole.
#[test]
fn twelve_signer_bonsai_certificate_block_fits() {
    use zebra_chain::{
        block::{Block, FEATURENET_SMALL_BLOCK_BYTES, MAX_BLOCK_BYTES},
        parameters::NetworkUpgrade,
        serialization::{ZcashDeserializeInto, ZcashSerialize},
    };
    use zcash_primitives::bft::scheme::{Scheme, TaggedSignature};

    let mut bonsai = vec![0; 1 + Scheme::Bonsai040.signature_len()];
    bonsai[0] = Scheme::Bonsai040 as u8;
    let bonsai = TaggedSignature::from_bytes(&bonsai).expect("a Bonsai-length tagged signature");
    assert_eq!(bonsai.as_bytes().len(), 7_813);
    let mut pointer = FatPointerToTFC::null();
    pointer.vote_for_block_without_finalizer_public_key[40..].copy_from_slice(&0x8000_0000u32.to_le_bytes());
    pointer.signatures = (0..12u8)
        .map(|i| FatPointerSignature { pub_key: PubKeyID([i; 32]), vote_signature: bonsai.clone() })
        .collect();
    assert_eq!(pointer.certificate_size(), 2 + 12 * (32 + 7_813));

    let reserved = non_transaction_block_bytes(&pointer);
    assert_eq!(reserved, non_transaction_block_bytes(&FatPointerToTFC::null()) + 12 * (32 + 7_813));
    assert_eq!(reserved, 95_676);
    assert!(FEATURENET_SMALL_BLOCK_BYTES - (reserved as u64) < 5_000);

    let network = Network::new_default_testnet();
    let height = NetworkUpgrade::FeaturenetUpgrade3
        .activation_height(&network)
        .expect("the featurenet schedules FeaturenetUpgrade3");
    assert_eq!(max_block_bytes_at(&network, height), MAX_BLOCK_BYTES);
    assert!(
        reserved as u64 + 1_000_000 < MAX_BLOCK_BYTES,
        "a {reserved}-byte certificate leaves at least 1,000,000 bytes for transactions"
    );

    // A real block carrying it: a test vector with a version 6 header.
    let mut block: Block = zebra_test::vectors::BLOCK_MAINNET_1_BYTES.zcash_deserialize_into().expect("parses");
    let mut header = (*block.header).clone();
    header.version = 6;
    header.bft_info = pointer.bft_info();
    block.header = header.into();
    block.certificate = pointer.signatures.clone();
    let bytes = block.zcash_serialize_to_vec().expect("serializes");
    assert!((bytes.len() as u64) < MAX_BLOCK_BYTES);
    let parsed: Block = bytes.zcash_deserialize_into().expect("a block with the certificate parses");
    assert_eq!(parsed.fat_pointer(), pointer);
    assert_eq!(parsed, block);
}

/// Checks that transaction selection reserves space for the block header and the transaction
/// count, which the height's limit ([`max_block_bytes_at`]) covers: a transaction exactly filling the remaining safe
/// budget is selected, and a transaction one byte larger is not (GHSA-95m2-vx53-v2jw).
#[test]
fn reserves_space_for_block_header_and_transaction_count() {
    let network = Network::Mainnet;
    let height = Height(1_000_000);
    let miner_params =
        MinerParams::from(Address::from(TransparentAddress::PublicKeyHash([0x7e; 20])));

    let coinbase_tx_size =
        TransactionTemplate::new_coinbase(&network, height, &miner_params, Amount::zero())
            .expect("valid coinbase transaction template")
            .data
            .as_ref()
            .len();

    let safe_budget = usize::try_from(max_block_bytes_at(&network, height)).expect("fits in memory")
        - non_transaction_block_bytes(&FatPointerToTFC::null())
        - coinbase_tx_size;

    let mut unmined_tx = network
        .unmined_transactions_in_blocks(..)
        .next()
        .expect("should not be empty");

    unmined_tx.transaction.size = safe_budget;

    assert_eq!(
        select_mempool_transactions(
            &network,
            height,
            &miner_params,
            vec![unmined_tx.clone()],
            TransactionDependencies::default(),
            None,
            &FatPointerToTFC::null(),
        )
        .len(),
        1,
        "should select a transaction exactly filling the safe block budget"
    );

    unmined_tx.transaction.size = safe_budget + 1;

    assert_eq!(
        select_mempool_transactions(
            &network,
            height,
            &miner_params,
            vec![unmined_tx],
            TransactionDependencies::default(),
            None,
            &FatPointerToTFC::null(),
        ),
        vec![],
        "should not select a transaction one byte over the safe block budget"
    );
}
