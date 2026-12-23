//! Non-finalized chain state management as defined by [RFC0005]
//!
//! [RFC0005]: https://zebra.zfnd.org/dev/rfcs/0005-state-updates.html

use std::{
    collections::{HashMap, HashSet},
    mem,
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio::sync::watch;
use zcash_primitives::bft::BlockHeight64;
use zebra_chain::{
    block::{self, Block},
    parameters::{Network, ShieldedPoolFreezes},
    sprout::{self},
    transparent,
};

use crate::{
    constants::{
        MAX_BLOCK_REORG_HEIGHT, MAX_NON_FINALIZED_CHAIN_FORKS,
        MIN_NON_FINALIZED_BLOCKS_OVER_INDEX_LIMIT,
    },
    request::{ContextuallyVerifiedBlock, FinalizableBlock},
    service::{
        check,
        finalized_state::{calculate_deferred_pool_balance_change, ZebraDb},
    },
    SemanticallyVerifiedBlock, ValidateContextError, WatchReceiver,
};

mod backup;
mod chain;

pub use backup::BackupTask;


#[cfg(test)]
mod tests;

pub(crate) use chain::{Chain, SpendingTransactionId};
// Public because it appears in the signature of the exported `update_bonds_with_pos_issuance`,
// so an outside caller cannot name the argument type without it.
pub use chain::BondStatusInChain;

/// The state of the chains in memory, including queued blocks.
///
/// Clones of the non-finalized state contain independent copies of the chains.
/// This is different from `FinalizedState::clone()`,
/// which returns a shared reference to the database.
///
/// Most chain data is clone-on-write using [`Arc`].
pub struct NonFinalizedState {
    // Chain Data
    //
    /// Ascending work, newest first within each tie. Iterating backwards gives the
    /// best chain first. Admission order is local to this state, so two nodes can
    /// legitimately prefer different tips with the same work (Trailing Finality F2).
    chain_set: Vec<Arc<Chain>>,

    // Configuration
    //
    /// The configured Zcash network.
    pub network: Network,

    /// drives slash burns; set at init
    pub(crate) slashfork_schedule: std::sync::Arc<zebra_chain::parameters::slashfork::SlashForkSchedule>,

    /// The maximum [`Self::index_entry_count`] of all chains, if any.
    max_index_entries: Option<usize>,

    // Diagnostics
    //
    /// Configures the non-finalized state to count metrics.
    ///
    /// Used for skipping metrics and progress bars when testing block proposals
    /// with a commit to a cloned non-finalized state.
    //
    // TODO: make this field private and set it via an argument to NonFinalizedState::new()
    should_count_metrics: bool,

    /// Number of chain forks transmitter.
    #[cfg(feature = "progress-bar")]
    chain_count_bar: Option<howudoin::Tx>,

    /// A chain fork length transmitter for each [`Chain`] in [`chain_set`](Self.chain_set).
    ///
    /// Because `chain_set` contains `Arc<Chain>`s, it is difficult to update the metrics state
    /// on each chain. ([`Arc`]s are read-only, and we don't want to clone them just for metrics.)
    #[cfg(feature = "progress-bar")]
    chain_fork_length_bars: Vec<howudoin::Tx>,
}

impl std::fmt::Debug for NonFinalizedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut f = f.debug_struct("NonFinalizedState");

        f.field("chain_set", &self.chain_set)
            .field("network", &self.network);

        f.field("should_count_metrics", &self.should_count_metrics);

        f.finish()
    }
}

impl Clone for NonFinalizedState {
    fn clone(&self) -> Self {
        Self {
            chain_set: self.chain_set.clone(),
            network: self.network.clone(),
            slashfork_schedule: self.slashfork_schedule.clone(),
            max_index_entries: self.max_index_entries,
            should_count_metrics: self.should_count_metrics,
            // Don't track progress in clones.
            #[cfg(feature = "progress-bar")]
            chain_count_bar: None,
            #[cfg(feature = "progress-bar")]
            chain_fork_length_bars: Vec::new(),
        }
    }
}

impl NonFinalizedState {
    /// Returns a new non-finalized state for `network`.
    // @Todo: move slashfork_schedule into Network?
    pub fn new(network: &Network, slashfork_schedule: std::sync::Arc<zebra_chain::parameters::slashfork::SlashForkSchedule>) -> NonFinalizedState {
        // A slash's guarantee that no burned bond was already withdrawn needs its activation at
        // the start of one of this network's staking days (see `slash_burn_set`). Config parsing
        // only checks that against the prototype calendar, so a network with its own calendar is
        // checked here, before any slash can meet a withdrawn bond.
        let period = u64::from(network.crosslink_parameters().staking.period);
        for rule in slashfork_schedule.rules() {
            assert!(
                rule.terminated_finalizers.is_empty() || rule.pow_activation_height.0 % period == 0,
                "the slashing slashfork at height {} does not start a staking day on this network (staking period {period})",
                rule.pow_activation_height,
            );
        }

        NonFinalizedState {
            chain_set: Default::default(),
            network: network.clone(),
            slashfork_schedule,
            // Upstream's limit finalizes blocks as little as 100 below the tip, which would break
            // the reorganization limit that Crosslink's fork choice relies on.
            max_index_entries: None,
            should_count_metrics: true,
            #[cfg(feature = "progress-bar")]
            chain_count_bar: None,
            #[cfg(feature = "progress-bar")]
            chain_fork_length_bars: Vec::new(),
        }
    }

    /// Writes the current non-finalized state to the backup directory at `backup_dir_path`.
    ///
    /// Reads the existing backup directory contents, writes any blocks that are in the
    /// non-finalized state but missing from the backup, and deletes any backup files that
    /// are no longer present in the non-finalized state.
    ///
    /// This method performs blocking I/O and should only be called from a blocking context.
    pub(crate) fn write_to_backup(&self, backup_dir_path: &Path) {
        let backup_blocks: HashMap<block::Hash, PathBuf> =
            backup::list_backup_dir_entries(backup_dir_path).collect();
        backup::update_non_finalized_state_backup(backup_dir_path, self, backup_blocks);
    }

