//! [`tower::Service`]s for Zebra's cached chain state.
//!
//! Zebra provides cached state access via two main services:
//! - [`StateService`]: a read-write service that writes blocks to the state,
//!   and redirects most read requests to the [`ReadStateService`].
//! - [`ReadStateService`]: a read-only service that answers from the most
//!   recent committed block.
//!
//! Most users should prefer [`ReadStateService`], unless they need to write blocks to the state.
//!
//! Zebra also provides access to the best chain tip via:
//! - [`LatestChainTip`]: a read-only channel that contains the latest committed
//!   tip.
//! - [`ChainTipChange`]: a read-only channel that can asynchronously await
//!   chain tip changes.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};

use futures::future::FutureExt;
use tower::{util::BoxService, Service, ServiceExt};
use tracing::{instrument, Instrument, Span};

#[cfg(any(test, feature = "proptest-impl"))]
use tower::buffer::Buffer;

use zebra_chain::{
    block::{self, CountedHeader, HeightDiff},
    diagnostic::CodeTimer,
    parameters::{SlashForkSchedule, Network, NetworkUpgrade},
    serialization::ZcashSerialize,
    subtree::NoteCommitmentSubtreeIndex,
};

use crate::{
    constants::{
        MAX_FIND_BLOCK_HASHES_RESULTS, MAX_FIND_BLOCK_HEADERS_RESULTS, MAX_LEGACY_CHAIN_BLOCKS,
    },
    request::TimedSpan,
    response::{BondInfoResponse, KnownBlock, NonFinalizedBlocksListener},
    service::{
        block_iter::any_ancestor_blocks,
        chain_tip::{ChainTipBlock, ChainTipChange, ChainTipSender, LatestChainTip},
        finalized_state::{FinalizedState, ZebraDb},
        non_finalized_state::{Chain, NonFinalizedState},
        pending_utxos::PendingUtxos,
        read::find,
        watch_receiver::WatchReceiver,
    },
    BoxError, CheckpointVerifiedBlock, Config, ReadRequest,
    ValidateContextError,
    ReadResponse, Request, Response, SemanticallyVerifiedBlock, StateInitError,
};

pub mod block_iter;
pub mod chain_prefix;
pub mod chain_tip;
pub mod watch_receiver;

pub mod check;

pub(crate) mod finalized_state;
pub(crate) mod non_finalized_state;
mod pending_utxos;
mod queued_blocks;
pub(crate) mod read;
pub mod stake_fixup;
pub mod staking_replay;
mod staking_trace;
mod traits;
pub mod write;

#[cfg(any(test, feature = "proptest-impl"))]
pub mod arbitrary;

#[cfg(test)]
mod tests;

pub use finalized_state::{OutputLocation, TransactionIndex, TransactionLocation};

pub use self::traits::{ReadState, State};

/// A read-write service for Zebra's cached blockchain state.
///
/// This service modifies and provides access to:
/// - the non-finalized state: the most recent blocks, up to
///   [`MAX_BLOCK_REORG_HEIGHT`](crate::MAX_BLOCK_REORG_HEIGHT) of them.
///   Zebra allows chain forks in the non-finalized state,
///   stores it in memory, and re-downloads it when restarted.
/// - the finalized state: older blocks that have many confirmations.
///   Zebra stores the single best chain in the finalized state,
///   and re-loads it from disk when restarted.
///
/// Read requests to this service are buffered, then processed concurrently.
/// Block write requests are buffered, then queued, then processed in order by a separate task.
///
/// Most state users can get faster read responses using the [`ReadStateService`],
/// because its requests do not share a [`tower::buffer::Buffer`] with block write requests.
///
/// To quickly get the latest block, use [`LatestChainTip`] or [`ChainTipChange`].
/// They can read the latest block directly, without queueing any requests.
#[derive(Debug)]
pub(crate) struct StateService {
    // Configuration
    //
    /// The configured Zcash network.
    network: Network,

    /// The height that we start storing UTXOs from finalized blocks.
    ///
    /// This height should be lower than the last few checkpoints,
    /// so the full verifier can verify UTXO spends from those blocks,
    /// even if they haven't been committed to the finalized state yet.

    // Queued Blocks
    //
    /// Queued blocks for the [`NonFinalizedState`] that arrived out of order.
    /// These blocks are awaiting their parent blocks before they can do contextual verification.

    /// Queued blocks for the [`FinalizedState`] that arrived out of order.
    /// These blocks are awaiting their parent blocks before they can do contextual verification.
    ///
    /// Indexed by their parent block hash.

    /// Channels to send blocks to the block write task.

    /// The [`block::Hash`] of the most recent block sent on
    /// `finalized_block_write_sender` or `non_finalized_block_write_sender`.
    ///
    /// On startup, this is:
    /// - the finalized tip, if there are stored blocks, or
    /// - the genesis block's parent hash, if the database is empty.
    ///
    /// If `invalid_block_write_reset_receiver` gets a reset, this is:
    /// - the hash of the last valid committed block (the parent of the invalid block).

    /// A set of block hashes that have been sent to the block write task.
    /// Hashes of blocks below the finalized tip height are periodically pruned.

    /// If an invalid block is sent on `finalized_block_write_sender`
    /// or `non_finalized_block_write_sender`,
    /// this channel gets the [`block::Hash`] of the valid tip.
    //
    // TODO: add tests for finalized and non-finalized resets (#2654)

    /// Receives the hash of every non-finalized block that the write task
    /// rejected, so the corresponding entry can be removed from
    /// `non_finalized_block_write_sent_hashes`.
    ///
    /// Without this, a rejected same-hash block locks out a later honest
    /// re-delivery of a block at the same hash as a "duplicate" until restart
    /// or reorg.

    // Pending UTXO Request Tracking
    //
    /// The set of outpoints with pending requests for their associated transparent::Output.
    pending_utxos: PendingUtxos,

    /// Instant tracking the last time `pending_utxos` was pruned.
    last_prune: Instant,

    // Updating Concurrently Readable State
    //
    /// A cloneable [`ReadStateService`], used to answer concurrent read requests.
    ///
    /// TODO: move users of read [`Request`]s to [`ReadStateService`], and remove `read_service`.
    read_service: ReadStateService,

    // Metrics
    //
    /// A metric tracking the maximum height that's currently in `finalized_state_queued_blocks`
    ///
    /// Set to `f64::NAN` if `finalized_state_queued_blocks` is empty, because grafana shows NaNs
    /// as a break in the graph.

    /// the slash index blocks verification at slashfork activations; set at init
    slashfork_schedule: Arc<SlashForkSchedule>,
}

/// What the crosslink fat-pointer gate ([`new_network::bft::admit_fat_pointer`](crate::new_network::bft::admit_fat_pointer)) decided about a block.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CrosslinkVerdict {
    /// Permanently invalid (e.g. `do_not_include_until_bc_height` violated, or the certificate
    /// finalizes a block that is not an ancestor of the carrying block's parent, or, before
    /// FeaturenetUpgrade5, is carried fewer than sigma + 1 blocks above what it finalizes).
    Reject,
    /// Admit the block.
    Accept {
        /// Whether this block pays PoS issuance. Currently always true and ignored by
        /// `Chain::push`: the variable reward is disabled and every block pays.
        ///
        /// When enabled: true exactly when the block advances the certificate (its `context_bft` names a
        /// different TFC than its parent's does) *and* that certificate is fresh: at most
        /// `sigma + FINALITY_LIVENESS_ALLOWANCE` blocks above the PoW block it finalizes. The
        /// gate is the one place that resolves both facts, so it decides here and the state
        /// carries the answer through to `Chain::push`.
        pos_payout: bool,
    },
}

/// A read-only service for accessing Zebra's cached blockchain state.
///
/// This service provides read-only access to:
/// - the non-finalized state: the most recent blocks, up to
///   [`MAX_BLOCK_REORG_HEIGHT`](crate::MAX_BLOCK_REORG_HEIGHT) of them.
/// - the finalized state: older blocks that have many confirmations.
///
/// Requests to this service are processed in parallel,
/// ignoring any blocks queued by the read-write [`StateService`].
///
/// This quick response behavior is better for most state users.
/// It allows other async tasks to make progress while concurrently reading data from disk.
#[derive(Clone, Debug)]
pub struct ReadStateService {
    // Configuration
    //
    /// The configured Zcash network.
    network: Network,

    // Shared Concurrently Readable State
    //
    /// A watch channel with a cached copy of the [`NonFinalizedState`].
    ///
    /// This state is only updated between requests,
    /// so it might include some block data that is also on `disk`.
    non_finalized_state_receiver: WatchReceiver<NonFinalizedState>,

    /// The shared inner on-disk database for the finalized state.
    ///
    /// RocksDB allows reads and writes via a shared reference,
    /// but [`ZebraDb`] doesn't expose any write methods or types.
    ///
    /// This chain is updated concurrently with requests,
    /// so it might include some block data that is also in `best_mem`.
    db: ZebraDb,

    /// A shared handle to a task that writes blocks to the [`NonFinalizedState`] or [`FinalizedState`],
    /// once the queues have received all their parent blocks.
    ///
    /// Used to check for panics when writing blocks.
    block_write_task: Option<Arc<std::thread::JoinHandle<()>>>,
}

impl Drop for StateService {
    fn drop(&mut self) {
        // The state service owns the state, tasks, and channels,
        // so dropping it should shut down everything.

        // Crosslink: the block writer is owned by new_network, so there is no write thread to
        // signal and no block-write channels to close here.

        // Log database metrics before shutting down
        info!("dropping the state: logging database metrics");
        self.log_db_metrics();

        // Then drop self.read_service, which checks the block write task for panics,
        // and tries to shut down the database.
    }
}

impl Drop for ReadStateService {
    fn drop(&mut self) {
        // The read state service shares the state,
        // so dropping it should check if we can shut down.

        // TODO: move this into a try_shutdown() method
        if let Some(block_write_task) = self.block_write_task.take() {
            if let Some(block_write_task_handle) = Arc::into_inner(block_write_task) {
                // We're the last database user, so we can tell it to shut down (blocking):
                // - flushes the database to disk, and
                // - drops the database, which cleans up any database tasks correctly.
                self.db.shutdown(true);

                // We are the last state with a reference to this thread, so we can
                // wait until the block write task finishes, then check for panics (blocking).
                // (We'd also like to abort the thread, but std::thread::JoinHandle can't do that.)

                // This log is verbose during tests.
                #[cfg(not(test))]
                info!("waiting for the block write task to finish");
                #[cfg(test)]
                debug!("waiting for the block write task to finish");

                // TODO: move this into a check_for_panics() method
                if let Err(thread_panic) = block_write_task_handle.join() {
                    std::panic::resume_unwind(thread_panic);
                } else {
                    debug!("shutting down the state because the block write task has finished");
                }
            }
        } else {
            // Even if we're not the last database user, try shutting it down.
            //
            // TODO: rename this to try_shutdown()?
            self.db.shutdown(false);
        }
    }
}

impl StateService {
    const PRUNE_INTERVAL: Duration = Duration::from_secs(30);

