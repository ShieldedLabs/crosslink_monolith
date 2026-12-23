//! Asynchronous verification of transactions.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use chrono::{DateTime, Utc};
use futures::{
    stream::{FuturesUnordered, StreamExt},
    FutureExt,
};
use tokio::sync::oneshot;
use tower::{
    buffer::Buffer,
    timeout::{error::Elapsed, Timeout},
    util::BoxService,
    Service, ServiceExt,
};
use tracing::Instrument;

use zcash_protocol::value::ZatBalance;
use zcash_primitives::bft::{BondKey, PubKeyID, StakingParameters, ZcashCrosslinkParameters};
use zcash_primitives::transaction::TxId;

use zebra_chain::{
    amount::{Amount, NonNegative},
    block,
    parameters::{Network, NetworkUpgrade},
    serialization::DateTime32,
    transaction::{
        self, HashType, SigHash, Transaction, UnminedTx, UnminedTxId, VerifiedUnminedTx,
    },
    transparent,
};

use zebra_node_services::mempool;
use zebra_script::{CachedFfiTransaction, Sigops};
use zebra_state as zs;

use crate::{error::TransactionError, primitives, script, BoxError};

pub mod check;
#[cfg(test)]
mod tests;

/// A timeout applied to UTXO lookup requests.
///
/// The exact value is non-essential, but this should be long enough to allow
/// out-of-order verification of blocks (UTXOs are not required to be ready
/// immediately) while being short enough to:
///   * prune blocks that are too far in the future to be worth keeping in the
///     queue,
///   * fail blocks that reference invalid UTXOs, and
///   * fail blocks that reference UTXOs from blocks that have temporarily failed
///     to download, because a peer sent Zebra a bad list of block hashes. (The
///     UTXO verification failure will restart the sync, and re-download the
///     chain in the correct order.)
const UTXO_LOOKUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6 * 60);

/// A timeout applied to output lookup requests sent to the mempool. This is shorter than the
/// timeout for the state UTXO lookups because a block is likely to be mined every 75 seconds
/// after Blossom is active, changing the best chain tip and requiring re-verification of transactions
/// in the mempool.
///
/// This is how long Zebra will wait for an output to be added to the mempool before verification
/// of the transaction that spends it will fail.
const MEMPOOL_OUTPUT_LOOKUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long to wait after responding to a mempool request with a transaction that creates new
/// transparent outputs before polling the mempool service so that it will try adding the verified
/// transaction and responding to any potential `AwaitOutput` requests.
///
/// The last should be long enough for the mempool service's `Downloads` to finish processing the
/// response from the transaction verifier; the earlier ones catch it sooner, as it usually is.
/// Each poll is a cheap no-op once the transaction has been taken in.
const POLL_MEMPOOL_DELAYS: [std::time::Duration; 4] =
    [Duration::from_millis(1), Duration::from_millis(4), Duration::from_millis(15), Duration::from_millis(30)];

/// How long after a transaction verifies the last of the `POLL_MEMPOOL_DELAYS` polls is made.
#[cfg(test)]
const POLL_MEMPOOL_DELAY: std::time::Duration = Duration::from_millis(50);

/// A mempool transaction that embeds a consensus branch ID (v5 onward) reaches its signature,
/// script and proof checks only once that branch ID equals the one our upgrade schedule has
/// active at the verification height. So those checks run over the sighash and circuit the
/// transaction's author chose, and their failures don't depend on our upgrade schedule.
///
/// Established in [`MempoolTxVerifier`]'s `call`, which runs
/// [`check_structure_and_network_rules`] (and so [`check::consensus_branch_id`]) before
/// building the sighasher. Relied on by [`TransactionError::is_state_dependent`].
pub(crate) const ASSUME_EMBEDDED_BRANCH_ID_CHECKED_BEFORE_CRYPTO: () = ();

/// The spent outputs a mempool transaction's sighash and scripts are checked against are in the
/// order of its inputs, whether each came from the best chain or the mempool. An outpoint fixes
/// its output, so those checks don't depend on where we found the outputs.
///
/// Established in `MempoolTxVerifier::mempool_spent_utxos`, which fills one slot per input.
/// Relied on by [`TransactionError::is_state_dependent`].
pub(crate) const ASSUME_SPENT_OUTPUTS_IN_INPUT_ORDER: () = ();

/// Asynchronous verification of block transactions.
///
/// # Correctness
///
/// Transaction verification requests should be wrapped in a timeout, so that
/// out-of-order and invalid requests do not hang indefinitely. See the [`router`](`crate::router`)
/// module documentation for details.
pub struct BlockTxVerifier<ZS> {
    network: Network,
    state: Timeout<ZS>,
    script_verifier: script::Verifier,
}

impl<ZS> BlockTxVerifier<ZS>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
{
    /// Creates a new block transaction verifier.
    pub fn new(network: &Network, state: ZS) -> Self {
        Self {
            network: network.clone(),
            state: Timeout::new(state, UTXO_LOOKUP_TIMEOUT),
            script_verifier: script::Verifier,
        }
    }
}

/// Asynchronous verification of mempool transactions.
///
/// # Correctness
///
/// Transaction verification requests should be wrapped in a timeout, so that
/// out-of-order and invalid requests do not hang indefinitely. See the [`router`](`crate::router`)
/// module documentation for details.
pub struct MempoolTxVerifier<ZS, Mempool> {
    network: Network,
    state: Timeout<ZS>,
    mempool: Option<Timeout<Mempool>>,
    script_verifier: script::Verifier,
    mempool_setup_rx: oneshot::Receiver<Mempool>,
}

impl<ZS, Mempool> MempoolTxVerifier<ZS, Mempool>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
    Mempool: Service<mempool::Request, Response = mempool::Response, Error = BoxError>
        + Send
        + Clone
        + 'static,
    Mempool::Future: Send + 'static,
{
    /// Creates a new mempool transaction verifier.
    pub fn new(network: &Network, state: ZS, mempool_setup_rx: oneshot::Receiver<Mempool>) -> Self {
        Self {
            network: network.clone(),
            state: Timeout::new(state, UTXO_LOOKUP_TIMEOUT),
            mempool: None,
            script_verifier: script::Verifier,
            mempool_setup_rx,
        }
    }
}

impl<ZS>
    MempoolTxVerifier<
        ZS,
        Buffer<BoxService<mempool::Request, mempool::Response, BoxError>, mempool::Request>,
    >
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
{
    /// Creates a new mempool transaction verifier for tests using a closed
    /// mempool setup channel receiver.
    #[cfg(test)]
    pub fn new_for_tests(network: &Network, state: ZS) -> Self {
        Self {
            network: network.clone(),
            state: Timeout::new(state, UTXO_LOOKUP_TIMEOUT),
            mempool: None,
            script_verifier: script::Verifier,
            mempool_setup_rx: oneshot::channel().1,
        }
    }
}

/// A request to verify a transaction as part of a block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockRequest {
    /// The mined transaction ID of `transaction`.
    /// Used for efficiency: callers should already have this,
    /// so no need to recompute it in the verifier.
    pub transaction_hash: transaction::Hash,
    /// The transaction itself.
    pub transaction: Arc<Transaction>,
    /// Additional UTXOs which are known at the time of verification.
    pub known_utxos: Arc<HashMap<transparent::OutPoint, transparent::OrderedUtxo>>,
    /// The height of the block containing this transaction.
    pub height: block::Height,
    /// The time that the block was mined.
    pub time: DateTime<Utc>,
}

/// A request to verify a transaction as part of the mempool.
///
/// Mempool transactions do not have any additional UTXOs.
///
/// Note: coinbase transactions are invalid in the mempool.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MempoolRequest {
    /// The transaction itself.
    pub transaction: UnminedTx,
    /// The height of the next block.
    ///
    /// The next block is the first block that could possibly contain a
    /// mempool transaction.
    pub height: block::Height,
}

/// A response to a block transaction verification request.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockResponse {
    /// The witnessed transaction ID for this transaction.
    ///
    /// [`BlockResponse`] responses can be uniquely identified by
    /// [`UnminedTxId::mined_id`], because the block's authorizing data root
    /// will be checked during contextual validation.
    pub tx_id: UnminedTxId,

    /// The miner fee for this transaction.
    ///
    /// `None` for coinbase transactions.
    ///
    /// # Consensus
    ///
    /// > The remaining value in the transparent transaction value pool
    /// > of a coinbase transaction is destroyed.
    ///
    /// <https://zips.z.cash/protocol/protocol.pdf#transactions>
    pub miner_fee: Option<Amount<NonNegative>>,

    /// The total number of transparent signature operations counted for block
    /// verification in this transaction: legacy sigops plus P2SH sigops.
    ///
    /// This value is used to enforce the block-level `MAX_BLOCK_SIGOPS` limit.
    pub sigops: u32,
}

