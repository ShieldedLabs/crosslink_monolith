//! Synchronous, executor-free block verification.
//!
//! Zebra's normal path ([`crate::block::SemanticBlockVerifier`]) is a tower `Service` that
//! returns a boxed future, and its crypto goes through `tower_batch_control::Batch`
//! services which accumulate items across *independent callers* under a 64-item / 100ms
//! policy (see `MAX_BATCH_SIZE` / `MAX_BATCH_LATENCY` in `primitives.rs`). That policy is
//! correct for Zebra, which verifies many blocks concurrently behind a download lookahead.
//!
//! It is the worst case for a caller that commits one block at a time down a serially
//! dependent chain: a single block rarely contributes 64 items, so every block waits out
//! the full 100ms latency timer and then verifies a batch of two or three — paying all of
//! the latency for almost none of the batching.
//!
//! These functions verify with the batch boundary set to *one block* instead of "whatever
//! arrived in 100ms":
//!
//! - [`block_check_header`] and [`block_check_body`] call straight into [`crate::block::check`],
//!   in `SemanticBlockVerifier::call`'s order, except that the header time check runs before
//!   the merkle check: the header is checked before the body exists.
//! - [`block_verify_expensive`] runs, for each transaction, the same functions
//!   [`crate::transaction::BlockTxVerifier`] runs, and feeds the Sapling, Orchard and Ironwood
//!   bundles to the same `sapling_crypto` / `orchard` batch validators that the `Batch` services
//!   feed, flushed once per block with no timer, no channel, and no executor.
//!
//! Within-block batching keeps nearly all of the algorithmic win (a batch verification is
//! a single multi-scalar multiplication rather than N independent ones, so per-item cost
//! falls as the batch grows). What is given up is cross-block amortization, which is worth
//! close to nothing when blocks are verified one at a time anyway.
//!
//! @Note: batch verification is all-or-nothing — a failed batch does not say which item
//!        failed. Zebra wraps its batch services in `tower_fallback::Fallback` to re-verify
//!        individually and attribute the failure. Block verification does not need that:
//!        any invalid signature or proof invalidates the whole block. Attribution only
//!        matters for the mempool, so there is no fallback path here.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Utc};

use zebra_state::new_network::{BlockVerifyError, CheapBlockChecks};

use zebra_chain::{
    amount::{Amount, NonNegative},
    block::{self, Block, Height},
    parameters::{Network, NetworkUpgrade, ShieldedPoolFreezes},
    transparent,
};
use zebra_script::CachedFfiTransaction;

use crate::{
    block::{check, VerifyBlockError, MAX_BLOCK_SIGOPS},
    error::{BlockError, TransactionError},
    primitives::{
        halo2::{self, QueueBatchVerify},
        sapling::SAPLING,
    },
    transaction as tx,
};

/// The shielded pool freeze heights this node applies, or empty for the built-in ones. Callers
/// reach these functions through plain function pointers, which carry no configuration.
static SHIELDED_POOL_FREEZES: OnceLock<ShieldedPoolFreezes> = OnceLock::new();

/// Applies `freezes` instead of the built-in shielded pool freeze heights. Only the first call has
/// an effect, so it must come before any block is verified.
pub fn set_shielded_pool_freezes(freezes: ShieldedPoolFreezes) {
    let _ = SHIELDED_POOL_FREEZES.set(freezes);
}

/// Bridge from the consensus error types to the shared, crate-agnostic one.
///
/// `misbehavior_score` is carried across so the caller can weight or drop a peer without
/// having to name `VerifyBlockError` (which lives in a crate zebra-state cannot depend on).
impl From<VerifyBlockError> for BlockVerifyError {
    fn from(err: VerifyBlockError) -> Self {
        BlockVerifyError {
            misbehavior_score: err.misbehavior_score(),
            msg: err.to_string(),
        }
    }
}