    /// Creates a new state service for the state `config` and `network`.
    ///
    /// Uses the `max_checkpoint_height` and `checkpoint_verify_concurrency_limit`
    /// to work out when it is near the final checkpoint.
    ///
    /// Returns the read-write and read-only state services,
    /// and read-only watch channels for its best chain tip.
    pub async fn new(
        config: Config,
        network: &Network,
        max_checkpoint_height: block::Height,
        checkpoint_verify_concurrency_limit: usize,
    ) -> (
        Self,
        ReadStateService,
        LatestChainTip,
        ChainTipChange,
        crate::service::write::WriteBlockWorkerTask,
    ) {
        let (finalized_state, finalized_tip, timer) = {
            let config = config.clone();
            let network = network.clone();
            tokio::task::spawn_blocking(move || {
                let timer = CodeTimer::start();
                let finalized_state = FinalizedState::new(
                    &config,
                    &network,
                    #[cfg(feature = "elasticsearch")]
                    true,
                )
                .expect(
                    "opening the read-write finalized state database failed; check that the \
                     state cache directory is writable and not locked by another Zebra instance, \
                     and that there is free disk space",
                );
                timer.finish_desc("opening finalized state database");

                let timer = CodeTimer::start();
                let finalized_tip = finalized_state.db.tip_block();

                (finalized_state, finalized_tip, timer)
            })
            .await
            .expect("failed to join blocking task")
        };

        // # Correctness
        //
        // The state service must set the finalized block write sender to `None`
        // if there are blocks in the restored non-finalized state that are above
        // the max checkpoint height so that non-finalized blocks can be written, otherwise,
        // Zebra will be unable to commit semantically verified blocks, and its chain sync will stall.
        //
        // The state service must not set the finalized block write sender to `None` if there
        // aren't blocks in the restored non-finalized state that are above the max checkpoint height,
        // otherwise, unless checkpoint sync is disabled in the zebra-consensus configuration,
        // Zebra will be unable to commit checkpoint verified blocks, and its chain sync will stall.
        let finalized_tip_height = finalized_tip
            .as_ref()
            .map(|tip| tip.coinbase_height().expect("valid block must have height"));
        let is_finalized_tip_past_max_checkpoint =
            finalized_tip_height.is_some_and(|tip_height| tip_height >= max_checkpoint_height);
        let backup_dir_path = config.non_finalized_state_backup_dir(network);

        if backup_dir_path.is_some() && !is_finalized_tip_past_max_checkpoint {
            tracing::info!(
                ?finalized_tip_height,
                ?max_checkpoint_height,
                "not restoring the non-finalized state backup, because the finalized tip is absent \
                 or below the max checkpoint height: Zebra will re-download and re-verify the \
                 blocks above its finalized tip"
            );
        }
        let _skip_backup_task = config.debug_skip_non_finalized_state_backup_task;
        let (non_finalized_state, non_finalized_state_sender, non_finalized_state_receiver, backup_task) =
            NonFinalizedState::new(network, config.slashfork_schedule.clone())
                .with_backup(
                    backup_dir_path.clone(),
                    &finalized_state.db,
                    is_finalized_tip_past_max_checkpoint,
                    config.debug_skip_non_finalized_state_backup_task,
                )
                .await;

        let initial_tip = non_finalized_state
            .best_tip_block()
            .map(|cv_block| cv_block.block.clone())
            .or(finalized_tip)
            .map(CheckpointVerifiedBlock::from)
            .map(ChainTipBlock::from);

        tracing::info!(chain_tip = ?initial_tip.as_ref().map(|tip| (tip.hash, tip.height)), "loaded Zebra state cache");

        let (chain_tip_sender, latest_chain_tip, chain_tip_change) =
            ChainTipSender::new(initial_tip, network);

        // Crosslink: the writer is handed to the caller rather than spawned. new_network owns it
        // and calls it directly, so every mutation of the chain state happens on one thread in a
        // known order, with the result available synchronously.
        let block_writer = write::WriteBlockWorkerTask::new(
            finalized_state.clone(),
            non_finalized_state,
            chain_tip_sender,
            non_finalized_state_sender,
            backup_task,
            // Crosslink commits through this writer, not the upstream write task, so the
            // synchronous backup the option asks for is written here.
            backup_dir_path.filter(|_| config.debug_skip_non_finalized_state_backup_task),
        );

        let read_service =
            ReadStateService::new(&finalized_state, None, non_finalized_state_receiver);

        let _full_verifier_utxo_lookahead = max_checkpoint_height
            - HeightDiff::try_from(checkpoint_verify_concurrency_limit)
                .expect("fits in HeightDiff");
        let _full_verifier_utxo_lookahead =
            _full_verifier_utxo_lookahead.unwrap_or(block::Height::MIN);
        let pending_utxos = PendingUtxos::default();

        let state = Self {
            network: network.clone(),
            pending_utxos,
            last_prune: Instant::now(),
            read_service: read_service.clone(),
            slashfork_schedule: config.slashfork_schedule.clone(),
        };
        timer.finish_desc("initializing state service");

        tracing::info!("starting legacy chain check");
        let timer = CodeTimer::start();

        if let (Some(tip), Some(nu5_activation_height)) = (
            {
                let read_state = state.read_service.clone();
                tokio::task::spawn_blocking(move || read_state.best_tip())
                    .await
                    .expect("task should not panic")
            },
            NetworkUpgrade::Nu5.activation_height(network),
        ) {
            if let Err(error) = check::legacy_chain(
                nu5_activation_height,
                any_ancestor_blocks(
                    &state.read_service.latest_non_finalized_state(),
                    &state.read_service.db,
                    tip.1,
                ),
                &state.network,
                MAX_LEGACY_CHAIN_BLOCKS,
            ) {
                let legacy_db_path = state.read_service.db.path().to_path_buf();
                panic!(
                    "Cached state contains a legacy chain.\n\
                     An outdated Zebra version did not know about a recent network upgrade,\n\
                     so it followed a legacy chain using outdated consensus branch rules.\n\
                     Hint: Delete your database, and restart Zebra to do a full sync.\n\
                     Database path: {legacy_db_path:?}\n\
                     Error: {error:?}",
                );
            }
        }

        tracing::info!("cached state consensus branch is valid: no legacy chain found");
        timer.finish_desc("legacy chain check");

        // Spawn a background task to periodically export RocksDB metrics to Prometheus
        let db_for_metrics = read_service.db.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                db_for_metrics.export_metrics();
            }
        });

        (state, read_service, latest_chain_tip, chain_tip_change, block_writer)
    }

    /// Call read only state service to log rocksdb database metrics.
    pub fn log_db_metrics(&self) {
        self.read_service.db.print_db_metrics();
    }

    /// Return the tip of the current best chain.
    pub fn best_tip(&self) -> Option<(block::Height, block::Hash)> {
        self.read_service.best_tip()
    }

    /// Assert some assumptions about the semantically verified `block` before it is queued.
    #[allow(dead_code)]
    fn assert_block_can_be_validated(&self, block: &SemanticallyVerifiedBlock) {
        // required by `Request::CommitSemanticallyVerifiedBlock` call
        assert!(
            block.height > self.network.mandatory_checkpoint_height(),
            "invalid semantically verified block height: the canopy checkpoint is mandatory, pre-canopy \
            blocks, and the canopy activation block, must be committed to the state as finalized \
            blocks"
        );
    }

}

impl ReadStateService {
    /// A handle to the finalized on-disk database (shares the same RocksDB instance).
    pub fn db_clone(&self) -> ZebraDb {
        self.db.clone()
    }

    /// Creates a new read-only state service, using the provided finalized state and
    /// block write task handle.
    ///
    /// Returns the newly created service,
    /// and a watch channel for updating the shared recent non-finalized chain.
    pub(crate) fn new(
        finalized_state: &FinalizedState,
        block_write_task: Option<Arc<std::thread::JoinHandle<()>>>,
        non_finalized_state_receiver: WatchReceiver<NonFinalizedState>,
    ) -> Self {
        let read_service = Self {
            network: finalized_state.network(),
            db: finalized_state.db.clone(),
            non_finalized_state_receiver,
            block_write_task,
        };

        tracing::debug!("created new read-only state service");

        read_service
    }

    /// Return the tip of the current best chain.
    pub fn best_tip(&self) -> Option<(block::Height, block::Hash)> {
        read::best_tip(&self.latest_non_finalized_state(), &self.db)
    }

    /// Return the tip of the finalized chain only.
    pub fn finalized_tip(&self) -> Option<(block::Height, block::Hash)> {
        self.db.tip()
    }

    /// Return whether `hash` is known to the non-finalized or finalized state.
    pub fn known_block(&self, hash: block::Hash) -> Option<KnownBlock> {
        read::find::non_finalized_state_contains_block_hash(&self.latest_non_finalized_state(), hash)
            .or_else(|| read::find::finalized_state_contains_block_hash(&self.db, hash))
    }

    /// Whether `ancestor` is `descendant` or one of its ancestors, across every chain this
    /// state holds.
    ///
    /// `None` means the question cannot be answered here yet, because this node has never seen
    /// one of the two blocks. Consensus rules built on this treat `None` as a defer and never
    /// as a violation: ancestry is fixed by a block's own bytes, so a `Some` answer is
    /// permanent, but an absent block may still arrive.
    ///
    /// Every non-finalized chain carries the whole of its own history above the finalized tip
    /// and descends from that tip, so a finalized block is an ancestor of every non-finalized
    /// one, and within a single chain the height ordering is the ancestry.
    pub fn is_ancestor_of(&self, ancestor: block::Hash, descendant: block::Hash) -> Option<bool> {
        self.non_finalized_state_receiver
            .with_watch_data(|non_finalized_state| {
                let ancestor_is_finalized = self.db.contains_hash(ancestor);
                let ancestor_is_known = ancestor_is_finalized
                    || non_finalized_state
                        .chain_iter()
                        .any(|chain| chain.height_by_hash(ancestor).is_some());
                if !ancestor_is_known {
                    return None;
                }

                // Where the descendant sits decides which history answers the question.
                if let Some((descendant_height, ancestor_height)) =
                    non_finalized_state.chain_iter().find_map(|chain| {
                        chain
                            .height_by_hash(descendant)
                            .map(|height| (height, chain.height_by_hash(ancestor)))
                    })
                {
                    return Some(match ancestor_height {
                        Some(ancestor_height) => ancestor_height <= descendant_height,
                        // Not on this branch above the finalized tip: an ancestor only if it is
                        // in the prefix every chain shares.
                        None => ancestor_is_finalized,
                    });
                }

                // The descendant is finalized, or not here at all. The finalized chain is
                // linear, so height ordering decides it.
                let descendant_height = self.db.height(descendant)?;
                Some(match self.db.height(ancestor) {
                    Some(ancestor_height) => ancestor_height <= descendant_height,
                    // Known here but not finalized, while the descendant is finalized: the
                    // ancestor is on a branch above it.
                    None => false,
                })
            })
    }