/// A response to a mempool transaction verification request.
#[derive(Clone, Debug, PartialEq)]
pub struct MempoolResponse {
    /// The full content of the verified mempool transaction.
    /// Also contains the transaction fee and other associated fields.
    ///
    /// Mempool transactions always have a transaction fee,
    /// because coinbase transactions are rejected from the mempool.
    ///
    /// [`MempoolResponse`] responses are uniquely identified by the
    /// [`UnminedTxId`] variant for their transaction version.
    pub transaction: VerifiedUnminedTx,

    /// A list of spent [`transparent::OutPoint`]s that were found in
    /// the mempool's list of `created_outputs`.
    ///
    /// Used by the mempool to determine dependencies between transactions
    /// in the mempool and to avoid adding transactions with missing spends
    /// to its verified set.
    pub spent_mempool_outpoints: Vec<transparent::OutPoint>,
}

#[cfg(any(test, feature = "proptest-impl"))]
impl From<VerifiedUnminedTx> for MempoolResponse {
    fn from(transaction: VerifiedUnminedTx) -> Self {
        MempoolResponse {
            transaction,
            spent_mempool_outpoints: Vec::new(),
        }
    }
}

impl<ZS> Service<BlockRequest> for BlockTxVerifier<ZS>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
{
    type Response = BlockResponse;
    type Error = TransactionError;
    type Future =
        Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send + 'static>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Block verification has no deferred startup dependencies: all required state is
        // provided at construction, and any missing UTXOs are handled during request
        // processing via state lookups.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: BlockRequest) -> Self::Future {
        let script_verifier = self.script_verifier;
        let network = self.network.clone();
        let state = self.state.clone();

        let tx = req.transaction.clone();
        // Reuse the caller's precomputed hash instead of calling `Transaction::unmined_id()`,
        // which would re-serialize and re-hash the whole transaction.
        // `Transaction::auth_digest()` returns `None` for exactly the versions that
        // `UnminedTxId::from(&Transaction)` maps to `Legacy` (v1-v4), and `Some` for those it
        // maps to `Witnessed` (v5 onward), so deriving the variant from it stays correct if a
        // later transaction version is added.
        let tx_id = match tx.auth_digest() {
            None => UnminedTxId::Legacy(req.transaction_hash),
            Some(auth_digest) => UnminedTxId::Witnessed(transaction::WtxId {
                id: req.transaction_hash,
                auth_digest,
            }),
        };
        let height = req.height;
        let time = req.time;
        let known_utxos = req.known_utxos.clone();
        let nu = NetworkUpgrade::current(&network, height);
        let span = tracing::debug_span!("tx", ?tx_id);

        async move {
            tracing::trace!(?tx_id, ?req, "got tx verify request");

            // NOTE: Crosslink short-circuited here on a transaction already verified in the
            // mempool. Upstream split the verifier into BlockTxVerifier and MempoolTxVerifier,
            // and the block path no longer holds a mempool handle, so the cache lookup is gone.
            // @todo(crosslink): reinstate the fast path on MempoolTxVerifier if it mattered for
            // block-verification throughput.

            // Do quick checks first
            check_block_transaction(tx.as_ref(), height, time, &network)?;

            tracing::trace!(?tx_id, "passed quick checks");

            // "The consensus rules applied to valueBalance, vShieldedOutput, and bindingSig
            // in non-coinbase transactions MUST also be applied to coinbase transactions."
            //
            // This rule is implicitly implemented during Sapling and Orchard verification,
            // because they do not distinguish between coinbase and non-coinbase transactions.
            //
            // Note: this rule originally applied to Sapling, but we assume it also applies to Orchard.
            //
            // https://zips.z.cash/zip-0213#specification

            // Load spent UTXOs from the block context and state.
            // The UTXOs are required for almost all the async checks.
            let (spent_utxos, spent_outputs) =
                Self::block_spent_utxos(tx.clone(), known_utxos, state.clone()).await?;

            let cached_ffi_transaction =
                Arc::new(CachedFfiTransaction::new(tx.clone(), Arc::new(spent_outputs), nu).map_err(|_| TransactionError::UnsupportedByNetworkUpgrade(tx.version(), nu))?);

            tracing::trace!(?tx_id, "got state UTXOs");

            let async_checks = transaction_crypto_items(tx.as_ref(), nu, cached_ffi_transaction.clone())?
                .into_async_checks(script_verifier);

            tracing::trace!(?tx_id, "awaiting async checks...");

            async_checks.check().await?;

            tracing::trace!(?tx_id, "finished async checks");

            let (miner_fee, sigops) =
                block_transaction_fee_and_sigops(tx.as_ref(), &spent_utxos, &cached_ffi_transaction)?;

            Ok(BlockResponse {
                tx_id,
                miner_fee,
                sigops,
            })
        }
            .inspect(move |result| {
                // Hide the transaction data to avoid filling the logs
                tracing::trace!(?tx_id, result = ?result.as_ref().map(|_tx| ()), "got tx verify result");
            })
            .instrument(span)
            .boxed()
    }
}

impl<ZS> BlockTxVerifier<ZS>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
{
    /// Looks up UTXOs spent by `tx` from the best chain state, also checking
    /// `known_utxos` for UTXOs from earlier transactions in the same block.
    ///
    /// Returns an `OutPoint -> Utxo` map and a vec of `Output`s in the same
    /// order as the matching inputs in `tx`.
    async fn block_spent_utxos(
        tx: Arc<Transaction>,
        known_utxos: Arc<HashMap<transparent::OutPoint, transparent::OrderedUtxo>>,
        state: Timeout<ZS>,
    ) -> Result<
        (
            HashMap<transparent::OutPoint, transparent::Utxo>,
            Vec<transparent::Output>,
        ),
        TransactionError,
    > {
        let inputs = tx.inputs();
        let mut spent_utxos = HashMap::new();
        // Pre-allocate with None so we can fill each slot by input index, preserving input order.
        let mut spent_outputs: Vec<Option<transparent::Output>> = vec![None; inputs.len()];

        for (input_idx, input) in inputs.iter().enumerate() {
            if let transparent::Input::PrevOut { outpoint, .. } = input {
                tracing::trace!("awaiting outpoint lookup");

                let utxo = if let Some(output) = known_utxos.get(outpoint) {
                    tracing::trace!("UTXO in known_utxos, discarding query");
                    output.utxo.clone()
                } else {
                    let response = state
                        .clone()
                        .oneshot(zebra_state::Request::AwaitUtxo(*outpoint))
                        .await
                        .map_err(|boxed_error| match boxed_error.downcast::<Elapsed>() {
                            Ok(_) => TransactionError::TransparentInputNotFound,
                            Err(boxed_error) => TransactionError::from(boxed_error),
                        })?;

                    if let zebra_state::Response::Utxo(utxo) = response {
                        utxo
                    } else {
                        unreachable!("AwaitUtxo always responds with Utxo")
                    }
                };
                tracing::trace!(?utxo, "got UTXO");
                spent_outputs[input_idx] = Some(utxo.output.clone());
                spent_utxos.insert(*outpoint, utxo);
            }
        }

        let spent_outputs: Vec<transparent::Output> = spent_outputs.into_iter().flatten().collect();

        Ok((spent_utxos, spent_outputs))
    }
}

