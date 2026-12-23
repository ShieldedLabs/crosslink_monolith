//! Tests for the Halo2 Orchard Action verifier.
//!
//! The key correctness property of this module is the **era split**: the Orchard Action circuit
//! (and therefore its verifying key) changes across protocol eras — it was fixed at NU6.2 for a
//! variable-base scalar-multiplication soundness bug (GHSA-jfw5-j458-pfv6) and extended again at
//! NU6.3 with the cross-address restriction. A proof produced under one circuit does not verify
//! under another era's key. These tests guard that:
//!
//!   * a real pre-NU6.2 Orchard proof verifies under the pre-NU6.2 (insecure) key, so historical
//!     blocks still re-sync;
//!   * the same proof is **rejected** by the NU6.2 (fixed) key, so the verifier is not
//!     "fail-open" — it does not accept whatever it is handed regardless of era; and
//!   * the Orchard verifier routing ([`orchard_v5_verifier_for`] / [`orchard_v6_verifier`])
//!     selects the matching key by block era — in particular a v5 Orchard bundle at NU6.3 routes
//!     to the NU6.3 cross-address key (the same key as v6 Orchard and Ironwood), not the fixed key.

use std::sync::Arc;

use orchard::bundle::{Authorized, Bundle};
use zcash_protocol::value::ZatBalance;
use zebra_chain::{
    block::Block,
    parameters::NetworkUpgrade,
    serialization::ZcashDeserializeInto,
    transaction::{HashType, SigHash},
    transparent,
};

use super::{
    orchard_v5_verifier_for, orchard_v6_verifier, Item, VERIFIER_NU6_2, VERIFIER_NU6_3_ONWARD,
    VERIFIER_PRE_NU6_2, VERIFYING_KEY_NU6_2, VERIFYING_KEY_PRE_NU6_2,
};

/// Returns one real pre-NU6.2 Orchard bundle and its sighash, extracted from the mainnet test
/// blocks.
///
/// These mainnet blocks are NU5-era Orchard history, mined long before NU6.2, so their proofs
/// were produced by the historical (insecure) circuit and only verify under
/// [`VERIFYING_KEY_PRE_NU6_2`]. Transactions with transparent inputs are skipped because their
/// sighash needs the previous outputs they spend, which are not in the test vectors.
fn pre_nu6_2_bundle_and_sighash() -> (Bundle<Authorized, ZatBalance>, SigHash) {
    for bytes in zebra_test::vectors::MAINNET_BLOCKS.values() {
        let block: Block = bytes
            .zcash_deserialize_into()
            .expect("hard-coded test vector must deserialize");

        for tx in &block.transactions {
            if tx.orchard_shielded_data().is_none() || !tx.inputs().is_empty() {
                continue;
            }

            let all_previous_outputs: Arc<Vec<transparent::Output>> = Arc::new(Vec::new());
            let Ok(sighasher) = tx.sighasher(NetworkUpgrade::Nu5, all_previous_outputs) else {
                continue;
            };
            let Some(bundle) = sighasher.orchard_bundle() else {
                continue;
            };

            let sighash = sighasher.sighash(HashType::ALL, None);
            return (bundle, sighash);
        }
    }

    panic!("mainnet test blocks must contain a transparent-input-free Orchard transaction");
}

/// A real pre-NU6.2 Orchard proof verifies under the pre-NU6.2 key and is rejected by the
/// post-NU6.2 key.
///
/// This is the core guard for the era split: it proves the two keys are genuinely different and
/// that selecting the wrong era's key causes a hard verification failure. If the verifier ever
/// "fails open" (e.g. validates everything against a single key, like the rejected zcashd WIP
/// shortcut), the wrong-key assertion below would fail.
#[test]
fn pre_nu6_2_proof_only_verifies_under_pre_nu6_2_key() {
    let (bundle, sighash) = pre_nu6_2_bundle_and_sighash();

    // Correct era key: the historical proof must verify, so pre-NU6.2 history still re-syncs.
    assert!(
        Item::new(bundle.clone(), sighash).verify_single(&VERIFYING_KEY_PRE_NU6_2),
        "a real pre-NU6.2 Orchard proof must verify under the pre-NU6.2 (insecure) key"
    );

    // Wrong era key: the same proof must be rejected. This is the not-fail-open guarantee.
    assert!(
        !Item::new(bundle, sighash).verify_single(&VERIFYING_KEY_NU6_2),
        "a pre-NU6.2 Orchard proof must be REJECTED by the post-NU6.2 (fixed) key; \
         verifying it would mean the era selection is fail-open"
    );
}