    /// Return the block identified by `hash_or_height`, searching all non-finalized chains
    /// before falling back to the finalized state.
    pub fn block_from_any_chain(&self, hash_or_height: crate::HashOrHeight) -> Option<Arc<block::Block>> {
        self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            for chain in non_finalized_state.chain_iter() {
                if let Some(contextual) = chain.block(hash_or_height) {
                    return Some(contextual.block.clone());
                }
            }
            self.db.block(hash_or_height)
        })
    }

    /// Return the header of the block identified by `hash_or_height`, searching all
    /// non-finalized chains before falling back to the finalized state.
    ///
    /// Mirrors `block_from_any_chain`, but avoids deserializing the whole block, for a caller
    /// that needs only the header of a block that may be on a side chain rather than the best
    /// chain. The header holds none of the fat pointer, which the block carries after it and
    /// binds through the header's block commitments.
    pub fn any_chain_block_header(
        &self,
        hash_or_height: crate::HashOrHeight,
    ) -> Option<Arc<block::Header>> {
        self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            for chain in non_finalized_state.chain_iter() {
                if let Some(contextual) = chain.block(hash_or_height) {
                    return Some(contextual.block.header.clone());
                }
            }
            self.db.block_header(hash_or_height)
        })
    }

    /// Look up this exact block's body citation, including on a losing branch.
    /// An unavailable block is distinct from a block with a null citation.
    pub fn any_chain_citation(&self, id: block::Hash) -> Option<block::FatPointerToTFC> {
        self.non_finalized_state_receiver.with_watch_data(|state| {
            state.chain_iter()
                .find_map(|chain| chain.block(id.into()).map(|b| b.block.fat_pointer_to_tfc.clone()))
                .or_else(|| self.db.block_prefix(id.into()).map(|(_, pointer)| pointer))
        })
    }

    fn pow_history(
        &self,
        bft: &crate::new_network::bft::BftChain,
        parent: block::Hash,
        height: block::Height,
        pointer: &block::FatPointerToTFC,
    ) -> Result<Option<Arc<block::fat_pointer_history::History>>, block::CommitmentError> {
        self.non_finalized_state_receiver.with_watch_data(|state| {
            let held = state.chain_iter().find_map(|chain| chain.block(parent.into()));
            check::pow_history(&self.network, &self.db, held, parent, height, pointer, check::PointerSource::Live(bft))
        })
    }

    /// Run the commit step's block commitment check early, on the history tree as of `block`'s
    /// parent (#303).
    ///
    /// Returns `Ok` without checking when the parent has no tree here: a fork below the
    /// finalized tip, which the commit step refuses.
    pub(crate) fn block_commitment_is_valid_for_parent(
        &self,
        block: &Arc<block::Block>,
    ) -> Result<(), ValidateContextError> {
        let parent_hash = block.header.previous_block_hash;
        // A chain keeps the tree as of each of its blocks.
        let history_tree = self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            non_finalized_state
                .chain_iter()
                .find_map(|chain| chain.history_tree(parent_hash.into()))
                .or_else(|| (self.db.finalized_tip_hash() == parent_hash).then(|| self.db.history_tree()))
        });
        let Some(history_tree) = history_tree else { return Ok(()) };
        let height = block.coinbase_height().ok_or_else(||
            block::CommitmentError::MissingBlockHeight { block_hash: block.hash() })?;
        let pointer_history = if block::fat_pointer_history::active(&self.network, height) {
            self.pow_history(
                &crate::new_network::bft::bft_chain().read().unwrap(),
                parent_hash, height, &block.fat_pointer_to_tfc,
            )?
        } else {
            None
        };
        check::block_commitment_is_valid_for_chain_history(
            block.clone(), &self.network, &history_tree, pointer_history.as_deref(),
        )
    }

    /// The network this state is for.
    pub fn network(&self) -> &Network {
        &self.network
    }

    /// Return the UTXO for `outpoint` if it exists in any non-finalized chain or in the
    /// finalized state.
    ///
    /// This is a *load*, not the spend check: whether the spend is legal (unspent, correctly
    /// ordered, mature coinbase) is decided later by
    /// [`check::utxo::transparent_spend()`](crate::service::check::utxo::transparent_spend)
    /// during contextual validation in the block write task.
    pub fn any_chain_utxo(&self, outpoint: &zebra_chain::transparent::OutPoint) -> Option<zebra_chain::transparent::Utxo> {
        self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            read::any_utxo(non_finalized_state, &self.db, *outpoint)
        })
    }

    /// Return the hash of the best chain block at `height`, if any.
    pub fn best_chain_block_hash(&self, height: block::Height) -> Option<block::Hash> {
        self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            read::hash_by_height(non_finalized_state.best_chain(), &self.db, height)
        })
    }

    /// Return hashes for best-chain blocks following `known_blocks`, up to `stop`.
    pub fn find_block_hashes(
        &self,
        known_blocks: Vec<block::Hash>,
        stop: Option<block::Hash>,
    ) -> Vec<block::Hash> {
        self.non_finalized_state_receiver
            .with_watch_data(|non_finalized_state| {
                read::find_chain_hashes(
                    non_finalized_state.best_chain(),
                    &self.db,
                    known_blocks,
                    stop,
                    MAX_FIND_BLOCK_HASHES_RESULTS,
                )
            })
    }

    /// Return headers for best-chain blocks following `known_blocks`, up to `stop`.
    pub fn find_block_headers(
        &self,
        known_blocks: Vec<block::Hash>,
        stop: Option<block::Hash>,
    ) -> Vec<CountedHeader> {
        self.non_finalized_state_receiver
            .with_watch_data(|non_finalized_state| {
                read::find_chain_headers(
                    non_finalized_state.best_chain(),
                    &self.db,
                    known_blocks,
                    stop,
                    MAX_FIND_BLOCK_HEADERS_RESULTS,
                )
            })
            .into_iter()
            .map(|header| CountedHeader { header })
            .collect()
    }

    /// Return the header, height, hash, and next block hash for the best-chain block identified
    /// by `hash_or_height`, if any.
    ///
    /// Every field comes from the one source that knows the block. The chain snapshot and the
    /// live db can disagree at overlapping heights while a Crosslink finalization is landing,
    /// so per-field chain-then-db lookups could pair a hash with another block's header.
    pub fn block_header(
        &self,
        hash_or_height: crate::HashOrHeight,
    ) -> Option<(Arc<block::Header>, block::Height, block::Hash, Option<block::Hash>)> {
        let best_chain = self.latest_best_chain();
        let chain = best_chain.as_deref();

        if let Some(block) = chain.and_then(|chain| chain.block(hash_or_height)) {
            let next_block_hash = self.next_block_hash(chain, block.height, block.hash);
            return Some((block.block.header.clone(), block.height, block.hash, next_block_hash));
        }

        let height = hash_or_height.height_or_else(|hash| self.db.height(hash))?;
        let hash = hash_or_height.hash_or_else(|height| self.db.hash(height))?;
        let header = self.db.block_header(height.into())?;
        let next_block_hash = self.next_block_hash(chain, height, hash);
        Some((header, height, hash, next_block_hash))
    }

    /// Return the hash of the block above the block `hash` at `height`, from either source,
    /// but only if it actually extends `hash`: an unchecked height lookup could name a block
    /// from the other side of an in-flight Crosslink finalization.
    fn next_block_hash(
        &self,
        chain: Option<&Chain>,
        height: block::Height,
        hash: block::Hash,
    ) -> Option<block::Hash> {
        let next_height = height.next().ok()?;
        if let Some(child) = chain.and_then(|chain| chain.block(next_height.into())) {
            return (child.block.header.previous_block_hash == hash).then_some(child.hash);
        }
        let child_hash = self.db.hash(next_height)?;
        let child = self.db.block_header(next_height.into())?;
        (child.previous_block_hash == hash).then_some(child_hash)
    }

    /// Run `f` against the latest non-finalized state.
    ///
    /// new_network builds its near-tip chain tree out of this instead of maintaining its own
    /// copy of it.
    pub(crate) fn with_non_finalized_state<U>(
        &self,
        f: impl FnOnce(&NonFinalizedState) -> U,
    ) -> U {
        self.non_finalized_state_receiver
            .with_watch_data(|non_finalized_state| f(&non_finalized_state))
    }

    /// Gets a clone of the latest non-finalized state from the `non_finalized_state_receiver`
    fn latest_non_finalized_state(&self) -> NonFinalizedState {
        self.non_finalized_state_receiver.cloned_watch_data()
    }

    /// Both wallet status methods need a marker sampled around the same chain
    /// snapshot. The writer can publish the marker before its matching chain.
    fn status_view(
        &self,
    ) -> std::io::Result<(NonFinalizedState, Option<(block::Height, block::Hash)>)> {
        use crate::new_network::fin;

        fin::sample_status_view(
            fin::fin,
            || self.latest_non_finalized_state(),
            |chain, marker| fin::marker_on_best(chain, &self.db, marker),
        )
        .ok_or_else(|| std::io::Error::other("could not sample a consistent Crosslink finality view"))
    }

    /// Gets a clone of the latest, best non-finalized chain from the `non_finalized_state_receiver`
    fn latest_best_chain(&self) -> Option<Arc<Chain>> {
        self.non_finalized_state_receiver
            .borrow_mapped(|non_finalized_state| non_finalized_state.best_chain().cloned())
    }

    /// The certificate that put `identity`'s hot key of `key_version` in force, if this node holds
    /// it: in a block of the best chain above the finalized tip, or in the finalized state, which
    /// keeps only each identity's newest. For exporting evidence; consensus never reads
    /// certificates back.
    pub fn hot_key_certificate(
        &self,
        identity: zcash_primitives::bft::PubKeyID,
        key_version: u64,
    ) -> Option<zcash_primitives::bft::hot_key::HotKeyCertificate> {
        let from_best_chain = self.latest_best_chain().and_then(|chain| {
            chain
                .blocks
                .values()
                .flat_map(|block| block.block.transactions.iter())
                .filter_map(|transaction| transaction.staking_action()?.hot_key_certificate())
                .find(|certificate| certificate.identity() == identity.0 && certificate.key_version == key_version)
                .cloned()
        });
        from_best_chain.or_else(|| self.db.finalizer_hot_key_certificate(identity, key_version))
    }

    /// The hot key `identity` last published on the best chain.
    pub fn published_hot_key(&self, identity: &zcash_primitives::bft::PubKeyID) -> Option<zcash_primitives::bft::hot_key::PublishedHotKey> {
        check::published_hot_key(identity, self.latest_best_chain().as_deref(), &self.db)
    }

    /// The chain a block at `height` on the best tip is validated against: the best chain, or
    /// with none, one seeded from the finalized tip, as committing the block would. If a slash
    /// activates at `height`, its burns are applied, because they land before the block's
    /// staking actions.
    ///
    /// Built afresh on every call and never cached: the burn set depends on the chain below
    /// `height`, which changes with every new block and reorg.
    fn chain_for_block_at(&self, height: block::Height) -> Option<Arc<Chain>> {
        let (best_chain, slashfork_schedule) = self.non_finalized_state_receiver.with_watch_data(|non_finalized_state| {
            (non_finalized_state.best_chain().cloned(), non_finalized_state.slashfork_schedule.clone())
        });
        let (mut chain, tip_height) = match best_chain {
            Some(chain) => {
                let tip_height = chain.non_finalized_tip_height();
                (chain, tip_height)
            }
            None => {
                let finalized_tip_height = self.db.finalized_tip_height()?;
                let chain = Arc::new(Chain::new(
                    &self.network,
                    finalized_tip_height,
                    self.db.note_commitment_trees_for_tip(),
                    self.db.history_tree(),
                    self.db.finalized_value_pool(),
                    self.db.all_bonds(),
                    self.db.all_finalizer_rewards(),
                    // Validation reads a key the chain holds none for from the finalized state.
                    std::iter::empty(),
                ));
                (chain, finalized_tip_height)
            }
        };

        let activating_rule = slashfork_schedule
            .rule_active_at(zcash_primitives::bft::BlockHeight64::from(height))
            .filter(|rule| rule.pow_activation_height == zcash_primitives::bft::BlockHeight64::from(height));
        if let Some(rule) = activating_rule {
            // A block at any other height isn't the next one on this chain, so its window
            // blocks aren't all in it; its burns wait for the chain to reach it.
            if tip_height.0 + 1 == height.0 {
                Arc::make_mut(&mut chain).apply_slash_burns(&self.db, &rule.terminated_finalizers, height);
            }
        }

        Some(chain)
    }

    /// Test-only access to the inner database.
    /// Can be used to modify the database without doing any consensus checks.
    #[cfg(any(test, feature = "proptest-impl"))]
    pub fn db(&self) -> &ZebraDb {
        &self.db
    }

    /// Logs rocksdb metrics using the read only state service.
    pub fn log_db_metrics(&self) {
        self.db.print_db_metrics();
    }
}

impl Service<Request> for StateService {
    type Response = Response;
    type Error = BoxError;
    type Future =
        Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send + 'static>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Check for panics in the block write task
        let poll = self.read_service.poll_ready(cx);

        // Prune outdated UTXO requests
        let now = Instant::now();

        if self.last_prune + Self::PRUNE_INTERVAL < now {
            let tip = self.best_tip();
            let old_len = self.pending_utxos.len();

            self.pending_utxos.prune();
            self.last_prune = now;

            let new_len = self.pending_utxos.len();
            let prune_count = old_len
                .checked_sub(new_len)
                .expect("prune does not add any utxo requests");
            if prune_count > 0 {
                tracing::debug!(
                    ?old_len,
                    ?new_len,
                    ?prune_count,
                    ?tip,
                    "pruned utxo requests"
                );
            } else {
                tracing::debug!(len = ?old_len, ?tip, "no utxo requests needed pruning");
            }
        }