impl<ZS, Mempool> Service<MempoolRequest> for MempoolTxVerifier<ZS, Mempool>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
    Mempool: Service<mempool::Request, Response = mempool::Response, Error = BoxError>
        + Send
        + Clone
        + 'static,
    Mempool::Future: Send + 'static,
{
    type Response = MempoolResponse;
    type Error = TransactionError;
    type Future =
        Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send + 'static>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Opportunistically install the mempool service once startup wiring provides it.
        // The verifier remains ready even before that happens: requests that require
        // mempool-only outputs will fail during verification if the mempool handle is
        // still unavailable.
        if self.mempool.is_none() {
            if let Ok(mempool) = self.mempool_setup_rx.try_recv() {
                self.mempool = Some(Timeout::new(mempool, MEMPOOL_OUTPUT_LOOKUP_TIMEOUT));
            }
        }

        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: MempoolRequest) -> Self::Future {
        let script_verifier = self.script_verifier;
        let network = self.network.clone();
        let state = self.state.clone();
        let mempool = self.mempool.clone();

        let tx = req.transaction.transaction.clone();
        let tx_id = req.transaction.id;
        let height = req.height;
        let unmined_tx = req.transaction.clone();
        let nu = NetworkUpgrade::current(&network, height);
        let span = tracing::debug_span!("tx", ?tx_id);

        async move {
            tracing::trace!(?tx_id, ?req, "got tx verify request");

            // Do quick checks first
            //
            // This includes the consensus branch ID check, which must stay ahead of the
            // sighasher and the crypto checks below.
            let () = ASSUME_EMBEDDED_BRANCH_ID_CHECKED_BEFORE_CRYPTO;
            check_structure_and_network_rules(tx.as_ref(), height, &network)?;

            // Validate the coinbase input consensus rules
            if tx.is_coinbase() {
                return Err(TransactionError::CoinbaseInMempool);
            }

            if !tx.is_valid_non_coinbase() {
                return Err(TransactionError::NonCoinbaseHasCoinbaseInput);
            }

            // A transaction larger than the next block may be is never mined (#457).
            let limit = block::max_block_bytes_at(&network, height);
            if unmined_tx.size as u64 > limit {
                return Err(TransactionError::TooLargeForBlock { size: unmined_tx.size as u64, limit, height });
            }

            // Validate `nExpiryHeight` consensus rules
            check::non_coinbase_expiry_height(&height, &tx)?;

            // Transaction invariants that apply regardless of request type or transaction version.
            // These are pure consensus rules over the transaction structure and must always hold.
            check_transaction_invariants(tx.as_ref(), height, &network)?;

            let params = network.crosslink_parameters();
            let staking = params.staking;
            check_staking_day_window(&tx, height, &params)?;
            check_staking_target_capability(&tx, &network)?;

            tracing::trace!(?tx_id, "passed quick checks");

            // FeaturenetUpgrade3 brings bond txids, and FeaturenetUpgrade4 the selected
            // withdrawal finality rule.
            let spends_bond_txids = NetworkUpgrade::FeaturenetUpgrade3
                .activation_height(&network)
                .is_some_and(|activation_height| height >= activation_height);
            let withdrawal_finality = zcash_primitives::bft::WITHDRAWAL_FINALITY.filter(|_| {
                NetworkUpgrade::FeaturenetUpgrade4
                    .activation_height(&network)
                    .is_some_and(|activation_height| height >= activation_height)
            });
            Self::check_mempool_staking_action_bond_state(&tx, height, &network, staking, spends_bond_txids, withdrawal_finality, state.clone()).await?;

            // Mempool transactions are checked against the next median-time-past from state.
            Self::verify_mempool_lock_time(tx.as_ref(), height, state.clone()).await?;

            // "The consensus rules applied to valueBalance, vShieldedOutput, and bindingSig
            // in non-coinbase transactions MUST also be applied to coinbase transactions."
            //
            // This rule is implicitly implemented during Sapling and Orchard verification,
            // because they do not distinguish between coinbase and non-coinbase transactions.
            //
            // Note: this rule originally applied to Sapling, but we assume it also applies to Orchard.
            //
            // https://zips.z.cash/zip-0213#specification

            // Load spent UTXOs from state.
            // The UTXOs are required for almost all the async checks.
            let (spent_utxos, spent_outputs, spent_mempool_outpoints) =
                Self::mempool_spent_utxos(tx.clone(), height, state.clone(), mempool.clone()).await?;

            // Mempool transactions have no block context, so there are no outputs from
            // earlier transactions in the same block to consider.
            check_maturity_height(tx.clone(), height, &network, &spent_utxos)?;

            // Reject non-standard input scripts (oversized or non-push-only
            // scriptSigs, and high-sigop P2SH redeem scripts) *before*
            // doing expensive script verification, to avoid DoS attacks on
            // the script interpreter.
            check::mempool_standard_input_scripts(tx.as_ref(), &spent_outputs)?;

            // Apply ZIP-317 policy before expensive cryptographic verification.
            let miner_fee = miner_fee(tx.as_ref(), &spent_utxos)?;
            let unpaid_actions = transaction::zip317::unpaid_actions(&unmined_tx, miner_fee);
            transaction::zip317::mempool_checks(unpaid_actions, miner_fee, unmined_tx.size)?;

            let cached_ffi_transaction =
                Arc::new(CachedFfiTransaction::new(tx.clone(), Arc::new(spent_outputs), nu).map_err(|_| TransactionError::UnsupportedByNetworkUpgrade(tx.version(), nu))?);

            tracing::trace!(?tx_id, "got state UTXOs");

            let async_checks = transaction_crypto_items(tx.as_ref(), nu, cached_ffi_transaction.clone())?
                .into_async_checks(script_verifier);

            // The async checks are lazy: nothing reaches a verifier until they are polled. Check
            // nullifiers and anchors first, because returning early does not remove items that are
            // already queued in a batch verifier, so a transaction the state rejects would still
            // cost its proofs (upstream Zebra's GHSA-2wx4-g5cf-32pf). Include service readiness in
            // the state deadline.
            let response = tokio::time::timeout(
                UTXO_LOOKUP_TIMEOUT,
                state.clone().oneshot(zs::Request::CheckBestChainTipNullifiersAndAnchors(
                    unmined_tx.clone(),
                )),
            )
            .await
            .map_err(BoxError::from)??;
            assert!(
                response == zs::Response::ValidBestChainTipNullifiersAndAnchors,
                "unexpected response to CheckBestChainTipNullifiersAndAnchors request"
            );

            tracing::trace!(?tx_id, "awaiting async checks...");

            async_checks.check().await?;

            tracing::trace!(?tx_id, "finished async checks");

            let sigops = tx.sigops().map_err(zebra_script::Error::from)?;

            // `spent_outputs` is in input order, see `ASSUME_SPENT_OUTPUTS_IN_INPUT_ORDER`.
            let spent_outputs = cached_ffi_transaction.all_previous_outputs().clone();

            let transaction = VerifiedUnminedTx::new(
                unmined_tx,
                miner_fee,
                sigops,
                cached_ffi_transaction.p2sh_sigops(),
                spent_outputs.into(),
            )?;

            if let Some(mut mempool) = mempool {
                tokio::spawn(async move {
                    // Best-effort polls of the mempool to provide a timely response to
                    // `sendrawtransaction` RPC calls or `AwaitOutput` mempool calls: the mempool
                    // takes a verified transaction in only when it is called.
                    for delay in POLL_MEMPOOL_DELAYS {
                        tokio::time::sleep(delay).await;
                        let _ = mempool
                            .ready()
                            .await
                            .expect("mempool poll_ready() method should not return an error")
                            .call(mempool::Request::CheckForVerifiedTransactions)
                            .await;
                    }
                });
            }

            Ok(MempoolResponse { transaction, spent_mempool_outpoints })
        }
            .inspect(move |result| {
                // Hide the transaction data to avoid filling the logs
                tracing::trace!(?tx_id, result = ?result.as_ref().map(|_tx| ()), "got tx verify result");
            })
            .instrument(span)
            .boxed()
    }
}