/// The header-only checks: proof of work, difficulty, and header time.
///
/// Split out from the body checks so a caller reassembling a block from the network can run
/// these on the first fragment and drop a bad-PoW block without
/// downloading the rest. Everything after this point is protected by proof-of-work cost.
///
/// `alleged_height` is the height claimed by whoever supplied the block. It is NOT trusted
/// here: difficulty depends on height, so one is needed, but the value is only bound to the
/// header once [`block_check_body`] validates the merkle root and re-derives the height from
/// the coinbase transaction. A caller that runs this early MUST pass the same height to
/// `block_check_body`, which rejects the block if the claim was wrong.
///
/// `check_pow` is `false` for block proposals and for networks with PoW disabled — matching
/// the `request.is_proposal() || network.disable_pow()` branch in `SemanticBlockVerifier`.
///
/// `now` is passed in rather than read from the clock inside, so the caller controls it.
pub fn block_check_header(
    header: &block::Header,
    network: &Network,
    alleged_height: Height,
    now: DateTime<Utc>,
    check_pow: bool,
) -> Result<(), BlockVerifyError> {
    let hash = header.hash();

    if alleged_height > Height::MAX {
        Err(VerifyBlockError::from(BlockError::MaxHeight(
            alleged_height,
            hash,
            Height::MAX,
        )))?;
    }

    // @Volatile: the order below is load-bearing and must match `SemanticBlockVerifier`.
    // Difficulty goes first deliberately — it raises the cost of attacks that manipulate any
    // of the other fields, so it must not be reordered for tidiness.
    if check_pow {
        check::difficulty_is_valid(header, network, &alleged_height, &hash)
            .map_err(VerifyBlockError::from)?;
        check::equihash_solution_is_valid(header).map_err(VerifyBlockError::from)?;
    } else {
        check::difficulty_threshold_is_valid(header, network, &alleged_height, &hash)
            .map_err(VerifyBlockError::from)?;
    }

    check::time_is_valid_at(header, now, &alleged_height, &hash).map_err(VerifyBlockError::Time)?;

    Ok(())
}

/// Whether this copy of a block can be the one its header was made for, as far as the copy alone
/// shows: the certificate names only seats the active roster has, and the header commits to
/// `height`, which the coinbase names, and to the transactions.
///
/// [`block_check_body`] runs the same checks, so no valid block fails here. This is for a node that
/// was just served the block and may have to wait for its parent. It costs hashing the transactions,
/// so check the header's proof of work first.
pub fn block_check_copy(block: &Block, network: &Network, height: Height) -> Result<(), BlockVerifyError> {
    let check = || {
        check::fat_pointer_fits_active_roster(block, network, &block.hash())?;
        check::coinbase_height_is_committed(block, height)?;
        let transaction_hashes: Vec<_> = block.transactions.iter().map(|t| t.hash()).collect();
        check::transactions_match_merkle_root(block, &transaction_hashes)
    };
    check().map_err(|err| {
        // The error for a transaction does not say what is wrong with it.
        let msg = match &err {
            BlockError::Transaction(err) => err.to_string(),
            err => err.to_string(),
        };
        BlockVerifyError { msg, ..VerifyBlockError::from(err).into() }
    })
}

