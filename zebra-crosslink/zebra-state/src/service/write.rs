//! Writing blocks to the finalized and non-finalized states.

use std::path::Path;

use indexmap::IndexMap;
use network_trace::finality::{Event, FinalityTrace, State};
use tokio::sync::watch;

use zebra_chain::block;

use crate::{
    constants::MAX_BLOCK_REORG_HEIGHT,
    new_network::fin,
    service::{
        check,
        finalized_state::{FinalizedState, ZebraDb},
        non_finalized_state::NonFinalizedState,
        ChainTipBlock, ChainTipSender,
    },
    BoxError, SemanticallyVerifiedBlock, ValidateContextError,
};
use zebra_chain::parallel::tree::NoteCommitmentTrees;

// These types are used in doc links
#[allow(unused_imports)]
use crate::service::{
    chain_tip::{ChainTipChange, LatestChainTip},
    non_finalized_state::Chain,
};

/// The maximum size of the parent error map.
///
/// We allow enough space for multiple concurrent chain forks with errors.
const PARENT_ERROR_MAP_LIMIT: usize = MAX_BLOCK_REORG_HEIGHT as usize * 2;

/// Run contextual validation on the prepared block and add it to the
/// non-finalized state if it is contextually valid.
#[tracing::instrument(
    level = "debug",
    skip(finalized_state, non_finalized_state, prepared),
    fields(
        height = ?prepared.height,
        hash = %prepared.hash,
        chains = non_finalized_state.chain_count()
    )
)]
pub(crate) fn validate_and_commit_non_finalized(
    finalized_state: &ZebraDb,
    non_finalized_state: &mut NonFinalizedState,
    prepared: SemanticallyVerifiedBlock,
) -> Result<(), ValidateContextError> {
    validate_and_commit_with_leaf(finalized_state, non_finalized_state, prepared, None)
}

pub(super) fn validate_and_commit_with_leaf(
    finalized_state: &ZebraDb,
    non_finalized_state: &mut NonFinalizedState,
    prepared: SemanticallyVerifiedBlock,
    cached_leaf: Option<zebra_chain::block::fat_pointer_history::Leaf>,
) -> Result<(), ValidateContextError> {
    check::initial_contextual_validity(finalized_state, non_finalized_state, &prepared)?;
    let parent_hash = prepared.block.header.previous_block_hash;

    if finalized_state.finalized_tip_hash() == parent_hash {
        non_finalized_state.commit_new_chain_with_leaf(prepared, finalized_state, cached_leaf)?;
    } else {
        non_finalized_state.commit_block_with_leaf(prepared, finalized_state, cached_leaf)?;
    }

    Ok(())
}

/// Publish the post-finalization state and its selected tip to the chain channels.
/// The tip is captured before finalization, which can move it into the database and
/// leave the non-finalized state empty.
///
/// If `backup_dir_path` is `Some`, the non-finalized state is written to the backup
/// directory before updating the channels.
///
/// Returns the selected chain tip height.
#[instrument(
    level = "debug",
    skip(
        non_finalized_state,
        chain_tip_sender,
        non_finalized_state_sender,
        backup_dir_path,
        tip_block,
    ),
    fields(chains = non_finalized_state.chain_count())
)]
fn update_latest_chain_channels(
    non_finalized_state: &NonFinalizedState,
    chain_tip_sender: &mut ChainTipSender,
    non_finalized_state_sender: &watch::Sender<NonFinalizedState>,
    backup_dir_path: Option<&Path>,
    tip_block: ChainTipBlock,
) -> block::Height {
    let tip_block_height = tip_block.height;

    if let Some(backup_dir_path) = backup_dir_path {
        non_finalized_state.write_to_backup(backup_dir_path);
    }

    // If the final receiver was just dropped, ignore the error.
    let _ = non_finalized_state_sender.send(non_finalized_state.clone());

    chain_tip_sender.set_best_non_finalized_tip(tip_block);

    tip_block_height
}