impl<ZS, Mempool> MempoolTxVerifier<ZS, Mempool>
where
    ZS: Service<zs::Request, Response = zs::Response, Error = BoxError> + Send + Clone + 'static,
    ZS::Future: Send + 'static,
    Mempool: Service<mempool::Request, Response = mempool::Response, Error = BoxError>
        + Send
        + Clone
        + 'static,
    Mempool::Future: Send + 'static,
{
    /// Checks a staking action against its bond as the next block, at `height`, would see it, so
    /// the mempool only holds actions that block could include. That is the bond at the best
    /// chain tip, unless a slash activating at `height` burns it first, and the hot keys published
    /// there. Blocks get the same rules from contextual validation in the state, against the chain
    /// they extend.
    async fn check_mempool_staking_action_bond_state(
        tx: &Transaction,
        height: block::Height,
        network: &Network,
        staking: StakingParameters,
        spends_bond_txids: bool,
        withdrawal_finality: Option<zcash_primitives::bft::WithdrawalFinality>,
        state: Timeout<ZS>,
    ) -> Result<(), TransactionError> {
        use zcash_primitives::transaction::StakingActionKind;

        let Some(staking_action) = tx.staking_action() else {
            return Ok(());
        };
        // A certificate names no bond; its version must be above the one in force at the tip, and
        // its identity must have stake, by bond or by bank, by the rules its block will be held to.
        // Otherwise anyone could replay an identity's mined certificate into the mempool, where it
        // would hold the identity's slot.
        if let Some(certificate) = staking_action.hot_key_certificate() {
            let identity = zcash_primitives::bft::PubKeyID(certificate.identity());
            let in_force = Self::published_hot_key(identity, state.clone()).await?.map(|published| published.key_version);
            zs::check::check_hot_key_version(identity, certificate.key_version, in_force).map_err(TransactionError::from)?;
            let zs::Response::IdentityStaked(staked) = state
                .oneshot(zs::Request::IdentityStakedForBlock { identity, height })
                .await
                .map_err(TransactionError::from)?
            else {
                unreachable!("IdentityStakedForBlock request always responds with IdentityStaked")
            };
            return zs::check::check_hot_key_staked(identity, staked).map_err(TransactionError::from);
        }
        // A reward conversion is the finalizer releasing its own bank value, so the hot key it
        // last published must have authorized exactly this (bond key, amount) on this chain.
        if let zcash_primitives::transaction::StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey, this_finalizer, amount_zats, finalizer_signature, ..
        } = staking_action
        {
            let published = Self::published_hot_key(*this_finalizer, state.clone()).await?;
            zs::check::check_reward_conversion_authorized(
                &network.genesis_hash().0,
                *this_finalizer,
                unique_pubkey,
                *amount_zats,
                finalizer_signature,
                published.as_ref(),
            )
            .map_err(TransactionError::from)?;
        }
        if staking_action.kind() == StakingActionKind::Null {
            return Ok(());
        }
        let bond_key = staking_action.bond_key();

        let zs::Response::BondInfo(bond_info) = state
            .clone()
            .oneshot(zs::Request::BondInfoForBlock { bond_key, height })
            .await
            .map_err(TransactionError::from)?
        else {
            unreachable!("BondInfoForBlock request always responds with BondInfo")
        };

        let finalizer_bank = if staking_action.kind() == StakingActionKind::ConvertFinalizerRewardToDelegationBond {
            let zs::Response::FinalizerRewardBalance(balance) = state
                .oneshot(zs::Request::FinalizerRewardBalance(staking_action.target_finalizer(&network.genesis_hash().0)))
                .await
                .map_err(TransactionError::from)?
            else {
                unreachable!("FinalizerRewardBalance request always responds with FinalizerRewardBalance")
            };
            balance
        } else {
            0
        };

        if staking_action.acts_on_existing_bond() {
            check_staking_action_spends(bond_key, staking_action.spends(), spends_bond_txids, bond_info.as_ref())?;
        }

        check_staking_action_bond_state(
            staking_action.kind(),
            bond_key,
            staking_action.amount_zats(),
            staking_action.from_finalizer_address().map(|from| from.identity(&network.genesis_hash().0)),
            finalizer_bank,
            bond_info,
            height,
            staking,
            withdrawal_finality,
        )
    }

    /// The hot key `identity` last published at the best chain tip, and its version.
    async fn published_hot_key(
        identity: zcash_primitives::bft::PubKeyID,
        state: Timeout<ZS>,
    ) -> Result<Option<zcash_primitives::bft::hot_key::PublishedHotKey>, TransactionError> {
        let zs::Response::PublishedHotKey(published) = state
            .oneshot(zs::Request::PublishedHotKey(identity))
            .await
            .map_err(TransactionError::from)?
        else {
            unreachable!("PublishedHotKey request always responds with PublishedHotKey")
        };
        Ok(published)
    }

    /// Validates mempool lock-time consensus rules.
    ///
    /// Queries state only for time-based lock times.
    async fn verify_mempool_lock_time(
        tx: &Transaction,
        height: block::Height,
        state: Timeout<ZS>,
    ) -> Result<(), TransactionError> {
        // Skip the state query if we don't need the time for this check.
        let next_median_time_past = if tx.lock_time_is_time() {
            // This state query is much faster than loading UTXOs from the database,
            // so it doesn't need to be executed in parallel
            Some(
                Self::mempool_best_chain_next_median_time_past(state)
                    .await?
                    .to_chrono(),
            )
        } else {
            None
        };

        // This consensus check makes sure Zebra produces valid block templates.
        check::lock_time_has_passed(tx, height, next_median_time_past)?;

        Ok(())
    }

    /// Fetches the median-time-past of the *next* block after the best state tip.
    ///
    /// This is used to verify that the lock times of mempool transactions
    /// can be included in any valid next block.
    async fn mempool_best_chain_next_median_time_past(
        state: Timeout<ZS>,
    ) -> Result<DateTime32, TransactionError> {
        let query = state
            .clone()
            .oneshot(zs::Request::BestChainNextMedianTimePast);

        if let zebra_state::Response::BestChainNextMedianTimePast(median_time_past) = query
            .await
            .map_err(|e| TransactionError::ValidateMempoolLockTimeError(e.to_string()))?
        {
            Ok(median_time_past)
        } else {
            unreachable!("Request::BestChainNextMedianTimePast always responds with BestChainNextMedianTimePast")
        }
    }

    /// Looks up UTXOs spent by a mempool `tx`, first querying the best chain state
    /// and then the mempool for inputs whose outputs are not present in the best chain.
    ///
    /// `height` is the next block height, used to construct `Utxo` values for
    /// outputs sourced from the mempool.
    ///
    /// Returns an `OutPoint -> Utxo` map, a vec of `Output`s in the same order
    /// as the matching inputs in `tx`, and a vec of `OutPoint`s that were
    /// sourced from the mempool rather than the best chain.
    async fn mempool_spent_utxos(
        tx: Arc<Transaction>,
        height: block::Height,
        state: Timeout<ZS>,
        mempool: Option<Timeout<Mempool>>,
    ) -> Result<
        (
            HashMap<transparent::OutPoint, transparent::Utxo>,
            Vec<transparent::Output>,
            Vec<transparent::OutPoint>,
        ),
        TransactionError,
    > {
        let inputs = tx.inputs();
        let mut spent_utxos = HashMap::new();
        // Pre-allocate with None so we can fill each slot by input index, preserving input order
        // even when chain and mempool UTXOs are fetched in separate passes.
        let () = ASSUME_SPENT_OUTPUTS_IN_INPUT_ORDER;
        let mut spent_outputs: Vec<Option<transparent::Output>> = vec![None; inputs.len()];
        // Stores (input_idx, outpoint) for UTXOs not found in the best chain (fetched from mempool later).
        let mut spent_mempool_outpoints: Vec<(usize, transparent::OutPoint)> = Vec::new();

        for (input_idx, input) in inputs.iter().enumerate() {
            if let transparent::Input::PrevOut { outpoint, .. } = input {
                tracing::trace!("awaiting outpoint lookup");

                let query = state
                    .clone()
                    .oneshot(zs::Request::UnspentBestChainUtxo(*outpoint));

                let zebra_state::Response::UnspentBestChainUtxo(utxo) = query
                    .await
                    .map_err(|_| TransactionError::TransparentInputNotFound)?
                else {
                    unreachable!("UnspentBestChainUtxo always responds with Option<Utxo>")
                };

                let Some(utxo) = utxo else {
                    spent_mempool_outpoints.push((input_idx, *outpoint));
                    continue;
                };

                tracing::trace!(?utxo, "got UTXO");
                spent_outputs[input_idx] = Some(utxo.output.clone());
                spent_utxos.insert(*outpoint, utxo);
            }
        }

        if let Some(mempool) = mempool {
            for &(input_idx, spent_mempool_outpoint) in &spent_mempool_outpoints {
                let query = mempool
                    .clone()
                    .oneshot(mempool::Request::AwaitOutput(spent_mempool_outpoint));

                let output = match query.await {
                    Ok(mempool::Response::UnspentOutput(output)) => output,
                    Ok(_) => unreachable!("UnspentOutput always responds with UnspentOutput"),
                    Err(err) => {
                        return match err.downcast::<Elapsed>() {
                            Ok(_) => Err(TransactionError::TransparentInputNotFound),
                            Err(err) => Err(err.into()),
                        };
                    }
                };

                spent_outputs[input_idx] = Some(output.clone());
                spent_utxos.insert(
                    spent_mempool_outpoint,
                    // Assume the Utxo height will be next height after the best chain tip height
                    //
                    // # Correctness
                    //
                    // If the tip height changes while an unmined transaction is being verified,
                    // the transaction must be re-verified before being added to the mempool.
                    transparent::Utxo::new(output, height, false),
                );
            }
        } else if !spent_mempool_outpoints.is_empty() {
            return Err(TransactionError::TransparentInputNotFound);
        }

        // Convert back to return types; slots are in input order.
        let spent_outputs: Vec<transparent::Output> = spent_outputs.into_iter().flatten().collect();
        let spent_mempool_outpoints: Vec<transparent::OutPoint> = spent_mempool_outpoints
            .into_iter()
            .map(|(_, op)| op)
            .collect();

        Ok((spent_utxos, spent_outputs, spent_mempool_outpoints))
    }
}

