//! Test vectors for raw block, raw transaction, and header-only treestate RPCs.

use std::sync::Arc;

use tower::buffer::Buffer;

use zebra_chain::{
    block::Block,
    chain_sync_status::MockSyncStatus,
    chain_tip::NoChainTip,
    parameters::Network::Mainnet,
    serialization::{ZcashDeserializeInto, ZcashSerialize},
};
use zebra_network::address_book_peers::MockAddressBookPeers;
use zebra_node_services::BoxError;
use zebra_state::{ReadRequest, ReadResponse};
use zebra_test::mock_service::MockService;

use super::super::*;

/// The ordinary notification method subscribes before reading, stays pending while supplied
/// state answers are not final, and reads again after each watch update. This tests the RPC
/// method with mocked state answers and a real watch; it does not exercise HTTP or FIN storage.
#[tokio::test(flavor = "multi_thread")]
async fn notify_block_finality_waits_and_rechecks_after_each_watch_update() {
    let _init_guard = zebra_test::init();

    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        // Obtain the existing response wrapper without exporting another test API. Only the
        // local watch below supplies notifications to the RPC under test.
        let (_, actual_read_state, _, _) = zebra_state::init_test_services(&Mainnet).await;
        let mut listener = actual_read_state
            .oneshot(ReadRequest::CrosslinkFinalizedTipChange)
            .await
            .unwrap();
        let (updates, local_receiver) = tokio::sync::watch::channel(None);
        let ReadResponse::CrosslinkFinalizedTipChange(subscription) = &mut listener else {
            panic!("the real read service returns a FIN listener");
        };
        subscription.0 = local_receiver;

        let mempool: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let state: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let mut read_state: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let (_tx, rx) = tokio::sync::watch::channel(None);
        let (rpc, rpc_tx_queue) = RpcImpl::new(
            Mainnet,
            Default::default(),
            Default::default(),
            "0.0.1",
            "RPC test",
            Buffer::new(mempool, 1),
            Buffer::new(state, 1),
            Buffer::new(read_state.clone(), 1),
            MockService::build().for_unit_tests(),
            MockSyncStatus::default(),
            NoChainTip,
            MockAddressBookPeers::default(),
            rx,
            None,
        );
        let hash = zebra_chain::block::Hash([7; 32]);
        let notification = tokio::spawn(async move {
            rpc.notify_tfl_block_becomes_final_by_hash(GetBlockHashResponse::new(hash))
                .await
        });

        read_state
            .expect_request(ReadRequest::CrosslinkFinalizedTipChange)
            .await
            .respond(listener);
        for height in [1, 2] {
            read_state
                .expect_request(ReadRequest::CrosslinkBlockFinality(hash))
                .await
                .respond(ReadResponse::CrosslinkBlockFinality(
                    TFLBlockFinality::NotYetFinalized,
                ));
            read_state.expect_no_requests().await;
            assert!(
                !notification.is_finished(),
                "a pending answer must keep waiting"
            );
            let marker = if height == 1 {
                zebra_chain::block::Hash([1; 32])
            } else {
                hash
            };
            updates.send_replace(Some((zebra_chain::block::Height(height), marker)));
        }
        read_state
            .expect_request(ReadRequest::CrosslinkBlockFinality(hash))
            .await
            .respond(ReadResponse::CrosslinkBlockFinality(
                TFLBlockFinality::Finalized,
            ));
        assert_eq!(
            notification.await.unwrap(),
            Some(TFLBlockFinality::Finalized)
        );
        read_state.expect_no_requests().await;
        rpc_tx_queue.abort();
    })
    .await
    .expect("the notification request sequence completes within its deadline");
}