        poll
    }

    #[instrument(name = "state", skip(self, req))]
    fn call(&mut self, req: Request) -> Self::Future {
        req.count_metric();
        let span = Span::current();

        match req {
            // Blocks are no longer committed through the state service: new_network owns the
            // writer and calls it directly. These arms exist only because the unreachable
            // consensus verifiers still name them.
            Request::CommitSemanticallyVerifiedBlock(_)
            | Request::CommitCheckpointVerifiedBlock(_) => {
                async {
                    Err(BoxError::from(
                        "blocks are committed through new_network, not the state service",
                    ))
                }
                .boxed()
            }

            Request::AwaitUtxo(outpoint) => {
                let timer = CodeTimer::start();
                // Prepare the AwaitUtxo future from PendingUxtos.
                let response_fut = self.pending_utxos.queue(outpoint);
                // Only instrument `response_fut`, the ReadStateService already
                // instruments its requests with the same span.

                let response_fut = response_fut.instrument(span).boxed();

                // The two in-flight UTXO tiers are gone with the block queue. They existed for
                // Zebra's concurrent download lookahead: a block could spend an output created by
                // a block verified but not yet committed. new_network submits only blocks whose
                // parent is already committed, and commits them one at a time, so a spent output
                // is always either created within the same block or already in the state.
                // We ignore any UTXOs in FinalizedState.finalized_state_queued_blocks,
                // because it is only used during checkpoint verification.
                //
                // This creates a rare race condition, but it doesn't seem to happen much in practice.
                // See #5126 for details.

                // Manually send a request to the ReadStateService,
                // to get UTXOs from any non-finalized chain or the finalized chain.
                let read_service = self.read_service.clone();

                // Run the request in an async block, so we can await the response.
                async move {
                    let req = ReadRequest::AnyChainUtxo(outpoint);

                    let rsp = read_service.oneshot(req).await?;

                    // Optional TODO:
                    //  - make pending_utxos.respond() async using a channel,
                    //    so we can respond to all waiting requests here
                    //
                    // This change is not required for correctness, because:
                    // - any waiting requests should have returned when the block was sent to the state
                    // - otherwise, the request returns immediately if:
                    //   - the block is in the non-finalized queue, or
                    //   - the block is in any non-finalized chain or the finalized state
                    //
                    // And if the block is in the finalized queue,
                    // that's rare enough that a retry is ok.
                    if let ReadResponse::AnyChainUtxo(Some(utxo)) = rsp {
                        // We got a UTXO, so we replace the response future with the result own.
                        timer.finish_desc("AwaitUtxo/any-chain");

                        return Ok(Response::Utxo(utxo));
                    }

                    // We're finished, but the returned future is waiting on the respond() channel.
                    timer.finish_desc("AwaitUtxo/waiting");

                    response_fut.await
                }
                .boxed()
            }

            // Used by sync, inbound, and block verifier to check if a block is already in the state
            // before downloading or validating it.
            // @Todo: We'd like a new request or modification to KnownBlock to allow
            //        NewNet to send full block data from blocks on sidechains. :SidechainSync
            Request::KnownBlock(hash) => {
                let timer = CodeTimer::start();


                let read_service = self.read_service.clone();

                async move {
                    let response = read_service.known_block(hash);

                    timer.finish_desc("Request::KnownBlock");

                    Ok(Response::KnownBlock(response))
                }
                .boxed()
            }

            // Runs concurrently using the ReadStateService
            Request::Tip
            | Request::Depth(_)
            | Request::BestChainNextMedianTimePast
            | Request::BestChainBlockHash(_)
            | Request::BlockLocator
            | Request::Transaction(_)
            | Request::AnyChainTransaction(_)
            | Request::UnspentBestChainUtxo(_)
            | Request::Block(_)
            | Request::AnyChainBlock(_)
            | Request::BlockAndSize(_)
            | Request::BlockHeader(_)
            | Request::FindBlockHashes { .. }
            | Request::FindBlockHeaders { .. }
            | Request::CheckBestChainTipNullifiersAndAnchors(_)
            | Request::BondInfo(_)
            | Request::BondInfoForBlock { .. }
            | Request::FinalizerRewardBalance(_)
            | Request::FinalizerRewardBalances
            | Request::PublishedHotKey(_)
            | Request::IdentityStakedForBlock { .. } => {
                // Redirect the request to the concurrent ReadStateService
                let read_service = self.read_service.clone();

                async move {
                    let req = req
                        .try_into()
                        .expect("ReadRequest conversion should not fail");

                    let rsp = read_service.oneshot(req).await?;
                    let rsp = rsp.try_into().expect("Response conversion should not fail");

                    Ok(rsp)
                }
                .boxed()
            }

            Request::CheckBlockProposalValidity(_) => {
                // Redirect the request to the concurrent ReadStateService
                let read_service = self.read_service.clone();

                async move {
                    let req = req
                        .try_into()
                        .expect("ReadRequest conversion should not fail");

                    let rsp = read_service.oneshot(req).await?;
                    let rsp = rsp.try_into().expect("Response conversion should not fail");

                    Ok(rsp)
                }
                .boxed()
            }
        }
    }
}

impl Service<ReadRequest> for ReadStateService {
    type Response = ReadResponse;
    type Error = BoxError;
    type Future =
        Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send + 'static>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Check for panics in the block write task
        //
        // TODO: move into a check_for_panics() method
        let block_write_task = self.block_write_task.take();

        if let Some(block_write_task) = block_write_task {
            if block_write_task.is_finished() {
                if let Some(block_write_task) = Arc::into_inner(block_write_task) {
                    // We are the last state with a reference to this task, so we can propagate any panics
                    if let Err(thread_panic) = block_write_task.join() {
                        std::panic::resume_unwind(thread_panic);
                    }
                }
            } else {
                // It hasn't finished, so we need to put it back
                self.block_write_task = Some(block_write_task);
            }
        }

        self.db.check_for_panics();