/// Checks that a staking action of `kind` applies to the bond described by `bond_info` at
/// `height`: the key is fresh for a new bond, and otherwise the bond has the status the action
/// needs, the withdrawal amount matches, and the staking action delay has passed.
///
/// Every rule `validate_delegation_bonds` applies to a block must be applied here too, or the
/// mempool admits an action that spoils every block template carrying it: the mined block is
/// rejected, and the action stays pending, so the next template carries it again.
/// `finalizer_bank` is the target finalizer's reward bank at the tip, read only for a conversion.
/// `withdrawal_finality`, given from FeaturenetUpgrade4 once a rule is selected, also holds a
/// withdrawal until the chain `bond_info` was read from has finalized the height that rule
/// requires.
fn check_staking_action_bond_state(
    kind: zcash_primitives::transaction::StakingActionKind,
    bond_key: BondKey,
    amount_zats: u64,
    from_finalizer: Option<PubKeyID>,
    finalizer_bank: u64,
    bond_info: Option<zs::BondInfoResponse>,
    height: block::Height,
    staking: StakingParameters,
    withdrawal_finality: Option<zcash_primitives::bft::WithdrawalFinality>,
) -> Result<(), TransactionError> {
    use zcash_primitives::transaction::StakingActionKind;

    let invalid = |reason: &str| Err(TransactionError::StakingActionBondStateInvalid { bond_key, reason: reason.to_string() });

    match (kind, bond_info) {
        (StakingActionKind::Null | StakingActionKind::PublishHotKey, _) => Ok(()),
        (StakingActionKind::CreateNewDelegationBond, None) => Ok(()),
        (StakingActionKind::ConvertFinalizerRewardToDelegationBond, None) => {
            if amount_zats == 0 {
                return invalid("the conversion is of zero zats");
            }
            if finalizer_bank < amount_zats {
                return invalid("the finalizer's reward bank cannot cover the conversion");
            }
            Ok(())
        }
        (StakingActionKind::CreateNewDelegationBond | StakingActionKind::ConvertFinalizerRewardToDelegationBond, Some(_)) => {
            invalid("the bond key already exists")
        }
        (_, None) => Err(TransactionError::StakingActionBondNotFound { bond_key }),
        (StakingActionKind::BeginDelegationUnbonding, Some(info)) => {
            if !matches!(info.status, zs::BondStatus::Active) {
                return invalid("the bond is not active");
            }
            check_staking_action_delay(bond_key, height, info.last_action_height, staking.action_delay)
        }
        (StakingActionKind::WithdrawDelegationBond, Some(info)) => {
            if !matches!(info.status, zs::BondStatus::Unbonding { .. }) {
                return invalid("the bond is not unbonding");
            }
            if u64::from(info.amount) != amount_zats {
                return invalid("the withdrawal amount does not match the bond");
            }
            check_staking_action_delay(bond_key, height, info.last_action_height, staking.action_delay)?;
            if let Some(rule) = withdrawal_finality {
                let required = block::Height(staking.withdrawal_required_finalized(rule, info.last_action_height.0));
                check_staking_withdrawal_finality(bond_key, info.last_action_height, info.chain_finalized_height, required)?;
            }
            Ok(())
        }
        (StakingActionKind::RetargetDelegationBond, Some(info)) => {
            if !matches!(info.status, zs::BondStatus::Active) {
                return invalid("the bond is not active");
            }
            if from_finalizer != Some(info.target_finalizer) {
                return invalid("from_finalizer is not the bond's current target");
            }
            Ok(())
        }
    }
}

/// From FeaturenetUpgrade3 an action on an existing bond must spend the bond's current txid,
/// so a replayed or stale action never enters the mempool; before it, the spending form is
/// refused. Blocks get the same rule from contextual validation in the state. A missing bond is
/// left to `check_staking_action_bond_state`, which reports it.
fn check_staking_action_spends(
    bond_key: BondKey,
    spends: Option<TxId>,
    spends_bond_txids: bool,
    bond_info: Option<&zs::BondInfoResponse>,
) -> Result<(), TransactionError> {
    let invalid = |reason: &str| Err(TransactionError::StakingActionBondStateInvalid { bond_key, reason: reason.to_string() });
    match (spends_bond_txids, spends, bond_info) {
        (false, None, _) => Ok(()),
        (false, Some(_), _) => invalid("an action cannot spend a bond txid before FeaturenetUpgrade3"),
        (true, None, _) => invalid("from FeaturenetUpgrade3 an action on a bond must spend its txid"),
        (true, Some(spends), Some(info)) if spends != info.bond_txid => invalid("the action spends a stale bond txid"),
        (true, Some(_), _) => Ok(()),
    }
}

/// Rejects an action on a bond at `height` when the bond's previous action, at
/// `last_action_height`, is less than `action_delay` blocks earlier.
fn check_staking_action_delay(
    bond_key: BondKey,
    height: block::Height,
    last_action_height: block::Height,
    action_delay: u32,
) -> Result<(), TransactionError> {
    if height.0 < last_action_height.0.saturating_add(action_delay) {
        return Err(TransactionError::StakingActionDelayNotMet {
            bond_key,
            last_action_height,
            current_height: height,
            required_delay: action_delay,
        });
    }
    Ok(())
}

/// Rejects a withdrawal of a bond unbonded at `unbonded_at` unless `finalized_height`, the
/// finalized height of the chain the next block extends, has reached `required_height`, as
/// `validate_delegation_bonds` applies the withdrawal finality rule.
fn check_staking_withdrawal_finality(
    bond_key: BondKey,
    unbonded_at: block::Height,
    finalized_height: Option<block::Height>,
    required_height: block::Height,
) -> Result<(), TransactionError> {
    match finalized_height {
        Some(finalized_height) if finalized_height >= required_height => Ok(()),
        _ => Err(TransactionError::StakingWithdrawalNotFinalized {
            bond_key,
            unbonded_at,
            finalized_height,
            required_height,
        }),
    }
}

/// Checks that each finalizer address a staking action carries passes its work stamp on this
/// chain (`FinalizerAddress::checked_identity`), so the identity it names is the one the stake
/// belongs to, and that a hot-key certificate authorizes itself. Needs only the network, so it
/// runs for mempool and block paths alike.
fn check_staking_target_capability(tx: &Transaction, network: &Network) -> Result<(), TransactionError> {
    if let Some(staking_action) = tx.staking_action() {
        // Retarget's claimed current target must pass too; whether it names the bond's actual
        // target is a contextual check in zebra-state (validate_delegation_bonds).
        for address in [staking_action.target_finalizer_address(), staking_action.from_finalizer_address()].into_iter().flatten() {
            if address.checked_identity(&network.genesis_hash().0).is_none() {
                return Err(TransactionError::StakingActionInvalidFinalizerAddress { address });
            }
        }

        // A hot-key certificate authorizes itself: it names this chain, its identity is its cold
        // key's, its hot key is usable, and its cold key signed it. Whether its version is above
        // the one in force is a contextual check in zebra-state.
        if let Some(certificate) = staking_action.hot_key_certificate() {
            certificate.check(&network.genesis_hash().0).map_err(|error| {
                TransactionError::StakingActionHotKeyCertificateInvalid {
                    identity: zcash_primitives::bft::PubKeyID(certificate.identity()),
                    reason: error.to_string(),
                }
            })?;
        }

    }
    Ok(())
}

/// Checks that staking actions are only performed from `h0` on, and within the allowed staking
/// window.
///
/// No staking action of any kind is valid below the bootstrap's `staking_height` (`h0`), the
/// first staking day. From there, staking actions are only valid when
/// `block_height % staking.period < staking.day_window`, using the network's staking calendar.
/// For example, with period 100 and day window 10, staking is allowed on blocks 0-9, 100-109,
/// 200-209, etc.
///
/// RetargetDelegationBond is exempt from the window rule and can be submitted at any time.
///
/// Returns `Ok(())` if the transaction has no staking action or is within the staking window.
fn check_staking_day_window(
    tx: &Transaction,
    height: block::Height,
    params: &ZcashCrosslinkParameters,
) -> Result<(), TransactionError> {
    use zcash_primitives::transaction::StakingActionKind;

    let staking_action = match tx.staking_action() {
        Some(action) => action,
        None => return Ok(()),
    };

    if let Some(staking_height) = params.bootstrap.staking_height() {
        if height.0 < staking_height {
            return Err(TransactionError::StakingActionBeforeActivation {
                block_height: height.0,
                staking_height,
            });
        }
    }

    let staking = params.staking;

    // Retarget and finalizer reward conversion are exempt from staking day
    // restrictions: neither moves value into or out of the staking pools from
    // outside (conversion only re-labels value already at stake). A hot-key certificate moves
    // no value either, and a finalizer whose hot key leaked must not wait for a window (D6).
    if matches!(
        staking_action.kind(),
        StakingActionKind::RetargetDelegationBond | StakingActionKind::ConvertFinalizerRewardToDelegationBond | StakingActionKind::PublishHotKey
    ) {
        return Ok(());
    }

    let block_height = height.0;

    // These heights are on the prototype calendar's chain. On a shrunk calendar they fall at
    // arbitrary positions in the cycle, so they must not exempt anything there.
    let excepted_heights = [ 1120, 2320, 2620, 2621, 3224 ];
    if staking == zcash_primitives::bft::PROTOTYPE_STAKING && excepted_heights.contains(&block_height) {
        // TODO: @Prod @Season2 remove this temporary cruft
        return Ok(());
    }


    let position_in_period = block_height % staking.period;

    if position_in_period >= staking.day_window {
        return Err(TransactionError::StakingActionOutsideWindow {
            block_height,
            period: staking.period,
            window: staking.day_window,
        });
    }

    Ok(())
}