    /// Accepts an optional path to the non-finalized state backup directory and a handle to the database.
    ///
    /// If a backup directory path is provided:
    /// - Creates a new backup directory at the provided path if none exists,
    /// - Restores non-finalized blocks from the backup directory, if any, and
    /// - Unless `skip_backup_task` is true, spawns a task that updates the non-finalized
    ///   backup cache with the latest non-finalized state sent to the returned watch channel.
    ///
    /// Returns the non-finalized state with a watch channel sender and receiver.
    ///
    /// Doesn't restore a block with a component in a pool that the shielded pool freeze heights
    /// built into this release freeze at its height.
    pub async fn with_backup(
        self,
        backup_dir_path: Option<PathBuf>,
        finalized_state: &ZebraDb,
        should_restore_backup: bool,
        skip_backup_task: bool,
    ) -> (
        Self,
        watch::Sender<NonFinalizedState>,
        WatchReceiver<NonFinalizedState>,
        Option<BackupTask>,
    ) {
        let shielded_pool_freezes = ShieldedPoolFreezes::builtin(&self.network);

        self.with_backup_and_shielded_pool_freezes(
            backup_dir_path,
            finalized_state,
            should_restore_backup,
            skip_backup_task,
            shielded_pool_freezes,
        )
        .await
    }

    /// Does what [`Self::with_backup`] does, but doesn't restore a block with a component in a
    /// pool that `shielded_pool_freezes` freezes at its height.
    pub(crate) async fn with_backup_and_shielded_pool_freezes(
        self,
        backup_dir_path: Option<PathBuf>,
        finalized_state: &ZebraDb,
        should_restore_backup: bool,
        skip_backup_task: bool,
        shielded_pool_freezes: ShieldedPoolFreezes,
    ) -> (
        Self,
        watch::Sender<NonFinalizedState>,
        WatchReceiver<NonFinalizedState>,
        Option<BackupTask>,
    ) {
        let with_watch_channel = |non_finalized_state: NonFinalizedState| {
            let (sender, receiver) = watch::channel(non_finalized_state.clone());
            (non_finalized_state, sender, WatchReceiver::new(receiver))
        };

        let Some(backup_dir_path) = backup_dir_path else {
            let (state, sender, receiver) = with_watch_channel(self);
            return (state, sender, receiver, None);
        };

        if !should_restore_backup {
            tracing::info!(
                ?backup_dir_path,
                spawning_backup_task = !skip_backup_task,
                "not restoring non-finalized blocks from backup, any backed up blocks that are \
                 missing from the non-finalized state will be deleted"
            );
        } else if skip_backup_task {
            tracing::info!(
                ?backup_dir_path,
                "restoring non-finalized blocks from backup (sync write mode, backup task skipped)"
            );
        } else {
            tracing::info!(
                ?backup_dir_path,
                "restoring non-finalized blocks from backup and spawning backup task"
            );
        }

        let non_finalized_state = {
            let backup_dir_path = backup_dir_path.clone();
            let finalized_state = finalized_state.clone();
            tokio::task::spawn_blocking(move || {
                // Create a new backup directory if none exists
                std::fs::create_dir_all(&backup_dir_path)
                    .expect("failed to create non-finalized state backup directory");

                if should_restore_backup {
                    backup::restore_backup(
                        self,
                        &backup_dir_path,
                        &finalized_state,
                        &shielded_pool_freezes,
                    )
                } else {
                    self
                }
            })
            .await
            .expect("failed to join blocking task")
        };

        let (non_finalized_state, sender, receiver) = with_watch_channel(non_finalized_state);

        let backup_task = (!skip_backup_task)
            .then(|| BackupTask::spawn(receiver.clone(), backup_dir_path));

        if !non_finalized_state.is_chain_set_empty() {
            let num_blocks_restored = non_finalized_state
                .best_chain()
                .expect("must have best chain if chain set is not empty")
                .len();

            tracing::info!(
                ?num_blocks_restored,
                "restored blocks from non-finalized backup cache"
            );
        } else if should_restore_backup {
            tracing::info!("no blocks were restored from the non-finalized backup cache");
        }

        (non_finalized_state, sender, receiver, backup_task)
    }

    /// Is the internal state of `self` the same as `other`?
    ///
    /// [`Chain`] has a custom [`Eq`] implementation based on proof of work,
    /// which is used to select the best chain. So we can't derive [`Eq`] for [`NonFinalizedState`].
    ///
    /// Unlike the custom trait impl, this method returns `true` if the entire internal state
    /// of two non-finalized states is equal.
    ///
    /// If the internal states are different, it returns `false`,
    /// even if the chains and blocks are equal.
    #[cfg(any(test, feature = "proptest-impl"))]
    #[allow(dead_code)]
    pub fn eq_internal_state(&self, other: &NonFinalizedState) -> bool {
        // this method must be updated every time a consensus-critical field is added to NonFinalizedState
        // (diagnostic fields can be ignored)

        self.chain_set.len() == other.chain_set.len()
            && self
                .chain_set
                .iter()
                .zip(other.chain_set.iter())
                .all(|(self_chain, other_chain)| self_chain.eq_internal_state(other_chain))
            && self.network == other.network
    }

    /// Returns an iterator over the non-finalized chains, with the best chain first.
    //
    // TODO: replace chain_set.iter().rev() with this method
    pub fn chain_iter(&self) -> impl Iterator<Item = &Arc<Chain>> {
        self.chain_set.iter().rev()
    }