/// The Orchard verifier routing selects the correct key by block era (network upgrade).
///
/// We compare service identity by pointer: the routing functions return a borrow of one of the
/// three global `Lazy` services, so routing to the wrong service is exactly routing to the wrong
/// key. The key correctness property guarded here is that the Orchard verifying key is a function
/// of the block era, NOT the transaction version: a **v5** Orchard bundle at NU6.3 routes to the
/// NU6.3 cross-address key — the same key as v6 Orchard and Ironwood — because the cross-address
/// restriction applies to every Orchard Action from NU6.3 onward regardless of transaction version
/// (ZIP 229), so it cannot be bypassed with a v5 transaction. Only NU6.2 uses the fixed key.
///
/// This is an async test because forcing the global `Lazy` verifiers builds their `Batch` layer,
/// which spawns a worker task and therefore needs a Tokio runtime.
#[tokio::test(flavor = "multi_thread")]
async fn orchard_verifier_routing_selects_the_correct_key() {
    let pre: &'static super::VerifierService = &VERIFIER_PRE_NU6_2;
    let post: &'static super::VerifierService = &VERIFIER_NU6_2;
    let post_nu6_3: &'static super::VerifierService = &VERIFIER_NU6_3_ONWARD;

    // v5 Orchard bundles before NU6.2 (incl. upgrades from before Orchard existed) route to the
    // insecure key, the only key pre-NU6.2 Orchard history verifies under.
    for nu in [
        NetworkUpgrade::Nu5,
        NetworkUpgrade::Nu6,
        NetworkUpgrade::Nu6_1,
    ] {
        assert!(
            std::ptr::eq(orchard_v5_verifier_for(nu), pre),
            "v5 Orchard at {nu:?} must route to the pre-NU6.2 (insecure) verifier"
        );
    }

    // NU6.2 — and only NU6.2 — uses the fixed key: it is active from the NU6.2 activation height
    // until NU6.3.
    assert!(
        std::ptr::eq(orchard_v5_verifier_for(NetworkUpgrade::Nu6_2), post),
        "v5 Orchard at NU6.2 must route to the post-NU6.2 (fixed) verifier"
    );

    // v5 Orchard bundles from NU6.3 onward route to the NU6.3 (cross-address) key, NOT the fixed
    // key — the cross-address restriction cannot be bypassed with a v5 transaction. This is the
    // regression guard for the routing bug.
    for nu in [NetworkUpgrade::Nu6_3, NetworkUpgrade::Nu7, NetworkUpgrade::Crosslink] {
        assert!(
            std::ptr::eq(orchard_v5_verifier_for(nu), post_nu6_3),
            "v5 Orchard at {nu:?} must route to the NU6.3 verifier, not the post-NU6.2 fixed key"
        );
    }

    // v6 Orchard + Ironwood bundles route to the same NU6.3 (cross-address) key.
    assert!(
        std::ptr::eq(orchard_v6_verifier(), post_nu6_3),
        "v6 Orchard/Ironwood must route to the NU6.3 verifier"
    );
}

/// A fallback verification doesn't start while all the fallback permits are taken, and its queued
/// job keeps its permit after its future is dropped. So the items of failed batches can't all be
/// queued on the Rayon pool, and nest until a thread's stack overflows (upstream Zebra's
/// GHSA-64rh-c68m-hq57).
#[tokio::test]
async fn fallback_verifications_are_bounded() {
    use std::{sync::Barrier, time::Duration};
    use tokio::sync::Semaphore;

    let (bundle, sighash) = pre_nu6_2_bundle_and_sighash();
    let threads = rayon::current_num_threads();
    // Fallbacks in other tests use the global permits, so this test counts its own.
    let fallback_permits = Arc::new(Semaphore::new(threads));

    let permits = fallback_permits
        .acquire_many(threads.try_into().expect("thread count fits in u32"))
        .await
        .expect("semaphore is never closed");

    let mut verification = Box::pin(super::Verifier::verify_single_spawning(
        Item::new(bundle.clone(), sighash),
        &VERIFYING_KEY_PRE_NU6_2,
        fallback_permits.clone(),
    ));

    assert!(
        tokio::time::timeout(Duration::from_secs(2), &mut verification).await.is_err(),
        "a fallback verification must wait while all the permits are taken"
    );

    drop(permits);

    verification.await.expect("a valid proof verifies once a permit is available");

    // A transaction's other checks drop its verification futures when one of them fails, so a
    // queued job must keep its permit. Keep every Rayon thread busy, so the job stays queued.
    let started = Arc::new(Barrier::new(threads + 1));
    let release = Arc::new(Barrier::new(threads + 1));
    for _ in 0..threads {
        let (started, release) = (started.clone(), release.clone());
        rayon::spawn(move || {
            started.wait();
            release.wait();
        });
    }
    started.wait();

    let mut queued = Box::pin(super::Verifier::verify_single_spawning(
        Item::new(bundle, sighash),
        &VERIFYING_KEY_PRE_NU6_2,
        fallback_permits.clone(),
    ));
    assert!(futures::poll!(&mut queued).is_pending());
    drop(queued);
    let available_permits = fallback_permits.available_permits();
    release.wait();

    assert_eq!(
        available_permits,
        threads - 1,
        "a queued verification keeps its permit after its future is dropped"
    );
}