/// Checks the rules a block applies to each of its transactions that need neither the chain state
/// nor the outputs the transaction spends. `height` and `time` are those of the block.
pub fn check_block_transaction(
    tx: &Transaction,
    height: block::Height,
    time: DateTime<Utc>,
    network: &Network,
) -> Result<(), TransactionError> {
    check::coinbase_has_no_staking_action(tx)?;

    // Staking actions are only allowed during specific block ranges.
    check_staking_day_window(tx, height, &network.crosslink_parameters())?;

    // The target finalizer address must be a valid capability (its embedded
    // signature verifies); the state contextual check enforces the same rule on blocks.
    check_staking_target_capability(tx, network)?;

    check_structure_and_network_rules(tx, height, network)?;

    if tx.is_coinbase() {
        check::coinbase_tx_no_prevout_joinsplit_spend(tx)?;
    } else if !tx.is_valid_non_coinbase() {
        return Err(TransactionError::NonCoinbaseHasCoinbaseInput);
    }

    // Validate `nExpiryHeight` consensus rules
    if tx.is_coinbase() {
        check::coinbase_expiry_height(&height, tx, network)?;
    } else {
        check::non_coinbase_expiry_height(&height, tx)?;
    }

    // Transaction invariants that apply regardless of request type or transaction version.
    // These are pure consensus rules over the transaction structure and must always hold.
    check_transaction_invariants(tx, height, network)?;

    // Block transactions are checked against the block's own time directly.
    check::lock_time_has_passed(tx, height, time)?;

    Ok(())
}

/// Performs basic structural validation and Orchard-related network upgrade rules.
fn check_structure_and_network_rules(
    tx: &Transaction,
    height: block::Height,
    network: &Network,
) -> Result<(), TransactionError> {
    // The network upgrade active at this height is used by several of the checks below;
    // `NetworkUpgrade::current` rebuilds the activation-height map on each call, so compute it
    // once and share it rather than recomputing it per check.
    let network_upgrade = NetworkUpgrade::current(network, height);

    check::has_inputs_and_outputs(tx)?;
    check::staking_action_amount(tx, height, network)?;
    check::has_enough_orchard_flags(tx)?;
    // NU6.3 / Ironwood flag rules (no-ops for pre-v6 transactions).
    check::has_enough_ironwood_flags(tx)?;
    check::orchard_cross_address_disabled(tx)?;
    // [NU6.3 onward] valueBalanceOrchard must be non-negative (Orchard pool frozen against new
    // inflows; see `orchard_value_balance_non_negative`).
    check::orchard_value_balance_non_negative(tx, network_upgrade)?;
    // [NU6.3 onward] Coinbase transactions must have an empty Orchard component (new shielded
    // coinbase value is routed to the Ironwood pool instead).
    check::coinbase_orchard_component_empty(tx, network_upgrade)?;
    check::consensus_branch_id(tx, height, network)?;

    // Soft fork: temporarily require transactions to not contain Orchard actions.
    //
    // This soft fork was added while NU 6.1 was the active epoch on the Zcash
    // chain, but we apply it uniformly even if NU 6.1 is not active in case it is
    // ported to other chains with a different sequence of NUs.
    //
    // This will be treated as "Rules that apply generally before the next NU"
    // when we add the NU that re-enables Orchard actions.
    if network.is_orchard_temporarily_disabled(height) && tx.orchard_shielded_data().is_some() {
        return Err(TransactionError::Other(
            "transaction has Orchard actions (temporarily disabled)".into(),
        ));
    }

    // From the network upgrade that re-enables Orchard actions (NU6.2), require
    // that any Orchard proof has the canonical length for its number of actions.
    // A proof that is present but not canonically sized can be padded with
    // arbitrary trailing data without affecting its validity, allowing excess
    // bandwidth and storage costs to be imposed while paying only fees sized to a
    // canonical proof (GHSA-jfw5-j458-pfv6).
    //
    // This is a constricting rule, so it is gated on that network upgrade:
    // Orchard actions mined before it, under earlier rules that did not enforce
    // the proof size, must remain valid so that nodes can sync and reindex the
    // chain before the soft fork that temporarily disabled Orchard. Orchard
    // bundles are deserialized leniently, so the size is checked here, where the
    // block height is available, rather than during parsing.
    //
    // The gate activates at the NU6.2 activation height committed in
    // MAINNET/TESTNET_ACTIVATION_HEIGHTS. See
    // `Network::orchard_canonical_proof_size_rule_active`.
    if network.orchard_canonical_proof_size_rule_active(height) {
        if let Some(orchard_shielded_data) = tx.orchard_shielded_data() {
            if !orchard_shielded_data.proof_size_is_canonical() {
                return Err(TransactionError::OrchardProofSize);
            }
        }
    }

    // The Ironwood bundle's Halo2 proof must also have a canonical size. Ironwood only exists
    // from NU6.3 onward (there is no legacy lenient period as there was for Orchard), so this is
    // enforced unconditionally whenever an Ironwood bundle is present. Like the Orchard bundle,
    // Ironwood bundles are deserialized leniently, so the size is checked here rather than during
    // parsing.
    if let Some(ironwood_shielded_data) = tx.ironwood_shielded_data() {
        if !ironwood_shielded_data.proof_size_is_canonical() {
            return Err(TransactionError::IronwoodProofSize);
        }
    }

    Ok(())
}

/// Validates transaction invariants.
fn check_transaction_invariants(
    tx: &Transaction,
    height: block::Height,
    network: &Network,
) -> Result<(), TransactionError> {
    // Consensus rule:
    //
    // > Either v_{pub}^{old} or v_{pub}^{new} MUST be zero.
    //
    // https://zips.z.cash/protocol/protocol.pdf#joinsplitdesc
    check::joinsplit_has_vpub_zero(tx)?;

    // [Canopy onward]: `vpub_old` MUST be zero.
    // https://zips.z.cash/protocol/protocol.pdf#joinsplitdesc
    check::disabled_add_to_sprout_pool(tx, height, network)?;

    check::spend_conflicts(tx)?;

    Ok(())
}

/// Checks that every transparent coinbase output spent by `tx` has matured
/// by `height`.
///
/// This check applies only to mempool transactions. Block transactions are
/// checked during contextual validation in the state (see #2336).
///
/// Calls [`check::tx_transparent_coinbase_spends_maturity`] with an empty
/// `block_new_outputs` map, since mempool transactions have no block context.
///
/// Returns `Ok(())` if every transparent coinbase output spent by the transaction is
/// mature and valid for the given height, or a [`TransactionError`] if the transaction
/// spends transparent coinbase outputs that are immature and invalid for the given height.
fn check_maturity_height(
    tx: Arc<Transaction>,
    height: block::Height,
    network: &Network,
    spent_utxos: &HashMap<transparent::OutPoint, transparent::Utxo>,
) -> Result<(), TransactionError> {
    check::tx_transparent_coinbase_spends_maturity(
        network,
        tx,
        height,
        Arc::new(HashMap::new()),
        spent_utxos,
    )
}

/// The transparent scripts, proofs and signatures of a transaction, gathered once the outputs it
/// spends are known. [`BlockTxVerifier`] and [`MempoolTxVerifier`] queue them on the shared batch
/// verifier services; [`crate::sync_verify`] batches them per block on the calling thread.
pub struct TransactionCryptoItems {
    /// The transaction and the outputs it spends, which the scripts are verified against.
    pub cached_ffi_transaction: Arc<CachedFfiTransaction>,
    /// The number of inputs whose scripts need verifying: all of them, except for a coinbase
    /// transaction, which spends no outputs.
    pub script_input_count: usize,
    /// The sighash that the shielded bundles and the Sprout JoinSplit signature sign.
    pub sighash: SigHash,
    /// The Sapling bundle.
    pub sapling_bundle: Option<sapling_crypto::Bundle<sapling_crypto::bundle::Authorized, ZatBalance>>,
    /// The Orchard-pool and Ironwood-pool bundles, each with the circuit it commits to.
    pub orchard_bundles: Vec<(
        ::orchard::bundle::Bundle<::orchard::bundle::Authorized, ZatBalance>,
        primitives::halo2::OrchardCircuit,
    )>,
    /// The Groth16 proof of each Sprout JoinSplit.
    pub sprout_proofs: Vec<primitives::groth16::Item>,
    /// The signature over all of the Sprout JoinSplits.
    pub sprout_signature: Option<primitives::ed25519::Item>,
}