    /// Insert `chain` into `self.chain_set`, apply `chain_filter` to the chains,
    /// then limit the number of tracked chains and the size of their indexes.
    fn insert_with<F>(&mut self, chain: Arc<Chain>, chain_filter: F)
    where
        F: FnOnce(&mut Vec<Arc<Chain>>),
    {
        // Insert before all tied tips so the incumbent stays best. Keep the new branch
        // available for later extensions. A duplicate must not change its original rank.
        let index = self.chain_set
            .partition_point(|c| c.partial_cumulative_work < chain.partial_cumulative_work);
        if !self.chain_set[index..]
            .iter()
            .take_while(|c| c.partial_cumulative_work == chain.partial_cumulative_work)
            .any(|c| c == &chain)
        {
            self.chain_set.insert(index, chain.clone());
        }

        chain_filter(&mut self.chain_set);

        // The chain holding `bft_final_snapshot` is exempt: dropping it would lose the only copy
        // of a block Π_bft has decided, which this node may still have to switch to
        // (Rule B3 of the Trailing Finality ZIP).
        let decided = crate::new_network::bft::bft_chain()
            .read()
            .unwrap()
            .bft_final_snapshot()
            .map(|snapshot| snapshot.hash);

        loop {
            let over_index_limit = self
                .max_index_entries
                .is_some_and(|max_index_entries| self.index_entry_count() > max_index_entries);
            if self.chain_set.len() <= MAX_NON_FINALIZED_CHAIN_FORKS && !over_index_limit {
                break;
            }

            // Keep the inserted chain and the best chain, so late forks can grow. Drop the
            // lowest-work chain, and on a work tie the one admitted first.
            let best = self.chain_set.len() - 1;
            let drop_me = (0..best)
                .rev()
                .filter(|&i| {
                    self.chain_set[i] != chain
                        && decided.map_or(true, |hash| !self.chain_set[i].contains_block_hash(hash))
                })
                .min_by_key(|&i| self.chain_set[i].partial_cumulative_work);

            // Every other chain is one that has to be kept.
            let Some(drop_me) = drop_me else { break };

            let evicted = self.chain_set.remove(drop_me);
            if self.should_count_metrics() {
                metrics::counter!("state.memory.fork.evicted.count").increment(1);
            }
            tracing::warn!(
                tip = ?evicted.non_finalized_tip_hash(),
                height = ?evicted.non_finalized_tip_height(),
                "the fork limit evicted a chain: if the node stops advancing, restart it"
            );
        }

        self.update_metrics_bars();
    }

    /// Sets the maximum [`Self::index_entry_count`] of all chains.
    #[cfg(test)]
    pub(crate) fn set_max_index_entries(&mut self, max_index_entries: Option<usize>) {
        self.max_index_entries = max_index_entries;
    }

    /// Insert `chain` into `self.chain_set`, then limit the number of tracked chains.
    fn insert(&mut self, chain: Arc<Chain>) {
        self.insert_with(chain, |_ignored_chain| { /* no filter */ })
    }

    /// Returns `true` if the best chain's root block should be finalized: when the best chain is
    /// longer than the reorg limit, or when the chains pass the index entry limit and the best
    /// chain is longer than [`MIN_NON_FINALIZED_BLOCKS_OVER_INDEX_LIMIT`].
    pub(crate) fn should_finalize_root(&self) -> bool {
        let Some(best_chain_len) = self.best_chain_len() else {
            return false;
        };

        best_chain_len > MAX_BLOCK_REORG_HEIGHT
            || (best_chain_len > MIN_NON_FINALIZED_BLOCKS_OVER_INDEX_LIMIT
                && self
                    .max_index_entries
                    .is_some_and(|max_index_entries| self.index_entry_count() > max_index_entries))
    }

    /// Finalize the lowest height block in the non-finalized portion of the best
    /// chain and update all side-chains to match.
    pub fn finalize(&mut self) -> FinalizableBlock {
        // Reinsert best first, then the remaining chains in preference order.
        // Removing the shared root must preserve the order of equal-work tips.
        let chains = mem::take(&mut self.chain_set);
        let mut chains = chains.into_iter();

        // extract best chain
        let mut best_chain = chains.next_back().expect("there's at least one chain");

        // clone if required
        let mut_best_chain = Arc::make_mut(&mut best_chain);

        // extract the rest into side_chains so they can be mutated
        let side_chains = chains;

        // Pop the lowest height block from the best chain to be finalized, and
        // also obtain its associated treestate, bond rewards, and unbonding amounts.
        let (best_chain_root, root_treestate, bond_rewards, finalizer_rewards, bond_burns, bank_burns, burned_value, unbonding_amounts) = mut_best_chain.pop_root();

        // Side chains rebuild their maps from the best chain's, so they keep sharing them.
        let shared_best_chain = best_chain.clone();

        // add best_chain back to `self.chain_set`
        if !best_chain.is_empty() {
            self.insert(best_chain);
        }

        // for each remaining chain in side_chains
        for mut side_chain in side_chains.rev() {
            if side_chain.non_finalized_root_hash() != best_chain_root.hash {
                // If we popped the root, the chain would be empty or orphaned,
                // so just drop it now.
                drop(side_chain);

                continue;
            }

            // otherwise, the popped root block is the same as the finalizing block

            // clone if required
            let mut_side_chain = Arc::make_mut(&mut side_chain);

            // remove the first block from `chain`
            //
            // Popping the root separately from the best chain stops sharing its map paths.
            mut_side_chain.detach_index_entries_at(best_chain_root.height);
            let (side_chain_root, _treestate, _side_rewards, _side_commissions, _side_burns, _side_bank_burns, _side_burned_value, _side_unbonding) = mut_side_chain.pop_root();
            assert_eq!(side_chain_root.hash, best_chain_root.hash);

            // Rebuilding costs about the entries the chains don't share, so wait until the chain
            // has removed that many separately since its last rebuild.
            if mut_side_chain
                .divergent_index_entries(&shared_best_chain)
                .is_some_and(|divergent| mut_side_chain.index_removals_since_rebuild >= divergent)
            {
                mut_side_chain.share_indexes_with(&shared_best_chain);
            }

            // add the chain back to `self.chain_set`
            if !side_chain.is_empty() {
                self.insert(side_chain);
            }
        }

        self.update_metrics_for_chains();

        // Add the treestate, bond rewards, and unbonding amounts to the finalized block.
        FinalizableBlock::new(Arc::unwrap_or_clone(best_chain_root), root_treestate, bond_rewards, finalizer_rewards, bond_burns, bank_burns, burned_value, unbonding_amounts)
    }