/// A worker task that reads, validates, and writes blocks to the
/// `finalized_state` or `non_finalized_state`.
///
/// `pub(crate)` so `new_network` can drive it directly rather than through the message
/// channel. The two `handle_*` methods below are the whole of what the run loop does per
/// message, so calling them is equivalent to sending the corresponding message.
pub struct WriteBlockWorkerTask {
    pub(crate) finalized_state: FinalizedState,
    pub(crate) non_finalized_state: NonFinalizedState,
    chain_tip_sender: ChainTipSender,
    non_finalized_state_sender: watch::Sender<NonFinalizedState>,
    backup_task: Option<super::non_finalized_state::BackupTask>,
    /// Where the non-finalized state is backed up before each channel update, when
    /// `debug_skip_non_finalized_state_backup_task` puts the backup there instead of in the task.
    sync_backup_dir: Option<std::path::PathBuf>,

    // Carried across messages. These were locals inside `run()`; they became fields so the
    // per-message work could be extracted into methods without changing what it does.
    prev_finalized_note_commitment_trees: Option<NoteCommitmentTrees>,
    /// Errors propagated down to queued child blocks: if a parent was rejected, every
    /// descendant is rejected with the same error.
    parent_error_map: IndexMap<block::Hash, ValidateContextError>,
    /// The best chain tip as of the last commit, so the `fin` update runs on a change of best
    /// chain rather than on every commit (Rule L1 of the Trailing Finality ZIP).
    last_best_tip: Option<block::Hash>,
    finality_trace: Option<FinalityTrace>,
    fork_trace: Option<network_trace::fork::ForkTrace<block::Hash>>,
}