/// The body checks: the certificate's signature count, then bind the transactions to the header,
/// then the block-level subsidy rules.
///
/// The merkle check here is what makes the rest of the block trustworthy — until it passes,
/// the transactions (and therefore `coinbase_height()`) are not committed to by the PoW'd
/// header and an attacker can vary them freely. Anything that consumes the height, including
/// the crosslink fat-pointer gate, must run after this.
///
/// `header_height` is the height [`block_check_header`] ran its height-dependent rules at.
pub fn block_check_body(
    block: &Block,
    network: &Network,
    header_height: Height,
) -> Result<CheapBlockChecks, BlockVerifyError> {
    let hash = block.hash();
    // First: the certificate follows the header, and bounding its signatures needs nothing else.
    check::fat_pointer_fits_active_roster(block, network, &hash).map_err(VerifyBlockError::from)?;

    let height = block
        .coinbase_height()
        .ok_or(BlockError::MissingHeight(hash))
        .map_err(VerifyBlockError::from)?;

    // The height picks the network upgrade the checks below use, so check that the header commits
    // to it before anything reads it. See `SemanticBlockVerifier`.
    check::coinbase_height_is_committed(block, height).map_err(VerifyBlockError::from)?;

    // Computed once here and handed back: the merkle check needs them now, sighashing needs
    // them later, and re-deriving them means re-hashing every transaction in the block.
    let transaction_hashes: Arc<[_]> = block.transactions.iter().map(|t| t.hash()).collect();

    check::merkle_root_validity(network, block, &transaction_hashes)
        .map_err(VerifyBlockError::from)?;

    // Only now is the height bound to the PoW'd header. If it differs, the header's difficulty
    // rules ran against the wrong height. With a height taken from the block itself this cannot
    // happen, so it is a caller bug rather than peer misbehaviour.
    if height != header_height {
        return Err(BlockVerifyError {
            msg: format!("header was checked at height {header_height:?}, but the block is at {height:?}"),
            misbehavior_score: 0,
        });
    }

    // Bounds the shielded work of the checks after it.
    check::shielded_action_limits_are_valid(block, network, height, hash)
        .map_err(VerifyBlockError::from)?;

    let coinbase_tx = check::coinbase_is_first(block).map_err(VerifyBlockError::from)?;

    // From the NSM reissuance height, the subsidy depends on the pools after the parent block,
    // which these checks don't have, so the state checks it in contextual validation.
    let expected_subsidy_and_deferred_pool_balance_change =
        if zebra_chain::parameters::subsidy::nsm_reissuance_is_active(height, network) {
            None
        } else {
            let expected_block_subsidy =
                zebra_chain::parameters::subsidy::block_subsidy(height, network)
                    .map_err(|e| VerifyBlockError::from(BlockError::from(e)))?;

            let deferred_pool_balance_change =
                check::subsidy_is_valid(block, network, expected_block_subsidy)
                    .map_err(VerifyBlockError::from)?;

            Some((expected_block_subsidy, deferred_pool_balance_change))
        };

    tx::check::coinbase_outputs_are_decryptable(&coinbase_tx, network, height)
        .map_err(VerifyBlockError::Transaction)?;

    Ok(CheapBlockChecks {
        hash,
        height,
        transaction_hashes,
        coinbase_tx,
        expected_subsidy_and_deferred_pool_balance_change,
    })
}

/// Header and body checks together, in `SemanticBlockVerifier` order.
///
/// Convenience for callers that already hold the whole block and have no reason to split.
pub fn block_check_cheap(
    block: &Block,
    network: &Network,
    now: DateTime<Utc>,
    check_pow: bool,
) -> Result<CheapBlockChecks, BlockVerifyError> {
    // The height is re-derived and bound to the header inside `block_check_body`; passing it
    // here only satisfies the difficulty check's need for a height.
    let alleged_height = block
        .coinbase_height()
        .ok_or(BlockError::MissingHeight(block.hash()))
        .map_err(VerifyBlockError::from)?;

    block_check_header(&block.header, network, alleged_height, now, check_pow)?;
    block_check_body(block, network, alleged_height)
}