    // ALT: return height
    /// Determine which blocks are now finalized, given a new finalized tip hash from the
    /// crosslink service
    pub fn crosslink_finalize(
        &mut self,
        hash: block::Hash,
    ) -> Option<Vec<Arc<ContextuallyVerifiedBlock>>> {
        if let Some(chain_containing_finalized_block) =
            self.find_chain(|chain| chain.height_by_hash(hash).is_some())
        {
            info!("crosslink finalize: found block in chain: {}", hash);
            let height = chain_containing_finalized_block
                .height_by_hash(hash)
                .unwrap();

            self.chain_set.retain(|c| c.contains_block_hash(hash));

            Some(
                chain_containing_finalized_block
                    .blocks
                    .range(..=height)
                    .map(|(_h, b)| b.clone())
                    .collect(),
            )
        } else {
            warn!(
                "crosslink finalize: couldn't find block in any chain: {}",
                hash
            );
            None
        }
    }

    /// Commit block to the non-finalized state, on top of:
    /// - an existing chain's tip, or
    /// - a newly forked chain.
    #[tracing::instrument(level = "debug", skip(self, finalized_state, prepared))]
    pub fn commit_block(
        &mut self,
        prepared: SemanticallyVerifiedBlock,
        finalized_state: &ZebraDb,
    ) -> Result<(), ValidateContextError> {
        self.commit_block_with_leaf(prepared, finalized_state, None)
    }

    pub(super) fn commit_block_with_leaf(
        &mut self,
        prepared: SemanticallyVerifiedBlock,
        finalized_state: &ZebraDb,
        cached_leaf: Option<block::fat_pointer_history::Leaf>,
    ) -> Result<(), ValidateContextError> {
        let parent_hash = prepared.block.header.previous_block_hash;
        let (height, hash) = (prepared.height, prepared.hash);

        let parent_chain = self.parent_chain(parent_hash)?;

        // If the block is invalid, return the error,
        // and drop the cloned parent Arc, or newly created chain fork.
        let modified_chain = self.validate_and_commit(parent_chain, prepared, finalized_state, cached_leaf)?;

        // If the block is valid:
        // - add the new chain fork or updated chain to the set of recent chains
        // - remove the parent chain, if it was in the chain set
        //   (if it was a newly created fork, it won't be in the chain set)
        self.insert_with(modified_chain, |chain_set| {
            chain_set.retain(|chain| chain.non_finalized_tip_hash() != parent_hash)
        });

        self.update_metrics_for_committed_block(height, hash);

        Ok(())
    }


    /// Commit block to the non-finalized state as a new chain where its parent
    /// is the finalized tip.
    #[tracing::instrument(level = "debug", skip(self, finalized_state, prepared))]
    #[allow(clippy::unwrap_in_result)]
    pub fn commit_new_chain(
        &mut self,
        prepared: SemanticallyVerifiedBlock,
        finalized_state: &ZebraDb,
    ) -> Result<(), ValidateContextError> {
        self.commit_new_chain_with_leaf(prepared, finalized_state, None)
    }

    pub(super) fn commit_new_chain_with_leaf(
        &mut self,
        prepared: SemanticallyVerifiedBlock,
        finalized_state: &ZebraDb,
        cached_leaf: Option<block::fat_pointer_history::Leaf>,
    ) -> Result<(), ValidateContextError> {
        let finalized_tip_height = finalized_state.finalized_tip_height();

        // TODO: fix tests that don't initialize the finalized state
        #[cfg(not(test))]
        let finalized_tip_height = finalized_tip_height.expect("finalized state contains blocks");
        #[cfg(test)]
        let finalized_tip_height = finalized_tip_height.unwrap_or(zebra_chain::block::Height(0));

        let mut chain = Chain::new(
            &self.network,
            finalized_tip_height,
            finalized_state.note_commitment_trees_for_tip(),
            finalized_state.history_tree(),
            finalized_state.finalized_value_pool(),
            finalized_state.all_bonds(),
            finalized_state.all_finalizer_rewards(),
            std::iter::empty(),
        );
        // The keys of the staked identities alone, which its snapshot rows name; a block that
        // stakes another identity brings its key in (`validate_and_commit`).
        let staked = chain.staked_identities();
        chain.hold_hot_keys(&staked, |identity| finalized_state.finalizer_hot_key(identity));

        let (height, hash) = (prepared.height, prepared.hash);

        // If the block is invalid, return the error, and drop the newly created chain fork
        let chain = self.validate_and_commit(Arc::new(chain), prepared, finalized_state, cached_leaf)?;

        // If the block is valid, add the new chain fork to the set of recent chains.
        self.insert(chain);
        self.update_metrics_for_committed_block(height, hash);

        Ok(())
    }