        Poll::Ready(Ok(()))
    }

    #[instrument(name = "read_state", skip(self, req))]
    fn call(&mut self, req: ReadRequest) -> Self::Future {
        req.count_metric();
        let timer = CodeTimer::start_desc(req.variant_name());
        let span = Span::current();
        let timed_span = TimedSpan::new(timer, span);
        let state = self.clone();

        if let ReadRequest::NonFinalizedBlocksListener { known_chain_tips } = req {
            // The non-finalized blocks listener is used to notify the state service
            // about new blocks that have been added to the non-finalized state.
            let non_finalized_blocks_listener = NonFinalizedBlocksListener::spawn(
                self.non_finalized_state_receiver.clone(),
                known_chain_tips,
            );

            return async move {
                Ok(ReadResponse::NonFinalizedBlocksListener(
                    non_finalized_blocks_listener,
                ))
            }
            .boxed();
        };

        let request_handler = move || match req {
            // Used by the `getblockchaininfo` RPC.
            ReadRequest::UsageInfo => Ok(ReadResponse::UsageInfo(state.db.size())),

            // Used by the StateService.
            ReadRequest::Tip => Ok(ReadResponse::Tip(read::tip(
                state.latest_best_chain(),
                &state.db,
            ))),

            ReadRequest::FinalizedTip => Ok(ReadResponse::Tip(state.finalized_tip())),

            // Used by `getblockchaininfo` RPC method.
            ReadRequest::TipPoolValues => {
                let (tip_height, tip_hash, value_balance) =
                    read::tip_with_value_balance(state.latest_best_chain(), &state.db)?
                        .ok_or(BoxError::from("no chain tip available yet"))?;

                Ok(ReadResponse::TipPoolValues {
                    tip_height,
                    tip_hash,
                    value_balance,
                })
            }

            // Used by getblock
            ReadRequest::BlockInfo(hash_or_height) => Ok(ReadResponse::BlockInfo(
                read::block_info(state.latest_best_chain(), &state.db, hash_or_height),
            )),

            // Used by crosslink to read the BFT roster at a block, separately from the commit
            // that finalized it.
            ReadRequest::CrosslinkAggregatedStakes(hash) => Ok(
                ReadResponse::CrosslinkAggregatedStakes(state.db.aggregated_stakes(&hash)),
            ),

            // Used by crosslink's BFT validation (Linearity) and its block-template context
            // selection, which both ask whether a snapshot lies on a particular chain.
            ReadRequest::CrosslinkIsAncestor {
                ancestor,
                descendant,
            } => Ok(ReadResponse::CrosslinkIsAncestor(
                state.is_ancestor_of(ancestor, descendant),
            )),

            ReadRequest::CrosslinkFatPointerToBftChainTip(requested) => {
                use zcash_primitives::bft::BlockHeight64;
                let tip = state.best_tip();
                if requested.is_some() && requested != tip {
                    return Err("mining parent changed while preparing the template".into());
                }
                let height = requested.map(|(height, _)| height.next()).transpose()?;
                let chain = crate::new_network::bft::bft_chain().read().unwrap();
                let pointer = crate::new_network::bft::fat_pointer_for_template(
                    &chain,
                    &state.network.crosslink_parameters(),
                    &state,
                    height.map_or(BlockHeight64(u64::MAX), BlockHeight64::from),
                    tip.map(|(_, hash)| hash),
                ).ok_or("template parent citation unavailable")?;
                let history_root = match (requested, height) {
                    (Some((_, parent)), Some(height)) => state
                        .pow_history(&chain, parent, height, &pointer)?
                        .map(|tree| tree.root()),
                    _ => None,
                };
                Ok(ReadResponse::CrosslinkFatPointerToBftChainTip { pointer, history_root })
            }

            // Used by the chain prefix export, which writes the result to a file.
            ReadRequest::CrosslinkChainPrefix(max_height) => Ok(
                ReadResponse::CrosslinkChainPrefix(state.chain_prefix(max_height).map(Arc::new)),
            ),

            ReadRequest::CrosslinkRoster => Ok(ReadResponse::CrosslinkRoster(
                crate::new_network::bft::bft_chain().read().unwrap().roster.clone(),
            )),

            // The current BFT roster, each member paired with its verified finalizer address
            // when the chain has revealed one. The roster is cloned once, so every returned
            // address belongs to a member of that one roster; addresses are then resolved from
            // a non-finalized snapshot taken before the finalized-state reads (see
            // `read::delegation::finalizer_addresses` for why that order loses no block).
            ReadRequest::CrosslinkRosterWithAddresses => {
                let roster = crate::new_network::bft::bft_chain().read().unwrap().roster.clone();
                let non_finalized_state = state.latest_non_finalized_state();
                let keys: Vec<PubKeyID> = roster.iter().map(|member| member.pub_key).collect();
                let addresses =
                    read::delegation::finalizer_addresses(&non_finalized_state, &state.db, &keys);

                Ok(ReadResponse::CrosslinkRosterWithAddresses(
                    roster.into_iter().zip(addresses).collect(),
                ))
            }

            // Stake at the PoW tip, not the BFT roster. Snapshot first: the helper then reads
            // the database, and a block committed between the two would otherwise be in neither.
            ReadRequest::CrosslinkBcTipRoster => {
                let non_finalized_state = state.latest_non_finalized_state();
                let (roster, signers) =
                    read::delegation::bc_tip_roster(&non_finalized_state, &state.db);
                Ok(ReadResponse::CrosslinkBcTipRoster { roster, signers })
            }

            ReadRequest::CrosslinkRecencyStatus => Ok(ReadResponse::CrosslinkRecencyStatus(
                crate::new_network::bft::bft_recency_status(),
            )),

            ReadRequest::CrosslinkFinalizedTip => Ok(ReadResponse::CrosslinkFinalizedTip(
                crate::new_network::fin::fin(),
            )),

            ReadRequest::CrosslinkFinalizedTipChange => {
                Ok(ReadResponse::CrosslinkFinalizedTipChange(
                    crate::response::CrosslinkFinListener(crate::new_network::fin::fin_change_rx()),
                ))
            }

            ReadRequest::CrosslinkBlockFinality(hash) => {
                let (selected, marker) = state.status_view()?;
                let answer = crate::new_network::fin::block_finality_with_marker(
                    &selected, &state.db, hash, marker,
                );
                Ok(ReadResponse::CrosslinkBlockFinality(answer))
            }

            ReadRequest::CrosslinkTxFinality(hash) => {
                let (non_finalized_state, marker) = state.status_view()?;
                let mined = read::mined_transaction(
                    non_finalized_state.best_chain().cloned(),
                    &state.db,
                    hash,
                );
                if mined.is_none() {
                    network_trace::wallet::record(|| {
                        let tip = read::best_tip(&non_finalized_state, &state.db);
                        let best = tip.map_or_else(|| "-".to_owned(), |(_, id)| id.to_string());
                        format!("Tx {hash} {best} unread - - None")
                    });
                }
                let answer = mined.map(|tx| crate::new_network::fin::mined_finality(hash, &tx, marker));
                Ok(ReadResponse::CrosslinkTxFinality(answer))
            }

            ReadRequest::CrosslinkIsActivated => Ok(ReadResponse::CrosslinkIsActivated(
                crate::new_network::bft::bft_chain().read().unwrap().is_activated,
            )),

            ReadRequest::CrosslinkBftDropped => Ok(ReadResponse::CrosslinkBftDropped(state.db.crosslink_bft_dropped())),

            // Used by the StateService.
            ReadRequest::Depth(hash) => Ok(ReadResponse::Depth(read::depth(
                state.latest_best_chain(),
                &state.db,
                hash,
            ))),

            // Used by the StateService.
            ReadRequest::BestChainNextMedianTimePast => {
                Ok(ReadResponse::BestChainNextMedianTimePast(
                    read::next_median_time_past(&state.latest_non_finalized_state(), &state.db)?,
                ))
            }

            // Used by the get_block (raw) RPC and the StateService.
            ReadRequest::Block(hash_or_height) => Ok(ReadResponse::Block(read::block(
                state.latest_best_chain(),
                &state.db,
                hash_or_height,
            ))),

            ReadRequest::AnyChainBlock(hash_or_height) => Ok(ReadResponse::Block(read::any_block(
                state.latest_non_finalized_state().chain_iter(),
                &state.db,
                hash_or_height,
            ))),

            // Like ReadRequest::Block, but searches all non-finalized chains.
            ReadRequest::BlockButAlsoAllChains(hash_or_height) => {
                let block = state.block_from_any_chain(hash_or_height);


                Ok(ReadResponse::BlockButAlsoAllChains(block))
            }

            // Used by the get_block (raw) RPC and the StateService.
            ReadRequest::BlockAndSize(hash_or_height) => Ok(ReadResponse::BlockAndSize(
                read::block_and_size(state.latest_best_chain(), &state.db, hash_or_height),
            )),

            // Used by the get_block (verbose) RPC and the StateService.
            ReadRequest::BlockHeader(hash_or_height) => {
                let best_chain = state.latest_best_chain();

                let height = hash_or_height
                    .height_or_else(|hash| {
                        read::find::height_by_hash(best_chain.clone(), &state.db, hash)
                    })
                    .ok_or_else(|| BoxError::from("block hash or height not found"))?;

                let hash = hash_or_height
                    .hash_or_else(|height| {
                        read::find::hash_by_height(best_chain.clone(), &state.db, height)
                    })
                    .ok_or_else(|| BoxError::from("block hash or height not found"))?;

                let next_height = height.next()?;
                let next_block_hash =
                    read::find::hash_by_height(best_chain.clone(), &state.db, next_height);

                let header = read::block_header(best_chain, &state.db, height.into())
                    .ok_or_else(|| BoxError::from("block hash or height not found"))?;

                Ok(ReadResponse::BlockHeader {
                    header,
                    hash,
                    height,
                    next_block_hash,
                })
            }

            // For the get_raw_transaction RPC and the StateService.
            ReadRequest::Transaction(hash) => Ok(ReadResponse::Transaction(
                read::mined_transaction(state.latest_best_chain(), &state.db, hash),
            )),

            ReadRequest::AnyChainTransaction(hash) => {
                Ok(ReadResponse::AnyChainTransaction(read::any_transaction(
                    state.latest_non_finalized_state().chain_iter(),
                    &state.db,
                    hash,
                )))
            }

            // Used by the getblock (verbose) RPC.
            ReadRequest::TransactionIdsForBlock(hash_or_height) => Ok(
                ReadResponse::TransactionIdsForBlock(read::transaction_hashes_for_block(
                    state.latest_best_chain(),
                    &state.db,
                    hash_or_height,
                )),
            ),

            ReadRequest::AnyChainTransactionIdsForBlock(hash_or_height) => {
                Ok(ReadResponse::AnyChainTransactionIdsForBlock(
                    read::transaction_hashes_for_any_block(
                        state.latest_non_finalized_state().chain_iter(),
                        &state.db,
                        hash_or_height,
                    ),
                ))
            }

            #[cfg(feature = "indexer")]
            ReadRequest::SpendingTransactionId(spend) => Ok(ReadResponse::TransactionId(
                read::spending_transaction_hash(state.latest_best_chain(), &state.db, spend),
            )),

            ReadRequest::UnspentBestChainUtxo(outpoint) => Ok(ReadResponse::UnspentBestChainUtxo(
                read::unspent_utxo(state.latest_best_chain(), &state.db, outpoint),
            )),

            // Manually used by the StateService to implement part of AwaitUtxo.
            ReadRequest::AnyChainUtxo(outpoint) => Ok(ReadResponse::AnyChainUtxo(read::any_utxo(
                state.latest_non_finalized_state(),
                &state.db,
                outpoint,
            ))),

            // Used by the StateService.
            ReadRequest::BlockLocator => Ok(ReadResponse::BlockLocator(
                read::block_locator(state.latest_best_chain(), &state.db).unwrap_or_default(),
            )),

            // Used by the StateService.
            ReadRequest::FindBlockHashes { known_blocks, stop } => {
                Ok(ReadResponse::BlockHashes(read::find_chain_hashes(
                    state.latest_best_chain(),
                    &state.db,
                    known_blocks,
                    stop,
                    MAX_FIND_BLOCK_HASHES_RESULTS,
                )))
            }

            // Used by the StateService.
            ReadRequest::FindBlockHeaders { known_blocks, stop } => Ok(ReadResponse::BlockHeaders(
                read::find_chain_headers(
                    state.latest_best_chain(),
                    &state.db,
                    known_blocks,
                    stop,
                    MAX_FIND_BLOCK_HEADERS_RESULTS,
                )
                .into_iter()
                .map(|header| CountedHeader { header })
                .collect(),
            )),

            ReadRequest::FindForkPoint { known_blocks } => {
                // Reject over-long locators before doing any work, so an untrusted
                // caller can't force unbounded lookups.
                let locator_len: u64 = known_blocks
                    .len()
                    .try_into()
                    .expect("usize always fits in u64 on supported (<=64-bit) platforms");
                if locator_len > block::MAX_BLOCK_LOCATOR_LENGTH {
                    return Err(BoxError::from(format!(
                        "FindForkPoint locator length {locator_len} exceeds \
                         MAX_BLOCK_LOCATOR_LENGTH ({})",
                        block::MAX_BLOCK_LOCATOR_LENGTH,
                    )));
                }

                Ok(ReadResponse::ForkPoint(read::find_fork_point(
                    state.latest_best_chain(),
                    &state.db,
                    known_blocks,
                )))
            }

            ReadRequest::SaplingTree(hash_or_height) => Ok(ReadResponse::SaplingTree(
                read::sapling_tree(state.latest_best_chain(), &state.db, hash_or_height),
            )),

            ReadRequest::OrchardTree(hash_or_height) => Ok(ReadResponse::OrchardTree(
                read::orchard_tree(state.latest_best_chain(), &state.db, hash_or_height),
            )),

            ReadRequest::IronwoodTree(hash_or_height) => Ok(ReadResponse::IronwoodTree(
                read::ironwood_tree(state.latest_best_chain(), &state.db, hash_or_height),
            )),

            ReadRequest::SaplingSubtrees { start_index, limit } => {
                let end_index = limit
                    .and_then(|limit| start_index.0.checked_add(limit.0))
                    .map(NoteCommitmentSubtreeIndex);

                let best_chain = state.latest_best_chain();
                let sapling_subtrees = if let Some(end_index) = end_index {
                    read::sapling_subtrees(best_chain, &state.db, start_index..end_index)
                } else {
                    // If there is no end bound, just return all the trees.
                    // If the end bound would overflow, just returns all the trees, because that's what
                    // `zcashd` does. (It never calculates an end bound, so it just keeps iterating until
                    // the trees run out.)
                    read::sapling_subtrees(best_chain, &state.db, start_index..)
                };

                Ok(ReadResponse::SaplingSubtrees(sapling_subtrees))
            }

            ReadRequest::OrchardSubtrees { start_index, limit } => {
                let end_index = limit
                    .and_then(|limit| start_index.0.checked_add(limit.0))
                    .map(NoteCommitmentSubtreeIndex);

                let best_chain = state.latest_best_chain();
                let orchard_subtrees = if let Some(end_index) = end_index {
                    read::orchard_subtrees(best_chain, &state.db, start_index..end_index)
                } else {
                    // If there is no end bound, just return all the trees.
                    // If the end bound would overflow, just returns all the trees, because that's what
                    // `zcashd` does. (It never calculates an end bound, so it just keeps iterating until
                    // the trees run out.)
                    read::orchard_subtrees(best_chain, &state.db, start_index..)
                };

                Ok(ReadResponse::OrchardSubtrees(orchard_subtrees))
            }

            ReadRequest::IronwoodSubtrees { start_index, limit } => {
                let end_index = limit
                    .and_then(|limit| start_index.0.checked_add(limit.0))
                    .map(NoteCommitmentSubtreeIndex);

                let best_chain = state.latest_best_chain();
                let ironwood_subtrees = if let Some(end_index) = end_index {
                    read::ironwood_subtrees(best_chain, &state.db, start_index..end_index)
                } else {
                    // If there is no end bound, just return all the trees.
                    // If the end bound would overflow, just returns all the trees, because that's what
                    // `zcashd` does. (It never calculates an end bound, so it just keeps iterating until
                    // the trees run out.)
                    read::ironwood_subtrees(best_chain, &state.db, start_index..)
                };

                Ok(ReadResponse::IronwoodSubtrees(ironwood_subtrees))
            }

            // For the get_address_balance RPC.
            ReadRequest::AddressBalance(addresses) => {
                let (balance, received) =
                    read::transparent_balance(state.latest_best_chain(), &state.db, addresses)?;
                Ok(ReadResponse::AddressBalance { balance, received })
            }

            // For the get_address_tx_ids RPC.
            ReadRequest::TransactionIdsByAddresses {
                addresses,
                height_range,
            } => read::transparent_tx_ids(
                state.latest_best_chain(),
                &state.db,
                addresses,
                height_range,
            )
            .map(ReadResponse::AddressesTransactionIds),

            // For the get_address_utxos RPC.
            ReadRequest::UtxosByAddresses(addresses) => read::address_utxos(
                &state.network,
                state.latest_best_chain(),
                &state.db,
                addresses,
            )
            .map(ReadResponse::AddressUtxos),

            ReadRequest::CheckBestChainTipNullifiersAndAnchors(unmined_tx) => {
                let latest_non_finalized_best_chain = state.latest_best_chain();

                check::nullifier::tx_no_duplicates_in_chain(
                    &state.db,
                    latest_non_finalized_best_chain.as_ref(),
                    &unmined_tx.transaction,
                )?;

                check::anchors::tx_anchors_refer_to_final_treestates(
                    &state.db,
                    latest_non_finalized_best_chain.as_ref(),
                    &unmined_tx,
                )?;

                Ok(ReadResponse::ValidBestChainTipNullifiersAndAnchors)
            }

            // Used by the get_block and get_block_hash RPCs.
            ReadRequest::BestChainBlockHash(height) => Ok(ReadResponse::BlockHash(
                read::hash_by_height(state.latest_best_chain(), &state.db, height),
            )),

            // Used by get_block_template and getblockchaininfo RPCs.
            ReadRequest::ChainInfo => {
                // # Correctness
                //
                // It is ok to do these lookups using multiple database calls. Finalized state updates
                // can only add overlapping blocks, and block hashes are unique across all chain forks.
                //
                // If there is a large overlap between the non-finalized and finalized states,
                // where the finalized tip is above the non-finalized tip,
                // Zebra is receiving a lot of blocks, or this request has been delayed for a long time.
                //
                // In that case, the `getblocktemplate` RPC will return an error because Zebra
                // is not synced to the tip. That check happens before the RPC makes this request.
                read::difficulty::get_block_template_chain_info(
                    &state.latest_non_finalized_state(),
                    &state.db,
                    &state.network,
                )
                .map(ReadResponse::ChainInfo)
            }

            // Used by getmininginfo, getnetworksolps, and getnetworkhashps RPCs.
            ReadRequest::SolutionRate { num_blocks, height } => {
                let latest_non_finalized_state = state.latest_non_finalized_state();
                // # Correctness
                //
                // It is ok to do these lookups using multiple database calls. Finalized state updates
                // can only add overlapping blocks, and block hashes are unique across all chain forks.
                //
                // The worst that can happen here is that the default `start_hash` will be below
                // the chain tip.
                let (tip_height, tip_hash) =
                    match read::tip(latest_non_finalized_state.best_chain(), &state.db) {
                        Some(tip_hash) => tip_hash,
                        None => return Ok(ReadResponse::SolutionRate(None)),
                    };

                let start_hash = match height {
                    Some(height) if height < tip_height => read::hash_by_height(
                        latest_non_finalized_state.best_chain(),
                        &state.db,
                        height,
                    ),
                    // use the chain tip hash if height is above it or not provided.
                    _ => Some(tip_hash),
                };

                let solution_rate = start_hash.and_then(|start_hash| {
                    read::difficulty::solution_rate(
                        &latest_non_finalized_state,
                        &state.db,
                        num_blocks,
                        start_hash,
                    )
                });

                Ok(ReadResponse::SolutionRate(solution_rate))
            }

            ReadRequest::CheckBlockProposalValidity(semantically_verified) => {
                tracing::debug!(
                    "attempting to validate and commit block proposal \
                         onto a cloned non-finalized state"
                );
                let mut latest_non_finalized_state = state.latest_non_finalized_state();

                // The previous block of a valid proposal must be on the best chain tip.
                let Some((_best_tip_height, best_tip_hash)) =
                    read::best_tip(&latest_non_finalized_state, &state.db)
                else {
                    return Err(
                        "state is empty: wait for Zebra to sync before submitting a proposal"
                            .into(),
                    );
                };

                if semantically_verified.block.header.previous_block_hash != best_tip_hash {
                    return Err("proposal is not based on the current best chain tip: \
                                    previous block hash must be the best chain tip"
                        .into());
                }

                // This clone of the non-finalized state is dropped when this closure returns.
                // The non-finalized state that's used in the rest of the state (including finalizing
                // blocks into the db) is not mutated here.
                //
                // TODO: Convert `CommitSemanticallyVerifiedError` to a new `ValidateProposalError`?
                latest_non_finalized_state.disable_metrics();

                write::validate_and_commit_non_finalized(
                    &state.db,
                    &mut latest_non_finalized_state,
                    semantically_verified,
                )?;

                Ok(ReadResponse::ValidBlockProposal)
            }

            ReadRequest::TipBlockSize => {
                // Respond with the length of the obtained block if any.
                Ok(ReadResponse::TipBlockSize(
                    state
                        .best_tip()
                        .and_then(|(tip_height, _)| {
                            read::block_info(
                                state.latest_best_chain(),
                                &state.db,
                                tip_height.into(),
                            )
                        })
                        .map(|info| info.size().try_into().expect("u32 should fit in usize"))
                        .or_else(|| {
                            find::tip_block(state.latest_best_chain(), &state.db)
                                .map(|b| b.zcash_serialized_size())
                        }),
                ))
            }

            ReadRequest::NonFinalizedBlocksListener { .. } => {
                unreachable!("should return early");
            }

            ReadRequest::FinalizerRewardBalance(finalizer) => {
                let balance = state
                    .non_finalized_state_receiver
                    .with_watch_data(|non_finalized_state| {
                        non_finalized_state
                            .best_chain()
                            .map(|chain| chain.finalizer_rewards.get(&finalizer).copied().unwrap_or(0))
                    })
                    .unwrap_or_else(|| state.db.finalizer_reward(&finalizer));

                Ok(ReadResponse::FinalizerRewardBalance(balance))
            }

            ReadRequest::FinalizerRewardBalances => {
                let mut banks = state
                    .non_finalized_state_receiver
                    .with_watch_data(|non_finalized_state| {
                        non_finalized_state
                            .best_chain()
                            .map(|chain| chain.finalizer_rewards.iter().map(|(k, v)| (*k, *v)).collect::<Vec<_>>())
                    })
                    .unwrap_or_else(|| state.db.all_finalizer_rewards());
                banks.retain(|(_, v)| *v != 0);
                banks.sort();

                Ok(ReadResponse::FinalizerRewardBalances(banks))
            }

            ReadRequest::PublishedHotKey(identity) => {
                let chain = state.latest_best_chain();
                Ok(ReadResponse::PublishedHotKey(check::published_hot_key(&identity, chain.as_deref(), &state.db)))
            }

            // The chain the block extends carries every bond and bank the finalized state holds; an
            // empty state has none.
            ReadRequest::IdentityStakedForBlock { identity, height } => Ok(ReadResponse::IdentityStaked(
                state.chain_for_block_at(height).is_some_and(|chain| check::delegation::has_stake(&identity, &chain, &state.db)),
            )),

            // Snapshot first: the helper then reads the database, and a block committed between
            // the two would otherwise be in neither (see `read::delegation::finalizer_addresses`).
            ReadRequest::FinalizerAddresses(keys) => {
                let non_finalized_state = state.latest_non_finalized_state();
                Ok(ReadResponse::FinalizerAddresses(read::delegation::finalizer_addresses(
                    &non_finalized_state,
                    &state.db,
                    &keys,
                )))
            }

            ReadRequest::InvalidStakingActions { height, staking_actions } => {
                // A block's bond rules read its parent chain, which also carries every bond and
                // reward bank the finalized state has.
                let invalid = match state.chain_for_block_at(height) {
                    Some(chain) => check::delegation::invalid_staking_actions(&staking_actions, height, &chain, &state.db),
                    // An empty state has no bonds, so only a create can be valid, and a template
                    // for the genesis block carries no mempool transactions anyway.
                    None => Vec::new(),
                };

                Ok(ReadResponse::InvalidStakingActions(invalid))
            }

            ReadRequest::BondInfo(bond_key) => {
                let chain = state.latest_best_chain();
                let bond_info = read::delegation::delegation_bond(&state.db, chain.as_deref(), &bond_key);
                Ok(ReadResponse::BondInfo(bond_info.map(|info| bond_info_response(info, chain.as_deref(), &state.db))))
            }

            ReadRequest::BondInfoForBlock { bond_key, height } => {
                let chain = state.chain_for_block_at(height);
                let bond_info = read::delegation::delegation_bond(&state.db, chain.as_deref(), &bond_key);
                Ok(ReadResponse::BondInfo(bond_info.map(|info| bond_info_response(info, chain.as_deref(), &state.db))))
            }

            // Used by the visualizer to render forks alongside the best chain: it follows each
            // one with a BlockSequence anchored on the tip.
            ReadRequest::SidechainForks => {
                let forks = state
                    .non_finalized_state_receiver
                    .with_watch_data(|non_finalized_state| read::sidechain_forks(&non_finalized_state));

                Ok(ReadResponse::SidechainForks(forks))
            }

            // A run of blocks read from one snapshot, so the caller cannot see half of one
            // chain and half of another. Used by the visualizer for its whole window.
            ReadRequest::BlockSequence {
                anchor,
                hi_height,
                lo_height,
                max_len,
            } => {
                let seq = state
                    .non_finalized_state_receiver
                    .with_watch_data(|non_finalized_state| {
                        read::block_sequence(
                            &non_finalized_state,
                            &state.db,
                            anchor,
                            hi_height,
                            lo_height,
                            max_len,
                        )
                    });

                Ok(ReadResponse::BlockSequence(seq))
            }

            // Used by `gettxout` RPC method.
            ReadRequest::IsTransparentOutputSpent(outpoint) => {
                let is_spent = read::unspent_utxo(state.latest_best_chain(), &state.db, outpoint);
                Ok(ReadResponse::IsTransparentOutputSpent(is_spent.is_none()))
            }
        };

        timed_span.spawn_blocking(request_handler)
    }
}