/// The expensive per-block verification: each transaction's version, network upgrade and staking
/// rules, transparent scripts, sigops and fees, and its proofs and signatures, with the Sapling and
/// the Orchard-circuit proofs batched once per verifying key.
///
/// Walks the block a single time. Per transaction it runs the checks
/// [`tx::BlockTxVerifier`] runs, through the same functions, and verifies scripts and Sprout
/// JoinSplits directly; it *collects* the Sapling, Orchard and Ironwood bundles without verifying
/// them. Only after the walk are the batches flushed, once each, for the whole block.
///
/// That is the same work Zebra's `Batch` services do, with the accumulation boundary moved
/// from "64 items or 100ms, across all concurrent callers" to "this block". A caller
/// committing one block at a time down a serially dependent chain never fills a 64-item batch,
/// so under the original policy it waits out the full latency timer and then verifies a batch
/// of two or three. Here there is no timer at all, and within-block batching still collapses
/// N verifications into one multi-scalar multiplication.
///
/// `lookup_utxo` resolves transparent outputs spent by this block that were created by
/// *earlier* blocks. Outputs created within this block are resolved internally and never reach
/// the closure. The caller owning the lookup is what lets this function be synchronous and
/// hold no state handle.
///
/// @Note: this is a *load*, not the spend check. Whether a spend is legal — the output exists,
///        is unspent, is correctly ordered within the chain, and is a mature coinbase — is
///        contextual, and is decided by `check::utxo::transparent_spend` in the state's write
///        task. That check is already synchronous; nothing here duplicates or replaces it.
///
/// @Note: batch verification is all-or-nothing — a failed batch does not say which item failed.
///        Zebra wraps its batch services in `tower_fallback::Fallback` to re-verify individually
///        and attribute the failure. Block verification does not need that: any invalid
///        signature or proof invalidates the whole block. Attribution only matters for the
///        mempool, so there is no fallback path here.
pub fn block_verify_expensive(
    block: &Block,
    network: &Network,
    cheap: &CheapBlockChecks,
    lookup_utxo: &dyn Fn(&transparent::OutPoint) -> Option<transparent::Utxo>,
) -> Result<HashMap<transparent::OutPoint, transparent::OrderedUtxo>, BlockVerifyError> {
    block_verify_expensive_with_shutdown(block, network, cheap, lookup_utxo, &zebra_chain::shutdown::is_shutting_down)
}

