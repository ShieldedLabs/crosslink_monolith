//! Tests for finalized database blocks and transactions.

#![allow(clippy::unwrap_in_result)]

mod snapshot;
mod vectors;

/// A read can retain a chain snapshot while the writer advances the database.
/// New database transactions must not appear above the selected read tip.
#[test]
fn transaction_read_ignores_blocks_above_its_chain_snapshot() {
    use crate::{
        arbitrary::Prepare,
        service::{
            finalized_state::{DiskWriteBatch, FinalizedBlock, FinalizedState, Treestate},
            non_finalized_state::NonFinalizedState,
            read,
        },
        tests::FakeChainHelper,
        Config,
    };
    use std::sync::Arc;
    use zebra_chain::{
        amount::{DeferredPoolBalanceChange, NonNegative},
        parameters::Network::Mainnet,
        value_balance::ValueBalance,
    };

    let _guard = zebra_test::init();
    let mut state = NonFinalizedState::new(&Mainnet, Default::default());
    // The batch below writes no note commitment trees, which the check at shutdown looks for.
    let finalized = FinalizedState::new_with_debug(
        &Config::ephemeral(),
        &Mainnet,
        true,
        false,
    )
    .unwrap();
    finalized.set_finalized_value_pool(ValueBalance::<NonNegative>::fake_populated_pool());
    let parent = Arc::new(Mainnet.test_block(653599, 583999).unwrap());
    state
        .commit_new_chain(parent.clone().prepare(), &finalized)
        .unwrap();
    let selected = state.best_chain().cloned().unwrap();
    let later = parent.make_fake_child().make_fake_child();
    let tx_hash = later.transactions[0].hash();

    // Only the header and transaction indexes are read here. Updating these in
    // one atomic batch reproduces the finalized writer passing the cached tip.
    let block = FinalizedBlock::from_checkpoint_verified(
        later.into(),
        Treestate::default(),
        DeferredPoolBalanceChange::zero(),
    );
    let mut batch = DiskWriteBatch::new();
    batch.prepare_block_header_and_transaction_data_batch(&finalized.db.db, &block);
    finalized.db.write(batch).unwrap();
    assert!(finalized.db.transaction(tx_hash).unwrap().1 > selected.non_finalized_tip().0);

    let current = read::mined_transaction(
        None::<Arc<crate::service::non_finalized_state::Chain>>,
        &finalized.db,
        tx_hash,
    )
    .unwrap();
    assert_eq!(current.confirmations, 1);
    assert_eq!(current.height, block.height);
    let previous = read::mined_transaction(
        Some(selected.clone()),
        &finalized.db,
        parent.transactions[0].hash(),
    )
    .unwrap();
    assert_eq!(previous.confirmations, 1);
    assert_eq!(previous.best_chain_tip_hash, parent.hash());
    assert!(
        read::mined_transaction(Some(selected.clone()), &finalized.db, tx_hash).is_none(),
        "a transaction above the sampled tip cannot belong to that read view",
    );
    assert!(
        read::any_transaction(std::iter::once(&selected), &finalized.db, tx_hash).is_none(),
        "the any-chain reader must also reject a mined result above its sampled tip",
    );
    assert_eq!(
        read::depth(Some(&selected), &finalized.db, parent.hash()),
        Some(0)
    );
    assert_eq!(
        read::depth(
            None::<&Arc<crate::service::non_finalized_state::Chain>>,
            &finalized.db,
            block.hash
        ),
        Some(0),
    );
    assert_eq!(
        read::depth(Some(&selected), &finalized.db, block.hash),
        None,
        "a database block above the captured chain tip has no depth in that view",
    );
}

thread_local! {
    /// Commits a block between a missing-header read and the height-membership check.
    pub(super) static AFTER_MISSING_HEADER: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}
