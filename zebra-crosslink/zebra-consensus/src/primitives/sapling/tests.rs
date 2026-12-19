//! Tests for the Sapling bundle verifier.

use std::{sync::Arc, time::Duration};

use zebra_chain::{
    block::{Block, Height},
    parameters::{Network, NetworkUpgrade},
    serialization::ZcashDeserializeInto,
    transaction::{HashType, Transaction},
    transparent,
};

use super::{verify_single, Item, FALLBACK_PERMITS};

/// Returns the verification item for `tx`'s Sapling bundle under `nu`, if it has one.
fn item(tx: &Transaction, nu: NetworkUpgrade) -> Option<Item> {
    let all_previous_outputs: Arc<Vec<transparent::Output>> = Arc::new(Vec::new());
    let sighasher = tx.sighasher(nu, all_previous_outputs).ok()?;
    let bundle = sighasher.sapling_bundle()?;

    Some(Item::new(bundle, sighasher.sighash(HashType::ALL, None)))
}

/// Returns the item of a real mainnet V4 Sapling transaction, under the network upgrade it was
/// mined in, so it verifies. Transactions with transparent inputs are skipped, because their
/// sighash needs the outputs they spend, which are not in the test vectors.
fn mined_v4_sapling_item() -> Item {
    for (height, bytes) in zebra_test::vectors::MAINNET_BLOCKS.iter() {
        let block: Block = bytes.zcash_deserialize_into().expect("hard-coded test vector must deserialize");
        let nu = NetworkUpgrade::current(&Network::Mainnet, Height(*height));
        for tx in &block.transactions {
            if tx.inputs().is_empty() && matches!(tx.as_ref(), Transaction::V4 { .. }) {
                if let Some(item) = item(tx, nu) {
                    return item;
                }
            }
        }
    }
    panic!("mainnet test blocks must contain a V4 Sapling transaction without transparent inputs")
}

/// A fallback verification doesn't start while all the fallback permits are taken, so the items of
/// failed batches can't all use the Rayon pool at once, and nest until a thread's stack overflows.
#[tokio::test(flavor = "multi_thread")]
async fn fallback_verifications_are_bounded() {
    let _init_guard = zebra_test::init();

    let item = mined_v4_sapling_item();
    let permits = FALLBACK_PERMITS
        .acquire_many(rayon::current_num_threads().try_into().expect("thread count fits in u32"))
        .await
        .expect("semaphore is never closed");

    let mut verification = verify_single(item);

    assert!(
        tokio::time::timeout(Duration::from_secs(2), &mut verification).await.is_err(),
        "a fallback verification must wait while all the permits are taken"
    );

    drop(permits);

    verification.await.expect("a valid bundle verifies once a permit is available");
}