fn block_verify_expensive_with_shutdown(
    block: &Block,
    network: &Network,
    cheap: &CheapBlockChecks,
    lookup_utxo: &dyn Fn(&transparent::OutPoint) -> Option<transparent::Utxo>,
    should_stop: &dyn Fn() -> bool,
) -> Result<HashMap<transparent::OutPoint, transparent::OrderedUtxo>, BlockVerifyError> {
    // Only pure verification is cancellable. The caller checks shutdown again before
    // entering the writer and must not report this as a peer/consensus rejection.
    let check_shutdown = || {
        if should_stop() {
            Err(BlockVerifyError {
                msg: "verification cancelled for shutdown".to_string(),
                misbehavior_score: 0,
            })
        } else {
            Ok(())
        }
    };
    check_shutdown()?;
    let transaction_error = |err: TransactionError| BlockVerifyError::from(VerifyBlockError::Transaction(err));

    let nu = NetworkUpgrade::current(network, cheap.height);
    let block_context = tx::BlockContext {
        height: cheap.height,
        time: block.header.time,
        network_upgrade: nu,
    };
    let freezes = SHIELDED_POOL_FREEZES
        .get()
        .copied()
        .unwrap_or_else(|| ShieldedPoolFreezes::builtin(network));

    // Outputs created by earlier transactions in this same block. Spends of these can never be
    // resolved by the caller — they are not in any committed chain yet.
    let known_utxos = transparent::new_ordered_outputs(block, &cheap.transaction_hashes);

    let mut sapling_items = Vec::new();
    let mut orchard_batches: Vec<(&'static halo2::ItemVerifyingKey, orchard::bundle::BatchValidator)> = Vec::new();

    let mut block_sigops: u32 = 0;
    let mut block_miner_fees = Amount::<NonNegative>::zero();

    let load_utxo = |outpoint: transparent::OutPoint| {
        known_utxos
            .get(&outpoint)
            .map(|ordered| ordered.utxo.clone())
            .or_else(|| lookup_utxo(&outpoint))
            .ok_or_else(|| BlockVerifyError {
                msg: format!("could not load the output spent by transparent input {outpoint:?}"),
                misbehavior_score: 0,
            })
    };

    for (tx, &transaction_hash) in block.transactions.iter().zip(cheap.transaction_hashes.iter()) {
        check_shutdown()?;
        tx::check_block_context_rules(tx, &block_context, network, &freezes).map_err(transaction_error)?;

        // Resolve the outputs this transaction spends. Coinbase inputs have a null prevout and
        // spend nothing, so they contribute no entries. A legacy input spends only a legacy coin,
        // and a post-quantum (PQ) input only a PQ coin.
        let mut spent_utxos = HashMap::new();
        let mut spent_outputs = Vec::new();
        for (input_index, input) in tx.inputs().iter().enumerate() {
            let transparent::Input::PrevOut { outpoint, .. } = input else {
                continue;
            };
            let utxo = load_utxo(*outpoint)?;
            if utxo.is_pq() {
                return Err(transaction_error(TransactionError::LegacyInputSpendsPqCoin { input_index }));
            }
            spent_outputs.push(utxo.output.clone());
            spent_utxos.insert(*outpoint, utxo);
        }

        let mut pq_spent_outputs = Vec::new();
        for (pq_input_index, outpoint) in tx.pq_spent_outpoints().enumerate() {
            let utxo = load_utxo(outpoint)?;
            let pq_output = utxo
                .pq_output()
                .ok_or_else(|| transaction_error(TransactionError::PqInputSpendsLegacyCoin { pq_input_index }))?;
            pq_spent_outputs.push((outpoint, pq_output));
            spent_utxos.insert(outpoint, utxo);
        }

        tx::check::transparent_delta_matches_spent_coins(tx, &spent_utxos).map_err(transaction_error)?;

        // The sighash for v5+ binds the spent outputs (ZIP-244), so this has to be built even
        // for a shielded-only transaction.
        let cached = Arc::new(
            CachedFfiTransaction::new(tx.clone(), Arc::new(spent_outputs), Arc::new(pq_spent_outputs), nu)
                .map_err(|error| transaction_error(tx::sighasher_error(error, tx.version(), nu)))?,
        );

        let (miner_fee, sigops) =
            tx::block_transaction_fee_and_sigops(tx, &spent_utxos, &cached).map_err(transaction_error)?;

        // Saturating: a sum that would overflow already exceeds MAX_BLOCK_SIGOPS.
        block_sigops = block_sigops.saturating_add(sigops);

        // Coinbase transactions consume the miner fee, so they add nothing to the block total.
        if let Some(miner_fee) = miner_fee {
            block_miner_fees = (block_miner_fees + miner_fee).map_err(|source| {
                VerifyBlockError::from(BlockError::SummingMinerFees {
                    height: cheap.height,
                    hash: cheap.hash,
                    source,
                })
            })?;
        }

        let tx_id = tx::unmined_id(tx, transaction_hash);
        let items = tx::transaction_crypto_items(tx, nu, cached, tx_id).map_err(transaction_error)?;

        check_shutdown()?;
        items.verify_unbatched().map_err(transaction_error)?;

        sapling_items.extend(items.sapling);

        for (item, circuit) in items.orchard {
            check_shutdown()?;
            let key = circuit.verifying_key();
            check_shutdown()?;
            let batch = match orchard_batches.iter().position(|(batch_key, _)| std::ptr::eq(*batch_key, key)) {
                Some(index) => &mut orchard_batches[index].1,
                None => {
                    orchard_batches.push((key, orchard::bundle::BatchValidator::new(key)));
                    &mut orchard_batches.last_mut().expect("just pushed").1
                }
            };

            // `queue` rejects a bundle whose cross-address restriction is not supported by this
            // circuit's verifying key. Ignoring that would accept an invalid bundle.
            batch
                .queue(item)
                .map_err(|_| transaction_error(TransactionError::Halo2VerificationFailed))?;
        }
    }

    // Block-level totals.
    if block_sigops > MAX_BLOCK_SIGOPS {
        return Err(VerifyBlockError::from(BlockError::TooManyTransparentSignatureOperations {
            height: cheap.height,
            hash: cheap.hash,
            sigops: block_sigops,
        })
        .into());
    }

    if let Some((expected_block_subsidy, deferred_pool_balance_change)) =
        cheap.expected_subsidy_and_deferred_pool_balance_change
    {
        check::miner_fees_are_valid(
            &cheap.coinbase_tx,
            cheap.height,
            block_miner_fees,
            expected_block_subsidy,
            deferred_pool_balance_change,
            network,
        )
        .map_err(VerifyBlockError::from)?;
    }

    // A crypto batch itself is indivisible: finish it, then observe cancellation.
    // No state write has started, and the writer must still check before committing.
    check_shutdown()?;
    if !sapling_items.is_empty() {
        let mut validator = sapling_crypto::BatchValidator::new();

        for item in sapling_items {
            check_shutdown()?;
            // `queue` does the structural half and can reject immediately.
            if !item.queue(&mut validator) {
                return Err(transaction_error(TransactionError::SaplingVerificationFailed));
            }
        }

        let (spend_vk, output_vk) = SAPLING.verifying_keys();
        check_shutdown()?;
        if !validator.validate(&spend_vk, &output_vk, rand::rng()) {
            return Err(transaction_error(TransactionError::SaplingVerificationFailed));
        }
    }

    for (_key, validator) in orchard_batches {
        check_shutdown()?;
        if !validator.validate(rand::rng()) {
            return Err(transaction_error(TransactionError::Halo2VerificationFailed));
        }
    }

    check_shutdown()?;
    Ok(known_utxos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zebra_chain::serialization::ZcashDeserialize;

    /// What [`block_check_copy`] says to a valid block with a version 5 coinbase after `forge`. The
    /// block hash stays the block's own. [`block_check_body`] has to agree, or a node would drop
    /// peers for blocks it finds valid.
    fn check_v5_copy(forge: impl FnOnce(&mut Block)) -> Result<(), String> {
        let network = Network::Mainnet;
        let block = zebra_test::vectors::MAINNET_BLOCKS.values()
            .map(|bytes| Block::zcash_deserialize(&bytes[..]).unwrap())
            .find(|block| block.transactions[0].version() == 5)
            .expect("a vector has a version 5 coinbase");
        let mut copy = block.clone();
        forge(&mut copy);
        assert_eq!(copy.hash(), block.hash());
        let height = copy.coinbase_height().unwrap();
        let of_copy = block_check_copy(&copy, &network, height).map_err(|err| err.msg);
        let of_body = block_check_body(&copy, &network, height).map(|_| ()).map_err(|err| err.msg);
        assert_eq!(of_copy.is_ok(), of_body.is_ok(), "{of_copy:?}, {of_body:?}");
        of_copy
    }

    /// Names another height in the coinbase, which leaves the merkle root as it is.
    fn name_height(copy: &mut Block, height: u32) {
        let mut inputs = copy.transactions[0].inputs();
        let transparent::Input::Coinbase { height: in_script, .. } = &mut inputs[0] else {
            panic!("a coinbase has a coinbase input");
        };
        *in_script = Height(height);
        copy.transactions[0] = Arc::new(copy.transactions[0].as_ref().clone().with_transparent_inputs(inputs));
        assert_eq!(copy.coinbase_height(), Some(Height(height)));
    }

    #[test]
    fn a_copy_its_header_does_not_commit_to_is_refused() {
        let heights: [fn(&Block) -> u32; 2] = [|_| 1, |copy| copy.coinbase_height().unwrap().0 + 1];
        for height_of in heights {
            let refusal = check_v5_copy(|copy| name_height(copy, height_of(copy))).unwrap_err();
            assert!(refusal.contains("coinbase expiry"), "{refusal}");
        }
        let refusal = check_v5_copy(|copy| copy.transactions.push(copy.transactions[0].clone())).unwrap_err();
        assert!(refusal.contains("merkle root"), "{refusal}");
    }

    /// As `a_copy_its_header_does_not_commit_to_is_refused`, with the block's own bytes.
    #[test]
    fn a_copy_its_header_does_not_commit_to_is_refused_control() {
        assert_eq!(check_v5_copy(|copy| name_height(copy, copy.coinbase_height().unwrap().0)), Ok(()));
    }

    #[test]
    fn shutdown_cancels_before_utxo_lookup_or_crypto() {
        let network = Network::Mainnet;
        let canopy_height = NetworkUpgrade::Canopy.activation_height(&network).unwrap();
        let (_, bytes) = zebra_test::vectors::MAINNET_BLOCKS.iter()
            .find(|(height, _)| Height(**height) >= canopy_height)
            .expect("post-Canopy vector exists");
        let block = Block::zcash_deserialize(&bytes[..]).expect("valid block vector");
        let cheap = block_check_cheap(&block, &network, block.header.time, true).unwrap();
        let lookup = |_: &transparent::OutPoint| panic!("cancelled verification must not read state");

        let err = block_verify_expensive_with_shutdown(&block, &network, &cheap, &lookup, &|| true)
            .expect_err("shutdown must cancel before expensive checks");
        assert_eq!(err.misbehavior_score, 0);
        assert_eq!(err.msg, "verification cancelled for shutdown");

        // A request arriving after setup must also stop at the first transaction.
        let checks = std::cell::Cell::new(0);
        let should_stop = || {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        };
        let err = block_verify_expensive_with_shutdown(&block, &network, &cheap, &lookup, &should_stop)
            .expect_err("shutdown must be checked between transactions");
        assert_eq!(checks.get(), 2);
        assert_eq!(err.misbehavior_score, 0);
        assert_eq!(err.msg, "verification cancelled for shutdown");
    }

    /// The cheap checks must accept every known-good mainnet block vector the semantic path
    /// can verify. Heights below Canopy activation are excluded: `subsidy_is_valid` has an
    /// explicit `unreachable!` for them (pre-Canopy funding rules were never implemented,
    /// those heights are checkpoint-only territory), so `SemanticBlockVerifier` cannot
    /// verify them either and acceptance would be unfaithful.
    ///
    /// This is the faithfulness test for the phase-2 hoist: these blocks are all real and all
    /// valid, so any rejection here means a check was reordered, dropped, or given the wrong
    /// inputs relative to `SemanticBlockVerifier`.
    #[test]
    fn cheap_checks_accept_all_mainnet_vectors() {
        let network = Network::Mainnet;
        let canopy_height = NetworkUpgrade::Canopy
            .activation_height(&network)
            .expect("Canopy activation height is known on mainnet");
        let mut checked = 0;

        for (height, bytes) in zebra_test::vectors::MAINNET_BLOCKS.iter() {
            if Height(*height) < canopy_height {
                continue;
            }

            let block = Block::zcash_deserialize(&bytes[..]).expect("test vector is a valid block");

            // `time_is_valid_at` rejects blocks more than 2h ahead of `now`, and these vectors
            // are historical, so anchor `now` to each block's own header time.
            let now = block.header.time;

            let cheap = block_check_cheap(&block, &network, now, true)
                .unwrap_or_else(|e| panic!("mainnet block {height} was rejected: {}", e.msg));

            assert_eq!(cheap.height.0, *height, "height mismatch for block {height}");
            assert_eq!(cheap.hash, block.hash(), "hash mismatch for block {height}");
            assert_eq!(
                cheap.transaction_hashes.len(),
                block.transactions.len(),
                "transaction hash count mismatch for block {height}"
            );
            checked += 1;
        }

        // 9 post-Canopy vectors exist today; the floor guards against a filter change
        // silently emptying the loop, not against the vector set shrinking.
        assert!(checked >= 5, "expected several post-Canopy vectors, got {checked}");
    }

    /// A block whose PoW does not meet the difficulty threshold must be rejected, and the
    /// rejection must carry a misbehaviour score (these are peer-attributable failures).
    #[test]
    fn cheap_checks_reject_tampered_pow() {
        let network = Network::Mainnet;
        let bytes = zebra_test::vectors::MAINNET_BLOCKS
            .get(&1)
            .expect("block 1 vector exists");
        let mut block = Block::zcash_deserialize(&bytes[..]).expect("valid block");

        // Bump the nonce: the header no longer hashes below its own difficulty threshold.
        block.header = Arc::new({
            let mut header = block::Header::clone(&block.header);
            header.nonce = [0xff; 32].into();
            header
        });

        let err = block_check_cheap(&block, &network, block.header.time, true)
            .expect_err("tampered proof of work must be rejected");
        assert!(err.misbehavior_score > 0, "PoW failure should be peer-attributable: {err:?}");
    }
}