/// The first transaction lookup reads the old view. Every subsequent state request
/// reads the replacement view, including a follow-up in the very same RPC call.
/// Both views contain the transaction at height 2 but have different block hashes
/// and depths. The read services contain checkpoint-supplied fixture histories.
#[tokio::test(flavor = "multi_thread")]
async fn verbose_transaction_keeps_one_view_when_state_switches_during_call() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let _init_guard = zebra_test::init();
    let blocks: Vec<Arc<Block>> = zebra_test::vectors::CONTINUOUS_MAINNET_BLOCKS
        .values()
        .take(4)
        .map(|bytes| bytes.zcash_deserialize_into().unwrap())
        .collect();
    let old_best: Vec<_> = blocks[..3].iter().map(|b| b.hash().to_string()).collect();
    let old_hash = blocks[2].hash();
    let txid = blocks[2].transactions[0].hash();
    let (state, old_view, tip, _) =
        zebra_state::populated_state(blocks[..3].to_vec(), &Mainnet).await;

    let mut replacement = blocks;
    let block = Arc::make_mut(&mut replacement[2]);
    Arc::make_mut(&mut block.header).time += chrono::Duration::seconds(1);
    let new_hash = block.hash();
    assert_ne!(old_hash, new_hash);
    Arc::make_mut(&mut Arc::make_mut(&mut replacement[3]).header).previous_block_hash = new_hash;
    let new_best: Vec<_> = replacement.iter().map(|b| b.hash().to_string()).collect();
    let (_new_state, new_view, _, _) = zebra_state::populated_state(replacement, &Mainnet).await;
    println!(
        "WalletSwitch Inputs {}",
        serde_json::json!({
            "old": old_best,
            "new": new_best,
            "query": txid.to_string(),
            "occurrences": [old_hash.to_string(), new_hash.to_string()],
        })
    );

    let switched = Arc::new(AtomicBool::new(false));
    let read = tower::service_fn(move |request: ReadRequest| {
        let old_view = old_view.clone();
        let new_view = new_view.clone();
        let switched = switched.clone();
        async move {
            if matches!(&request, ReadRequest::AnyChainTransaction(id) if *id == txid)
                && !switched.swap(true, Ordering::SeqCst)
            {
                old_view.oneshot(request).await
            } else {
                new_view.oneshot(request).await
            }
        }
    });
    let mempool = tower::service_fn(|_req: mempool::Request| async {
        Ok::<_, BoxError>(mempool::Response::Transactions(vec![]))
    });
    let (_tx, rx) = tokio::sync::watch::channel(None);
    let (rpc, rpc_tx_queue) = RpcImpl::new(
        Mainnet,
        Default::default(),
        Default::default(),
        "0.0.1",
        "RPC test",
        Buffer::new(mempool, 1),
        state,
        Buffer::new(read, 1),
        MockService::build().for_unit_tests(),
        MockSyncStatus::default(),
        tip,
        MockAddressBookPeers::default(),
        rx,
        None,
    );
    let old = (old_hash.to_string(), 1);
    let new = (new_hash.to_string(), 2);
    for first in [true, false] {
        let reply = rpc
            .get_raw_transaction(txid.to_string(), Some(1), None)
            .await
            .unwrap();
        let json = serde_json::to_value(reply).unwrap();
        println!("WalletSwitch Reply {json}");
        assert_eq!(json["txid"], txid.to_string());
        assert_eq!(json["height"], 2);
        assert_eq!(json["in_active_chain"], true);
        let observed = (
            json["blockhash"].as_str().unwrap().to_owned(),
            json["confirmations"].as_i64().unwrap(),
        );
        assert!(
            observed == new || (first && observed == old),
            "hash and depth {observed:?} must share one view; old {old:?}, new {new:?}"
        );
    }
    rpc_tx_queue.abort();
}

/// Verbosity-0 `getblock` and `getrawtransaction` return byte-identical serialized payloads
/// when served from stored bytes.
#[tokio::test(flavor = "multi_thread")]
async fn rpc_getblock_and_getrawtransaction_verbosity_0_match_serialized_bytes() {
    let _init_guard = zebra_test::init();

    let blocks: Vec<Arc<Block>> = zebra_test::vectors::CONTINUOUS_MAINNET_BLOCKS
        .values()
        .map(|bytes| bytes.zcash_deserialize_into().unwrap())
        .collect();

    let mempool = tower::service_fn(|_req: mempool::Request| async {
        Ok::<_, BoxError>(mempool::Response::Transactions(vec![]))
    });
    let (state, read_state, tip, _) = zebra_state::populated_state(blocks.clone(), &Mainnet).await;
    let (_tx, rx) = tokio::sync::watch::channel(None);
    let (rpc, rpc_tx_queue) = RpcImpl::new(
        Mainnet,
        Default::default(),
        Default::default(),
        "0.0.1",
        "RPC test",
        Buffer::new(mempool, 1),
        Buffer::new(state, 1),
        Buffer::new(read_state, 1),
        MockService::build().for_unit_tests(),
        MockSyncStatus::default(),
        tip,
        MockAddressBookPeers::default(),
        rx,
        None,
    );

    for block in blocks {
        let height = block.coinbase_height().unwrap();
        let expected_block_bytes = block.zcash_serialize_to_vec().unwrap();
        assert_eq!(
            rpc.get_block(height.0.to_string(), Some(0))
                .await
                .expect("block exists"),
            GetBlockResponse::Raw(expected_block_bytes.clone().into())
        );

        for tx in &block.transactions {
            let expected_tx_bytes = tx.zcash_serialize_to_vec().unwrap();
            for block_hash in [None, Some(block.hash().to_string())] {
                assert_eq!(
                    rpc.get_raw_transaction(tx.hash().to_string(), Some(0), block_hash)
                        .await
                        .expect("transaction exists"),
                    GetRawTransactionResponse::Raw(expected_tx_bytes.clone().into())
                );
            }
        }
    }

    rpc_tx_queue.abort();
}