impl WriteBlockWorkerTask {
    /// Build the block writer.
    ///
    /// No thread and no channels: the caller (new_network) owns this and calls the handlers
    /// directly. That makes every mutation of the chain state happen on one thread, in a known
    /// order, with the result available synchronously.
    #[instrument(
        level = "debug",
        skip_all,
        fields(
            network = %non_finalized_state.network
        )
    )]
    pub fn new(
        finalized_state: FinalizedState,
        non_finalized_state: NonFinalizedState,
        chain_tip_sender: ChainTipSender,
        non_finalized_state_sender: watch::Sender<NonFinalizedState>,
        backup_task: Option<super::non_finalized_state::BackupTask>,
        sync_backup_dir: Option<std::path::PathBuf>,
    ) -> WriteBlockWorkerTask {
        WriteBlockWorkerTask {
            finalized_state,
            non_finalized_state,
            chain_tip_sender,
            non_finalized_state_sender,
            backup_task,
            sync_backup_dir,
            prev_finalized_note_commitment_trees: None,
            parent_error_map: IndexMap::new(),
            last_best_tip: None,
            fork_trace: None,
            finality_trace: None,
        }
    }

    /// Separate output from the preceding process before restore can emit
    /// a stop or launch a task. Keep writer observations disabled until Boot.
    pub(crate) fn begin_finality_trace(&self) -> Option<FinalityTrace> {
        let sigma = self.finalized_state.network().crosslink_parameters().bc_confirmation_depth_sigma;
        FinalityTrace::from_env(MAX_BLOCK_REORG_HEIGHT, sigma).unwrap_or_else(|error| {
            tracing::error!(%error, "cannot start BFT finality trace");
            None
        })
    }

    /// Begin after both the block state and the local finality marker have been restored.
    pub(crate) fn start_fork_trace(&mut self, lifetime: Option<FinalityTrace>) {
        self.finality_trace = lifetime;
        self.trace_finality(Event::Boot);
        network_trace::citation::record(|| {
            let db = &self.finalized_state.db;
            let tip = self.non_finalized_state.best_tip_block()
                .map(|b| (b.height, b.hash, Some((b.block.header.clone(), b.block.fat_pointer_to_tfc.clone()))))
                .or_else(|| db.tip().map(|(h, id)| (h, id, db.block_prefix(id.into()))));
            let Some((height, id, prefix)) = tip else { return "Boot empty".into() };
            let (owner, pointer) = prefix.map_or_else(|| ("?".into(), "?".into()), |(header, fp)| {
                (header.hash().to_string(), fin::pointer_id(&fp))
            });
            format!("Boot {} {id} {owner} {pointer}", height.0)
        });
        match network_trace::fork::ForkTrace::from_env() {
            Ok(capture) => self.fork_trace = capture,
            Err(error) => tracing::error!(%error, "cannot start fork trace"),
        }
        if self.fork_trace.is_some() {
            let tip = self.non_finalized_state.best_tip_block()
                .map(|block| (block.height, block.hash))
                .or_else(|| self.finalized_state.db.tip());
            if let Some(tip) = tip {
                self.trace_fork(None, tip);
            }
        }
    }

    /// Sample after a complete writer transition. Only trace mode enumerates the bond inventory.
    pub(crate) fn trace_finality(&mut self, event: Event<block::Hash>) {
        use crate::new_network::bft;
        let Some(trace) = &mut self.finality_trace else { return };
        let db = &self.finalized_state.db;
        let pow = &self.non_finalized_state;
        let Some((_, best)) = pow.best_tip().or_else(|| db.tip()) else { return };
        let snapshot = bft::bft_chain().read().unwrap().bft_final_snapshot().map(|s| s.hash);
        let mut held = false;
        let mut aggregate = false;
        let mut bonds = Vec::new();
        if let Some(hash) = snapshot {
            if let Some(chain) = pow.find_chain(|chain| chain.contains_block_hash(hash)) {
                held = true;
                aggregate = chain.aggregated_stakes_at(hash).is_some();
                bonds.extend(chain.bonds.values().map(|(bond, _)| {
                    (bond.created_at.height.0, bond.created_at.index.as_usize())
                }));
            } else if db.height(hash).is_some() {
                held = true;
                aggregate = db.aggregated_stakes(&hash).is_some();
                bonds.extend(db.all_bonds().map(|(_, bond, _)| {
                    (bond.created_at.height.0, bond.created_at.index.as_usize())
                }));
            }
        }
        let queued = matches!(event, Event::Need(hash) if bft::is_decided_missing_pow_block(hash));
        let state = State {
            best, fin: fin::fin().map(|(_, hash)| hash), snapshot, held, aggregate, bonds, queued,
            dropped: bft::bft_is_dropped(),
            suspended: bft::bft_is_suspended(),
            task: bft::has_tenderlink_task(),
            record: db.crosslink_bft_dropped().map(|(_, hash)| hash),
            pending: bft::unresolved_decision(db).map(|hash| block::Hash(hash.0)),
        };
        if let Err(error) = trace.observe(event, state) {
            tracing::error!(%error, "BFT finality trace stopped");
            self.finality_trace = None;
        }
    }

    /// Sample the writer itself. The read service may still hold an earlier generation.
    pub(crate) fn decision_state(&self) -> Option<(block::Hash, Option<block::Hash>)> {
        if !self.fork_trace.as_ref()?.records_decisions() {
            return None;
        }
        let (_, best) = self.non_finalized_state.best_tip().or_else(|| self.finalized_state.db.tip())?;
        Some((best, fin::fin().map(|(_, hash)| hash)))
    }

    pub(crate) fn trace_decision(
        &mut self,
        before: (block::Hash, Option<block::Hash>),
        tip: &crate::new_network::bft::DecidedTip,
    ) {
        let after = self.decision_state();
        let Some(trace) = self.fork_trace.as_mut() else { return };
        let result = match after {
            Some(after) => trace.decision(tip.block_hash, tip.final_snapshot.hash, before, after),
            None => Err(std::io::Error::other("missing tip after BFT decision")),
        };
        if let Err(error) = result {
            tracing::error!(%error, "fork trace stopped after BFT decision");
            self.fork_trace = None;
        }
    }

    fn trace_fork(
        &mut self,
        admitted: Option<network_trace::fork::Admission<block::Hash>>,
        (height, hash): (block::Height, block::Hash),
    ) {
        use network_trace::fork::Block;
        let Some(trace) = self.fork_trace.as_mut() else { return };
        let fin = crate::new_network::fin::fin().map(|(h, id)| Block(h.0, id));
        let result = trace.observe(admitted, Block(height.0, hash), fin, |id| {
            self.non_finalized_state.best_chain()
                .and_then(|chain| chain.block(id.into()))
                .map(|b| b.block.header.previous_block_hash)
                .or_else(|| self.finalized_state.db.block_header(id.into())
                    .map(|header| header.previous_block_hash))
        });
        if let Err(error) = result {
            tracing::error!(%error, "fork trace stopped before the end of the run");
            self.fork_trace = None;
        }
    }

    /// Finish the last non-finalized backup after all commits have completed.
    /// The runtime must stay alive until this returns; no backup is detached.
    pub(crate) async fn finish_backup(&mut self) {
        if let Some(task) = self.backup_task.take() {
            task.finish().await;
        }
    }

    /// Commit a checkpoint-verified block straight to the finalized state.
    ///
    /// Used by `zebrad copy-state` and tests, which have an already-validated chain and so
    /// need the write path without any verification in front of it.
    pub fn commit_checkpoint_verified(
        &mut self,
        checkpoint_verified: crate::CheckpointVerifiedBlock,
    ) -> Result<block::Hash, BoxError> {
        let tip_block = ChainTipBlock::from(checkpoint_verified.clone());

        let (hash, trees) = self.finalized_state.commit_finalized_direct(
            checkpoint_verified.into(),
            self.prev_finalized_note_commitment_trees.take(),
            "commit checkpoint-verified block",
        )?;
        self.prev_finalized_note_commitment_trees = Some(trees);

        // @Volatile: publishing the tip is not optional. Everything downstream of
        // `latest_chain_tip` -- the sync progress task, the mempool, lightwallet_server -- reads this watch
        // channel, not the database. Committing without publishing leaves them seeing an empty
        // chain forever. The old finalized write loop did this immediately after committing.
        self.chain_tip_sender.set_finalized_tip(tip_block);

        Ok(hash)
    }

    /// Commit the genesis block directly to the finalized state.
    ///
    /// Genesis is the one block with no parent and no possibility of reorg, so it goes to the
    /// finalized state rather than entering a non-finalized chain. Its hash is checked against
    /// the configured network genesis by the caller, which is the whole of what the checkpoint
    /// verifier contributed at height 0.
    pub fn commit_genesis(
        &mut self,
        genesis: std::sync::Arc<zebra_chain::block::Block>,
    ) -> Result<block::Hash, BoxError> {
        self.commit_checkpoint_verified(crate::CheckpointVerifiedBlock::from(genesis))
    }

    /// Drop BFT if the next reorg-depth commit leaves the decided block on no chain this node holds.
    ///
    /// Committing the best chain's root drops every chain that forks below it. When Π_bft's
    /// decision sits on one of those, the best chain has run the full reorg depth past its fork
    /// from that decision, and the node can no longer switch to it (Rule B4 of the Trailing Finality ZIP).
    fn crosslink_drop_bft_if_commit_conflicts(&self) {
        if let Some((decided_height, decided_hash, root_hash)) = self.crosslink_commit_conflict() {
            crate::new_network::bft::drop_bft(
                format!(
                    "This node's best chain forks below the block decided at height {} ({decided_hash}) and has reached the reorg depth, so committing {root_hash} leaves that block behind.",
                    decided_height.0,
                ),
                (decided_height, decided_hash),
                &self.finalized_state.db,
            );
        }
    }

    /// A crash just before the depth commit can leave the last reversible
    /// fork intact. Wait for the next selection before starting a signer.
    /// This test does not permanently drop BFT at exactly the limit.
    pub(crate) fn crosslink_at_commit_boundary(&self) -> bool {
        self.non_finalized_state.best_chain_len() == Some(MAX_BLOCK_REORG_HEIGHT)
            && self.crosslink_commit_conflict().is_some()
    }

    fn crosslink_commit_conflict(&self) -> Option<(block::Height, block::Hash, block::Hash)> {
        if crate::new_network::bft::bft_is_dropped() {
            return None;
        }
        let snapshot = crate::new_network::bft::bft_chain().read().unwrap().bft_final_snapshot()?;
        let decided_hash = snapshot.hash;
        let decided_height = snapshot.height.expect("live decisions have a snapshot height");
        // A decided block that is already committed cannot be dropped by a later commit.
        if self.finalized_state.db.height(decided_hash).is_some() {
            return None;
        }
        let root_hash = self.non_finalized_state.best_chain()?.non_finalized_root_hash();
        self.non_finalized_state.commit_would_drop(decided_hash, root_hash)
            .then_some((decided_height, decided_hash, root_hash))
    }

    /// Older databases can already be past activation without a stored marker.
    /// Restore or initialize it before BFT starts, even if no new block arrives.
    pub(crate) fn restore_crosslink_fin(&mut self) {
        let db = &self.finalized_state.db;
        fin::load(db);
        let tip = self.non_finalized_state.best_tip_block()
            .map(|block| block.height)
            .or_else(|| db.tip().map(|(height, _)| height));
        if let Some(height) = tip {
            self.ensure_initial_fin(height);
        }
    }

    /// Rule L3. Return whether L1 may run. A supplied BFT chain has no finality height.
    fn ensure_initial_fin(&mut self, best_height: block::Height) -> bool {
        let bootstrap = self.finalized_state.network().crosslink_parameters().bootstrap;
        let (Some(roster_height), Some(finality_height)) = (bootstrap.roster_height(), bootstrap.finality_height()) else {
            return true;
        };
        if best_height.0 < finality_height {
            return false;
        }

        if fin::fin().is_none() {
            let height = block::Height(roster_height);
            // Depth finalization has already committed the roster block where the finality wait is
            // the reorg limit. On a shorter wait the best chain still holds it, and `fin` must name
            // a block in the database.
            let held = self.non_finalized_state.best_chain().and_then(|chain| chain.hash_by_height(height));
            if let Some(hash) = held {
                self.handle_crosslink_finalize(hash).expect("the best chain holds the roster block");
            }
            let db = &self.finalized_state.db;
            let hash = db.hash(height).expect("the roster block is finalized at the finality height");
            // Do not publish an activated tip or start BFT without its durable floor.
            fin::advance(db, height, hash).expect("activation requires a durable initial fin");
        }
        true
    }

    /// Advance `fin` if the new best chain offers a candidate above it (Rules L1 and F2 of the Trailing Finality ZIP).
    ///
    /// A change of best chain is the protocol's trigger, not a BFT decision and not every
    /// commit: a decision names a snapshot that may sit on a chain this node is not following,
    /// and only the chain the node actually selected can move its own finalized marker.
    fn crosslink_update_fin(&mut self, best_height: block::Height) {
        crate::new_network::bft::resume_if_reconstructed(self);
        // Rule B4 freezes local finality even if a later PoW block cites an older decision.
        if crate::new_network::bft::bft_is_dropped()
            || crate::new_network::bft::bft_is_suspended()
            || !self.ensure_initial_fin(best_height)
        {
            return;
        }
        let sigma = self
            .finalized_state
            .network()
            .crosslink_parameters()
            .bc_confirmation_depth_sigma;

        let candidate = {
            let chain = crate::new_network::bft::bft_chain().read().unwrap();
            fin::candidate(
                &chain,
                &self.non_finalized_state,
                &self.finalized_state.db,
                sigma,
            )
        };
        let Some((height, hash)) = candidate else {
            return;
        };

        if let Some((fin_height, fin_hash)) = fin::fin() {
            // A candidate at or below `fin` is the benign reorg case: keep `fin`, record nothing.
            if height <= fin_height {
                return;
            }
            // `fin ⪯ N`. Both lie on the best chain, so ancestry reduces to the height test
            // above plus the best chain still holding `fin` itself at its own height.
            let holds_fin = self
                .non_finalized_state
                .best_chain()
                .and_then(|c| c.hash_by_height(fin_height))
                .or_else(|| self.finalized_state.db.hash(fin_height))
                == Some(fin_hash);
            if !holds_fin {
                // The refused switch of Rule F2 of the Trailing Finality ZIP. Zebra rejects blocks forking below its
                // finalized tip, so the chain never entered the node's view in the first place.
                // @Todo: persist the hazard record this stands in for (Rule L1 of the Trailing Finality ZIP).
                warn!(
                    "crosslink fin: a candidate at height {} arrived on a chain that does not hold \
                     fin at height {}; fin stays where it is",
                    height.0, fin_height.0,
                );
                return;
            }
        }

        if let Err(err) = self.handle_crosslink_finalize(hash) {
            warn!("crosslink fin: could not finalize {} at height {}: {err}", hash, height.0);
            return;
        }
        if let Err(err) = fin::advance(&self.finalized_state.db, height, hash) {
            tracing::error!("could not store fin at height {}: {err}", height.0);
        }
    }

    /// Crosslink-finalize `hash` and everything it implicitly finalizes.
    ///
    /// The reply is the hash alone. The validator set at a block is read separately, through
    /// [`ReadRequest::CrosslinkAggregatedStakes`](crate::ReadRequest::CrosslinkAggregatedStakes):
    /// the roster is a function of a block, not of the act of committing it (Rule S2 of the Trailing Finality ZIP).
    ///
    /// Succeeds for a hash the finalized database already holds. A caller that stored whatever
    /// it finalized as `fin` would therefore move `fin` backwards after a benign reorganization:
    /// the `fin ⪯ N` test belongs to the caller (`crosslink_update_fin`), and `fin::advance`
    /// aborts on a regression.
    pub fn handle_crosslink_finalize(
        &mut self,
        hash: block::Hash,
    ) -> Result<block::Hash, BoxError> {
        if let Some(newly_finalized_blocks) = self.non_finalized_state.crosslink_finalize(hash) {
            let tip_block = ChainTipBlock::from(self.non_finalized_state.best_tip_block()
                .expect("crosslink_finalize retained a chain containing the snapshot").clone());

            info!("finalized {}, which implicitly finalizes:", hash);
            for i in 0..newly_finalized_blocks.len() {
                let finalizable_block = self.non_finalized_state.finalize();

                match self.finalized_state.commit_finalized_direct(
                    finalizable_block,
                    None,
                    "commit Crosslink-finalized block",
                ) {
                    Ok((hash, _)) => {
                        info!("  {}: {}", i, hash);
                    }
                    Err(err) => {
                        unreachable!("unexpected finalized block commit error: {}", err)
                    }
                }
            }

            // The finalized tip changed, so this is stale and needs invalidation, or else it will write duplicate trees.
            self.prev_finalized_note_commitment_trees = None;

            update_latest_chain_channels(
                &self.non_finalized_state,
                &mut self.chain_tip_sender,
                &self.non_finalized_state_sender,
                self.sync_backup_dir.as_deref(),
                tip_block,
            );

            Ok(hash)
        } else if self.finalized_state.db.contains_hash(hash) {
            warn!("Crosslink finalization: already de-facto finalized as below reorg height");
            Ok(hash)
        } else {
            Err("Couldn't find finalized block".into())
        }
    }

    /// Contextually validate and commit one semantically verified block, then finalize
    /// anything that fell past the reorg limit.
    ///
    /// Extracted verbatim from the run loop's `Commit` arm.
    pub fn handle_commit(
        &mut self,
        queued_child: SemanticallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        // Keep the input block only when tracing. A losing block can be pruned during commit.
        let trace_input = (self.fork_trace.is_some()
            || network_trace::citation::enabled()
            || self.finality_trace.is_some()
            || network_trace::finality::feedback_enabled())
            .then(|| queued_child.block.clone());
        let citation = network_trace::ancestry::enabled().then(||
            crate::new_network::bft::trace_pointer(&queued_child.block.fat_pointer_to_tfc)
        );
        let wallet_txs = network_trace::wallet::enabled().then(|| queued_child.transaction_hashes.clone());
        let child_height = queued_child.height.0;
        let child_hash = queued_child.hash;
        let parent_hash = queued_child.block.header.previous_block_hash;

        let _queued_block_height = queued_child.block.coinbase_height().expect("committed block should have a coinbase height").0;

        // If the parent block was marked as rejected, also reject all its children.
        //
        // At this point, we know that all the block's descendants are invalid, because we
        // checked all the consensus rules before committing the failing ancestor block to
        // the non-finalized state.
        let result = if let Some(parent_error) = self.parent_error_map.get(&parent_hash) {
            Err(parent_error.clone())
        } else {
            tracing::trace!(?child_hash, "validating queued child");
            validate_and_commit_non_finalized(
                &self.finalized_state.db,
                &mut self.non_finalized_state,
                queued_child,
            )
        };

        if let Err(ref error) = result {
            // If the block is invalid, mark any descendant blocks as rejected.
            self.parent_error_map.insert(child_hash, error.clone());

            // Make sure the error map doesn't get too big.
            if self.parent_error_map.len() > PARENT_ERROR_MAP_LIMIT {
                // We only add one hash at a time, so we only need to remove one extra here.
                self.parent_error_map.shift_remove_index(0);
            }

            return result;
        }

        if let Some(cited) = citation {
            network_trace::ancestry::record(|| format!("Commit {child_hash} {parent_hash} {cited}"));
        }

        // A hash commits only to the header, so an error stored under this one may be a copy's
        // that was refused for its body. This block committed, so its header is good and its
        // children must be judged on their own.
        self.parent_error_map.shift_remove(&child_hash);

        // Capture the selected tip before finalization can move it into the database.
        let tip_block = ChainTipBlock::from(self.non_finalized_state.best_tip_block()
            .expect("just successfully inserted a non-finalized block above").clone());

        while self.non_finalized_state.should_finalize_root() {
            self.crosslink_drop_bft_if_commit_conflicts();

            tracing::trace!("finalizing block past the reorg limit");
            let contextually_verified_with_trees = self.non_finalized_state.finalize();

            self.prev_finalized_note_commitment_trees = self.finalized_state
                        .commit_finalized_direct(contextually_verified_with_trees, self.prev_finalized_note_commitment_trees.take(), "commit contextually-verified request")
                        .expect(
                            "unexpected finalized block commit error: note commitment and history trees were already checked by the non-finalized state",
                        ).1.into();
        }

        // The protocol's `fin` trigger is a change of best chain, so it runs here rather than on
        // every commit or on a BFT decision (Rule L1 of the Trailing Finality ZIP).
        let best_tip = self.non_finalized_state.best_chain().and_then(|c| c.tip_block()).map(|b| b.hash);
        if best_tip.is_some() && best_tip != self.last_best_tip {
            self.last_best_tip = best_tip;
            self.crosslink_update_fin(tip_block.height);
        }

        // One writer owns both observations. Include losing commits and retain
        // the selected tip identity even when finalization moved it into the DB.
        if let Some(input_block) = trace_input {
            use network_trace::fork::{Admission, Block, Snapshot};
            use zcash_primitives::bft::FatPointerToTFC;
            let pointer = &input_block.fat_pointer_to_tfc;
            network_trace::citation::record(|| {
                let id = fin::pointer_id(pointer);
                format!("Commit {child_height} {child_hash} {parent_hash} {id} {}", tip_block.hash)
            });
            if self.fork_trace.is_some() {
                let snapshot = if *pointer == FatPointerToTFC::null() {
                    Snapshot::Null
                } else {
                    let chain = crate::new_network::bft::bft_chain().read().unwrap();
                    fin::cited_snapshot(&chain, &self.finalized_state.db, pointer)
                        .map_or(Snapshot::Unresolved, Snapshot::Hash)
                };
                let input = Admission {
                    child: Block(child_height, child_hash),
                    parent: parent_hash,
                    work: input_block.header.difficulty_threshold.to_work().map_or(0, |w| w.as_u128()),
                    limit: MAX_BLOCK_REORG_HEIGHT,
                    sigma: self.finalized_state.network().crosslink_parameters().bc_confirmation_depth_sigma,
                    snapshot,
                };
                self.trace_fork(Some(input), (tip_block.height, tip_block.hash));
            }
            network_trace::finality::feedback(|| format!("Accepted {child_height} {child_hash} {parent_hash} {}",
                fin::pointer_id(pointer)));
            if self.finality_trace.is_some() {
                use zcash_primitives::transaction::StakingActionKind;
                let cited = fin::cited_snapshot(
                    &crate::new_network::bft::bft_chain().read().unwrap(),
                    &self.finalized_state.db,
                    pointer,
                );
                let created = input_block.transactions.iter().enumerate().filter_map(|(index, tx)| {
                    (tx.staking_action()?.kind() == StakingActionKind::Create)
                        .then_some((child_height, index))
                }).collect();
                self.trace_finality(Event::Commit(child_hash, parent_hash, cited, created));
            }
        }

        // Publish only after depth/BFT finalization has pruned the writer's chains. A
        // pre-prune clone can advertise a side-chain snapshot whose stakes are no longer held.
        let tip_block_height = update_latest_chain_channels(
            &self.non_finalized_state,
            &mut self.chain_tip_sender,
            &self.non_finalized_state_sender,
            self.sync_backup_dir.as_deref(),
            tip_block,
        );
        if let Some(txs) = wallet_txs {
            network_trace::wallet::record(|| {
                let ids = txs.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
                format!("Commit {child_hash} {parent_hash} {ids}")
            });
        }

        // Update the metrics if semantic and contextual validation passes
        metrics::counter!("state.full_verifier.committed.block.count").increment(1);
        metrics::counter!("zcash.chain.verified.block.total").increment(1);

        metrics::gauge!("state.full_verifier.committed.block.height")
            .set(tip_block_height.0 as f64);

        // This height gauge is updated for both fully verified and checkpoint blocks.
        metrics::gauge!("zcash.chain.verified.block.height").set(tip_block_height.0 as f64);

        tracing::trace!("finished processing queued block");

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zebra_chain::{chain_tip::ChainTip, parameters::Network};

    #[test]
    fn publishes_empty_post_finalization_state_with_captured_tip() {
        let state = NonFinalizedState::new(&Network::Mainnet, Default::default());
        let (sender, mut receiver) = watch::channel(state.clone());
        let (mut chain_tip_sender, latest_tip, _) = ChainTipSender::new(None, &Network::Mainnet);
        // The selected tip may now be finalized, with no non-finalized chain left to read it from.
        let tip = ChainTipBlock {
            hash: block::Hash([1; 32]),
            height: block::Height(10),
            time: chrono::DateTime::from_timestamp(1_000, 0).unwrap(),
            transactions: Vec::new(),
            transaction_hashes: Vec::new().into(),
            previous_block_hash: block::Hash([2; 32]),
        };
        let height = update_latest_chain_channels(&state, &mut chain_tip_sender, &sender, None, tip.clone());
        assert_eq!(height, tip.height);
        assert!(receiver.has_changed().unwrap());
        assert!(receiver.borrow_and_update().is_chain_set_empty());
        assert_eq!(latest_tip.best_tip_height(), Some(tip.height));
        assert_eq!(latest_tip.best_tip_hash(), Some(tip.hash));
    }
}