/// Initialize a state service from the provided [`Config`].
/// Returns a boxed state service, a read-only state service,
/// and receivers for state chain tip updates.
///
/// Each `network` has its own separate on-disk database.
///
/// The state uses the `max_checkpoint_height` and `checkpoint_verify_concurrency_limit`
/// to work out when it is near the final checkpoint.
///
/// To share access to the state, wrap the returned service in a `Buffer`,
/// or clone the returned [`ReadStateService`].
///
/// It's possible to construct multiple state services in the same application (as
/// long as they, e.g., use different storage locations), but doing so is
/// probably not what you want.
pub async fn init(
    config: Config,
    network: &Network,
    max_checkpoint_height: block::Height,
    checkpoint_verify_concurrency_limit: usize,
) -> (
    BoxService<Request, Response, BoxError>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
    crate::service::write::WriteBlockWorkerTask,
) {
    let (state_service, read_only_state_service, latest_chain_tip, chain_tip_change, block_writer) =
        StateService::new(
            config,
            network,
            max_checkpoint_height,
            checkpoint_verify_concurrency_limit,
        )
        .await;

    (
        BoxService::new(state_service),
        read_only_state_service,
        latest_chain_tip,
        chain_tip_change,
        block_writer,
    )
}

/// Initialize a read state service from the provided [`Config`].
/// Returns a read-only state service,
///
/// Each `network` has its own separate on-disk database.
///
/// To share access to the state, clone the returned [`ReadStateService`].
pub fn init_read_only(
    config: Config,
    network: &Network,
) -> Result<
    (
        ReadStateService,
        ZebraDb,
        tokio::sync::watch::Sender<NonFinalizedState>,
    ),
    StateInitError,
> {
    let finalized_state = FinalizedState::new_with_debug(
        &config,
        network,
        true,
        #[cfg(feature = "elasticsearch")]
        false,
        true,
    )?;
    let (non_finalized_state_sender, non_finalized_state_receiver) =
        tokio::sync::watch::channel(NonFinalizedState::new(network, Default::default()));

    Ok((
        ReadStateService::new(
            &finalized_state,
            None,
            WatchReceiver::new(non_finalized_state_receiver),
        ),
        finalized_state.db.clone(),
        non_finalized_state_sender,
    ))
}

/// Calls [`init_read_only`] with the provided [`Config`] and [`Network`] from a blocking task.
///
/// Returns a [`tokio::task::JoinHandle`] whose output is a [`Result`]: awaiting it yields a
/// [`JoinError`](tokio::task::JoinError) if the blocking task panicked or was cancelled, and
/// otherwise an `Err(`[`StateInitError`]`)` if the read-only state could not be opened (for
/// example, a missing read-only database).
pub fn spawn_init_read_only(
    config: Config,
    network: &Network,
) -> tokio::task::JoinHandle<
    Result<
        (
            ReadStateService,
            ZebraDb,
            tokio::sync::watch::Sender<NonFinalizedState>,
        ),
        StateInitError,
    >,
> {
    let network = network.clone();
    tokio::task::spawn_blocking(move || init_read_only(config, &network))
}

/// Calls [`init`] with the provided [`Config`] and [`Network`] from a blocking task.
/// Returns a [`tokio::task::JoinHandle`] with a boxed state service,
/// a read state service, and receivers for state chain tip updates.
pub fn spawn_init(
    config: Config,
    network: &Network,
    max_checkpoint_height: block::Height,
    checkpoint_verify_concurrency_limit: usize,
) -> tokio::task::JoinHandle<(
    BoxService<Request, Response, BoxError>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
    crate::service::write::WriteBlockWorkerTask,
)> {
    let network = network.clone();
    tokio::task::spawn(async move {
        init(
            config,
            &network,
            max_checkpoint_height,
            checkpoint_verify_concurrency_limit,
        )
        .await
    })
}

/// Returns a [`StateService`] with an ephemeral [`Config`] and a buffer with a single slot.
///
/// This can be used to create a state service for testing. See also [`init`].
#[cfg(any(test, feature = "proptest-impl"))]
pub async fn init_test(
    network: &Network,
) -> Buffer<BoxService<Request, Response, BoxError>, Request> {
    // TODO: pass max_checkpoint_height and checkpoint_verify_concurrency limit
    //       if we ever need to test final checkpoint sent UTXO queries
    let (state_service, _, _, _, _block_writer) =
        StateService::new(Config::ephemeral(), network, block::Height::MAX, 0).await;

    Buffer::new(BoxService::new(state_service), 1)
}

/// Initializes a state service with an ephemeral [`Config`] and a buffer with a single slot,
/// then returns the read-write service, read-only service, and tip watch channels.
///
/// This can be used to create a state service for testing. See also [`init`].
#[cfg(any(test, feature = "proptest-impl"))]
pub async fn init_test_services(
    network: &Network,
) -> (
    Buffer<BoxService<Request, Response, BoxError>, Request>,
    ReadStateService,
    LatestChainTip,
    ChainTipChange,
) {
    // TODO: pass max_checkpoint_height and checkpoint_verify_concurrency limit
    //       if we ever need to test final checkpoint sent UTXO queries
    let (state_service, read_state_service, latest_chain_tip, chain_tip_change, _block_writer) =
        StateService::new(Config::ephemeral(), network, block::Height::MAX, 0).await;

    let state_service = Buffer::new(BoxService::new(state_service), 1);

    (
        state_service,
        read_state_service,
        latest_chain_tip,
        chain_tip_change,
    )
}