/// Checks that the version of `tx` is valid at network upgrade `nu`, checks its staking action
/// signature, and gathers the scripts, proofs and signatures it still needs verified.
///
/// Returns [`TransactionError::WrongVersion`] for V1-V3 transactions, which
/// are not supported by any network upgrade Zebra verifies.
pub fn transaction_crypto_items(
    tx: &Transaction,
    nu: NetworkUpgrade,
    cached_ffi_transaction: Arc<CachedFfiTransaction>,
) -> Result<TransactionCryptoItems, TransactionError> {
    use primitives::halo2::OrchardCircuit;

    let (joinsplit_data, orchard_circuit) = match tx {
        Transaction::V1 { .. } | Transaction::V2 { .. } | Transaction::V3 { .. } => {
            tracing::debug!(?tx, "got transaction with wrong version");
            return Err(TransactionError::WrongVersion);
        }
        Transaction::V4 { joinsplit_data, .. } => {
            verify_v4_transaction_network_upgrade(tx, nu)?;
            (joinsplit_data.as_ref(), OrchardCircuit::V5(nu))
        }
        Transaction::V5 { .. } => {
            verify_v5_transaction_network_upgrade(tx, nu)?;
            (None, OrchardCircuit::V5(nu))
        }
        Transaction::V6 { .. } => {
            verify_v6_transaction_network_upgrade(tx, nu)?;
            (None, OrchardCircuit::V6)
        }
        // Crosslink carries the v6 body, so it takes the v6 verification path.
        Transaction::VCrosslink { .. } => {
            check::staking_action_signature(tx, cached_ffi_transaction.sighasher())?;
            verify_v6_transaction_network_upgrade(tx, nu)?;
            (None, OrchardCircuit::V6)
        }
    };

    let sighasher = cached_ffi_transaction.sighasher();
    let sighash = sighasher.sighash(HashType::ALL, None);

    // The Sapling batch verifier checks the following consensus rules:
    //
    // # Consensus
    //
    // > The proof π_ZKSpend MUST be valid given a primary input formed from the other fields
    // > except spendAuthSig.
    //
    // > The spend authorization signature MUST be a valid SpendAuthSig signature over SigHash
    // > using rk as the validating key.
    //
    // > [NU5 onward] As specified in § 5.4.7 ‘RedDSA, RedJubjub, and RedPallas’ on p. 88, the
    // > validation of the 𝑅 component of the signature changes to prohibit non-canonical
    // > encodings.
    //
    // https://zips.z.cash/protocol/protocol.pdf#spenddesc
    //
    // # Consensus
    //
    // > The proof π_ZKOutput MUST be valid given a primary input formed from the other fields
    // > except C^enc and C^out.
    //
    // https://zips.z.cash/protocol/protocol.pdf#outputdesc
    //
    // # Consensus
    //
    // > The Spend transfers and Action transfers of a transaction MUST be consistent with its
    // > vbalanceSapling value as specified in § 4.13 ‘Balance and Binding Signature (Sapling)’.
    //
    // https://zips.z.cash/protocol/protocol.pdf#spendsandoutputs
    //
    // # Consensus
    //
    // > [Sapling onward] If effectiveVersion ≥ 4 and nSpendsSapling + nOutputsSapling > 0,
    // > then:
    // >
    // > – let bvk^{Sapling} and SigHash be as defined in § 4.13;
    // > – bindingSigSapling MUST represent a valid signature under the transaction binding
    // >   validating key bvk Sapling of SigHash — i.e.
    // >   BindingSig^{Sapling}.Validate_{bvk^{Sapling}}(SigHash, bindingSigSapling ) = 1.
    //
    // Note that the `if` part is indirectly enforced, since the `sapling_shielded_data` is only
    // parsed if those conditions apply in [`Transaction::zcash_deserialize`].
    //
    // > [NU5 onward] As specified in § 5.4.7, the validation of the 𝑅 component of the
    // > signature changes to prohibit non-canonical encodings.
    //
    // https://zips.z.cash/protocol/protocol.pdf#txnconsensus
    let sapling_bundle = sighasher.sapling_bundle();

    // # Consensus
    //
    // > The proof 𝜋 MUST be valid given a primary input (cv, rt^{Orchard}, nf, rk, cm_x,
    // > enableSpends, enableOutputs)
    //
    // <https://zips.z.cash/protocol/protocol.pdf#actiondesc>
    //
    // Unlike Sapling, Orchard shielded transactions have a single aggregated Halo2 proof per
    // transaction, even with multiple Actions, so it is verified once instead of once per Action
    // description. The Ironwood bundle reuses the Orchard Action proof system and the NU6.3
    // circuit.
    let orchard_bundles = sighasher
        .orchard_bundle()
        .map(|bundle| (bundle, orchard_circuit))
        .into_iter()
        .chain(sighasher.ironwood_bundle().map(|bundle| (bundle, OrchardCircuit::V6)))
        .collect();

    let mut sprout_proofs = Vec::new();
    let mut sprout_signature = None;
    if let Some(joinsplit_data) = joinsplit_data {
        for joinsplit in joinsplit_data.joinsplits() {
            // # Consensus
            //
            // > The proof π_ZKJoinSplit MUST be valid given a
            // > primary input formed from the relevant other fields and h_{Sig}
            //
            // https://zips.z.cash/protocol/protocol.pdf#joinsplitdesc
            sprout_proofs.push(primitives::groth16::Item::from_joinsplit(
                joinsplit,
                &joinsplit_data.pub_key,
            )?);
        }

        // # Consensus
        //
        // > If effectiveVersion ≥ 2 and nJoinSplit > 0, then:
        // > - joinSplitPubKey MUST be a valid encoding of an Ed25519 validating key
        // > - joinSplitSig MUST represent a valid signature under
        //     joinSplitPubKey of dataToBeSigned, as defined in § 4.11
        //
        // https://zips.z.cash/protocol/protocol.pdf#txnconsensus
        //
        // The `if` part is indirectly enforced, since the `joinsplit_data`
        // is only parsed if those conditions apply in
        // [`Transaction::zcash_deserialize`].
        //
        // The valid encoding is defined in
        //
        // > A valid Ed25519 validating key is defined as a sequence of 32
        // > bytes encoding a point on the Ed25519 curve
        //
        // https://zips.z.cash/protocol/protocol.pdf#concreteed25519
        //
        // which is enforced during signature verification, in both batched
        // and single verification, when decompressing the encoded point.
        //
        // https://zips.z.cash/protocol/protocol.pdf#sproutnonmalleability
        // https://zips.z.cash/protocol/protocol.pdf#txnencodingandconsensus
        sprout_signature = Some((joinsplit_data.pub_key, joinsplit_data.sig, &sighash).into());
    }

    Ok(TransactionCryptoItems {
        script_input_count: if tx.is_coinbase() { 0 } else { tx.inputs().len() },
        cached_ffi_transaction,
        sighash,
        sapling_bundle,
        orchard_bundles,
        sprout_proofs,
        sprout_signature,
    })
}

impl TransactionCryptoItems {
    /// Queues every item on the shared batch verifier services.
    fn into_async_checks(self, script_verifier: script::Verifier) -> AsyncChecks {
        let mut checks = AsyncChecks::new();

        for input_index in 0..self.script_input_count {
            checks.push(script_verifier.oneshot(script::Request {
                cached_ffi_transaction: self.cached_ffi_transaction.clone(),
                input_index,
            }));
        }

        for proof in self.sprout_proofs {
            checks.push(primitives::groth16::JOINSPLIT_VERIFIER.oneshot(proof));
        }
        if let Some(signature) = self.sprout_signature {
            checks.push(primitives::ed25519::VERIFIER.clone().oneshot(signature));
        }

        if let Some(bundle) = self.sapling_bundle {
            checks.push(
                primitives::sapling::VERIFIER
                    .clone()
                    .oneshot(primitives::sapling::Item::new(bundle, self.sighash)),
            );
        }

        for (bundle, circuit) in self.orchard_bundles {
            checks.push(
                circuit
                    .verifier()
                    .clone()
                    .oneshot(primitives::halo2::Item::new(bundle, self.sighash)),
            );
        }

        checks
    }

    /// Verifies, on the calling thread, the items that are not batched per block: the transparent
    /// scripts, the Sprout JoinSplit proofs and the Sprout signature.
    pub fn verify_unbatched(&self) -> Result<(), TransactionError> {
        for input_index in 0..self.script_input_count {
            self.cached_ffi_transaction.is_valid(input_index)?;
        }

        for proof in &self.sprout_proofs {
            proof
                .clone()
                .verify_single(primitives::groth16::SPROUT.prepared_verifying_key())
                .map_err(|err| TransactionError::Groth16(err.to_string()))?;
        }
        if let Some(signature) = &self.sprout_signature {
            signature.clone().verify_single()?;
        }

        Ok(())
    }
}