/// `z_gettreestate` reports a missing block, not empty trees, when an active pool's tree lookup
/// finds nothing after the header lookup succeeded.
#[tokio::test(flavor = "multi_thread")]
async fn z_get_treestate_reports_missing_block_when_tree_vanishes() {
    let _init_guard = zebra_test::init();

    let block: Arc<Block> = zebra_test::vectors::BLOCK_MAINNET_GENESIS_BYTES
        .zcash_deserialize_into()
        .unwrap();
    let hash = block.hash();

    for missing_orchard in [false, true] {
        // Sapling is active at both heights; Orchard only at the NU5 one.
        let height = if missing_orchard {
            zebra_chain::parameters::NetworkUpgrade::Nu5
        } else {
            zebra_chain::parameters::NetworkUpgrade::Sapling
        }
        .activation_height(&Mainnet)
        .unwrap();

        let mempool: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let state: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let mut read_state: MockService<_, _, _, BoxError> = MockService::build()
            .with_max_request_delay(std::time::Duration::from_secs(5))
            .for_unit_tests();
        let (_tx, rx) = tokio::sync::watch::channel(None);
        let (rpc, _rpc_tx_queue) = RpcImpl::new(
            Mainnet,
            Default::default(),
            Default::default(),
            "0.0.1",
            "RPC test",
            Buffer::new(mempool, 1),
            Buffer::new(state, 1),
            Buffer::new(read_state.clone(), 1),
            MockService::build().for_unit_tests(),
            MockSyncStatus::default(),
            NoChainTip,
            MockAddressBookPeers::default(),
            rx,
            None,
        );

        let treestate = tokio::spawn(async move { rpc.z_get_treestate(hash.to_string()).await });

        read_state
            .expect_request(ReadRequest::BlockHeader(hash.into()))
            .await
            .respond(ReadResponse::BlockHeader {
                header: block.header.clone(),
                hash,
                height,
                next_block_hash: None,
            });
        let sapling = read_state
            .expect_request(ReadRequest::AnyChainSaplingTree(hash))
            .await;
        if missing_orchard {
            sapling.respond(ReadResponse::SaplingTree(Some(Default::default())));
            read_state
                .expect_request(ReadRequest::AnyChainOrchardTree(hash))
                .await
                .respond(ReadResponse::OrchardTree(None));
        } else {
            sapling.respond(ReadResponse::SaplingTree(None));
        }

        let error = treestate
            .await
            .expect("task should not panic")
            .expect_err("a vanished tree should be an error");
        assert_eq!(error.code(), -8, "missing_orchard: {missing_orchard}");
        assert_eq!(
            error.message(),
            "the requested block is not in the main chain"
        );
    }
}

/// `z_gettreestate` maps missing-header errors to `-8` while preserving operational and
/// database corruption errors as `-1` (`LegacyCode::Misc`).
#[tokio::test(flavor = "multi_thread")]
async fn z_get_treestate_preserves_operational_errors() {
    let _init_guard = zebra_test::init();

    let hash = zebra_chain::block::Hash([0x11; 32]);
    for (state_err, expected_code, expected_message) in [
        (
            BoxError::from("block hash or height not found"),
            -8,
            "the requested block is not in the main chain",
        ),
        (
            BoxError::from(zebra_state::BlockReadError::CorruptBlock {
                height: zebra_chain::block::Height(42),
            }),
            -1,
            "corrupt block metadata at height Height(42)",
        ),
        (
            BoxError::from("unexpected read failure"),
            -1,
            "unexpected read failure",
        ),
    ] {
        let mempool: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let state: MockService<_, _, _, BoxError> = MockService::build().for_unit_tests();
        let mut read_state: MockService<_, _, _, BoxError> = MockService::build()
            .with_max_request_delay(std::time::Duration::from_secs(5))
            .for_unit_tests();
        let (_tx, rx) = tokio::sync::watch::channel(None);
        let (rpc, _rpc_tx_queue) = RpcImpl::new(
            Mainnet,
            Default::default(),
            Default::default(),
            "0.0.1",
            "RPC test",
            Buffer::new(mempool, 1),
            Buffer::new(state, 1),
            Buffer::new(read_state.clone(), 1),
            MockService::build().for_unit_tests(),
            MockSyncStatus::default(),
            NoChainTip,
            MockAddressBookPeers::default(),
            rx,
            None,
        );

        let treestate = tokio::spawn(async move { rpc.z_get_treestate(hash.to_string()).await });

        read_state
            .expect_request(ReadRequest::BlockHeader(hash.into()))
            .await
            .respond(Err(state_err));

        let error = treestate
            .await
            .expect("task should not panic")
            .expect_err("header read error should fail");
        assert_eq!(error.code(), expected_code);
        assert_eq!(error.message(), expected_message);
    }
}