/// Process a delegation bond from a staking action.
///
/// Updates the chain's delegation bond state based on the staking action kind:
/// - CreateNewDelegationBond: creates new bond
/// - BeginDelegationUnbonding: looks up bond from self.delegation_bonds, updates status,
///   decreases staking_bonded pool, increases staking_unbonded pool
/// - WithdrawDelegationBond: looks up bond from self.delegation_bonds and updates status
///
/// expects a non-empty bond_retargets
pub fn update_chain_tip_with_delegation_bond(
    chain_value_pools: &mut zebra_chain::value_balance::ValueBalance<zebra_chain::amount::NonNegative>,
    delegation_bonds: &mut HashMap<finalized_state::disk_format::BondKey, (finalized_state::disk_format::DelegationBond, non_finalized_state::BondStatusInChain)>,
    bond_retargets: &mut Vec<HashMap<finalized_state::disk_format::BondKey, PubKeyID>>,
    finalizer_rewards: &mut HashMap<PubKeyID, u64>,
    chain_id: &[u8; 32],
    staking_action: &zcash_primitives::transaction::StakingAction,
    transaction_hash: &zebra_chain::transaction::Hash,
    transaction_location: finalized_state::disk_format::TransactionLocation,
) -> Result<(), ValidateContextError> {
    use zcash_primitives::transaction::StakingActionKind;

    let bond_key = staking_action.bond_key();

    match staking_action.kind() {
        StakingActionKind::CreateNewDelegationBond => {
            // Extract bond data
            // Note: amount validation should have been done during contextual validation
            let amount = zebra_chain::amount::Amount::try_from(staking_action.amount_zats())
                .expect("bond amount should have been validated");
            let target_finalizer = staking_action.target_finalizer(chain_id);

            let bond = finalized_state::disk_format::DelegationBond::new(
                amount,
                target_finalizer,
                transaction_location,
            );

            // Insert as active bond
            // Note: duplicate bond check should have been done during contextual validation
            let previous = delegation_bonds.insert(bond_key, (bond, non_finalized_state::BondStatusInChain::Active));
            assert!(
                previous.is_none(),
                "duplicate delegation bond should have been rejected during validation"
            );
        }
        StakingActionKind::BeginDelegationUnbonding => {
            let (bond, status) = delegation_bonds.get_mut(&bond_key)
                .expect("bond must exist in chain (should have been validated)");
            *status = non_finalized_state::BondStatusInChain::Unbonding { unbonded_at: transaction_location };
            let bond = *bond;

            // Decrease staking_bonded pool by bond amount
            let current_bonded = chain_value_pools.staking_bonded_amount();
            let new_bonded = (current_bonded - bond.amount)
                .map_err(|e| ValidateContextError::InvalidDelegationBond(
                        format!("staking_bonded pool underflow when unbonding: {:?}", e)
                ))?;
            chain_value_pools.set_staking_bonded_amount(new_bonded);

            // Increase staking_unbonded pool by bond amount
            let current_unbonded = chain_value_pools.staking_unbonded_amount();
            let new_unbonded = (current_unbonded + bond.amount)
                .map_err(|e| ValidateContextError::InvalidDelegationBond(
                        format!("staking_unbonded pool overflow when unbonding: {:?}", e)
                ))?;
            chain_value_pools.set_staking_unbonded_amount(new_unbonded);
        }
        StakingActionKind::WithdrawDelegationBond => {
            let (_bond, status) = delegation_bonds.get_mut(&bond_key)
                .expect("bond must exist in chain (should have been validated)");
            let non_finalized_state::BondStatusInChain::Unbonding { unbonded_at } = *status else {
                panic!("withdrawn bond should have been validated to be unbonding");
            };
            *status = non_finalized_state::BondStatusInChain::Withdrawn {
                withdrawn_at: transaction_location,
                unbonded_at: Some(unbonded_at),
            };
        }
        StakingActionKind::RetargetDelegationBond => {
            // Get the old target first (immutable borrow)
            let old_target = {
                let (bond, _status) = delegation_bonds.get(&bond_key)
                    .expect("bond must exist in chain (should have been validated)");
                bond.target_finalizer
            };

            // The transaction names both endpoints and contextual validation
            // checked `from` against the bond's current target, so by the time a
            // block is applied the two must agree — the retarget chain is fully
            // derivable by replaying transactions in either direction.
            assert_eq!(
                staking_action.from_finalizer_address().expect("retarget carries from").identity(chain_id),
                old_target,
                "retarget from_finalizer should have been validated against the bond's current target"
            );

            // Record the pre-block target for this bond (only if not already recorded in this block)
            // This allows us to restore the original target on revert
            let retargets_this_block = bond_retargets.last_mut()
                .expect("bond_retargets should have been initialized for this block");
            retargets_this_block.entry(bond_key).or_insert(old_target);

            // Update only target_finalizer (not created_at or amount)
            let new_target = staking_action.target_finalizer(chain_id);
            let (bond, _status) = delegation_bonds.get_mut(&bond_key)
                .expect("bond must exist in chain");
            bond.target_finalizer = new_target;
        }
        StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
            // The bank pays for the bond. Pool balances move through the transaction's
            // own value balance (finalizer_rewards -> staking_bonded), so only the
            // per-finalizer ledger and the bond set change here.
            let finalizer = staking_action.target_finalizer(chain_id);
            let amount_zats = staking_action.amount_zats();
            let bank = finalizer_rewards.get_mut(&finalizer)
                .expect("finalizer reward balance should have been validated");
            *bank = bank.checked_sub(amount_zats)
                .expect("finalizer reward balance should have been validated to cover the conversion");

            let amount = zebra_chain::amount::Amount::try_from(amount_zats)
                .expect("bond amount should have been validated");
            let bond = finalized_state::disk_format::DelegationBond::new(amount, finalizer, transaction_location);
            let previous = delegation_bonds.insert(bond_key, (bond, non_finalized_state::BondStatusInChain::Active));
            assert!(
                previous.is_none(),
                "duplicate delegation bond should have been rejected during validation"
            );
        }
        // A certificate touches no bond: `Chain` keeps hot keys itself.
        StakingActionKind::PublishHotKey | StakingActionKind::Null => {}
    }

    if staking_action.spends().is_some() {
        let (bond, _status) = delegation_bonds.get_mut(&bond_key)
            .expect("a spent bond must exist in chain (should have been validated)");
        bond.bond_txid = Some(TxId::from(*transaction_hash));
    }

    Ok(())
}

use finalized_state::disk_format::{BondKey, DelegationBond};
use non_finalized_state::BondStatusInChain;
use std::collections::BTreeSet;
use zcash_primitives::bft::{PubKeyID};
use zcash_primitives::transaction::TxId;

fn bond_info_response(
    (bond, status): (DelegationBond, finalized_state::disk_format::BondStatus),
    chain: Option<&non_finalized_state::Chain>,
    finalized_state: &ZebraDb,
) -> BondInfoResponse {
    use finalized_state::disk_format::BondStatus;
    BondInfoResponse {
        bond_txid: check::delegation::bond_txid(&bond, chain, finalized_state),
        amount: bond.amount,
        status,
        last_action_height: match status {
            BondStatus::Active | BondStatus::Burned => bond.created_at.height,
            BondStatus::Unbonding { unbonded_at } => unbonded_at.height,
            BondStatus::Withdrawn { withdrawn_at } => withdrawn_at.height,
        },
        target_finalizer: bond.target_finalizer,
        chain_finalized_height: match status {
            BondStatus::Unbonding { .. } => check::delegation::chain_finalized_height(chain, finalized_state),
            BondStatus::Active | BondStatus::Withdrawn { .. } | BondStatus::Burned => None,
        },
    }
}

pub fn burn_delegation_bonds(delegation_bonds: &mut HashMap<BondKey, (DelegationBond, BondStatusInChain)>, burn_set: &BTreeSet<BondKey>) -> Vec<(BondKey, BondStatusInChain)> {
    let mut reverts = Vec::new();
    for bond_key in burn_set {
        if let Some((_, status)) = delegation_bonds.get_mut(bond_key) {
            // The slash analysis window is sized so that no bond in a burn set can withdraw
            // before the activation block, on any calendar `StakingParameters::is_valid`
            // accepts, so a withdrawn one means the window or the staking delays changed
            // without it.
            if matches!(status, non_finalized_state::BondStatusInChain::Withdrawn { .. }) {
                tracing::error!("burning a withdrawn bond: {}", bond_key);
                debug_assert!(false, "burning a withdrawn bond: {}", bond_key);
            }
            reverts.push((*bond_key, *status));
            *status = non_finalized_state::BondStatusInChain::Burned;
        }
    }
    reverts
}

/// Empties the reward bank of every slashed finalizer, so a slash burns the commission it
/// banked along with the bonds delegated to it. The value stays in the `finalizer_rewards`
/// pool, locked like a burned bond's in `staking_bonded`. Returns each emptied bank's prior
/// balance, for a revert to add back.
///
/// The bank is set to zero, not removed: a chain's banks shadow the finalized state's, and
/// a missing entry would let the finalized balance show through.
pub fn burn_finalizer_banks<'a>(finalizer_rewards: &mut HashMap<PubKeyID, u64>, finalizers: impl IntoIterator<Item = &'a PubKeyID>) -> Vec<(PubKeyID, u64)> {
    let mut reverts = Vec::new();
    for finalizer in finalizers {
        if let Some(bank) = finalizer_rewards.get_mut(finalizer) {
            if *bank != 0 {
                reverts.push((*finalizer, *bank));
                *bank = 0;
            }
        }
    }
    reverts
}


/// The staking reward every block at `height` pays (variable reward disabled): the block subsidy's
/// `pos_subsidy`, which the consensus check withheld from the miner. Zero before activation.
pub fn pos_block_reward(height: block::Height, network: &Network) -> u64 {
    use zebra_chain::parameters::subsidy::{block_subsidy, pos_subsidy};
    let subsidy = block_subsidy(height, network).unwrap_or_default();
    pos_subsidy(height, network, subsidy).map(u64::from).unwrap_or_default()
}

/// A position that shares a block's PoS issuance: an active bond, or a roster finalizer's
/// reward bank, a virtual bond on itself. The derived order, bonds before banks and then by
/// key, breaks ties between equal amounts when picking who takes the rounding remainder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StakeHolder {
    Bond(BondKey),
    Bank(PubKeyID),
}

#[cfg(test)]
mod stake_holder_tests {
    use super::{BondKey, PubKeyID, StakeHolder};

    /// The remainder holder rule both issuance paths use, `amount > a || (amount == a &&
    /// holder < h)`, against the (key, is_bank) expressions it replaced: the current path's,
    /// and the legacy path's two loops, which see bonds first and then banks.
    #[test]
    fn remainder_tie_break_matches_the_key_and_bool_rules() {
        let keys = [[0u8; 32], [1; 32], [2; 32]];
        let holder = |key: [u8; 32], is_bank: bool| if is_bank { StakeHolder::Bank(PubKeyID(key)) } else { StakeHolder::Bond(BondKey(key)) };
        let mut cases = 0;
        for (key, is_bank, amount) in keys.iter().flat_map(|&k| [(k, false), (k, true)]).flat_map(|(k, b)| [(k, b, 1u64), (k, b, 2)]) {
            for (k, b, a) in keys.iter().flat_map(|&k| [(k, false), (k, true)]).flat_map(|(k, b)| [(k, b, 1u64), (k, b, 2)]) {
                let typed = amount > a || (amount == a && holder(key, is_bank) < holder(k, b));
                let current = amount > a || (amount == a && ((b && !is_bank) || (b == is_bank && key < k)));
                let legacy = amount > a || (amount == a && if is_bank { b && key < k } else { b || key < k });
                assert_eq!(typed, current, "{key:?} {is_bank} {amount} against {k:?} {b} {a}");
                assert_eq!(typed, legacy, "{key:?} {is_bank} {amount} against {k:?} {b} {a}");
                cases += 1;
            }
        }
        assert_eq!(cases, 144);

        let (bond, bank) = (holder([2; 32], false), holder([0; 32], true));
        assert!(bond < bank, "at equal amounts a bond beats a bank, whatever the keys");
        assert!(holder([0; 32], false) < holder([1; 32], false), "of two bonds the smaller key wins");
        assert!(holder([0; 32], true) < holder([1; 32], true), "of two banks the smaller key wins");
    }
}