/// Returns what a block counts for its transaction `tx`: the miner fee, which is `None` for a
/// coinbase transaction, and the transparent signature operations.
pub fn block_transaction_fee_and_sigops(
    tx: &Transaction,
    spent_utxos: &HashMap<transparent::OutPoint, transparent::Utxo>,
    cached_ffi_transaction: &CachedFfiTransaction,
) -> Result<(Option<Amount<NonNegative>>, u32), TransactionError> {
    let miner_fee = if tx.is_coinbase() {
        None
    } else {
        Some(miner_fee(tx, spent_utxos)?)
    };

    // In block validation, the consensus sigop total must include P2SH
    // redeem-script sigops, matching zcashd's `ConnectBlock` which sums
    // `GetLegacySigOpCount` and `GetP2SHSigOpCount` per transaction before
    // comparing against `MAX_BLOCK_SIGOPS`. Coinbase inputs contribute zero P2SH
    // sigops. See
    // <https://github.com/ZcashFoundation/zebra/security/advisories/GHSA-jv4h-j224-23cc>.
    let sigops = tx
        .sigops()
        .map_err(zebra_script::Error::from)?
        .saturating_add(cached_ffi_transaction.p2sh_sigops());

    Ok((miner_fee, sigops))
}

/// Verifies if a V4 `transaction` is supported by `network_upgrade`.
fn verify_v4_transaction_network_upgrade(
    transaction: &Transaction,
    network_upgrade: NetworkUpgrade,
) -> Result<(), TransactionError> {
    match network_upgrade {
        // Supports V4 transactions
        //
        // # Consensus
        //
        // > [Sapling to Canopy inclusive, pre-NU5] The transaction version number MUST be 4,
        // > and the version group ID MUST be 0x892F2085.
        //
        // > [NU5 onward] The transaction version number MUST be 4 or 5.
        // > If the transaction version number is 4 then the version group ID MUST be 0x892F2085.
        // > If the transaction version number is 5 then the version group ID MUST be 0x26A7270A.
        //
        // https://zips.z.cash/protocol/protocol.pdf#txnconsensus
        //
        // Note: Here we verify the transaction version number of the above two rules, the group
        // id is checked in zebra-chain crate, in the transaction serialize.
        NetworkUpgrade::Sapling
        | NetworkUpgrade::Blossom
        | NetworkUpgrade::Heartwood
        | NetworkUpgrade::Canopy
        | NetworkUpgrade::Nu5
        | NetworkUpgrade::Nu6
        | NetworkUpgrade::Nu6_1
        | NetworkUpgrade::Nu6_2
        | NetworkUpgrade::Nu6_3
        | NetworkUpgrade::FeaturenetUpgrade1
        | NetworkUpgrade::FeaturenetUpgrade2
        | NetworkUpgrade::FeaturenetUpgrade3
        | NetworkUpgrade::FeaturenetUpgrade4
        | NetworkUpgrade::FeaturenetUpgrade5 | NetworkUpgrade::FeaturenetUpgrade6 => Ok(()),

        #[cfg(zcash_unstable = "zfuture")]
        NetworkUpgrade::ZFuture => Ok(()),

        // Does not support V4 transactions
        NetworkUpgrade::Genesis
        | NetworkUpgrade::BeforeOverwinter
        | NetworkUpgrade::Overwinter
        | NetworkUpgrade::Nu7 => Err(TransactionError::UnsupportedByNetworkUpgrade(
            transaction.version(),
            network_upgrade,
        )),
    }
}

/// Verifies if a V5 `transaction` is supported by `network_upgrade`.
fn verify_v5_transaction_network_upgrade(
    transaction: &Transaction,
    network_upgrade: NetworkUpgrade,
) -> Result<(), TransactionError> {
    match network_upgrade {
        // Supports V5 transactions
        //
        // # Consensus
        //
        // > [NU5 onward] The transaction version number MUST be 4 or 5.
        // > If the transaction version number is 4 then the version group ID MUST be 0x892F2085.
        // > If the transaction version number is 5 then the version group ID MUST be 0x26A7270A.
        //
        // https://zips.z.cash/protocol/protocol.pdf#txnconsensus
        //
        // Note: Here we verify the transaction version number of the above rule, the group
        // id is checked in zebra-chain crate, in the transaction serialize.
        NetworkUpgrade::Nu5
        | NetworkUpgrade::Nu6
        | NetworkUpgrade::Nu6_1
        | NetworkUpgrade::Nu6_2
        | NetworkUpgrade::Nu6_3
        | NetworkUpgrade::FeaturenetUpgrade1
        | NetworkUpgrade::FeaturenetUpgrade2
        | NetworkUpgrade::FeaturenetUpgrade3
        | NetworkUpgrade::FeaturenetUpgrade4
        | NetworkUpgrade::FeaturenetUpgrade5 | NetworkUpgrade::FeaturenetUpgrade6
        | NetworkUpgrade::Nu7 => Ok(()),

        #[cfg(zcash_unstable = "zfuture")]
        NetworkUpgrade::ZFuture => Ok(()),

        // Does not support V5 transactions
        NetworkUpgrade::Genesis
        | NetworkUpgrade::BeforeOverwinter
        | NetworkUpgrade::Overwinter
        | NetworkUpgrade::Sapling
        | NetworkUpgrade::Blossom
        | NetworkUpgrade::Heartwood
        | NetworkUpgrade::Canopy => Err(TransactionError::UnsupportedByNetworkUpgrade(
            transaction.version(),
            network_upgrade,
        )),
    }
}

/// Verifies that a V6 `transaction` is supported by `network_upgrade`.
///
/// V6 transactions are only valid from NU6.3 onward.
fn verify_v6_transaction_network_upgrade(
    transaction: &Transaction,
    network_upgrade: NetworkUpgrade,
) -> Result<(), TransactionError> {
    match network_upgrade {
        NetworkUpgrade::Nu6_3
        | NetworkUpgrade::FeaturenetUpgrade1
        | NetworkUpgrade::FeaturenetUpgrade2
        | NetworkUpgrade::FeaturenetUpgrade3
        | NetworkUpgrade::FeaturenetUpgrade4
        | NetworkUpgrade::FeaturenetUpgrade5 | NetworkUpgrade::FeaturenetUpgrade6
        | NetworkUpgrade::Nu7 => Ok(()),

        #[cfg(zcash_unstable = "zfuture")]
        NetworkUpgrade::ZFuture => Ok(()),

        // V6 transactions are not valid before NU6.3.
        NetworkUpgrade::Genesis
        | NetworkUpgrade::BeforeOverwinter
        | NetworkUpgrade::Overwinter
        | NetworkUpgrade::Sapling
        | NetworkUpgrade::Blossom
        | NetworkUpgrade::Heartwood
        | NetworkUpgrade::Canopy
        | NetworkUpgrade::Nu5
        | NetworkUpgrade::Nu6
        | NetworkUpgrade::Nu6_1
        | NetworkUpgrade::Nu6_2 => Err(TransactionError::UnsupportedByNetworkUpgrade(
            transaction.version(),
            network_upgrade,
        )),
    }
}

/// Calculates the miner fee from the transaction's value balance.
fn miner_fee(
    tx: &Transaction,
    spent_utxos: &HashMap<transparent::OutPoint, transparent::Utxo>,
) -> Result<Amount<NonNegative>, TransactionError> {
    match tx.value_balance(spent_utxos) {
        Ok(value_balance) => value_balance
            .remaining_transaction_value()
            .map_err(|_| TransactionError::IncorrectFee),
        Err(_) => Err(TransactionError::IncorrectFee),
    }
}

/// A set of unordered asynchronous checks that should succeed.
///
/// A wrapper around [`FuturesUnordered`] with some auxiliary methods.
struct AsyncChecks(FuturesUnordered<Pin<Box<dyn Future<Output = Result<(), BoxError>> + Send>>>);

impl AsyncChecks {
    /// Create an empty set of unordered asynchronous checks.
    pub fn new() -> Self {
        AsyncChecks(FuturesUnordered::new())
    }

    /// Push a check into the set.
    pub fn push(&mut self, check: impl Future<Output = Result<(), BoxError>> + Send + 'static) {
        self.0.push(check.boxed());
    }

    /// Push a set of checks into the set.
    ///
    /// This method can be daisy-chained.
    #[allow(dead_code)]
    pub fn and(mut self, checks: AsyncChecks) -> Self {
        self.0.extend(checks.0);
        self
    }

    /// Wait until all checks in the set finish.
    ///
    /// If any of the checks fail, this method immediately returns the error and cancels all other
    /// checks by dropping them.
    async fn check(mut self) -> Result<(), BoxError> {
        // Wait for all asynchronous checks to complete
        // successfully, or fail verification if they error.
        while let Some(check) = self.0.next().await {
            tracing::trace!(?check, remaining = self.0.len());
            check?;
        }

        Ok(())
    }
}

impl<F> FromIterator<F> for AsyncChecks
where
    F: Future<Output = Result<(), BoxError>> + Send + 'static,
{
    fn from_iter<I>(iterator: I) -> Self
    where
        I: IntoIterator<Item = F>,
    {
        AsyncChecks(iterator.into_iter().map(FutureExt::boxed).collect())
    }
}