    /// Contextually validate `prepared` using `finalized_state`.
    /// If validation succeeds, push `prepared` onto `new_chain`.
    ///
    /// `new_chain` should start as a clone of the parent chain fork,
    /// or the finalized tip.
    #[tracing::instrument(
        level = "debug",
        skip(self, finalized_state, new_chain, prepared),
        fields(height = ?prepared.height, hash = %prepared.hash)
    )]
    fn validate_and_commit(
        &self,
        mut new_chain: Arc<Chain>,
        prepared: SemanticallyVerifiedBlock,
        finalized_state: &ZebraDb,
        cached_leaf: Option<block::fat_pointer_history::Leaf>,
    ) -> Result<Arc<Chain>, ValidateContextError> {
        let height = prepared.height;

        // Reads from disk
        check::transactions_are_new_to_chain(&prepared, &new_chain, finalized_state)?;

        // Reads from disk
        //
        // TODO: if these disk reads show up in profiles, run them in parallel, using std::thread::spawn()
        let spent_utxos = check::utxo::transparent_spend(
            &prepared,
            &new_chain,
            &new_chain.spent_utxos,
            finalized_state,
        )?;

        // At a slashfork's PoW activation height A, burn every bond delegated to a slashed
        // finalizer at the end of any block in [A - W, A), and empty the slashed finalizers'
        // reward banks. The burn is part of the state at the end of A - 1, so it comes before
        // A's own staking actions are validated: none of them may withdraw, unbond or redelegate
        // a burned bond, or convert a burned bank. This lives here, not in commit_block, so
        // that a block starting a new chain (parent == finalized tip, via commit_new_chain)
        // burns too.
        let slash_burns = match self.slashfork_schedule.rule_active_at(BlockHeight64::from(height)) {
            Some(rule) if rule.pow_activation_height == BlockHeight64::from(height) => {
                let finalizers = &rule.terminated_finalizers;
                let burns = Arc::make_mut(&mut new_chain).apply_slash_burns(finalized_state, finalizers, height);
                tracing::info!(
                    "slashfork slash burns at height {}: burned {} bond(s) and {} reward bank(s) for {} terminated finalizer(s): {:?} {:?}",
                    height.0,
                    burns.bonds.len(),
                    burns.banks.len(),
                    finalizers.len(),
                    burns.bonds.iter().map(|(bond_key, _)| bond_key.to_string()).collect::<Vec<_>>(),
                    burns.banks,
                );
                burns
            }
            _ => Default::default(),
        };

        // A bond this block creates or redelegates may stake an identity the chain holds no hot key
        // for; its snapshot row names the key, so the chain takes it in from the finalized state.
        let chain_id = self.network.genesis_hash().0;
        let targets: Vec<zcash_primitives::bft::PubKeyID> = prepared
            .block
            .transactions
            .iter()
            .filter_map(|transaction| transaction.staking_action()?.target_finalizer_address())
            .map(|address| address.identity(&chain_id))
            .filter(|identity| !new_chain.hot_keys.contains_key(identity))
            .collect();
        if !targets.is_empty() {
            Arc::make_mut(&mut new_chain).hold_hot_keys(&targets, |identity| finalized_state.finalizer_hot_key(identity));
        }
        super::staking_trace::begin(&prepared, &new_chain, &self.slashfork_schedule);

        // Validate bonds
        // Reads from disk
        check::bond::validate_bonds(
            &prepared,
            &new_chain,
            finalized_state,
        )?;

        // Reads from disk
        check::anchors::block_sapling_orchard_anchors_refer_to_final_treestates(
            finalized_state,
            &new_chain,
            &prepared,
        )?;

        // Reads from disk
        let sprout_final_treestates = check::anchors::block_fetch_sprout_final_treestates(
            finalized_state,
            &new_chain,
            &prepared,
        );

        let block_hash = prepared.hash;
        let transaction_count = prepared.block.transactions.len();
        let spent_utxo_count = spent_utxos.len();
        let deferred_pool_balance_change = calculate_deferred_pool_balance_change(
            height,
            &self.network,
            new_chain.chain_value_pools,
        )
        .map_err(|subsidy_error| ValidateContextError::InvalidSubsidy {
            subsidy_error: subsidy_error.into(),
            height,
            block_hash,
        })?;

        let (mut contextual, block_fees) = ContextuallyVerifiedBlock::with_block_spent_utxos_and_fees(
            prepared.clone(),
            spent_utxos,
            deferred_pool_balance_change,
            &self.network,
            new_chain.chain_value_pools,
        )
        .map_err(|value_balance_error| {
            ValidateContextError::CalculateBlockChainValueChange {
                value_balance_error,
                height,
                block_hash,
                transaction_count,
                spent_utxo_count,
            }
        })?;

        // The semantic verifier defers parent-dependent payouts to this exact-parent check.
        if zebra_chain::parameters::subsidy::nsm_reissuance_is_active(height, &self.network) {
            check::nsm_subsidy_is_valid(
                &contextual,
                &self.network,
                new_chain.chain_value_pools,
                block_fees.expect("reissuance starts no earlier than NU7 fee accounting"),
            )?;
        }

        check::fat_pointer_is_null_where_unbindable(&prepared.block, &self.network)?;
        {
            let chain;
            let source = match cached_leaf {
                Some(leaf) => check::PointerSource::Backup(leaf),
                None => {
                    chain = crate::new_network::bft::bft_chain().read().unwrap();
                    check::PointerSource::Live(&chain)
                }
            };
            contextual.pointer_history = Some(check::pow_history(
                finalized_state, new_chain.tip_block(), prepared.block.header.previous_block_hash,
                &prepared.block.fat_pointer_to_tfc, source,
            )?);
        }

        let mut chain =
            Self::validate_and_update_parallel(new_chain, contextual, sprout_final_treestates)?;

        if slash_burns != chain::SlashBurnReverts::default() {
            Arc::make_mut(&mut chain).record_slash_burns(slash_burns);
        }

        Ok(chain)
    }

    /// Validate `contextual` and update `new_chain`, doing CPU-intensive work in parallel batches.
    #[allow(clippy::unwrap_in_result)]
    #[tracing::instrument(
        skip(new_chain, contextual, sprout_final_treestates),
        fields(height = ?contextual.height, hash = %contextual.hash)
    )]
    fn validate_and_update_parallel(
        new_chain: Arc<Chain>,
        contextual: ContextuallyVerifiedBlock,
        sprout_final_treestates: HashMap<sprout::tree::Root, Arc<sprout::tree::NoteCommitmentTree>>,
    ) -> Result<Arc<Chain>, ValidateContextError> {
        let mut block_commitment_result = None;
        let mut sprout_anchor_result = None;
        let mut chain_push_result = None;

        // Clone function arguments for different threads
        let block = contextual.block.clone();
        let network = new_chain.network();
        let history_tree = new_chain.history_block_commitment_tree();
        let pointer_history = contextual.pointer_history.clone().expect("the caller sets the block's certificate history");

        let block2 = contextual.block.clone();
        let height = contextual.height;
        let transaction_hashes = contextual.transaction_hashes.clone();

        rayon::in_place_scope_fifo(|scope| {
            scope.spawn_fifo(|_scope| {
                block_commitment_result = Some(check::block_commitment_is_valid_for_chain_history(
                    block,
                    &network,
                    &history_tree,
                    &pointer_history,
                ));
            });

            scope.spawn_fifo(|_scope| {
                sprout_anchor_result =
                    Some(check::anchors::block_sprout_anchors_refer_to_treestates(
                        sprout_final_treestates,
                        block2,
                        transaction_hashes,
                        height,
                    ));
            });

            // We're pretty sure the new block is valid,
            // so clone the inner chain if needed, then add the new block.
            //
            // Pushing a block onto a Chain can launch additional parallel batches.
            // TODO: should we pass _scope into Chain::push()?
            scope.spawn_fifo(|_scope| {
                // TODO: Replace with Arc::unwrap_or_clone() when it stabilises:
                // https://github.com/rust-lang/rust/issues/93610
                let new_chain = Arc::try_unwrap(new_chain)
                    .unwrap_or_else(|shared_chain| (*shared_chain).clone());
                chain_push_result = Some(
                    new_chain
                        .push(contextual)
                        .map(Arc::new),
                );
            });
        });

        // Don't return the updated Chain unless all the parallel results were Ok
        block_commitment_result.expect("scope has finished")?;
        sprout_anchor_result.expect("scope has finished")?;

        chain_push_result.expect("scope has finished")
    }

    /// Returns the length of the non-finalized portion of the current best chain
    /// or `None` if the best chain has no blocks.
    pub fn best_chain_len(&self) -> Option<u32> {
        // This `as` can't overflow because the number of blocks in the chain is limited to i32::MAX,
        // and the non-finalized chain is further limited by the rollback window
        // (`MAX_BLOCK_REORG_HEIGHT`, currently 1000 blocks).
        Some(self.best_chain()?.blocks.len() as u32)
    }

    /// Returns the root height of the non-finalized state, if the non-finalized state is not empty.
    pub fn root_height(&self) -> Option<block::Height> {
        self.best_chain()
            .map(|chain| chain.non_finalized_root_height())
    }

    /// Returns the index entries in all chains, counting the entries of blocks that chains share
    /// once, and the entries that chains have stopped sharing.
    pub(crate) fn index_entry_count(&self) -> usize {
        let mut seen_blocks = HashSet::new();
        let mut entries = 0;
        for chain in &self.chain_set {
            entries += chain.detached_index_entry_count();
            for block in chain.blocks.values() {
                if seen_blocks.insert(Arc::as_ptr(block)) {
                    entries += chain.block_index_entry_count(block);
                }
            }
        }
        entries
    }

    /// Returns `true` if `hash` is contained in the non-finalized portion of any
    /// known chain.
    pub fn any_chain_contains(&self, hash: &block::Hash) -> bool {
        self.chain_set
            .iter()
            .rev()
            .any(|chain| chain.height_by_hash.contains_key(hash))
    }

    /// Returns the first chain satisfying the given predicate.
    ///
    /// Prefer the most work, then the first admitted tip at that work.
    pub fn find_chain<P>(&self, mut predicate: P) -> Option<Arc<Chain>>
    where
        P: FnMut(&Chain) -> bool,
    {
        // Reverse the iteration order, to find highest difficulty chains first.
        self.chain_set
            .iter()
            .rev()
            .find(|chain| predicate(chain))
            .cloned()
    }

    /// Returns the [`transparent::Utxo`] pointed to by the given
    /// [`transparent::OutPoint`] if it is present in any chain.
    ///
    /// UTXOs are returned regardless of whether they have been spent.
    pub fn any_utxo(&self, outpoint: &transparent::OutPoint) -> Option<transparent::Utxo> {
        self.chain_set
            .iter()
            .rev()
            .find_map(|chain| chain.created_utxo(outpoint))
    }

    /// Returns the `block` with the given hash in any chain.
    #[allow(dead_code)]
    pub fn any_block_by_hash(&self, hash: block::Hash) -> Option<Arc<Block>> {
        // This performs efficiently because the number of chains is limited to 10.
        for chain in self.chain_set.iter().rev() {
            if let Some(prepared) = chain
                .height_by_hash
                .get(&hash)
                .and_then(|height| chain.blocks.get(height))
            {
                return Some(prepared.block.clone());
            }
        }

        None
    }

    /// Returns the previous block hash for the given block hash in any chain.
    #[allow(dead_code)]
    pub fn any_prev_block_hash_for_hash(&self, hash: block::Hash) -> Option<block::Hash> {
        // This performs efficiently because the blocks are in memory.
        self.any_block_by_hash(hash)
            .map(|block| block.header.previous_block_hash)
    }

    /// Returns the hash for a given `block::Height` if it is present in the best chain.
    #[allow(dead_code)]
    pub fn best_hash(&self, height: block::Height) -> Option<block::Hash> {
        self.best_chain()?
            .blocks
            .get(&height)
            .map(|prepared| prepared.hash)
    }

    /// Returns the tip of the best chain.
    #[allow(dead_code)]
    pub fn best_tip(&self) -> Option<(block::Height, block::Hash)> {
        let best_chain = self.best_chain()?;
        let height = best_chain.non_finalized_tip_height();
        let hash = best_chain.non_finalized_tip_hash();

        Some((height, hash))
    }

    /// Returns the block at the tip of the best chain.
    #[allow(dead_code)]
    pub fn best_tip_block(&self) -> Option<&ContextuallyVerifiedBlock> {
        let best_chain = self.best_chain()?;

        best_chain.tip_block()
    }

    /// Returns the height of `hash` in the best chain.
    #[allow(dead_code)]
    pub fn best_height_by_hash(&self, hash: block::Hash) -> Option<block::Height> {
        let best_chain = self.best_chain()?;
        let height = *best_chain.height_by_hash.get(&hash)?;
        Some(height)
    }

    /// Returns the height of `hash` in any chain.
    #[allow(dead_code)]
    pub fn any_height_by_hash(&self, hash: block::Hash) -> Option<block::Height> {
        for chain in self.chain_set.iter().rev() {
            if let Some(height) = chain.height_by_hash.get(&hash) {
                return Some(*height);
            }
        }

        None
    }

    /// Returns `true` if the best chain contains `sprout_nullifier`.
    #[cfg(any(test, feature = "proptest-impl"))]
    #[allow(dead_code)]
    pub fn best_contains_sprout_nullifier(&self, sprout_nullifier: &sprout::Nullifier) -> bool {
        self.best_chain()
            .map(|best_chain| best_chain.sprout_nullifiers.contains_key(sprout_nullifier))
            .unwrap_or(false)
    }

    /// Returns `true` if the best chain contains `sapling_nullifier`.
    #[cfg(any(test, feature = "proptest-impl"))]
    #[allow(dead_code)]
    pub fn best_contains_sapling_nullifier(
        &self,
        sapling_nullifier: &zebra_chain::sapling::Nullifier,
    ) -> bool {
        self.best_chain()
            .map(|best_chain| {
                best_chain
                    .sapling_nullifiers
                    .contains_key(sapling_nullifier)
            })
            .unwrap_or(false)
    }

    /// Returns `true` if the best chain contains `orchard_nullifier`.
    #[cfg(any(test, feature = "proptest-impl"))]
    #[allow(dead_code)]
    pub fn best_contains_orchard_nullifier(
        &self,
        orchard_nullifier: &zebra_chain::orchard::Nullifier,
    ) -> bool {
        self.best_chain()
            .map(|best_chain| {
                best_chain
                    .orchard_nullifiers
                    .contains_key(orchard_nullifier)
            })
            .unwrap_or(false)
    }

    /// The validator set as of `hash`, from whichever held chain carries that block.
    ///
    /// A roster read for a block above the finalized tip answers from here; below it, from the
    /// database. The two agree because both aggregate the same way.
    pub fn aggregated_stakes_at(&self, hash: block::Hash) -> Option<Vec<(zcash_primitives::bft::PubKeyID, u64)>> {
        self.chain_set
            .iter()
            .rev()
            .find_map(|chain| chain.aggregated_stakes_at(hash))
    }

    /// Whether committing `block` would leave `decided` on no chain this node holds.
    ///
    /// Committing a block drops every chain that does not hold it, so the answer is yes exactly
    /// when some chain holds `decided` and none of those chains holds `block`. A `decided` block
    /// this node has never seen is not protected here: there is no chain to keep.
    pub fn commit_would_drop(&self, decided: block::Hash, block: block::Hash) -> bool {
        let mut held = false;

        for chain in &self.chain_set {
            if chain.contains_block_hash(decided) {
                if chain.contains_block_hash(block) {
                    return false;
                }
                held = true;
            }
        }

        held
    }

    /// Return the non-finalized portion of the current best chain.
    pub fn best_chain(&self) -> Option<&Arc<Chain>> {
        self.chain_iter().next()
    }

    /// Return the number of chains.
    pub fn chain_count(&self) -> usize {
        self.chain_set.len()
    }

    /// Returns true if this [`NonFinalizedState`] contains no chains.
    pub fn is_chain_set_empty(&self) -> bool {
        self.chain_count() == 0
    }

    /// Return the chain whose tip block hash is `parent_hash`.
    ///
    /// The chain can be an existing chain in the non-finalized state, or a freshly
    /// created fork.
    fn parent_chain(&self, parent_hash: block::Hash) -> Result<Arc<Chain>, ValidateContextError> {
        match self.find_chain(|chain| chain.non_finalized_tip_hash() == parent_hash) {
            // Clone the existing Arc<Chain> in the non-finalized state
            Some(chain) => Ok(chain.clone()),
            // Create a new fork
            None => {
                // Check the lowest difficulty chains first,
                // because the fork could be closer to their tip.
                let fork_chain = self
                    .chain_set
                    .iter()
                    .rev()
                    .find_map(|chain| chain.fork(parent_hash))
                    .ok_or(ValidateContextError::NotReadyToBeCommitted)?;

                Ok(Arc::new(fork_chain))
            }
        }
    }

    /// Should this `NonFinalizedState` instance track metrics and progress bars?
    fn should_count_metrics(&self) -> bool {
        self.should_count_metrics
    }

    /// Update the metrics after `block` is committed
    fn update_metrics_for_committed_block(&self, height: block::Height, hash: block::Hash) {
        if !self.should_count_metrics() {
            return;
        }

        metrics::counter!("state.memory.committed.block.count").increment(1);
        metrics::gauge!("state.memory.committed.block.height").set(height.0 as f64);

        if self
            .best_chain()
            .expect("metrics are only updated after initialization")
            .non_finalized_tip_hash()
            == hash
        {
            metrics::counter!("state.memory.best.committed.block.count").increment(1);
            metrics::gauge!("state.memory.best.committed.block.height").set(height.0 as f64);
        }

        self.update_metrics_for_chains();
    }

    /// Update the metrics after `self.chain_set` is modified
    fn update_metrics_for_chains(&self) {
        if !self.should_count_metrics() {
            return;
        }

        metrics::gauge!("state.memory.chain.count").set(self.chain_set.len() as f64);
        metrics::gauge!("state.memory.best.chain.length",)
            .set(self.best_chain_len().unwrap_or_default() as f64);
        // Index entry counts are far below the integers f64 represents exactly.
        metrics::gauge!("state.memory.index.entries").set(self.index_entry_count() as f64);
        metrics::gauge!("state.memory.best.chain.index.entries").set(
            self.best_chain()
                .map_or(0, |chain| chain.index_entry_count()) as f64,
        );

        if let Some(best_chain) = self.best_chain() {
            let value_pools = best_chain.chain_value_pools;
            metrics::gauge!("zcash.pool.value.zatoshis", "name" => "transparent")
                .set(u64::from(value_pools.transparent_amount()) as f64);
            metrics::gauge!("zcash.pool.value.zatoshis", "name" => "sprout")
                .set(u64::from(value_pools.sprout_amount()) as f64);
            metrics::gauge!("zcash.pool.value.zatoshis", "name" => "sapling")
                .set(u64::from(value_pools.sapling_amount()) as f64);
            metrics::gauge!("zcash.pool.value.zatoshis", "name" => "orchard")
                .set(u64::from(value_pools.orchard_amount()) as f64);
            metrics::gauge!("zcash.pool.value.zatoshis", "name" => "ironwood")
                .set(u64::from(value_pools.ironwood_amount()) as f64);

            metrics::gauge!("zcash.pool.notes.created", "name" => "sprout")
                .set(best_chain.sprout_note_commitment_tree_for_tip().count() as f64);
            metrics::gauge!("zcash.pool.notes.created", "name" => "sapling")
                .set(best_chain.sapling_note_commitment_tree_for_tip().count() as f64);
            metrics::gauge!("zcash.pool.notes.created", "name" => "orchard")
                .set(best_chain.orchard_note_commitment_tree_for_tip().count() as f64);
            metrics::gauge!("zcash.pool.notes.created", "name" => "ironwood")
                .set(best_chain.ironwood_note_commitment_tree_for_tip().count() as f64);
        }
    }

    /// Update the progress bars after any chain is modified.
    /// This includes both chain forks and committed blocks.
    fn update_metrics_bars(&mut self) {
        // TODO: make chain_count_bar interior mutable, move to update_metrics_for_committed_block()

        if !self.should_count_metrics() {
            #[allow(clippy::needless_return)]
            return;
        }

        #[cfg(feature = "progress-bar")]
        {
            use std::cmp::Ordering::*;

            if matches!(howudoin::cancelled(), Some(true)) {
                self.disable_metrics();
                return;
            }

            // Update the chain count bar
            if self.chain_count_bar.is_none() {
                self.chain_count_bar = Some(howudoin::new_root().label("Chain Forks"));
            }

            let chain_count_bar = self
                .chain_count_bar
                .as_ref()
                .expect("just initialized if missing");
            let finalized_tip_height = self
                .best_chain()
                .map(|chain| chain.non_finalized_root_height().0 - 1);

            chain_count_bar.set_pos(u64::try_from(self.chain_count()).expect("fits in u64"));
            // .set_len(u64::try_from(MAX_NON_FINALIZED_CHAIN_FORKS).expect("fits in u64"));

            if let Some(finalized_tip_height) = finalized_tip_height {
                chain_count_bar.desc(format!("Finalized Root {finalized_tip_height}"));
            }

            // Update each chain length bar, creating or deleting bars as needed
            let prev_length_bars = self.chain_fork_length_bars.len();

            match self.chain_count().cmp(&prev_length_bars) {
                Greater => self
                    .chain_fork_length_bars
                    .resize_with(self.chain_count(), || {
                        howudoin::new_with_parent(chain_count_bar.id())
                    }),
                Less => {
                    let redundant_bars = self.chain_fork_length_bars.split_off(self.chain_count());
                    for bar in redundant_bars {
                        bar.close();
                    }
                }
                Equal => {}
            }

            // It doesn't matter what chain the bar was previously used for,
            // because we update everything based on the latest chain in that position.
            for (chain_length_bar, chain) in
                std::iter::zip(self.chain_fork_length_bars.iter(), self.chain_iter())
            {
                let fork_height = chain
                    .last_fork_height
                    .unwrap_or_else(|| chain.non_finalized_tip_height())
                    .0;

                // We need to initialize and set all the values of the bar here, because:
                // - the bar might have been newly created, or
                // - the chain this bar was previously assigned to might have changed position.
                chain_length_bar
                    .label(format!("Fork {fork_height}"))
                    .set_pos(u64::try_from(chain.len()).expect("fits in u64"));
                // TODO: should this be MAX_BLOCK_REORG_HEIGHT?
                // .set_len(u64::from(
                //     zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY,
                // ));

                // TODO: store work in the finalized state for each height (#7109),
                //       and show the full chain work here, like `zcashd` (#7110)
                //
                // For now, we don't show any work here, see the deleted code in PR #7087.
                let mut desc = String::new();

                if let Some((recent_fork_height, recent_fork_length)) =
                    chain.recent_fork_height().zip(chain.recent_fork_length())
                {
                    let mut plural = "s";
                    if recent_fork_length == 1 {
                        plural = "";
                    }

                    desc.push_str(&format!(
                        " at {recent_fork_height:?} + {recent_fork_length} block{plural}"
                    ));
                }

                chain_length_bar.desc(desc);
            }
        }
    }

    /// Stop tracking metrics for this non-finalized state and all its chains.
    pub fn disable_metrics(&mut self) {
        self.should_count_metrics = false;

        #[cfg(feature = "progress-bar")]
        {
            let count_bar = self.chain_count_bar.take().into_iter();
            let fork_bars = self.chain_fork_length_bars.drain(..);
            count_bar.chain(fork_bars).for_each(howudoin::Tx::close);
        }
    }
}

impl Drop for NonFinalizedState {
    fn drop(&mut self) {
        self.disable_metrics();
    }
}