/// Legacy (before `FeaturenetUpgrade1`) PoS issuance payout, kept bit-for-bit
/// for consensus compatibility. See [`update_bonds_with_pos_issuance`].
///
/// Pays one block's PoS issuance. Each active bond earns its stake-weighted share of
/// `bond_reward_total`; of that share, one part in [`FINALIZER_COMMISSION_DIVISOR`]
/// (rounded down) is the commission credited to the bond's target finalizer in
/// `finalizer_rewards`, and the rest is added to the bond.
///
/// Every finalizer's reward bank is a virtual bond targeting that finalizer: it
/// weighs in the stake total exactly like a bond of the same amount and earns the
/// same share. Its commission would go to the very same bank, so the bank is simply
/// credited its whole share.
///
/// Only finalizers in the active roster are paid into their banks. The roster is
/// the top `active_roster_max_n` (a network parameter) finalizers by total stake (bonds plus bank, ties
/// to the larger key) as of this block's bond state, the same ordering tenderlink
/// applies to the aggregated-stakes snapshot. A bond pointed at a finalizer outside
/// the roster keeps its whole reward, and such a finalizer's bank (if it has one from
/// earlier) neither weighs nor earns until it is back in. This keeps the number of
/// banks bounded by the roster size instead of by the number of distinct targets.
///
/// Returns the amounts actually paid, per bond and per finalizer, so a revert can
/// undo exactly what was done without recomputing. Both are empty when nothing is
/// at stake.
fn update_bonds_with_pos_issuance_legacy(
    active_roster_max_n: usize,
    bond_reward_total: u64,
    delegation_bonds: &mut HashMap<finalized_state::disk_format::BondKey, (finalized_state::disk_format::DelegationBond, non_finalized_state::BondStatusInChain)>,
    finalizer_rewards: &mut HashMap<PubKeyID, u64>,
    ) -> (Vec<(BondKey, u64)>, Vec<(PubKeyID, u64)>)
{
    use zebra_chain::amount::Amount;
    use crate::constants::FINALIZER_COMMISSION_DIVISOR;

    // The active roster: rank every finalizer by what it would show in the
    // aggregated-stakes snapshot (active bonds targeting it plus its bank).
    let in_roster: std::collections::HashSet<PubKeyID> = {
        let mut stakes: HashMap<PubKeyID, u64> = HashMap::new();
        for (bond, status) in delegation_bonds.values() {
            if *status == non_finalized_state::BondStatusInChain::Active {
                *stakes.entry(bond.target_finalizer).or_insert(0) += bond.amount.zatoshis() as u64;
            }
        }
        for (finalizer, bank) in finalizer_rewards.iter() {
            if *bank != 0 {
                *stakes.entry(*finalizer).or_insert(0) += bank;
            }
        }
        let mut ranked: Vec<(u64, PubKeyID)> = stakes.into_iter().map(|(k, v)| (v, k)).collect();
        ranked.sort_by_key(|&(stake, key)| std::cmp::Reverse((stake, key)));
        ranked.iter().take(active_roster_max_n).map(|&(_, key)| key).collect()
    };

    /*
       Note(Sam): This is inspired from Andrews earlier code. We will use the fact the integer division only rounds
       down to make sure we do not accidentally mint zats. We first identify the biggest bond, this bond will recieve the remainder.
    */
    // The stake set is the active bonds plus the non-empty banks. One [StakeHolder] ordering
    // picks the remainder holder deterministically: largest amount, then bonds before banks,
    // then the smallest key.
    let mut total_staked_zats = 0u64;
    let mut max_staker: Option<StakeHolder> = None;
    let mut biggest = 0u64;
    for (bond_key, (bond, status)) in delegation_bonds.iter() {
        if *status != non_finalized_state::BondStatusInChain::Active { continue; }
        let amount = bond.amount.zatoshis() as u64;
        total_staked_zats += amount;
        let holder = StakeHolder::Bond(*bond_key);
        if amount > biggest || (amount == biggest && max_staker.map_or(true, |h| holder < h)) {
            max_staker = Some(holder);
            biggest = amount;
        }
    }
    for (finalizer, bank) in finalizer_rewards.iter() {
        if *bank == 0 || !in_roster.contains(finalizer) { continue; }
        total_staked_zats += bank;
        let holder = StakeHolder::Bank(*finalizer);
        if *bank > biggest || (*bank == biggest && max_staker.map_or(true, |h| holder < h)) {
            max_staker = Some(holder);
            biggest = *bank;
        }
    }
    let Some(max_staker) = max_staker else {
        return (Vec::new(), Vec::new());
    };
    // Bonds can hold zero zats, so stake can exist and still total zero. Shares are proportional
    // to stake and `share` divides by the total, so there is nothing to pay: the reward goes
    // unpaid and is burned, as for a block that pays no stakers.
    if total_staked_zats == 0 {
        return (Vec::new(), Vec::new());
    }

    let mut so_far_payed_reward = 0u64;

    // The split is per bond rather than off the top so a finalizer's commission is
    // exactly the sum over its own delegators; the two vectors always sum to
    // `bond_reward_total`.
    let mut reward_per_bond: Vec<(BondKey, u64)> = Vec::new();
    let mut commission_per_finalizer: HashMap<PubKeyID, u64> = HashMap::new();
    fn pay(
        reward_per_bond: &mut Vec<(BondKey, u64)>,
        commission_per_finalizer: &mut HashMap<PubKeyID, u64>,
        in_roster: &std::collections::HashSet<PubKeyID>,
        bond_key: BondKey,
        bond: &mut finalized_state::disk_format::DelegationBond,
        reward: u64,
    ) {
        let commission = if in_roster.contains(&bond.target_finalizer) { reward / FINALIZER_COMMISSION_DIVISOR } else { 0 };
        let to_bond = reward - commission;
        bond.amount = (bond.amount + Amount::new(to_bond as i64)).unwrap();
        reward_per_bond.push((bond_key, to_bond));
        if commission > 0 {
            *commission_per_finalizer.entry(bond.target_finalizer).or_insert(0) += commission;
        }
    }

    let share = |amount: u64| -> u64 {
        let mul: u128 = (amount as u128) * (bond_reward_total as u128);
        (mul / (total_staked_zats as u128)) as u64
    };

    for (bond_key, (bond, bond_status)) in delegation_bonds.iter_mut() {
        if *bond_status == non_finalized_state::BondStatusInChain::Active && StakeHolder::Bond(*bond_key) != max_staker {
            let reward = share(bond.amount.zatoshis() as u64);
            so_far_payed_reward += reward;
            pay(&mut reward_per_bond, &mut commission_per_finalizer, &in_roster, *bond_key, bond, reward);
        }
    }
    for (finalizer, bank) in finalizer_rewards.iter() {
        if *bank != 0 && in_roster.contains(finalizer) && StakeHolder::Bank(*finalizer) != max_staker {
            let reward = share(*bank);
            so_far_payed_reward += reward;
            *commission_per_finalizer.entry(*finalizer).or_insert(0) += reward;
        }
    }

    // Biggest position gets the remainder.
    let remainder = bond_reward_total - so_far_payed_reward;
    match max_staker {
        StakeHolder::Bond(bond_key) => {
            let (bond, _status) = delegation_bonds.get_mut(&bond_key).expect("checked earlier");
            pay(&mut reward_per_bond, &mut commission_per_finalizer, &in_roster, bond_key, bond, remainder);
        }
        StakeHolder::Bank(finalizer) => {
            *commission_per_finalizer.entry(finalizer).or_insert(0) += remainder;
        }
    }

    let commission_per_finalizer: Vec<(PubKeyID, u64)> = commission_per_finalizer.into_iter().collect();
    for (finalizer, commission) in &commission_per_finalizer {
        *finalizer_rewards.entry(*finalizer).or_insert(0) += commission;
    }

    (reward_per_bond, commission_per_finalizer)
}

/// Pays one block's PoS issuance, `bond_reward_total`.
///
/// Before `FeaturenetUpgrade1` this is the legacy per-bond 90/10 split
/// ([`update_bonds_with_pos_issuance_legacy`]). From that height on, the issuance is split
/// once at the top: one part in [`FINALIZER_COMMISSION_DIVISOR`] (rounded down) is the
/// finalizer pool and the rest is the bond pool.
///
/// * The bond pool is shared by all active bonds and the non-empty banks of roster
///   finalizers (a bank is a virtual bond) in proportion to their amounts, with no regard to
///   whether a bond's target finalizer is in the active roster. A bank's share is credited to
///   the bank. The rounding remainder goes to the biggest of them.
/// * The finalizer pool is shared by the finalizers in the active roster (top
///   the network's `active_roster_max_n` by active bonds plus bank) in proportion to that same stake, and
///   credited to their banks. The rounding remainder goes to the biggest roster finalizer.
///
/// A pool with nobody to pay is left unpaid (burned). Returns the amounts actually paid, per
/// bond and per finalizer, so a revert can undo exactly what was done.
pub fn update_bonds_with_pos_issuance(
    network: &Network,
    height: block::Height,
    bond_reward_total: u64,
    delegation_bonds: &mut HashMap<finalized_state::disk_format::BondKey, (finalized_state::disk_format::DelegationBond, non_finalized_state::BondStatusInChain)>,
    finalizer_rewards: &mut HashMap<PubKeyID, u64>,
    ) -> (Vec<(BondKey, u64)>, Vec<(PubKeyID, u64)>)
{
    use zebra_chain::amount::Amount;
    use crate::constants::FINALIZER_COMMISSION_DIVISOR;
    let active_roster_max_n = network.crosslink_parameters().active_roster_max_n;

    use zcash_protocol::consensus::{NetworkUpgrade, Parameters};
    if !network.is_nu_active(NetworkUpgrade::FeaturenetUpgrade1, height.0.into()) {
        return update_bonds_with_pos_issuance_legacy(active_roster_max_n, bond_reward_total, delegation_bonds, finalizer_rewards);
    }

    let finalizer_pool = bond_reward_total / FINALIZER_COMMISSION_DIVISOR;
    let bond_pool = bond_reward_total - finalizer_pool;

    // Stake per finalizer as of this block's state (active bonds plus bank), before any
    // payment below, and the roster ranked from it exactly as in the legacy path.
    let mut stakes: HashMap<PubKeyID, u64> = HashMap::new();
    for (bond, status) in delegation_bonds.values() {
        if *status == non_finalized_state::BondStatusInChain::Active {
            *stakes.entry(bond.target_finalizer).or_insert(0) += bond.amount.zatoshis() as u64;
        }
    }
    for (finalizer, bank) in finalizer_rewards.iter() {
        if *bank != 0 {
            *stakes.entry(*finalizer).or_insert(0) += bank;
        }
    }
    let mut ranked: Vec<(u64, PubKeyID)> = stakes.into_iter().map(|(k, v)| (v, k)).collect();
    ranked.sort_by_key(|&(stake, key)| std::cmp::Reverse((stake, key)));
    let roster: Vec<(u64, PubKeyID)> = ranked.into_iter().take(active_roster_max_n).collect();

    // Bond pool: every active bond plus every non-empty roster bank (a bank is a virtual
    // bond), stake-weighted. The remainder goes to the biggest staker (ties: bonds before
    // banks, then the smallest key). A bank's share is credited to the bank.
    let mut reward_per_bond: Vec<(BondKey, u64)> = Vec::new();
    let mut bank_rewards: HashMap<PubKeyID, u64> = HashMap::new();
    let roster_set: std::collections::HashSet<PubKeyID> = roster.iter().map(|&(_, k)| k).collect();
    let mut total_staked = 0u64;
    let mut biggest: Option<(StakeHolder, u64)> = None;
    let mut consider = |holder: StakeHolder, amount: u64| {
        if biggest.map_or(true, |(h, a)| amount > a || (amount == a && holder < h)) {
            biggest = Some((holder, amount));
        }
    };
    for (bond_key, (bond, status)) in delegation_bonds.iter() {
        if *status != non_finalized_state::BondStatusInChain::Active { continue; }
        let amount = bond.amount.zatoshis() as u64;
        total_staked += amount;
        consider(StakeHolder::Bond(*bond_key), amount);
    }
    for (finalizer, bank) in finalizer_rewards.iter() {
        if *bank == 0 || !roster_set.contains(finalizer) { continue; }
        total_staked += bank;
        consider(StakeHolder::Bank(*finalizer), *bank);
    }
    if let (Some((biggest_key, _)), true) = (biggest, total_staked > 0) {
        let share = |amount: u64| ((amount as u128 * bond_pool as u128) / total_staked as u128) as u64;
        let mut paid = 0u64;
        for (bond_key, (bond, status)) in delegation_bonds.iter_mut() {
            if *status != non_finalized_state::BondStatusInChain::Active { continue; }
            let reward = share(bond.amount.zatoshis() as u64);
            paid += reward;
            bond.amount = (bond.amount + Amount::new(reward as i64)).unwrap();
            reward_per_bond.push((*bond_key, reward));
        }
        for (finalizer, bank) in finalizer_rewards.iter() {
            if *bank == 0 || !roster_set.contains(finalizer) { continue; }
            let reward = share(*bank);
            paid += reward;
            *bank_rewards.entry(*finalizer).or_insert(0) += reward;
        }
        let remainder = bond_pool - paid;
        if remainder > 0 {
            match biggest_key {
                StakeHolder::Bond(key) => {
                    let (bond, _) = delegation_bonds.get_mut(&key).expect("checked earlier");
                    bond.amount = (bond.amount + Amount::new(remainder as i64)).unwrap();
                    match reward_per_bond.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, r)) => *r += remainder,
                        None => reward_per_bond.push((key, remainder)),
                    }
                }
                StakeHolder::Bank(key) => *bank_rewards.entry(key).or_insert(0) += remainder,
            }
        }
    }

    // Finalizer pool: roster members by stake (roster is sorted biggest first, ties to the
    // larger key, so the biggest is the first entry). Remainder to the biggest.
    let roster_stake: u64 = roster.iter().map(|&(stake, _)| stake).sum();
    if roster_stake > 0 {
        let mut paid = 0u64;
        for &(stake, finalizer) in &roster {
            let reward = ((stake as u128 * finalizer_pool as u128) / roster_stake as u128) as u64;
            paid += reward;
            *bank_rewards.entry(finalizer).or_insert(0) += reward;
        }
        *bank_rewards.entry(roster[0].1).or_insert(0) += finalizer_pool - paid;
    }

    // One entry per finalizer: its bank's total credit from both pools.
    bank_rewards.retain(|_, r| *r > 0);
    let commission_per_finalizer: Vec<(PubKeyID, u64)> = bank_rewards.into_iter().collect();
    for (finalizer, reward) in &commission_per_finalizer {
        *finalizer_rewards.entry(*finalizer).or_insert(0) += reward;
    }

    (reward_per_bond, commission_per_finalizer)
}
