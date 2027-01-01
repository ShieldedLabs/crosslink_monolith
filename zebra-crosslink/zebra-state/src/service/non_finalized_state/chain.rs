//! [`Chain`] implements a single non-finalized blockchain,
//! starting at the finalized tip.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::{Bound, Deref, DerefMut, RangeBounds, RangeInclusive},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use mset::MultiSet;
use tracing::instrument;

use zebra_chain::{
    amount::{Amount, NegativeAllowed, NonNegative},
    block::{self, Height},
    block_info::BlockInfo,
    history_tree::HistoryTree,
    ironwood, orchard,
    parallel::tree::NoteCommitmentTrees,
    parameters::Network,
    primitives::zcash_history::BlockCommitmentTreeRoots,
    sapling,
    serialization::ZcashSerialize as _,
    sprout,
    subtree::{NoteCommitmentSubtree, NoteCommitmentSubtreeData, NoteCommitmentSubtreeIndex},
    transaction::{self, Transaction},
    transparent,
    value_balance::ValueBalance,
    work::difficulty::PartialCumulativeWork,
};

use zcash_primitives::bft::{hot_key::PublishedHotKey, PubKeyID};
use zcash_primitives::transaction::TxId;

use crate::{
    request::Treestate,
    service::{
        check,
        finalized_state::disk_format::{
            self, BondKey,
        },
        staking_pool::{settle_staking_value_pools, with_pos_issuance, ChainStakingPool, FinalizedStaking, StakingPool},
    },
    ContextuallyVerifiedBlock, HashOrHeight, OutputLocation, TransactionLocation,
    ValidateContextError,
};

#[cfg(feature = "indexer")]
use crate::request::Spend;

use self::index::{AddressBlockTransfers, BlockTransparentTransfers, TransferKey};

pub mod index;

/// A single non-finalized partial chain, from the child of the finalized tip,
/// to a non-finalized chain tip.
#[derive(Clone, Debug, Default)]
pub struct Chain {
    // Config
    //
    /// The configured network for this chain.
    network: Network,

    /// The internal state of this chain.
    inner: ChainInner,

    // Diagnostics
    //
    /// The last height this chain forked at. Diagnostics only.
    ///
    /// This field is only used for metrics. It is not consensus-critical, and it is not checked for
    /// equality.
    ///
    /// We keep the same last fork height in both sides of a clone, because every new block clones a
    /// chain, even if it's just growing that chain.
    ///
    /// # Note
    ///
    /// Most diagnostics are implemented on the `NonFinalizedState`, rather than each chain. Some
    /// diagnostics only use the best chain, and others need to modify the Chain state, but that's
    /// difficult with `Arc<Chain>`s.
    pub(super) last_fork_height: Option<Height>,

    /// Estimates of the transaction, spend, and nullifier entries this chain no longer shares
    /// with other chains, because it removed blocks from its maps separately from them, or
    /// rebuilt them. Keyed by the chain's tip height when the entries were detached.
    ///
    /// Once the chain finalizes past that height, it has removed every entry it held at the time,
    /// rewriting the map paths it detached, so the estimate is retired.
    ///
    /// It is not checked for equality.
    detached_index_entries: BTreeMap<block::Height, usize>,

    /// The transaction, spend, and nullifier entries this chain removed separately from the best
    /// chain since it last rebuilt its maps from it.
    ///
    /// It is not checked for equality.
    pub(crate) index_removals_since_rebuild: usize,
}

/// Spending transaction id type when the `indexer` feature is selected.
#[cfg(feature = "indexer")]
pub(crate) type SpendingTransactionId = transaction::Hash;

/// Spending transaction id type when the `indexer` feature is not selected.
#[cfg(not(feature = "indexer"))]
pub(crate) type SpendingTransactionId = ();

/// The status of a live bond in the non-finalized chain.
///
/// The bond's `created_at` always stays at its creation; the later actions are dated here.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BondStatusInChain {
    /// Bond is active and receiving rewards.
    Active,
    /// Bond has begun unbonding (first transaction completed).
    Unbonding {
        /// The transaction location where unbonding began.
        unbonded_at: disk_format::TransactionLocation,
    },
}

/// The status as the finalized state stores it.
impl From<BondStatusInChain> for disk_format::BondStatus {
    fn from(status: BondStatusInChain) -> Self {
        match status {
            BondStatusInChain::Active => disk_format::BondStatus::Active,
            BondStatusInChain::Unbonding { unbonded_at } => disk_format::BondStatus::Unbonding { unbonded_at },
        }
    }
}

/// What a slashfork's slash burns took at its activation block, for a revert to restore.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashBurnReverts {
    /// Each burned bond as it was before the burn.
    pub bonds: Vec<(disk_format::BondKey, (disk_format::Bond, BondStatusInChain))>,
    /// The slashed finalizers whose reward banks were emptied.
    pub banks: Vec<PubKeyID>,
}

/// The internal state of [`Chain`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ChainInner {
    // Blocks, heights, hashes, and transaction locations
    //
    /// The contextually valid blocks which form this non-finalized partial chain, in height order.
    ///
    /// Records are immutable once pushed, so snapshots share them.
    pub(crate) blocks: BTreeMap<block::Height, Arc<ContextuallyVerifiedBlock>>,

    /// An index of block heights for each block hash in `blocks`.
    pub height_by_hash: HashMap<block::Hash, block::Height>,

    // Indexes that grow with the transactions, spends, and nullifiers in `blocks` are persistent
    // maps. Every commit and fork clones its parent chain, because readers' snapshots still hold
    // it, and these clones share the unchanged entries instead of copying them.
    //
    /// An index of [`TransactionLocation`]s for each transaction hash in `blocks`.
    pub(crate) tx_loc_by_hash: imbl::HashMap<transaction::Hash, TransactionLocation>,

    // Transparent outputs and spends
    //
    /// The spending transaction ids by [`transparent::OutPoint`]s spent by `blocks`,
    /// including spent outputs created by earlier transactions or blocks in the chain.
    ///
    /// Note: Spending transaction ids are only tracked when the `indexer` feature is selected.
    pub(crate) spent_utxos: imbl::HashMap<transparent::OutPoint, SpendingTransactionId>,

    // Bonds
    //
    /// Bonds created or operated on by blocks in this chain.
    /// Maps BondKey -> (Bond, BondStatusInChain).
    /// We store the full bond data and status to support chain reorgs.
    pub(crate) bonds:
        HashMap<disk_format::BondKey, (disk_format::Bond, BondStatusInChain)>,

    /// The value of every active bond, unbonding bond and finalizer reward bank at this chain's
    /// tip, seeded from the finalized state. It journals each of this chain's blocks, oldest
    /// first, so a tip revert undoes one and finalizing the root hands its rows on.
    pub(crate) staking_pool: ChainStakingPool,

    /// Whether the staking pool's record of the block being committed is open: a slash fork's
    /// burns open it before the block is validated, and the commit closes it.
    pub(crate) staking_block_open: bool,

    /// The chain value pools before each block, to restore when it is reverted. Indexed by block
    /// position in the chain (0 = first non-finalized block).
    pub(crate) value_pools_before: Vec<ValueBalance<NonNegative>>,

    /// The validator set as of each block in this chain, indexed the same way, from the same
    /// aggregation the finalized path uses, with the hot keys it names. A roster read at a block
    /// this chain holds but the finalized state does not answers from here.
    pub(crate) aggregated_stakes: Vec<disk_format::AggregatedStakes>,

    /// Hot keys in force at this chain's tip: each identity's newest published certificate's,
    /// for the identities this chain has staked (`Chain::hold_hot_keys`, from the finalized state)
    /// and those its `PublishHotKey` actions name. An identity with no entry has the key the
    /// finalized state holds for it.
    pub(crate) hot_keys: HashMap<PubKeyID, PublishedHotKey>,

    /// The hot key each certificate replaced, at each block height, in block order, to restore
    /// on revert. Indexed by block position in the chain (0 = first non-finalized block).
    pub(crate) hot_key_reverts: Vec<Vec<(PubKeyID, Option<PublishedHotKey>)>>,

    /// The txid of each finalizer's last conversion in this chain. A finalizer with no entry has
    /// the last conversion the finalized state holds for it.
    pub(crate) last_conversions: HashMap<PubKeyID, TxId>,

    /// The entry each conversion replaced in `last_conversions`, at each block height, in block
    /// order, to restore on revert. Indexed by block position in the chain.
    pub(crate) last_conversion_reverts: Vec<Vec<(PubKeyID, Option<TxId>)>>,

    /// The bond each staking action found under its bond key at each block height, in block order,
    /// or `None` when no live bond had the key, to restore on revert.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    pub(crate) bond_reverts: Vec<Vec<(disk_format::BondKey, Option<(disk_format::Bond, BondStatusInChain)>)>>,

    /// The bonds burned at each block height, as they were before the burn, to restore on revert.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    pub(crate) bond_burns: Vec<Vec<(disk_format::BondKey, (disk_format::Bond, BondStatusInChain))>>,


    // Note commitment trees
    //
    /// The Sprout note commitment tree for each anchor.
    /// This is required for interstitial states.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) sprout_trees_by_anchor:
        HashMap<sprout::tree::Root, Arc<sprout::tree::NoteCommitmentTree>>,
    /// The Sprout note commitment tree for each height.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip tree.
    /// This extra tree is removed when the first non-finalized block is committed.
    pub(crate) sprout_trees_by_height:
        BTreeMap<block::Height, Arc<sprout::tree::NoteCommitmentTree>>,

    /// The Sapling note commitment tree for each height.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip tree.
    /// This extra tree is removed when the first non-finalized block is committed.
    pub(crate) sapling_trees_by_height:
        BTreeMap<block::Height, Arc<sapling::tree::NoteCommitmentTree>>,

    /// The Orchard note commitment tree for each height.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip tree.
    /// This extra tree is removed when the first non-finalized block is committed.
    pub(crate) orchard_trees_by_height:
        BTreeMap<block::Height, Arc<orchard::tree::NoteCommitmentTree>>,

    /// The Ironwood note commitment tree for each height (NU6.3).
    ///
    /// Ironwood reuses the Orchard tree type. When a chain is forked from the finalized tip, also
    /// contains the finalized tip tree, which is removed when the first non-finalized block is
    /// committed.
    pub(crate) ironwood_trees_by_height:
        BTreeMap<block::Height, Arc<orchard::tree::NoteCommitmentTree>>,

    // History trees
    //
    /// The ZIP-221 history tree for each height, including all finalized blocks,
    /// and the non-finalized `blocks` below that height in this chain.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip tree.
    /// This extra tree is removed when the first non-finalized block is committed.
    pub(crate) history_trees_by_height: BTreeMap<block::Height, Arc<HistoryTree>>,

    // Anchors
    //
    /// The Sprout anchors created by `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) sprout_anchors: MultiSet<sprout::tree::Root>,
    /// The Sprout anchors created by each block in `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) sprout_anchors_by_height: BTreeMap<block::Height, sprout::tree::Root>,

    /// The Sapling anchors created by `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) sapling_anchors: MultiSet<sapling::tree::Root>,
    /// The Sapling anchors created by each block in `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) sapling_anchors_by_height: BTreeMap<block::Height, sapling::tree::Root>,
    /// A list of Sapling subtrees completed in the non-finalized state
    pub(crate) sapling_subtrees:
        BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<sapling_crypto::Node>>,

    /// The Orchard anchors created by `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) orchard_anchors: MultiSet<orchard::tree::Root>,
    /// The Orchard anchors created by each block in `blocks`.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root.
    /// This extra root is removed when the first non-finalized block is committed.
    pub(crate) orchard_anchors_by_height: BTreeMap<block::Height, orchard::tree::Root>,
    /// A list of Orchard subtrees completed in the non-finalized state
    pub(crate) orchard_subtrees:
        BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<orchard::tree::Node>>,

    /// The Ironwood anchors created by `blocks` (NU6.3). Reuses the Orchard tree root type.
    ///
    /// When a chain is forked from the finalized tip, also contains the finalized tip root, which
    /// is removed when the first non-finalized block is committed.
    pub(crate) ironwood_anchors: MultiSet<orchard::tree::Root>,
    /// The Ironwood anchors created by each block in `blocks`.
    pub(crate) ironwood_anchors_by_height: BTreeMap<block::Height, orchard::tree::Root>,
    /// A list of Ironwood subtrees completed in the non-finalized state.
    pub(crate) ironwood_subtrees:
        BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<orchard::tree::Node>>,

    // Nullifiers
    //
    /// The Sprout nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) sprout_nullifiers: imbl::HashMap<sprout::Nullifier, SpendingTransactionId>,
    /// The Sapling nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) sapling_nullifiers: imbl::HashMap<sapling::Nullifier, SpendingTransactionId>,
    /// The Orchard nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) orchard_nullifiers: imbl::HashMap<orchard::Nullifier, SpendingTransactionId>,
    /// The Ironwood nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) ironwood_nullifiers: imbl::HashMap<ironwood::Nullifier, SpendingTransactionId>,

    // Transparent Transfers
    // TODO: move to the transparent section
    //
    /// The transparent address changes of each block in `blocks`, shared with every chain that
    /// contains the block.
    pub(crate) transparent_transfers_by_height: BTreeMap<Height, Arc<BlockTransparentTransfers>>,

    /// The transaction, spend, and nullifier index entries that each block in `blocks` adds.
    pub(crate) index_entries_by_height: BTreeMap<Height, usize>,

    // Chain Work
    //
    /// The cumulative work represented by `blocks`.
    ///
    /// Since the best chain is determined by the largest cumulative work,
    /// the work represented by finalized blocks can be ignored,
    /// because they are common to all non-finalized chains.
    pub(super) partial_cumulative_work: PartialCumulativeWork,

    // Chain Pools
    //
    /// The chain value pool balances of the tip of this [`Chain`], including the block value pool
    /// changes from all finalized blocks, and the non-finalized blocks in this chain.
    ///
    /// When a new chain is created from the finalized tip, it is initialized with the finalized tip
    /// chain value pool balances.
    pub(crate) chain_value_pools: ValueBalance<NonNegative>,
    /// The block info after the given block height.
    pub(crate) block_info_by_height: BTreeMap<block::Height, BlockInfo>,
}

impl Chain {
    /// Create a new Chain with the given finalized tip trees and network.
    ///
    /// The subtree fields of `note_commitment_trees` are unused: a forked chain starts tracking
    /// subtrees from empty and fills them from its own block commits.
    pub(crate) fn new(
        network: &Network,
        finalized_tip_height: Height,
        note_commitment_trees: NoteCommitmentTrees,
        history_tree: Arc<HistoryTree>,
        finalized_tip_chain_value_pools: ValueBalance<NonNegative>,
        finalized_bonds: impl IntoIterator<Item = (disk_format::BondKey, disk_format::Bond, disk_format::BondStatus)>,
        finalized_staking_pool: StakingPool,
        finalized_hot_keys: impl IntoIterator<Item = (PubKeyID, PublishedHotKey)>,
    ) -> Self {
        // Passing the trees in a named struct (rather than four adjacent positional arguments, two
        // of them the same `Arc<orchard::tree::NoteCommitmentTree>` type) makes an orchard/ironwood
        // swap a compile error instead of silent tree corruption.
        let NoteCommitmentTrees {
            sprout: sprout_note_commitment_tree,
            sapling: sapling_note_commitment_tree,
            orchard: orchard_note_commitment_tree,
            ironwood: ironwood_note_commitment_tree,
            ..
        } = note_commitment_trees;
        // Convert finalized bonds to chain format with their actual status
        let bonds: HashMap<_, _> = finalized_bonds
            .into_iter()
            .map(|(key, bond, status)| {
                let chain_status = match status {
                    disk_format::BondStatus::Active => BondStatusInChain::Active,
                    disk_format::BondStatus::Unbonding { unbonded_at } => BondStatusInChain::Unbonding { unbonded_at },
                };
                (key, (bond, chain_status))
            })
            .collect();

        let inner = ChainInner {
            blocks: Default::default(),
            height_by_hash: Default::default(),
            tx_loc_by_hash: Default::default(),
            spent_utxos: Default::default(),
            bonds,
            staking_pool: ChainStakingPool(finalized_staking_pool),
            staking_block_open: false,
            value_pools_before: Vec::new(),
            aggregated_stakes: Vec::new(),
            hot_keys: finalized_hot_keys.into_iter().collect(),
            hot_key_reverts: Vec::new(),
            last_conversions: HashMap::new(),
            last_conversion_reverts: Vec::new(),
            bond_reverts: Vec::new(),
            bond_burns: Vec::new(),
            sprout_anchors: MultiSet::new(),
            sprout_anchors_by_height: Default::default(),
            sprout_trees_by_anchor: Default::default(),
            sprout_trees_by_height: Default::default(),
            sapling_anchors: MultiSet::new(),
            sapling_anchors_by_height: Default::default(),
            sapling_trees_by_height: Default::default(),
            sapling_subtrees: Default::default(),
            orchard_anchors: MultiSet::new(),
            orchard_anchors_by_height: Default::default(),
            orchard_trees_by_height: Default::default(),
            orchard_subtrees: Default::default(),
            ironwood_anchors: MultiSet::new(),
            ironwood_anchors_by_height: Default::default(),
            ironwood_trees_by_height: Default::default(),
            ironwood_subtrees: Default::default(),
            sprout_nullifiers: Default::default(),
            sapling_nullifiers: Default::default(),
            orchard_nullifiers: Default::default(),
            ironwood_nullifiers: Default::default(),
            transparent_transfers_by_height: Default::default(),
            index_entries_by_height: Default::default(),
            partial_cumulative_work: Default::default(),
            history_trees_by_height: Default::default(),
            chain_value_pools: finalized_tip_chain_value_pools,
            block_info_by_height: Default::default(),
        };

        let mut chain = Self {
            network: network.clone(),
            inner,
            last_fork_height: None,
            detached_index_entries: Default::default(),
            index_removals_since_rebuild: 0,
        };

        chain.add_sprout_tree_and_anchor(finalized_tip_height, sprout_note_commitment_tree);
        chain.add_sapling_tree_and_anchor(finalized_tip_height, sapling_note_commitment_tree);
        chain.add_orchard_tree_and_anchor(finalized_tip_height, orchard_note_commitment_tree);
        chain.add_ironwood_tree_and_anchor(finalized_tip_height, ironwood_note_commitment_tree);
        chain.add_history_tree(finalized_tip_height, history_tree);

        chain
    }

    /// Is the internal state of `self` the same as `other`?
    ///
    /// Chain equality compares work and tip identity. This method also checks
    /// the entire internal state of both chains.
    ///
    /// If the internal states are different, it returns `false`,
    /// even if the blocks in the two chains are equal.
    #[cfg(any(test, feature = "proptest-impl"))]
    pub fn eq_internal_state(&self, other: &Chain) -> bool {
        self.inner == other.inner
    }

    /// Returns the last fork height if that height is still in the non-finalized state.
    /// Otherwise, if that fork has been finalized, returns `None`.
    #[allow(dead_code)]
    pub fn recent_fork_height(&self) -> Option<Height> {
        self.last_fork_height
            .filter(|last| last >= &self.non_finalized_root_height())
    }

    /// Returns this chain fork's length, if its fork is still in the non-finalized state.
    /// Otherwise, if the fork has been finalized, returns `None`.
    #[allow(dead_code)]
    pub fn recent_fork_length(&self) -> Option<u32> {
        let fork_length = self.non_finalized_tip_height() - self.recent_fork_height()?;

        // If the fork is above the tip, it is invalid, so just return `None`
        // (Ignoring invalid data is ok because this is metrics-only code.)
        fork_length.try_into().ok()
    }

    /// Push a contextually valid non-finalized block into this chain as the new tip.
    ///
    /// If the block is invalid, drops this chain, and returns an error.
    ///
    /// The state service must also complete its other contextual checks, including reserve-funded
    /// subsidy and miner fees. This method validates the chain updates in
    /// [`Self::update_chain_tip_with`]; success alone does not establish contextual validity.
    #[instrument(level = "debug", skip(self, block), fields(block = %block.block))]
    pub fn push(mut self, block: ContextuallyVerifiedBlock) -> Result<Chain, ValidateContextError> {
        // update cumulative data members
        let entries_before = self.shared_map_entry_count();
        self.update_chain_tip_with_block_parallel(&block)?;
        let block_entries = self.shared_map_entry_count() - entries_before;
        self.index_entries_by_height
            .insert(block.height, block_entries);

        tracing::debug!(block = %block.block, "adding block to chain");
        self.blocks.insert(block.height, Arc::new(block));

        Ok(self)
    }

    /// Pops the lowest height block of the non-finalized portion of a chain, and returns it with
    /// its treestate and its staking as this chain computed it.
    #[instrument(level = "debug", skip(self))]
    pub(crate) fn pop_root(&mut self) -> (Arc<ContextuallyVerifiedBlock>, Treestate, FinalizedStaking) {
        // Obtain the lowest height.
        let block_height = self.non_finalized_root_height();

        // Obtain the treestate associated with the block being finalized.
        let treestate = self
            .treestate(block_height.into())
            .expect("The treestate must be present for the root height.");

        if treestate.note_commitment_trees.sapling_subtree.is_some() {
            self.sapling_subtrees.pop_first();
        }

        if treestate.note_commitment_trees.orchard_subtree.is_some() {
            self.orchard_subtrees.pop_first();
        }

        if treestate.note_commitment_trees.ironwood_subtree.is_some() {
            self.ironwood_subtrees.pop_first();
        }

        // Remove the lowest height block from `self.blocks`.
        let block = self
            .blocks
            .remove(&block_height)
            .expect("only called while blocks is populated");
        self.index_entries_by_height.remove(&block_height);

        // The block's staking, taken BEFORE revert_chain_with discards its logs. Each log holds
        // one entry per block, oldest first.
        let aggregated_stakes = self.aggregated_stakes.remove(0);
        self.hot_key_reverts.remove(0);
        self.last_conversion_reverts.remove(0);
        self.bond_reverts.remove(0);
        // The burn is permanent once the block is finalized.
        let bond_burns: Vec<BondKey> = self.bond_burns.remove(0).into_iter().map(|(bond_key, _bond)| bond_key).collect();
        self.value_pools_before.remove(0);
        let value_pools = self.value_pools_before.first().copied().unwrap_or(self.chain_value_pools);
        let rows = self.staking_pool.oldest_block_rows();
        self.staking_pool.forget_oldest_block();
        let staking = FinalizedStaking { rows, value_pools, aggregated_stakes, bond_burns };

        // Update cumulative data members.
        self.revert_chain_with(block.as_ref(), RevertPosition::Root);

        if let Some(root_height) = self.blocks.keys().next().copied() {
            self.detached_index_entries = self.detached_index_entries.split_off(&root_height);
        } else {
            self.detached_index_entries.clear();
        }

        (block, treestate, staking)
    }

    /// Returns the height of the chain root.
    pub fn non_finalized_root_height(&self) -> block::Height {
        self.blocks
            .keys()
            .next()
            .cloned()
            .expect("only called while blocks is populated")
    }

    /// Fork and return a chain at the block with the given `fork_tip`, if it is part of this
    /// chain. Otherwise, if this chain does not contain `fork_tip`, returns `None`.
    pub fn fork(&self, fork_tip: block::Hash) -> Option<Self> {
        if !self.height_by_hash.contains_key(&fork_tip) {
            return None;
        }

        let mut forked = self.clone();

        // Revert blocks above the fork
        while forked.non_finalized_tip_hash() != fork_tip {
            forked.detach_index_entries_at(forked.non_finalized_tip_height());
            forked.pop_tip();

            forked.last_fork_height = Some(forked.non_finalized_tip_height());
        }

        Some(forked)
    }

    /// Returns the [`Network`] for this chain.
    pub fn network(&self) -> Network {
        self.network.clone()
    }

    /// Returns the [`ContextuallyVerifiedBlock`] with [`block::Hash`] or
    /// [`Height`], if it exists in this chain.
    pub fn block(&self, hash_or_height: HashOrHeight) -> Option<&ContextuallyVerifiedBlock> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.blocks.get(&height).map(Arc::as_ref)
    }

    /// Returns the [`Transaction`] with [`transaction::Hash`], if it exists in this chain.
    pub fn transaction(
        &self,
        hash: transaction::Hash,
    ) -> Option<(&Arc<Transaction>, block::Height, DateTime<Utc>)> {
        self.tx_loc_by_hash.get(&hash).map(|tx_loc| {
            (
                &self.blocks[&tx_loc.height].block.transactions[tx_loc.index.as_usize()],
                tx_loc.height,
                self.blocks[&tx_loc.height].block.header.time,
            )
        })
    }

    /// Returns the [`Transaction`] at [`TransactionLocation`], if it exists in this chain.
    #[allow(dead_code)]
    pub fn transaction_by_loc(&self, tx_loc: TransactionLocation) -> Option<&Arc<Transaction>> {
        self.blocks
            .get(&tx_loc.height)?
            .block
            .transactions
            .get(tx_loc.index.as_usize())
    }

    /// Returns the [`transaction::Hash`] for the transaction at [`TransactionLocation`],
    /// if it exists in this chain.
    pub fn transaction_hash_by_loc(
        &self,
        tx_loc: TransactionLocation,
    ) -> Option<&transaction::Hash> {
        self.blocks
            .get(&tx_loc.height)?
            .transaction_hashes
            .get(tx_loc.index.as_usize())
    }

    /// Returns the [`transaction::Hash`]es in the block with `hash_or_height`,
    /// if it exists in this chain.
    ///
    /// Hashes are returned in block order.
    ///
    /// Returns `None` if the block is not found.
    pub fn transaction_hashes_for_block(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<Arc<[transaction::Hash]>> {
        let transaction_hashes = self.block(hash_or_height)?.transaction_hashes.clone();

        Some(transaction_hashes)
    }

    /// Returns the [`block::Hash`] for `height`, if it exists in this chain.
    pub fn hash_by_height(&self, height: Height) -> Option<block::Hash> {
        let hash = self.blocks.get(&height)?.hash;

        Some(hash)
    }

    /// The validator set as of `hash`, if this chain holds that block.
    ///
    /// The per-block vector is indexed from this chain's root, the same way `bond_rewards` is.
    pub fn aggregated_stakes_at(&self, hash: block::Hash) -> Option<Vec<(PubKeyID, u64)>> {
        self.aggregated_snapshot_at(hash).map(|snapshot| snapshot.0)
    }

    /// The validator set as of `hash` with the hot keys it names, if this chain holds that block.
    pub fn aggregated_snapshot_at(&self, hash: block::Hash) -> Option<disk_format::AggregatedStakes> {
        let height = self.height_by_hash(hash)?;
        let root_height = *self.blocks.keys().next()?;
        let index = height.0.checked_sub(root_height.0)? as usize;
        self.aggregated_stakes.get(index).cloned()
    }

    /// Returns the [`Height`] for `hash`, if it exists in this chain.
    pub fn height_by_hash(&self, hash: block::Hash) -> Option<Height> {
        self.height_by_hash.get(&hash).cloned()
    }

    /// Returns true is the chain contains the given block hash.
    /// Returns false otherwise.
    pub fn contains_block_hash(&self, hash: block::Hash) -> bool {
        self.height_by_hash.contains_key(&hash)
    }

    /// Returns true is the chain contains the given block height.
    /// Returns false otherwise.
    pub fn contains_block_height(&self, height: Height) -> bool {
        self.blocks.contains_key(&height)
    }

    /// Returns true is the chain contains the given block hash or height.
    /// Returns false otherwise.
    #[allow(dead_code)]
    pub fn contains_hash_or_height(&self, hash_or_height: impl Into<HashOrHeight>) -> bool {
        use HashOrHeight::*;

        let hash_or_height = hash_or_height.into();

        match hash_or_height {
            Hash(hash) => self.contains_block_hash(hash),
            Height(height) => self.contains_block_height(height),
        }
    }

    /// Returns the non-finalized tip block height and hash.
    pub fn non_finalized_tip(&self) -> (Height, block::Hash) {
        (
            self.non_finalized_tip_height(),
            self.non_finalized_tip_hash(),
        )
    }

    /// Returns the non-finalized tip block height, hash, and total pool value balances.
    pub fn non_finalized_tip_with_value_balance(
        &self,
    ) -> (Height, block::Hash, ValueBalance<NonNegative>) {
        (
            self.non_finalized_tip_height(),
            self.non_finalized_tip_hash(),
            self.chain_value_pools,
        )
    }

    /// Returns the total pool balance after the block specified by
    /// [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn block_info(&self, hash_or_height: HashOrHeight) -> Option<BlockInfo> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.block_info_by_height.get(&height).cloned()
    }

    /// Returns the Sprout note commitment tree of the tip of this [`Chain`],
    /// including all finalized notes, and the non-finalized notes in this chain.
    ///
    /// If the chain is empty, instead returns the tree of the finalized tip,
    /// which was supplied in [`Chain::new()`]
    ///
    /// # Panics
    ///
    /// If this chain has no sprout trees. (This should be impossible.)
    pub fn sprout_note_commitment_tree_for_tip(&self) -> Arc<sprout::tree::NoteCommitmentTree> {
        self.sprout_trees_by_height
            .last_key_value()
            .expect("only called while sprout_trees_by_height is populated")
            .1
            .clone()
    }

    /// Returns the Sprout [`NoteCommitmentTree`](sprout::tree::NoteCommitmentTree) specified by
    /// a [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn sprout_tree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<Arc<sprout::tree::NoteCommitmentTree>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.sprout_trees_by_height
            .range(..=height)
            .next_back()
            .map(|(_height, tree)| tree.clone())
    }

    /// Adds the Sprout `tree` to the tree and anchor indexes at `height`.
    ///
    /// `height` can be either:
    ///
    /// - the height of a new block that has just been added to the chain tip, or
    /// - the finalized tip height—the height of the parent of the first block of a new chain.
    ///
    /// Stores only the first tree in each series of identical trees.
    ///
    /// # Panics
    ///
    /// - If there's a tree already stored at `height`.
    /// - If there's an anchor already stored at `height`.
    fn add_sprout_tree_and_anchor(
        &mut self,
        height: Height,
        tree: Arc<sprout::tree::NoteCommitmentTree>,
    ) {
        // Having updated all the note commitment trees and nullifier sets in
        // this block, the roots of the note commitment trees as of the last
        // transaction are the anchor treestates of this block.
        //
        // Use the previously cached root which was calculated in parallel.
        let anchor = tree.root();
        trace!(?height, ?anchor, "adding sprout tree");

        // Add the new tree only if:
        //
        // - it differs from the previous one, or
        // - there's no previous tree.
        if height.is_min()
            || self
                .sprout_tree(height.previous().expect("prev height").into())
                .is_none_or(|prev_tree| prev_tree != tree)
        {
            assert_eq!(
                self.sprout_trees_by_height.insert(height, tree.clone()),
                None,
                "incorrect overwrite of sprout tree: trees must be reverted then inserted",
            );
        }

        // Store the root.
        assert_eq!(
            self.sprout_anchors_by_height.insert(height, anchor),
            None,
            "incorrect overwrite of sprout anchor: anchors must be reverted then inserted",
        );

        // Multiple inserts are expected here,
        // because the anchors only change if a block has shielded transactions.
        self.sprout_anchors.insert(anchor);
        self.sprout_trees_by_anchor.insert(anchor, tree);
    }

    /// Removes the Sprout tree and anchor indexes at `height`.
    ///
    /// `height` can be at two different [`RevertPosition`]s in the chain:
    ///
    /// - a tip block above a chain fork—only the tree and anchor at that height are removed, or
    /// - a root block—all trees and anchors at and below that height are removed, including
    ///   temporary finalized tip trees.
    ///
    ///   # Panics
    ///
    ///  - If the anchor being removed is not present.
    ///  - If there is no tree at `height`.
    fn remove_sprout_tree_and_anchor(&mut self, position: RevertPosition, height: Height) {
        let (removed_heights, highest_removed_tree) = if position == RevertPosition::Root {
            (
                // Remove all trees and anchors at or below the removed block.
                // This makes sure the temporary trees from finalized tip forks are removed.
                self.sprout_anchors_by_height
                    .keys()
                    .cloned()
                    .filter(|index_height| *index_height <= height)
                    .collect(),
                // Cache the highest (rightmost) tree before its removal.
                self.sprout_tree(height.into()),
            )
        } else {
            // Just remove the reverted tip trees and anchors.
            // We don't need to cache the highest (rightmost) tree.
            (vec![height], None)
        };

        for height in &removed_heights {
            let anchor = self
                .sprout_anchors_by_height
                .remove(height)
                .expect("Sprout anchor must be present if block was added to chain");

            self.sprout_trees_by_height.remove(height);

            trace!(?height, ?position, ?anchor, "removing sprout tree");

            // Multiple removals are expected here,
            // because the anchors only change if a block has shielded transactions.
            assert!(
                self.sprout_anchors.remove(&anchor),
                "Sprout anchor must be present if block was added to chain"
            );
            if !self.sprout_anchors.contains(&anchor) {
                self.sprout_trees_by_anchor.remove(&anchor);
            }
        }

        // # Invariant
        //
        // The height following after the removed heights in a non-empty non-finalized state must
        // always have its tree.
        //
        // The loop above can violate the invariant, and if `position` is [`RevertPosition::Root`],
        // it will always violate the invariant. We restore the invariant by storing the highest
        // (rightmost) removed tree just above `height` if there is no tree at that height.
        if !self.is_empty() && height < self.non_finalized_tip_height() {
            let next_height = height
                .next()
                .expect("Zebra should never reach the max height in normal operation.");

            self.sprout_trees_by_height
                .entry(next_height)
                .or_insert_with(|| {
                    highest_removed_tree.expect("There should be a cached removed tree.")
                });
        }
    }

    /// Returns the Sapling note commitment tree of the tip of this [`Chain`],
    /// including all finalized notes, and the non-finalized notes in this chain.
    ///
    /// If the chain is empty, instead returns the tree of the finalized tip,
    /// which was supplied in [`Chain::new()`]
    ///
    /// # Panics
    ///
    /// If this chain has no sapling trees. (This should be impossible.)
    pub fn sapling_note_commitment_tree_for_tip(&self) -> Arc<sapling::tree::NoteCommitmentTree> {
        self.sapling_trees_by_height
            .last_key_value()
            .expect("only called while sapling_trees_by_height is populated")
            .1
            .clone()
    }

    /// Returns the Sapling [`NoteCommitmentTree`](sapling::tree::NoteCommitmentTree) specified
    /// by a [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn sapling_tree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<Arc<sapling::tree::NoteCommitmentTree>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.sapling_trees_by_height
            .range(..=height)
            .next_back()
            .map(|(_height, tree)| tree.clone())
    }

    /// Returns the Sapling [`NoteCommitmentSubtree`] that was completed at a block with
    /// [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    ///
    /// # Concurrency
    ///
    /// This method should not be used to get subtrees in concurrent code by height,
    /// because the same heights in different chain forks can have different subtrees.
    pub fn sapling_subtree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<NoteCommitmentSubtree<sapling_crypto::Node>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.sapling_subtrees
            .iter()
            .find(|(_index, subtree)| subtree.end_height == height)
            .map(|(index, subtree)| subtree.with_index(*index))
    }

    /// Returns a list of Sapling [`NoteCommitmentSubtree`]s in the provided range.
    ///
    /// Unlike the finalized state and `ReadRequest::SaplingSubtrees`, the returned subtrees
    /// can start after `start_index`. These subtrees are continuous up to the tip.
    ///
    /// There is no API for retrieving single subtrees by index, because it can accidentally be
    /// used to create an inconsistent list of subtrees after concurrent non-finalized and
    /// finalized updates.
    pub fn sapling_subtrees_in_range(
        &self,
        range: impl std::ops::RangeBounds<NoteCommitmentSubtreeIndex>,
    ) -> BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<sapling_crypto::Node>> {
        self.sapling_subtrees
            .range(range)
            .map(|(index, subtree)| (*index, *subtree))
            .collect()
    }

    /// Returns the Sapling [`NoteCommitmentSubtree`] if it was completed at the tip height.
    pub fn sapling_subtree_for_tip(&self) -> Option<NoteCommitmentSubtree<sapling_crypto::Node>> {
        if !self.is_empty() {
            let tip = self.non_finalized_tip_height();
            self.sapling_subtree(tip.into())
        } else {
            None
        }
    }

    /// Adds the Sapling `tree` to the tree and anchor indexes at `height`.
    ///
    /// `height` can be either:
    ///
    /// - the height of a new block that has just been added to the chain tip, or
    /// - the finalized tip height—the height of the parent of the first block of a new chain.
    ///
    /// Stores only the first tree in each series of identical trees.
    ///
    /// # Panics
    ///
    /// - If there's a tree already stored at `height`.
    /// - If there's an anchor already stored at `height`.
    fn add_sapling_tree_and_anchor(
        &mut self,
        height: Height,
        tree: Arc<sapling::tree::NoteCommitmentTree>,
    ) {
        let anchor = tree.root();
        trace!(?height, ?anchor, "adding sapling tree");

        // Add the new tree only if:
        //
        // - it differs from the previous one, or
        // - there's no previous tree.
        if height.is_min()
            || self
                .sapling_tree(height.previous().expect("prev height").into())
                .is_none_or(|prev_tree| prev_tree != tree)
        {
            assert_eq!(
                self.sapling_trees_by_height.insert(height, tree),
                None,
                "incorrect overwrite of sapling tree: trees must be reverted then inserted",
            );
        }

        // Store the root.
        assert_eq!(
            self.sapling_anchors_by_height.insert(height, anchor),
            None,
            "incorrect overwrite of sapling anchor: anchors must be reverted then inserted",
        );

        // Multiple inserts are expected here,
        // because the anchors only change if a block has shielded transactions.
        self.sapling_anchors.insert(anchor);
    }

    /// Removes the Sapling tree and anchor indexes at `height`.
    ///
    /// `height` can be at two different [`RevertPosition`]s in the chain:
    ///
    /// - a tip block above a chain fork—only the tree and anchor at that height are removed, or
    /// - a root block—all trees and anchors at and below that height are removed, including
    ///   temporary finalized tip trees.
    ///
    ///   # Panics
    ///
    ///  - If the anchor being removed is not present.
    ///  - If there is no tree at `height`.
    fn remove_sapling_tree_and_anchor(&mut self, position: RevertPosition, height: Height) {
        let (removed_heights, highest_removed_tree) = if position == RevertPosition::Root {
            (
                // Remove all trees and anchors at or below the removed block.
                // This makes sure the temporary trees from finalized tip forks are removed.
                self.sapling_anchors_by_height
                    .keys()
                    .cloned()
                    .filter(|index_height| *index_height <= height)
                    .collect(),
                // Cache the highest (rightmost) tree before its removal.
                self.sapling_tree(height.into()),
            )
        } else {
            // Just remove the reverted tip trees and anchors.
            // We don't need to cache the highest (rightmost) tree.
            (vec![height], None)
        };

        for height in &removed_heights {
            let anchor = self
                .sapling_anchors_by_height
                .remove(height)
                .expect("Sapling anchor must be present if block was added to chain");

            self.sapling_trees_by_height.remove(height);

            trace!(?height, ?position, ?anchor, "removing sapling tree");

            // Multiple removals are expected here,
            // because the anchors only change if a block has shielded transactions.
            assert!(
                self.sapling_anchors.remove(&anchor),
                "Sapling anchor must be present if block was added to chain"
            );
        }

        // # Invariant
        //
        // The height following after the removed heights in a non-empty non-finalized state must
        // always have its tree.
        //
        // The loop above can violate the invariant, and if `position` is [`RevertPosition::Root`],
        // it will always violate the invariant. We restore the invariant by storing the highest
        // (rightmost) removed tree just above `height` if there is no tree at that height.
        if !self.is_empty() && height < self.non_finalized_tip_height() {
            let next_height = height
                .next()
                .expect("Zebra should never reach the max height in normal operation.");

            self.sapling_trees_by_height
                .entry(next_height)
                .or_insert_with(|| {
                    highest_removed_tree.expect("There should be a cached removed tree.")
                });
        }
    }

    /// Returns the Orchard note commitment tree of the tip of this [`Chain`],
    /// including all finalized notes, and the non-finalized notes in this chain.
    ///
    /// If the chain is empty, instead returns the tree of the finalized tip,
    /// which was supplied in [`Chain::new()`]
    ///
    /// # Panics
    ///
    /// If this chain has no orchard trees. (This should be impossible.)
    pub fn orchard_note_commitment_tree_for_tip(&self) -> Arc<orchard::tree::NoteCommitmentTree> {
        self.orchard_trees_by_height
            .last_key_value()
            .expect("only called while orchard_trees_by_height is populated")
            .1
            .clone()
    }

    /// Returns the Orchard
    /// [`NoteCommitmentTree`](orchard::tree::NoteCommitmentTree) specified by a
    /// [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn orchard_tree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<Arc<orchard::tree::NoteCommitmentTree>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.orchard_trees_by_height
            .range(..=height)
            .next_back()
            .map(|(_height, tree)| tree.clone())
    }

    /// Returns the Orchard [`NoteCommitmentSubtree`] that was completed at a block with
    /// [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    ///
    /// # Concurrency
    ///
    /// This method should not be used to get subtrees in concurrent code by height,
    /// because the same heights in different chain forks can have different subtrees.
    pub fn orchard_subtree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<NoteCommitmentSubtree<orchard::tree::Node>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.orchard_subtrees
            .iter()
            .find(|(_index, subtree)| subtree.end_height == height)
            .map(|(index, subtree)| subtree.with_index(*index))
    }

    /// Returns a list of Orchard [`NoteCommitmentSubtree`]s in the provided range.
    ///
    /// Unlike the finalized state and `ReadRequest::OrchardSubtrees`, the returned subtrees
    /// can start after `start_index`. These subtrees are continuous up to the tip.
    ///
    /// There is no API for retrieving single subtrees by index, because it can accidentally be
    /// used to create an inconsistent list of subtrees after concurrent non-finalized and
    /// finalized updates.
    pub fn orchard_subtrees_in_range(
        &self,
        range: impl std::ops::RangeBounds<NoteCommitmentSubtreeIndex>,
    ) -> BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<orchard::tree::Node>> {
        self.orchard_subtrees
            .range(range)
            .map(|(index, subtree)| (*index, *subtree))
            .collect()
    }

    /// Returns the Orchard [`NoteCommitmentSubtree`] if it was completed at the tip height.
    pub fn orchard_subtree_for_tip(&self) -> Option<NoteCommitmentSubtree<orchard::tree::Node>> {
        if !self.is_empty() {
            let tip = self.non_finalized_tip_height();
            self.orchard_subtree(tip.into())
        } else {
            None
        }
    }

    /// Adds the Orchard `tree` to the tree and anchor indexes at `height`.
    ///
    /// `height` can be either:
    ///
    /// - the height of a new block that has just been added to the chain tip, or
    /// - the finalized tip height—the height of the parent of the first block of a new chain.
    ///
    /// Stores only the first tree in each series of identical trees.
    ///
    /// # Panics
    ///
    /// - If there's a tree already stored at `height`.
    /// - If there's an anchor already stored at `height`.
    fn add_orchard_tree_and_anchor(
        &mut self,
        height: Height,
        tree: Arc<orchard::tree::NoteCommitmentTree>,
    ) {
        let prev_tree = (!height.is_min())
            .then(|| self.orchard_tree(height.previous().expect("prev height").into()))
            .flatten();

        // Deref once to `ChainInner` so the disjoint field borrows below can be split.
        let inner: &mut ChainInner = self;
        Self::add_note_commitment_tree_and_anchor(
            "orchard",
            &mut inner.orchard_trees_by_height,
            &mut inner.orchard_anchors_by_height,
            &mut inner.orchard_anchors,
            height,
            tree,
            prev_tree,
        );
    }

    /// Removes the Orchard tree and anchor indexes at `height`.
    ///
    /// `height` can be at two different [`RevertPosition`]s in the chain:
    ///
    /// - a tip block above a chain fork—only the tree and anchor at that height are removed, or
    /// - a root block—all trees and anchors at and below that height are removed, including
    ///   temporary finalized tip trees.
    ///
    ///   # Panics
    ///
    ///  - If the anchor being removed is not present.
    ///  - If there is no tree at `height`.
    fn remove_orchard_tree_and_anchor(&mut self, position: RevertPosition, height: Height) {
        // Cache the highest (rightmost) tree before its removal, to restore the invariant below.
        let highest_removed_tree = (position == RevertPosition::Root)
            .then(|| self.orchard_tree(height.into()))
            .flatten();
        let non_finalized_tip_height = (!self.is_empty()).then(|| self.non_finalized_tip_height());

        let inner: &mut ChainInner = self;
        Self::remove_note_commitment_tree_and_anchor(
            "orchard",
            &mut inner.orchard_trees_by_height,
            &mut inner.orchard_anchors_by_height,
            &mut inner.orchard_anchors,
            position,
            height,
            highest_removed_tree,
            non_finalized_tip_height,
        );
    }

    /// Shared implementation of `add_{orchard,ironwood}_tree_and_anchor`.
    ///
    /// Ironwood reuses the Orchard note commitment tree and root types, so the two pools index into
    /// identically-typed maps; only the target fields and the `pool` log/panic label differ.
    /// `prev_tree` is the tree at the previous height (`None` at the minimum height).
    fn add_note_commitment_tree_and_anchor(
        pool: &'static str,
        trees_by_height: &mut BTreeMap<Height, Arc<orchard::tree::NoteCommitmentTree>>,
        anchors_by_height: &mut BTreeMap<Height, orchard::tree::Root>,
        anchors: &mut MultiSet<orchard::tree::Root>,
        height: Height,
        tree: Arc<orchard::tree::NoteCommitmentTree>,
        prev_tree: Option<Arc<orchard::tree::NoteCommitmentTree>>,
    ) {
        // Having updated all the note commitment trees and nullifier sets in this block, the roots
        // of the note commitment trees as of the last transaction are the anchor treestates of this
        // block. Use the previously cached root which was calculated in parallel.
        let anchor = tree.root();
        trace!(?height, ?anchor, pool, "adding note commitment tree");

        // Add the new tree only if it differs from the previous one, or there's no previous tree.
        if height.is_min() || prev_tree.is_none_or(|prev_tree| prev_tree != tree) {
            assert_eq!(
                trees_by_height.insert(height, tree),
                None,
                "incorrect overwrite of {pool} tree: trees must be reverted then inserted",
            );
        }

        // Store the root.
        assert_eq!(
            anchors_by_height.insert(height, anchor),
            None,
            "incorrect overwrite of {pool} anchor: anchors must be reverted then inserted",
        );

        // Multiple inserts are expected here,
        // because the anchors only change if a block has shielded transactions.
        anchors.insert(anchor);
    }

    /// Shared implementation of `remove_{orchard,ironwood}_tree_and_anchor`.
    ///
    /// `highest_removed_tree` is the tree at `height` cached before removal (only needed for
    /// [`RevertPosition::Root`]); `non_finalized_tip_height` is `None` when the chain is empty.
    #[allow(clippy::too_many_arguments)]
    fn remove_note_commitment_tree_and_anchor(
        pool: &'static str,
        trees_by_height: &mut BTreeMap<Height, Arc<orchard::tree::NoteCommitmentTree>>,
        anchors_by_height: &mut BTreeMap<Height, orchard::tree::Root>,
        anchors: &mut MultiSet<orchard::tree::Root>,
        position: RevertPosition,
        height: Height,
        highest_removed_tree: Option<Arc<orchard::tree::NoteCommitmentTree>>,
        non_finalized_tip_height: Option<Height>,
    ) {
        let removed_heights: Vec<Height> = if position == RevertPosition::Root {
            // Remove all trees and anchors at or below the removed block.
            // This makes sure the temporary trees from finalized tip forks are removed.
            anchors_by_height
                .keys()
                .cloned()
                .filter(|index_height| *index_height <= height)
                .collect()
        } else {
            // Just remove the reverted tip trees and anchors.
            vec![height]
        };

        for height in &removed_heights {
            let anchor = anchors_by_height.remove(height).unwrap_or_else(|| {
                panic!("{pool} anchor must be present if block was added to chain")
            });

            trees_by_height.remove(height);

            trace!(
                ?height,
                ?position,
                ?anchor,
                pool,
                "removing note commitment tree"
            );

            // Multiple removals are expected here,
            // because the anchors only change if a block has shielded transactions.
            assert!(
                anchors.remove(&anchor),
                "{pool} anchor must be present if block was added to chain"
            );
        }

        // # Invariant
        //
        // The height following after the removed heights in a non-empty non-finalized state must
        // always have its tree.
        //
        // The loop above can violate the invariant, and if `position` is [`RevertPosition::Root`],
        // it will always violate the invariant. We restore the invariant by storing the highest
        // (rightmost) removed tree just above `height` if there is no tree at that height.
        if let Some(non_finalized_tip_height) = non_finalized_tip_height {
            if height < non_finalized_tip_height {
                let next_height = height
                    .next()
                    .expect("Zebra should never reach the max height in normal operation.");

                trees_by_height.entry(next_height).or_insert_with(|| {
                    highest_removed_tree.expect("There should be a cached removed tree.")
                });
            }
        }
    }

    // Ironwood note commitment tree methods (NU6.3).
    //
    // Ironwood reuses the Orchard note commitment tree type, but maintains its own tree/anchor/
    // subtree indexes. These mirror the Orchard methods above.

    /// Returns the Ironwood note commitment tree of the tip of this [`Chain`].
    ///
    /// # Panics
    ///
    /// If this chain has no ironwood trees. (This should be impossible.)
    pub fn ironwood_note_commitment_tree_for_tip(&self) -> Arc<orchard::tree::NoteCommitmentTree> {
        self.ironwood_trees_by_height
            .last_key_value()
            .expect("only called while ironwood_trees_by_height is populated")
            .1
            .clone()
    }

    /// Returns the Ironwood [`NoteCommitmentTree`](orchard::tree::NoteCommitmentTree) specified by
    /// a [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn ironwood_tree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<Arc<orchard::tree::NoteCommitmentTree>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.ironwood_trees_by_height
            .range(..=height)
            .next_back()
            .map(|(_height, tree)| tree.clone())
    }

    /// Returns the Ironwood [`NoteCommitmentSubtree`] that was completed at a block with
    /// [`HashOrHeight`], if it exists in the non-finalized [`Chain`].
    pub fn ironwood_subtree(
        &self,
        hash_or_height: HashOrHeight,
    ) -> Option<NoteCommitmentSubtree<orchard::tree::Node>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.ironwood_subtrees
            .iter()
            .find(|(_index, subtree)| subtree.end_height == height)
            .map(|(index, subtree)| subtree.with_index(*index))
    }

    /// Returns a list of Ironwood [`NoteCommitmentSubtree`]s in the provided range.
    pub fn ironwood_subtrees_in_range(
        &self,
        range: impl std::ops::RangeBounds<NoteCommitmentSubtreeIndex>,
    ) -> BTreeMap<NoteCommitmentSubtreeIndex, NoteCommitmentSubtreeData<orchard::tree::Node>> {
        self.ironwood_subtrees
            .range(range)
            .map(|(index, subtree)| (*index, *subtree))
            .collect()
    }

    /// Returns the Ironwood [`NoteCommitmentSubtree`] if it was completed at the tip height.
    pub fn ironwood_subtree_for_tip(&self) -> Option<NoteCommitmentSubtree<orchard::tree::Node>> {
        if !self.is_empty() {
            let tip = self.non_finalized_tip_height();
            self.ironwood_subtree(tip.into())
        } else {
            None
        }
    }

    /// Adds the Ironwood `tree` to the tree and anchor indexes at `height`.
    ///
    /// See [`Chain::add_orchard_tree_and_anchor`] for the height semantics and invariants.
    fn add_ironwood_tree_and_anchor(
        &mut self,
        height: Height,
        tree: Arc<orchard::tree::NoteCommitmentTree>,
    ) {
        let prev_tree = (!height.is_min())
            .then(|| self.ironwood_tree(height.previous().expect("prev height").into()))
            .flatten();

        let inner: &mut ChainInner = self;
        Self::add_note_commitment_tree_and_anchor(
            "ironwood",
            &mut inner.ironwood_trees_by_height,
            &mut inner.ironwood_anchors_by_height,
            &mut inner.ironwood_anchors,
            height,
            tree,
            prev_tree,
        );
    }

    /// Removes the Ironwood tree and anchor indexes at `height`.
    ///
    /// See [`Chain::remove_orchard_tree_and_anchor`] for the revert-position semantics and invariants.
    fn remove_ironwood_tree_and_anchor(&mut self, position: RevertPosition, height: Height) {
        let highest_removed_tree = (position == RevertPosition::Root)
            .then(|| self.ironwood_tree(height.into()))
            .flatten();
        let non_finalized_tip_height = (!self.is_empty()).then(|| self.non_finalized_tip_height());

        let inner: &mut ChainInner = self;
        Self::remove_note_commitment_tree_and_anchor(
            "ironwood",
            &mut inner.ironwood_trees_by_height,
            &mut inner.ironwood_anchors_by_height,
            &mut inner.ironwood_anchors,
            position,
            height,
            highest_removed_tree,
            non_finalized_tip_height,
        );
    }

    /// Returns the History tree of the tip of this [`Chain`],
    /// including all finalized blocks, and the non-finalized blocks below the chain tip.
    ///
    /// If the chain is empty, instead returns the tree of the finalized tip,
    /// which was supplied in [`Chain::new()`]
    ///
    /// # Panics
    ///
    /// If this chain has no history trees. (This should be impossible.)
    pub fn history_block_commitment_tree(&self) -> Arc<HistoryTree> {
        self.history_trees_by_height
            .last_key_value()
            .expect("only called while history_trees_by_height is populated")
            .1
            .clone()
    }

    /// Returns the [`HistoryTree`] specified by a [`HashOrHeight`], if it
    /// exists in the non-finalized [`Chain`].
    pub fn history_tree(&self, hash_or_height: HashOrHeight) -> Option<Arc<HistoryTree>> {
        let height =
            hash_or_height.height_or_else(|hash| self.height_by_hash.get(&hash).cloned())?;

        self.history_trees_by_height.get(&height).cloned()
    }

    /// Add the History `tree` to the history tree index at `height`.
    ///
    /// `height` can be either:
    /// - the height of a new block that has just been added to the chain tip, or
    /// - the finalized tip height: the height of the parent of the first block of a new chain.
    fn add_history_tree(&mut self, height: Height, tree: Arc<HistoryTree>) {
        // The history tree commits to all the blocks before this block.
        //
        // Use the previously cached root which was calculated in parallel.
        trace!(?height, "adding history tree");

        assert_eq!(
            self.history_trees_by_height.insert(height, tree),
            None,
            "incorrect overwrite of history tree: trees must be reverted then inserted",
        );
    }

    /// Remove the History tree index at `height`.
    ///
    /// `height` can be at two different [`RevertPosition`]s in the chain:
    /// - a tip block above a chain fork: only that height is removed, or
    /// - a root block: all trees below that height are removed,
    ///   including temporary finalized tip trees.
    fn remove_history_tree(&mut self, position: RevertPosition, height: Height) {
        trace!(?height, ?position, "removing history tree");

        if position == RevertPosition::Root {
            // Remove all trees at or below the reverted root block.
            // This makes sure the temporary trees from finalized tip forks are removed.
            self.history_trees_by_height
                .retain(|index_height, _tree| *index_height > height);
        } else {
            // Just remove the reverted tip tree.
            self.history_trees_by_height
                .remove(&height)
                .expect("History tree must be present if block was added to chain");
        }
    }

    fn treestate(&self, hash_or_height: HashOrHeight) -> Option<Treestate> {
        let sprout_tree = self.sprout_tree(hash_or_height)?;
        let sapling_tree = self.sapling_tree(hash_or_height)?;
        let orchard_tree = self.orchard_tree(hash_or_height)?;
        let ironwood_tree = self.ironwood_tree(hash_or_height)?;
        let history_tree = self.history_tree(hash_or_height)?;
        let sapling_subtree = self.sapling_subtree(hash_or_height);
        let orchard_subtree = self.orchard_subtree(hash_or_height);
        let ironwood_subtree = self.ironwood_subtree(hash_or_height);

        Some(Treestate::new(
            NoteCommitmentTrees {
                sprout: sprout_tree,
                sapling: sapling_tree,
                sapling_subtree,
                orchard: orchard_tree,
                orchard_subtree,
                ironwood: ironwood_tree,
                ironwood_subtree,
            },
            history_tree,
            self.block(hash_or_height)?.pointer_history.clone(),
        ))
    }

    /// Returns the block hash of the tip block.
    pub fn non_finalized_tip_hash(&self) -> block::Hash {
        self.blocks
            .values()
            .next_back()
            .expect("only called while blocks is populated")
            .hash
    }

    /// Returns the non-finalized root block hash and height.
    #[allow(dead_code)]
    pub fn non_finalized_root(&self) -> (block::Hash, block::Height) {
        (
            self.non_finalized_root_hash(),
            self.non_finalized_root_height(),
        )
    }

    /// Returns the block hash of the non-finalized root block.
    pub fn non_finalized_root_hash(&self) -> block::Hash {
        self.blocks
            .values()
            .next()
            .expect("only called while blocks is populated")
            .hash
    }

    /// Returns the block hash of the `n`th block from the non-finalized root.
    ///
    /// This is the block at `non_finalized_root_height() + n`.
    #[allow(dead_code)]
    pub fn non_finalized_nth_hash(&self, n: usize) -> Option<block::Hash> {
        self.blocks.values().nth(n).map(|block| block.hash)
    }

    /// Remove the highest height block of the non-finalized portion of a chain.
    fn pop_tip(&mut self) {
        let block_height = self.non_finalized_tip_height();

        let block = self
            .blocks
            .remove(&block_height)
            .expect("only called while blocks is populated");
        self.index_entries_by_height.remove(&block_height);

        // If the popped block completed a Sapling or Orchard subtree, remove the corresponding
        // subtree from this chain too. Subtrees are inserted by `push` keyed by the highest subtree
        // index, so the last entry's `end_height` matches the popped block iff a subtree was
        // completed at that height.
        if self
            .sapling_subtrees
            .last_key_value()
            .is_some_and(|(_, subtree)| subtree.end_height == block_height)
        {
            self.sapling_subtrees.pop_last();
        }
        if self
            .orchard_subtrees
            .last_key_value()
            .is_some_and(|(_, subtree)| subtree.end_height == block_height)
        {
            self.orchard_subtrees.pop_last();
        }
        if self
            .ironwood_subtrees
            .last_key_value()
            .is_some_and(|(_, subtree)| subtree.end_height == block_height)
        {
            self.ironwood_subtrees.pop_last();
        }

        assert!(
            !self.blocks.is_empty(),
            "Non-finalized chains must have at least one block to be valid"
        );

        self.revert_chain_with(block.as_ref(), RevertPosition::Tip);
    }

    /// Return the non-finalized tip height for this chain.
    ///
    /// # Panics
    ///
    /// Panics if called while the chain is empty,
    /// or while the chain is updating its internal state with the first block.
    pub fn non_finalized_tip_height(&self) -> block::Height {
        self.max_block_height()
            .expect("only called while blocks is populated")
    }

    /// Return the non-finalized tip height for this chain,
    /// or `None` if `self.blocks` is empty.
    fn max_block_height(&self) -> Option<block::Height> {
        self.blocks.keys().next_back().cloned()
    }

    /// Return the non-finalized tip block for this chain,
    /// or `None` if `self.blocks` is empty.
    pub fn tip_block(&self) -> Option<&ContextuallyVerifiedBlock> {
        self.blocks.values().next_back().map(Arc::as_ref)
    }

    /// Returns true if the non-finalized part of this chain is empty.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Returns the non-finalized length of this chain.
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Returns the number of blocks, transactions, transparent outputs and spends, and
    /// nullifiers in this chain.
    pub(crate) fn index_entry_count(&self) -> usize {
        self.blocks
            .values()
            .map(|block| self.block_index_entry_count(block))
            .sum()
    }

    /// Returns the index entries that `block` adds to this chain, counting the block itself.
    ///
    /// Chains that contain the same block share these entries.
    pub(crate) fn block_index_entry_count(&self, block: &ContextuallyVerifiedBlock) -> usize {
        1 + block.new_outputs.len()
            + self
                .index_entries_by_height
                .get(&block.height)
                .copied()
                .unwrap_or_default()
    }

    /// Records that this chain is about to remove the transaction, spend, and nullifier entries
    /// of the block at `height` separately from other chains.
    pub(crate) fn detach_index_entries_at(&mut self, height: Height) {
        let entries = self
            .index_entries_by_height
            .get(&height)
            .copied()
            .unwrap_or_default();
        *self
            .detached_index_entries
            .entry(self.non_finalized_tip_height())
            .or_default() += entries;
        self.index_removals_since_rebuild += entries;
    }

    /// Returns an estimate of the transaction, spend, and nullifier entries this chain doesn't
    /// share with other chains.
    ///
    /// A chain can't hold more unshared entries than it has.
    pub(crate) fn detached_index_entry_count(&self) -> usize {
        self.detached_index_entries
            .values()
            .sum::<usize>()
            .min(self.shared_map_entry_count())
    }

    /// Returns the height of the highest block that this chain and `other` share, if they share
    /// their root block.
    fn common_tip_height(&self, other: &Chain) -> Option<Height> {
        self.blocks
            .iter()
            .zip(other.blocks.iter())
            .take_while(|((height, block), (other_height, other_block))| {
                height == other_height && block.hash == other_block.hash
            })
            .last()
            .map(|((height, _), _)| *height)
    }

    /// Returns the transaction, spend, and nullifier entries in the blocks above `height`.
    fn index_entries_above(&self, height: Height) -> usize {
        self.index_entries_by_height
            .range((Bound::Excluded(height), Bound::Unbounded))
            .map(|(_, entries)| entries)
            .sum()
    }

    /// Returns the transaction, spend, and nullifier entries in the blocks that this chain and
    /// `other` don't share, or `None` if they don't share their root block.
    pub(crate) fn divergent_index_entries(&self, other: &Chain) -> Option<usize> {
        let common_tip = self.common_tip_height(other)?;
        Some(self.index_entries_above(common_tip) + other.index_entries_above(common_tip))
    }

    /// Rebuilds this chain's transaction, spend, and nullifier maps from `other`'s, so they share
    /// the entries of the blocks the chains have in common.
    ///
    /// The maps keep the same contents. Does nothing if the chains don't share their root block.
    pub(crate) fn share_indexes_with(&mut self, other: &Chain) {
        let Some(common_tip) = self.common_tip_height(other) else {
            return;
        };
        let above = (Bound::Excluded(common_tip), Bound::Unbounded);
        let other_blocks: Vec<_> = other.blocks.range(above).map(|(_, block)| block).collect();
        let own_blocks: Vec<_> = self.blocks.range(above).map(|(_, block)| block).collect();
        let transactions = |blocks: &[&Arc<ContextuallyVerifiedBlock>]| -> Vec<Arc<Transaction>> {
            blocks
                .iter()
                .flat_map(|block| block.block.transactions.iter().cloned())
                .collect()
        };
        let (other_transactions, own_transactions) =
            (transactions(&other_blocks), transactions(&own_blocks));

        let tx_loc_by_hash = rebase_map(
            &other.tx_loc_by_hash,
            &self.tx_loc_by_hash,
            other_blocks
                .iter()
                .flat_map(|block| block.transaction_hashes.iter().copied()),
            own_blocks
                .iter()
                .flat_map(|block| block.transaction_hashes.iter().copied()),
        );
        let spent_utxos = rebase_map(
            &other.spent_utxos,
            &self.spent_utxos,
            other_transactions
                .iter()
                .flat_map(|tx| tx.spent_outpoints()),
            own_transactions.iter().flat_map(|tx| tx.spent_outpoints()),
        );
        let sprout_nullifiers = rebase_map(
            &other.sprout_nullifiers,
            &self.sprout_nullifiers,
            other_transactions
                .iter()
                .flat_map(|tx| tx.sprout_nullifiers()),
            own_transactions
                .iter()
                .flat_map(|tx| tx.sprout_nullifiers()),
        );
        let sapling_nullifiers = rebase_map(
            &other.sapling_nullifiers,
            &self.sapling_nullifiers,
            other_transactions
                .iter()
                .flat_map(|tx| tx.sapling_nullifiers()),
            own_transactions
                .iter()
                .flat_map(|tx| tx.sapling_nullifiers()),
        );
        let orchard_nullifiers = rebase_map(
            &other.orchard_nullifiers,
            &self.orchard_nullifiers,
            other_transactions
                .iter()
                .flat_map(|tx| tx.orchard_nullifiers()),
            own_transactions
                .iter()
                .flat_map(|tx| tx.orchard_nullifiers()),
        );
        let ironwood_nullifiers = rebase_map(
            &other.ironwood_nullifiers,
            &self.ironwood_nullifiers,
            other_transactions
                .iter()
                .flat_map(|tx| tx.ironwood_nullifiers()),
            own_transactions
                .iter()
                .flat_map(|tx| tx.ironwood_nullifiers()),
        );

        self.tx_loc_by_hash = tx_loc_by_hash;
        self.spent_utxos = spent_utxos;
        self.sprout_nullifiers = sprout_nullifiers;
        self.sapling_nullifiers = sapling_nullifiers;
        self.orchard_nullifiers = orchard_nullifiers;
        self.ironwood_nullifiers = ironwood_nullifiers;

        // The installed maps keep the copies `other` detached even if `other` is evicted, so this
        // chain counts them too. Removing `other`'s blocks also copied the paths to their
        // entries, and this chain's own entries above the common tip are now only in its maps.
        // Other chains that contain those blocks may hold their own copies, so they are counted
        // for each chain.
        let tip_height = self
            .non_finalized_tip_height()
            .max(other.non_finalized_tip_height());
        self.detached_index_entries = other.detached_index_entries.clone();
        *self.detached_index_entries.entry(tip_height).or_default() +=
            other.index_entries_above(common_tip) + self.index_entries_above(common_tip);
        self.index_removals_since_rebuild = 0;
    }

    /// Returns the number of entries in the transaction, spend, and nullifier indexes.
    fn shared_map_entry_count(&self) -> usize {
        self.tx_loc_by_hash.len()
            + self.spent_utxos.len()
            + self.sprout_nullifiers.len()
            + self.sapling_nullifiers.len()
            + self.orchard_nullifiers.len()
            + self.ironwood_nullifiers.len()
    }

    /// Returns the unspent transaction outputs (UTXOs) in this non-finalized chain.
    ///
    /// Callers should also check the finalized state for available UTXOs.
    /// If UTXOs remain unspent when a block is finalized, they are stored in the finalized state,
    /// and removed from the relevant chain(s).
    #[cfg(test)]
    pub fn unspent_utxos(&self) -> HashMap<transparent::OutPoint, transparent::OrderedUtxo> {
        self.blocks
            .values()
            .flat_map(|block| block.new_outputs.iter())
            .filter(|(outpoint, _)| self.created_ordered_utxo(outpoint).is_some())
            .filter(|(outpoint, _)| !self.spent_utxos.contains_key(*outpoint))
            .map(|(outpoint, utxo)| (*outpoint, utxo.as_ref().clone()))
            .collect()
    }

    /// Returns the output created by this chain at `outpoint`, including outputs that this chain
    /// already spends.
    ///
    /// Outputs stay in the block that created them, which every chain containing the block
    /// shares, so the chain doesn't keep its own copy of each output.
    pub(crate) fn created_ordered_utxo(
        &self,
        outpoint: &transparent::OutPoint,
    ) -> Option<&Arc<transparent::OrderedUtxo>> {
        let location = self.tx_loc_by_hash.get(&outpoint.hash)?;
        let block = self.blocks.get(&location.height)?;

        // `new_outputs` can also contain unrelated outputs, which are ignored. Post-quantum
        // outputs follow the legacy outputs.
        let output_count = block.block.transactions[location.index.as_usize()]
            .transparent_bundle()
            .map_or(0, |bundle| bundle.vout().len() + bundle.pq_outputs().len());
        if usize::try_from(outpoint.index).ok()? >= output_count {
            return None;
        }

        block.new_outputs.get(outpoint)
    }

    /// Returns the [`transparent::Utxo`] pointed to by the given
    /// [`transparent::OutPoint`] if it was created by this chain.
    ///
    /// UTXOs are returned regardless of whether they have been spent.
    pub fn created_utxo(&self, outpoint: &transparent::OutPoint) -> Option<transparent::Utxo> {
        self.created_ordered_utxo(outpoint)
            .map(|utxo| utxo.utxo.clone())
    }

    /// Returns the [`Hash`](transaction::Hash) of the transaction that spent an output at
    /// the provided [`transparent::OutPoint`] or revealed the provided nullifier, if it exists
    /// and is spent or revealed by this chain.
    #[cfg(feature = "indexer")]
    pub fn spending_transaction_hash(&self, spend: &Spend) -> Option<transaction::Hash> {
        match spend {
            Spend::OutPoint(outpoint) => self.spent_utxos.get(outpoint),
            Spend::Sprout(nullifier) => self.sprout_nullifiers.get(nullifier),
            Spend::Sapling(nullifier) => self.sapling_nullifiers.get(nullifier),
            Spend::Orchard(nullifier) => self.orchard_nullifiers.get(nullifier),
            Spend::Ironwood(nullifier) => self.ironwood_nullifiers.get(nullifier),
        }
        .cloned()
    }

    // Address and PQ key index queries

    /// Returns the transparent transfers of `keys` in the blocks of this chain at `heights`, in
    /// chain order. The keys are addresses or PQ locks.
    fn transfers<'a, K: TransferKey>(
        &'a self,
        keys: &'a HashSet<K>,
        heights: impl RangeBounds<Height>,
    ) -> impl Iterator<Item = &'a AddressBlockTransfers> + 'a {
        self.transparent_transfers_by_height
            .range(heights)
            .flat_map(move |(_height, transfers)| transfers.for_keys(keys))
    }

    /// Returns a tuple of the transparent balance change and the total received funds for
    /// `addresses` in this non-finalized chain.
    ///
    /// If the balance doesn't change for any of the addresses, returns zero.
    ///
    /// # Correctness
    ///
    /// Callers should apply this balance change to the finalized state balance for `addresses`.
    ///
    /// The total balance will only be correct if this partial chain matches the finalized state.
    /// Specifically, the root of this partial chain must be a child block of the finalized tip.
    pub fn partial_transparent_balance_change(
        &self,
        addresses: &HashSet<transparent::Address>,
    ) -> (Amount<NegativeAllowed>, u64) {
        self.partial_transparent_balance_change_from(addresses, self.non_finalized_root_height())
    }

    /// Returns the transparent balance change and the total received funds for `addresses` in
    /// the blocks of this chain at `min_height` and above.
    ///
    /// Readers use this when the finalized state already contains the blocks below `min_height`,
    /// so they are counted once.
    pub(crate) fn partial_transparent_balance_change_from(
        &self,
        addresses: &HashSet<transparent::Address>,
        min_height: Height,
    ) -> (Amount<NegativeAllowed>, u64) {
        self.balance_change_from(addresses, min_height)
    }

    /// Returns the balance change and the total received funds for the PQ coins locked to `keys`
    /// in the blocks of this chain at `min_height` and above.
    ///
    /// # Correctness
    ///
    /// Callers should apply this change to the finalized balance of `keys`, under the same
    /// conditions as [`Self::partial_transparent_balance_change_from`].
    pub(crate) fn partial_pq_balance_change_from(
        &self,
        keys: &HashSet<transparent::PqLock>,
        min_height: Height,
    ) -> (Amount<NegativeAllowed>, u64) {
        self.balance_change_from(keys, min_height)
    }

    /// Returns the balance change and the total received funds for `keys` in the blocks of this
    /// chain at `min_height` and above.
    fn balance_change_from<K: TransferKey>(
        &self,
        keys: &HashSet<K>,
        min_height: Height,
    ) -> (Amount<NegativeAllowed>, u64) {
        // Sum in i128, so partial sums can't overflow before the total is checked.
        let (balance, received) = self.transfers(keys, min_height..).fold(
            (0i128, 0u64),
            |(balance, received), transfers| {
                (
                    balance + i128::from(transfers.balance().zatoshis()),
                    // Saturate like the finalized path (#10556).
                    received.saturating_add(transfers.received()),
                )
            },
        );

        (
            Amount::try_from(balance).expect("unexpected amount overflow"),
            received,
        )
    }

    /// Returns the transparent UTXO changes for `addresses` in this non-finalized chain:
    /// - the UTXOs created by this chain in `query_height_range` that it doesn't spend,
    ///   at most `max_entries` of them, the first in chain order, and
    /// - the outputs this chain spends.
    ///
    /// If the UTXOs don't change for any of the addresses, returns empty lists.
    ///
    /// # Correctness
    ///
    /// Callers should apply these non-finalized UTXO changes to the finalized state UTXOs.
    ///
    /// The UTXOs will only be correct if the non-finalized chain matches or overlaps with
    /// the finalized state.
    ///
    /// Specifically, a block in the partial chain must be a child block of the finalized tip.
    /// (But the child block does not have to be the partial chain root.)
    ///
    /// Combining these UTXOs with finalized UTXOs, removing the spent outputs, and keeping the
    /// first `max_entries` gives the same result as using all the created UTXOs: the unspent
    /// UTXOs this method leaves out are all after the ones it returns.
    pub fn partial_transparent_utxo_changes(
        &self,
        addresses: &HashSet<transparent::Address>,
        query_height_range: &RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> (
        BTreeMap<OutputLocation, transparent::Output>,
        BTreeSet<OutputLocation>,
    ) {
        let (created_utxos, spent_utxos) =
            self.utxo_changes(addresses, query_height_range, max_entries);
        let created_utxos = created_utxos
            .into_iter()
            .map(|(out_loc, utxo)| (out_loc, utxo.utxo.output.clone()))
            .collect();

        (created_utxos, spent_utxos)
    }

    /// Returns the UTXO changes for the PQ coins locked to `keys` in this non-finalized chain:
    /// - the PQ coins created by this chain in `query_height_range` that it doesn't spend,
    ///   at most `max_entries` of them, the first in chain order, and
    /// - the PQ coins this chain spends.
    ///
    /// # Correctness
    ///
    /// Callers should apply these changes to the finalized state UTXOs, under the same
    /// conditions as [`Self::partial_transparent_utxo_changes`].
    pub fn partial_pq_utxo_changes(
        &self,
        keys: &HashSet<transparent::PqLock>,
        query_height_range: &RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> (
        BTreeMap<OutputLocation, transparent::PqOutput>,
        BTreeSet<OutputLocation>,
    ) {
        let (created_utxos, spent_utxos) = self.utxo_changes(keys, query_height_range, max_entries);
        let created_utxos = created_utxos
            .into_iter()
            .map(|(out_loc, utxo)| {
                let output = utxo
                    .utxo
                    .pq_output()
                    .expect("the PQ key index only holds PQ coins");
                (out_loc, output)
            })
            .collect();

        (created_utxos, spent_utxos)
    }

    /// Returns the UTXOs created by this chain for `keys` in `query_height_range` that it
    /// doesn't spend, at most `max_entries` of them, the first in chain order, and the outputs
    /// of `keys` this chain spends.
    fn utxo_changes<'a, K: TransferKey>(
        &'a self,
        keys: &'a HashSet<K>,
        query_height_range: &RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> (
        BTreeMap<OutputLocation, &'a Arc<transparent::OrderedUtxo>>,
        BTreeSet<OutputLocation>,
    ) {
        let spent_utxos: BTreeSet<OutputLocation> = self
            .transfers(keys, ..)
            .flat_map(|transfers| transfers.spent())
            .copied()
            .collect();

        // `BTreeMap::range` panics on a range that ends before it starts.
        if query_height_range.is_empty() {
            return (BTreeMap::new(), spent_utxos);
        }

        // Only keep the outputs that can be in the result, so the memory used by this query is
        // bounded by `max_entries`, not by the number of outputs the keys received.
        let mut created_utxos = BTreeMap::new();
        for transfers in self.transfers(keys, query_height_range.clone()) {
            for (out_loc, utxo) in transfers.created() {
                if !spent_utxos.contains(out_loc) {
                    insert_within_limit(&mut created_utxos, *out_loc, utxo, max_entries);
                }
            }
        }

        (created_utxos, spent_utxos)
    }

    /// Returns the number of UTXOs that `addresses` spend in this partial non-finalized chain.
    ///
    /// A limited finalized UTXO query has to over-fetch by this many entries, because any of
    /// the UTXOs it returns can turn out to be spent here.
    pub fn partial_transparent_spent_utxo_count(
        &self,
        addresses: &HashSet<transparent::Address>,
    ) -> usize {
        self.spent_utxo_count(addresses)
    }

    /// Returns the number of PQ coins locked to `keys` that this partial non-finalized chain
    /// spends. See [`Self::partial_transparent_spent_utxo_count`].
    pub fn partial_pq_spent_utxo_count(&self, keys: &HashSet<transparent::PqLock>) -> usize {
        self.spent_utxo_count(keys)
    }

    /// Returns the number of UTXOs of `keys` that this chain spends.
    fn spent_utxo_count<K: TransferKey>(&self, keys: &HashSet<K>) -> usize {
        self.transfers(keys, ..)
            .map(|transfers| transfers.spent().len())
            .sum()
    }

    /// Returns the [`transaction::Hash`]es used by `addresses` to receive or spend funds,
    /// in the non-finalized chain, filtered using the `query_height_range`,
    /// at most `max_entries` of them, the first in chain order.
    ///
    /// If none of the addresses receive or spend funds in this partial chain, returns an empty list.
    ///
    /// # Correctness
    ///
    /// Callers should combine these non-finalized transactions with the finalized state transactions.
    ///
    /// The transaction IDs will only be correct if the non-finalized chain matches or overlaps with
    /// the finalized state.
    ///
    /// Specifically, a block in the partial chain must be a child block of the finalized tip.
    /// (But the child block does not have to be the partial chain root.)
    ///
    /// This condition does not apply if there is only one address.
    /// Since address transactions are only appended by blocks,
    /// and the finalized state query reads them in order,
    /// it is impossible to get inconsistent transactions for a single address.
    pub fn partial_transparent_tx_ids(
        &self,
        addresses: &HashSet<transparent::Address>,
        query_height_range: RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> BTreeMap<TransactionLocation, transaction::Hash> {
        self.tx_ids(addresses, query_height_range, max_entries)
    }

    /// Returns the [`transaction::Hash`]es that send to or spend from the PQ coins locked to
    /// `keys` in this non-finalized chain, filtered using the `query_height_range`, at most
    /// `max_entries` of them, the first in chain order.
    ///
    /// # Correctness
    ///
    /// Callers should combine these transactions with the finalized state transactions, under
    /// the same conditions as [`Self::partial_transparent_tx_ids`].
    pub fn partial_pq_tx_ids(
        &self,
        keys: &HashSet<transparent::PqLock>,
        query_height_range: RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> BTreeMap<TransactionLocation, transaction::Hash> {
        self.tx_ids(keys, query_height_range, max_entries)
    }

    /// Returns the [`transaction::Hash`]es that send to or spend from `keys` in this chain,
    /// within `query_height_range`, at most `max_entries` of them, the first in chain order.
    fn tx_ids<K: TransferKey>(
        &self,
        keys: &HashSet<K>,
        query_height_range: RangeInclusive<Height>,
        max_entries: Option<usize>,
    ) -> BTreeMap<TransactionLocation, transaction::Hash> {
        // `BTreeMap::range` panics on a range that ends before it starts.
        if query_height_range.is_empty() {
            return BTreeMap::new();
        }

        // Keep the result bounded by `max_entries`, not by the number of transactions the
        // keys have in this chain.
        let mut tx_ids = BTreeMap::new();
        for transfers in self.transfers(keys, query_height_range) {
            for (tx_loc, tx_hash) in transfers.transactions() {
                insert_within_limit(&mut tx_ids, *tx_loc, *tx_hash, max_entries);
            }
        }

        tx_ids
    }

    /// Returns the tip's note commitment trees and subtrees, which a new block's trees extend.
    pub(crate) fn note_commitment_trees_for_tip(&self) -> NoteCommitmentTrees {
        NoteCommitmentTrees {
            sprout: self.sprout_note_commitment_tree_for_tip(),
            sapling: self.sapling_note_commitment_tree_for_tip(),
            sapling_subtree: self.sapling_subtree_for_tip(),
            orchard: self.orchard_note_commitment_tree_for_tip(),
            orchard_subtree: self.orchard_subtree_for_tip(),
            ironwood: self.ironwood_note_commitment_tree_for_tip(),
            ironwood_subtree: self.ironwood_subtree_for_tip(),
        }
    }

    /// Update the chain tip with the `contextually_valid` block,
    /// running note commitment tree updates in parallel with other updates.
    ///
    /// Used to implement `update_chain_tip_with::<ContextuallyVerifiedBlock>`.
    #[instrument(
        skip(self, contextually_valid),
        fields(height = ?contextually_valid.height, hash = %contextually_valid.hash)
    )]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with_block_parallel(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        let height = contextually_valid.height;

        // Prepare data for parallel execution
        let mut nct = self.note_commitment_trees_for_tip();

        let mut tree_result = None;
        let mut partial_result = None;

        // Run 4 tasks in parallel:
        // - sprout, sapling, and orchard tree updates and root calculations
        // - the rest of the Chain updates
        rayon::in_place_scope_fifo(|scope| {
            // Spawns a separate rayon task for each note commitment tree
            tree_result = Some(nct.update_trees_parallel(&contextually_valid.block.clone()));

            scope.spawn_fifo(|_scope| {
                partial_result =
                    Some(self.update_chain_tip_with_block_except_trees(contextually_valid));
            });
        });

        tree_result.expect("scope has already finished")?;
        partial_result.expect("scope has already finished")?;

        // Update the note commitment trees in the chain.
        self.add_sprout_tree_and_anchor(height, nct.sprout);
        self.add_sapling_tree_and_anchor(height, nct.sapling);
        self.add_orchard_tree_and_anchor(height, nct.orchard);
        self.add_ironwood_tree_and_anchor(height, nct.ironwood);

        if let Some(subtree) = nct.sapling_subtree {
            self.sapling_subtrees
                .insert(subtree.index, subtree.into_data());
        }
        if let Some(subtree) = nct.orchard_subtree {
            self.orchard_subtrees
                .insert(subtree.index, subtree.into_data());
        }
        if let Some(subtree) = nct.ironwood_subtree {
            self.ironwood_subtrees
                .insert(subtree.index, subtree.into_data());
        }

        let sapling_root = self.sapling_note_commitment_tree_for_tip().root();
        let orchard_root = self.orchard_note_commitment_tree_for_tip().root();
        let ironwood_root = self.ironwood_note_commitment_tree_for_tip().root();

        // TODO: update the history trees in a rayon thread, if they show up in CPU profiles
        let mut history_tree = self.history_block_commitment_tree();
        let history_tree_mut = Arc::make_mut(&mut history_tree);
        history_tree_mut
            .push(
                &self.network,
                contextually_valid.block.clone(),
                BlockCommitmentTreeRoots {
                    sapling: &sapling_root,
                    orchard: &orchard_root,
                    ironwood: &ironwood_root,
                },
            )
            .map_err(Arc::new)?;

        self.add_history_tree(height, history_tree);

        Ok(())
    }

    /// Process a bond from a staking action.
    ///
    /// Updates the chain's bond state based on the staking action kind:
    /// - Create: creates new bond
    /// - Unbond: looks up bond from self.bonds, updates status,
    ///   decreases staking_delegated pool, increases staking_undelegated pool
    /// - Withdraw: removes the bond from self.bonds
    fn update_chain_tip_with_bond(
        &mut self,
        staking_action: &zcash_primitives::transaction::StakingAction,
        transaction_hash: &transaction::Hash,
        transaction_location: disk_format::TransactionLocation,
    ) -> Result<(), ValidateContextError> {
        let chain_id = self.network().genesis_hash().0;
        let ChainInner { bonds, bond_reverts, staking_pool, hot_keys, hot_key_reverts, last_conversions, last_conversion_reverts, .. } = &mut self.inner;
        if let Some(certificate) = staking_action.hot_key_certificate() {
            // Unconditional: contextual validation has applied the version rule
            // (`check::check_hot_key_version`) to every block a chain is extended with.
            let identity = PubKeyID(certificate.identity());
            let previous = hot_keys.insert(identity, certificate.published());
            hot_key_reverts
                .last_mut()
                .expect("hot_key_reverts should have been initialized for this block")
                .push((identity, previous));
        }
        if staking_action.kind() == zcash_primitives::transaction::StakingActionKind::ConvertFinalizerReward {
            let finalizer = staking_action.target_finalizer(&chain_id);
            let previous = last_conversions.insert(finalizer, TxId::from(*transaction_hash));
            last_conversion_reverts
                .last_mut()
                .expect("last_conversion_reverts should have been initialized for this block")
                .push((finalizer, previous));
        }
        if let Some(bond_key) = staking_action.bond_key() {
            bond_reverts
                .last_mut()
                .expect("bond_reverts should have been initialized for this block")
                .push((bond_key, bonds.get(&bond_key).copied()));
        }
        crate::service::update_chain_tip_with_bond(
            bonds,
            staking_pool,
            &chain_id,
            staking_action,
            transaction_hash,
            transaction_location
        )
    }

    /// Undoes the tip block's staking actions on the bond records, last first: each bond key
    /// names again the bond its action found, or none. The staking pool and the value pools are
    /// restored whole by the caller.
    fn revert_bonds(&mut self) {
        let bond_reverts = self.bond_reverts.pop().expect("bond reverts must exist for tip block");
        for (bond_key, before) in bond_reverts.into_iter().rev() {
            match before {
                Some(before) => self.bonds.insert(bond_key, before),
                None => self.bonds.remove(&bond_key),
            };
        }
    }

    /// Opens the staking pool's record of the block being committed, if it is not open yet.
    fn open_staking_block(&mut self) {
        if !self.staking_block_open {
            self.inner.staking_pool.begin_block(usize::MAX);
            self.inner.staking_block_open = true;
        }
    }

    /// Used to implement `update_chain_tip_with::<ContextuallyVerifiedBlock>`.
    #[instrument(
        skip(self, contextually_valid),
        fields(height = ?contextually_valid.height, hash = %contextually_valid.hash)
    )]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with_block_except_trees(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        let (block, hash, height, transaction_hashes, chain_value_pool_change, pos_payout) = (
            contextually_valid.block.as_ref(),
            contextually_valid.hash,
            contextually_valid.height,
            &contextually_valid.transaction_hashes,
            &contextually_valid.chain_value_pool_change,
            contextually_valid.pos_payout,
        );

        // add hash to height_by_hash
        let prior_height = self.height_by_hash.insert(hash, height);
        assert!(
            prior_height.is_none(),
            "block heights must be unique within a single chain"
        );

        // add work to partial cumulative work
        let block_work = block
            .header
            .difficulty_threshold
            .to_work()
            .expect("work has already been validated");
        self.partial_cumulative_work += block_work;

        // Each log holds one entry per block, so a block that changes nothing pushes an empty one.
        self.open_staking_block();
        let parent_pools = self.chain_value_pools;
        self.value_pools_before.push(parent_pools);
        self.bond_reverts.push(Vec::new());
        self.bond_burns.push(Vec::new());
        self.hot_key_reverts.push(Vec::new());
        self.last_conversion_reverts.push(Vec::new());

        // for each transaction in block
        for (transaction_index, (transaction, transaction_hash)) in block
            .transactions
            .iter()
            .zip(transaction_hashes.iter().cloned())
            .enumerate()
        {
            // Shielded-data updates run before the transparent updates and
            // the `tx_loc_by_hash` insert so that a duplicate transaction
            // (same hash → same nullifiers) is rejected with a clean
            // `Duplicate{Sprout|Sapling|Orchard|Ironwood}Nullifier` error by
            // `add_to_non_finalized_chain_unique` before reaching the
            // defense-in-depth assertions on `tx_loc_by_hash` and
            // `spent_utxos` below.
            {
                #[cfg(not(feature = "indexer"))]
                let transaction_hash = ();

                // Sprout nullifiers
                let sprout_nfs: Vec<_> = transaction.sprout_nullifiers().collect();
                check::nullifier::add_to_non_finalized_chain_unique(
                    &mut self.sprout_nullifiers,
                    sprout_nfs,
                    transaction_hash,
                )?;

                // Sapling nullifiers
                let sapling_nfs: Vec<_> = transaction.sapling_nullifiers().collect();
                check::nullifier::add_to_non_finalized_chain_unique(
                    &mut self.sapling_nullifiers,
                    sapling_nfs,
                    transaction_hash,
                )?;

                // Orchard nullifiers
                let orchard_nfs: Vec<_> = transaction.orchard_nullifiers().collect();
                check::nullifier::add_to_non_finalized_chain_unique(
                    &mut self.orchard_nullifiers,
                    orchard_nfs,
                    transaction_hash,
                )?;

                // Ironwood nullifiers
                let ironwood_nfs: Vec<_> = transaction.ironwood_nullifiers().collect();
                check::nullifier::add_to_non_finalized_chain_unique(
                    &mut self.ironwood_nullifiers,
                    ironwood_nfs,
                    transaction_hash,
                )?;
            }

            // add key `transaction.hash` and value `(height, tx_index)` to `tx_loc_by_hash`
            let transaction_location = TransactionLocation::from_usize(height, transaction_index);
            let prior_pair = self
                .tx_loc_by_hash
                .insert(transaction_hash, transaction_location);
            assert_eq!(
                prior_pair, None,
                "transactions must be unique within a single chain"
            );

            // delete the utxos this consumed
            self.add_spent_outpoints(transaction, &transaction_hash);

            // process bonds if this transaction has a staking action
            if let Some(staking_action) = transaction.staking_action() {
                self.update_chain_tip_with_bond(
                    &staking_action,
                    &transaction_hash,
                    transaction_location,
                )?;
            }

        }

        // Index the block's address changes once, for every chain that will contain the block.
        let transfers = BlockTransparentTransfers::new(contextually_valid, &self.network);
        self.transparent_transfers_by_height
            .insert(height, Arc::new(transfers));

        // update the chain value pool balances
        let size = block.zcash_serialized_size();
        self.update_chain_tip_with(&(*chain_value_pool_change, height, size))?;

        // PoS issuance is paid by EVERY block (zero below the height at which BFT finality starts):
        // the staking pool shares it between bonds and finalizer banks.
        //
        // VARIABLE REWARD DISABLED. It paid only a block that advanced finality promptly, as
        // decided by the crosslink fat-pointer gate (`pos_payout`: cert changed vs the parent's,
        // carried no more than sigma + FINALITY_LIVENESS_ALLOWANCE above what it finalizes).
        //
        // The amount is the staking share the consensus check already withheld from the
        // coinbase (`pos_subsidy`).
        {
            crate::service::staking_trace::after_actions(self, hash, height);
            let _ = pos_payout; // variable reward disabled; see above
            let reward = if height.0 > 0 {
                crate::service::pos_block_reward(height, &self.network, parent_pools).map_err(|subsidy_error| {
                    ValidateContextError::InvalidSubsidy { subsidy_error: subsidy_error.into(), height, block_hash: hash }
                })?
            } else {
                0
            };
            network_trace::staking::record(|| format!("Issue {hash} {reward}"));
            // With nothing at stake the pool holds none of the reward, so settling the pools below
            // moves all of it to the NSM value balance.
            self.inner.staking_pool.pay(reward);
            // The chain stores the rows its journal names (`oldest_block_rows`), so it needs no
            // record of what changed, which would otherwise grow with every key ever touched.
            let _ = self.inner.staking_pool.take_changed();
            self.inner.staking_block_open = false;

            // The staking pools are what the staking pool holds for its holders, and what they
            // fall short of the value that entered them goes to the NSM value balance. A block
            // that would leave them holding more than entered is invalid: no block creates value.
            let accounted = with_pos_issuance(self.chain_value_pools, reward);
            let pools = settle_staking_value_pools(accounted, self.staking_pool.pool_values())
                .map_err(|excess| ValidateContextError::InvalidBond(format!("block {hash} at {height:?}: {excess}")))?;
            self.inner.chain_value_pools = pools;
            self.block_info_by_height.insert(height, BlockInfo::new(pools, size as u32));
            crate::service::staking_trace::after_rewards(self, hash);
        }

        // The validator set as of this block, taken once its bond state is final. `Chain` is the
        // only place that knows it for a block the finalized state does not hold yet.
        let stakes = self.staking_pool.stakes();
        if network_trace::roster::enabled() {
            // A finalizer's stake is its bonds and bank rounded once, which can exceed the sum of
            // their rounded values by under a zatoshi a bond. Each active bond is traced at its
            // value and the bank input carries the rest, so the inputs add up to the stake.
            let bonds: Vec<(PubKeyID, u64)> = self.bonds.iter()
                .filter(|(_, (_, status))| matches!(status, BondStatusInChain::Active))
                .map(|(key, (bond, _))| (bond.target_finalizer, self.staking_pool.value(*key)))
                .collect();
            let mut bonded = BTreeMap::<PubKeyID, u64>::new();
            for &(finalizer, value) in &bonds {
                *bonded.entry(finalizer).or_default() += value;
            }
            let banks = stakes.iter().map(|&(finalizer, stake)| {
                let rest = stake.checked_sub(bonded.get(&finalizer).copied().unwrap_or(0));
                (finalizer, rest.expect("a stake covers its bonds' values"))
            });
            crate::new_network::bft::trace_stake_inputs(hash, height, bonds.into_iter(), banks);
        }
        let stakes = crate::service::finalized_state::zebra_db::bond::aggregate_stakes(std::iter::empty(), stakes);
        let hot_keys = crate::service::finalized_state::zebra_db::bond::snapshot_hot_keys(
            &stakes,
            |finalizer| self.hot_keys.get(finalizer).cloned(),
            self.network.crosslink_parameters().active_roster_max_n,
        );
        self.aggregated_stakes.push(disk_format::AggregatedStakes(stakes, hot_keys));
        Ok(())
    }

    /// Holds the finalized state's hot key for every finalizer with shares, as a chain begun at the
    /// finalized tip must: its snapshot rows name the key of each one whose stake reads a zat. One
    /// whose stake reads 0 zats counts too, as rewards can grow it to a zat with no action naming
    /// the finalizer.
    pub(crate) fn hold_staked_hot_keys(&mut self, db: &crate::service::finalized_state::ZebraDb) {
        let staked: Vec<PubKeyID> = self.staking_pool.stakes().into_iter().map(|(finalizer, _stake)| finalizer).collect();
        self.hold_hot_keys(&staked, |identity| db.finalizer_hot_key(identity));
    }

    /// The identities `block`'s actions stake that this chain holds no hot key for.
    pub(crate) fn targets_without_hot_key(&self, block: &block::Block) -> Vec<PubKeyID> {
        let chain_id = self.network.genesis_hash().0;
        block
            .transactions
            .iter()
            .filter_map(|transaction| transaction.staking_action()?.target_finalizer_address())
            .map(|address| address.identity(&chain_id))
            .filter(|identity| !self.hot_keys.contains_key(identity))
            .collect()
    }

    /// Holds the hot key `hot_key_of` gives (the finalized state's) for each of `identities` this
    /// chain holds none for. `hot_keys` holds the keys its blocks published over those the
    /// finalized state held when they were taken in: validation reads a key from the finalized
    /// state when the chain holds none, but a snapshot row is built from the chain alone, so the
    /// chain holds the key of every identity a row may name.
    pub(crate) fn hold_hot_keys(&mut self, identities: &[PubKeyID], hot_key_of: impl Fn(&PubKeyID) -> Option<PublishedHotKey>) {
        for identity in identities {
            if !self.hot_keys.contains_key(identity) {
                if let Some(published) = hot_key_of(identity) {
                    self.inner.hot_keys.insert(*identity, published);
                }
            }
        }
    }

    // Lazy burn-set computation at activation: the chain's bond state at the end of
    // block `activation - 1` plus a read of the `slash_window` blocks, each block
    // from this chain or the finalized db. See `slash_burn_set` for why those two
    // sources are complete.
    pub fn slash_window_burns(&self, db: &crate::service::finalized_state::ZebraDb, finalizers: &[PubKeyID], activation: Height) -> BTreeSet<BondKey> {
        use crate::service::finalized_state::slashing::{slash_burn_set, slash_window};

        let slashed_finalizers: std::collections::BTreeSet<PubKeyID> = finalizers.iter().copied().collect();
        let slash_analysis_window = self.network().crosslink_parameters().staking.slash_analysis_window();
        let window_blocks = slash_window(activation, slash_analysis_window).map(|height| {
            self.block(crate::HashOrHeight::Height(height)).map(|cvb| cvb.block.clone())
                .or_else(|| db.block(crate::HashOrHeight::Height(height)).expect("finalized blocks are readable"))
                .expect("every height below activation is finalized or in this chain")
        });

        slash_burn_set(&self.network().genesis_hash().0, &self.inner.bonds, window_blocks, &slashed_finalizers, activation, slash_analysis_window)
    }

    // Burns before the activation block is pushed: the bonds in the slash window and the
    // slashed finalizers' reward banks. Returns what they held for `record_slash_burns` to
    // file under that block once it is pushed.
    ///
    /// The burns open the staking pool's record of the activation block, so reverting that block
    /// undoes them with it. The value they burn leaves the staking pools when the block settles
    /// them, for the NSM value balance.
    pub(crate) fn apply_slash_burns(&mut self, db: &crate::service::finalized_state::ZebraDb, finalizers: &[PubKeyID], activation: Height) -> SlashBurnReverts {
        let burn_set = self.slash_window_burns(db, finalizers, activation);
        self.burn(&burn_set, finalizers)
    }

    /// Burns the bonds of `burn_set` and empties the banks of `finalizers`, before the block
    /// being committed, in its staking pool record.
    pub(crate) fn burn(&mut self, burn_set: &BTreeSet<BondKey>, finalizers: &[PubKeyID]) -> SlashBurnReverts {
        self.open_staking_block();
        let bonds = crate::service::burn_bonds(&mut self.inner.bonds, burn_set);
        for (bond_key, _bond) in &bonds {
            self.inner.staking_pool.burn(*bond_key);
        }
        let mut banks = Vec::new();
        for finalizer in finalizers {
            if self.inner.staking_pool.burn_bank(*finalizer) != 0 {
                banks.push(*finalizer);
            }
        }
        SlashBurnReverts { bonds, banks }
    }

    /// Puts `zats` into `finalizer`'s bank from outside the chain, for a test.
    #[cfg(test)]
    pub(crate) fn seed_bank(&mut self, finalizer: PubKeyID, zats: u64) {
        self.inner.staking_pool.seed_bank(finalizer, zats);
    }

    /// Files the burned bonds of `reverts` under the activation block, which is the chain's tip,
    /// to put back if it is reverted.
    pub(crate) fn record_slash_burns(&mut self, reverts: SlashBurnReverts) {
        self.inner.bond_burns.last_mut().expect("the activation block was just pushed").extend(reverts.bonds);
    }
}

/// Returns `base` without the `removed` keys, and with the `added` keys and their values in `own`.
///
/// The result shares its other entries with `base`. In tests, it must equal `own`.
fn rebase_map<K, V>(
    base: &imbl::HashMap<K, V>,
    own: &imbl::HashMap<K, V>,
    removed: impl IntoIterator<Item = K>,
    added: impl IntoIterator<Item = K>,
) -> imbl::HashMap<K, V>
where
    K: Clone + Eq + std::hash::Hash + std::fmt::Debug,
    V: Clone + Eq + std::fmt::Debug,
{
    let mut rebased = base.clone();
    for key in removed {
        rebased.remove(&key);
    }
    for key in added {
        let value = own
            .get(&key)
            .expect("a chain indexes the entries of its own blocks")
            .clone();
        rebased.insert(key, value);
    }

    #[cfg(test)]
    assert_eq!(&rebased, own, "rebuilt maps keep their contents");

    rebased
}

/// Inserts `key` and `value` into `map`, then removes its last entry if it has more than
/// `limit` entries.
fn insert_within_limit<K: Ord, V>(
    map: &mut BTreeMap<K, V>,
    key: K,
    value: V,
    limit: Option<usize>,
) {
    map.insert(key, value);

    if limit.is_some_and(|limit| map.len() > limit) {
        map.pop_last();
    }
}

impl Deref for Chain {
    type Target = ChainInner;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for Chain {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

/// The revert position being performed on a chain.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RevertPosition {
    /// The chain root is being reverted via [`Chain::pop_root`], when a block
    /// is finalized.
    Root,

    /// The chain tip is being reverted via [`Chain::pop_tip`],
    /// when a chain is forked.
    Tip,
}

/// Helper trait to organize inverse operations done on the [`Chain`] type.
///
/// Used to overload update and revert methods, based on the type of the argument,
/// and the position of the removed block in the chain.
///
/// This trait was motivated by the length of the `push`, [`Chain::pop_root`],
/// and [`Chain::pop_tip`] functions, and fear that it would be easy to
/// introduce bugs when updating them, unless the code was reorganized to keep
/// related operations adjacent to each other.
pub(crate) trait UpdateWith<T> {
    /// When `T` is added to the chain tip,
    /// update [`Chain`] cumulative data members to add data that are derived from `T`.
    fn update_chain_tip_with(&mut self, _: &T) -> Result<(), ValidateContextError>;

    /// When `T` is removed from `position` in the chain,
    /// revert [`Chain`] cumulative data members to remove data that are derived from `T`.
    fn revert_chain_with(&mut self, _: &T, position: RevertPosition);
}

impl UpdateWith<ContextuallyVerifiedBlock> for Chain {
    #[instrument(
        skip(self, contextually_valid),
        fields(height = ?contextually_valid.height, hash = %contextually_valid.hash)
    )]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        self.update_chain_tip_with_block_parallel(contextually_valid)
    }

    #[instrument(
        skip(self, contextually_valid),
        fields(height = ?contextually_valid.height, hash = %contextually_valid.hash)
    )]
    fn revert_chain_with(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
        position: RevertPosition,
    ) {
        // Revert staking rewards FIRST, before reverting transactions
        if position == RevertPosition::Root {
            // Block being finalized - rewards already extracted by pop_root, nothing to do here
        } else {
            // The staking pool undoes the block's burns, actions and payout as one, and the value
            // pools go back to the parent's.
            self.inner.staking_pool.undo_block();
            self.inner.chain_value_pools = self.value_pools_before.pop().expect("pools must exist for tip block");
            self.aggregated_stakes.pop();

            // Revert hot keys - restore each one a certificate replaced, last first
            let hot_key_reverts = self.hot_key_reverts.pop().expect("hot key reverts must exist for tip block");
            for (identity, previous) in hot_key_reverts.into_iter().rev() {
                match previous {
                    Some(previous) => self.hot_keys.insert(identity, previous),
                    None => self.hot_keys.remove(&identity),
                };
            }

            // Revert last conversions - restore each one a conversion replaced, last first
            let last_conversion_reverts = self.last_conversion_reverts.pop().expect("last conversion reverts must exist for tip block");
            for (finalizer, previous) in last_conversion_reverts.into_iter().rev() {
                match previous {
                    Some(previous) => self.last_conversions.insert(finalizer, previous),
                    None => self.last_conversions.remove(&finalizer),
                };
            }
            self.revert_bonds();

            // Revert slash burns - put each burned bond back. The staking actions, undone above,
            // came after the burn, so a key one of them reused names no bond here.
            let burns = self.bond_burns.pop().expect("burns must exist for tip block");
            for (bond_key, bond) in burns {
                self.bonds.insert(bond_key, bond);
            }

        }

        let (block, hash, height, transaction_hashes, chain_value_pool_change) = (
            contextually_valid.block.as_ref(),
            contextually_valid.hash,
            contextually_valid.height,
            &contextually_valid.transaction_hashes,
            &contextually_valid.chain_value_pool_change,
        );

        // remove the blocks hash from `height_by_hash`
        assert!(
            self.height_by_hash.remove(&hash).is_some(),
            "hash must be present if block was added to chain"
        );

        // remove the block's address changes, which other chains may still share
        assert!(
            self.transparent_transfers_by_height
                .remove(&height)
                .is_some(),
            "address changes must be present if block was added to chain"
        );

        // TODO: move this to a Work or block header UpdateWith.revert...()?
        // remove work from partial_cumulative_work
        let block_work = block
            .header
            .difficulty_threshold
            .to_work()
            .expect("work has already been validated");
        self.partial_cumulative_work -= block_work;

        // for each transaction in block
        for (transaction, transaction_hash) in
            block.transactions.iter().zip(transaction_hashes.iter())
        {
            // reset the utxos this consumed
            self.remove_spent_outpoints(transaction);

            // TODO: move this to the history tree UpdateWith.revert...()?
            // remove `transaction.hash` from `tx_loc_by_hash`
            assert!(
                self.tx_loc_by_hash.remove(transaction_hash).is_some(),
                "transactions must be present if block was added to chain"
            );

            // remove the shielded nullifiers

            // Sprout nullifiers
            let sprout_nfs: Vec<_> = transaction.sprout_nullifiers().collect();
            check::nullifier::remove_from_non_finalized_chain(
                &mut self.sprout_nullifiers,
                sprout_nfs,
            );

            // Sapling nullifiers
            let sapling_nfs: Vec<_> = transaction.sapling_nullifiers().collect();
            check::nullifier::remove_from_non_finalized_chain(
                &mut self.sapling_nullifiers,
                sapling_nfs,
            );

            // Orchard nullifiers
            let orchard_nfs: Vec<_> = transaction.orchard_nullifiers().collect();
            check::nullifier::remove_from_non_finalized_chain(
                &mut self.orchard_nullifiers,
                orchard_nfs,
            );

            // Ironwood nullifiers
            let ironwood_nfs: Vec<_> = transaction.ironwood_nullifiers().collect();
            check::nullifier::remove_from_non_finalized_chain(
                &mut self.ironwood_nullifiers,
                ironwood_nfs,
            );
        }

        // TODO: move these to the shielded UpdateWith.revert...()?
        self.remove_sprout_tree_and_anchor(position, height);
        self.remove_sapling_tree_and_anchor(position, height);
        self.remove_orchard_tree_and_anchor(position, height);
        self.remove_ironwood_tree_and_anchor(position, height);

        // TODO: move this to the history tree UpdateWith.revert...()?
        self.remove_history_tree(position, height);

        // revert the chain value pool balances, if needed
        // note that size is 0 because it isn't need for reverting
        self.revert_chain_with(&(*chain_value_pool_change, height, 0), position);
    }
}

// Transparent inputs
impl Chain {
    /// Indexes the outpoints that `transaction`, with hash `spending_tx_hash`, spends.
    fn add_spent_outpoints(
        &mut self,
        transaction: &Transaction,
        spending_tx_hash: &transaction::Hash,
    ) {
        #[cfg(not(feature = "indexer"))]
        let _ = spending_tx_hash;

        for spent_outpoint in transaction.spent_outpoints() {
            #[cfg(feature = "indexer")]
            let insert_value = *spending_tx_hash;
            #[cfg(not(feature = "indexer"))]
            let insert_value = ();

            // Index the spent outpoint in the chain
            let was_spend_newly_inserted = self
                .spent_utxos
                .insert(spent_outpoint, insert_value)
                .is_none();
            assert!(
                was_spend_newly_inserted,
                "unexpected duplicate spent output: should be checked earlier"
            );
        }
    }

    /// Removes the outpoints that `transaction` spends from the index.
    fn remove_spent_outpoints(&mut self, transaction: &Transaction) {
        for spent_outpoint in transaction.spent_outpoints() {
            // Revert the spent outpoint in the chain
            let was_spent_outpoint_removed = self.spent_utxos.remove(&spent_outpoint).is_some();
            assert!(
                was_spent_outpoint_removed,
                "spent_utxos must be present if block was added to chain"
            );
        }
    }
}

impl UpdateWith<(ValueBalance<NegativeAllowed>, Height, usize)> for Chain {
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with(
        &mut self,
        (block_value_pool_change, height, size): &(ValueBalance<NegativeAllowed>, Height, usize),
    ) -> Result<(), ValidateContextError> {
        match self
            .chain_value_pools
            .add_chain_value_pool_change(*block_value_pool_change)
        {
            Ok(chain_value_pools) => {
                self.chain_value_pools = chain_value_pools;
                self.block_info_by_height
                    .insert(*height, BlockInfo::new(chain_value_pools, *size as u32));
            }
            Err(value_balance_error) => Err(ValidateContextError::AddValuePool {
                value_balance_error,
                chain_value_pools: Box::new(self.chain_value_pools),
                block_value_pool_change: Box::new(*block_value_pool_change),
                height: Some(*height),
            })?,
        };

        Ok(())
    }

    /// Forgets the block's value pools.
    ///
    /// The chain value pools themselves are restored by the block's own revert, to the parent's
    /// as `value_pools_before` saved them: a block's staking pools are settled from the staking
    /// pool, so they are not its value change applied to the parent's, and subtracting that
    /// change would not give the parent's back. Finalizing the root leaves them unchanged:
    /// [`ChainInner::chain_value_pools`] tracks the chain value pools for all finalized blocks,
    /// and the non-finalized blocks in this chain.
    fn revert_chain_with(
        &mut self,
        (_block_value_pool_change, height, _size): &(ValueBalance<NegativeAllowed>, Height, usize),
        _position: RevertPosition,
    ) {
        self.block_info_by_height.remove(height);
    }
}

impl PartialEq for Chain {
    /// A duplicate tip on the same work is the same chain. Only the owning
    /// non-finalized state knows which of two distinct tied tips arrived first.
    fn eq(&self, other: &Self) -> bool {
        self.partial_cumulative_work == other.partial_cumulative_work
            && self.tip_block().map(|b| b.hash) == other.tip_block().map(|b| b.hash)
    }
}

impl Eq for Chain {}

#[cfg(test)]
impl Chain {
    /// Inserts the supplied Sapling note commitment subtree into the chain.
    pub(crate) fn insert_sapling_subtree(
        &mut self,
        subtree: NoteCommitmentSubtree<sapling_crypto::Node>,
    ) {
        self.inner
            .sapling_subtrees
            .insert(subtree.index, subtree.into_data());
    }

    /// Inserts the supplied Orchard note commitment subtree into the chain.
    pub(crate) fn insert_orchard_subtree(
        &mut self,
        subtree: NoteCommitmentSubtree<orchard::tree::Node>,
    ) {
        self.inner
            .orchard_subtrees
            .insert(subtree.index, subtree.into_data());
    }
}

/// Fuzzes the staking value pools against the bonds and banks they back.
///
/// Each run seeds a chain with random bonds and banks, then pushes blocks, pops the tip and
/// finalizes the root at random. A block carries the random staking actions that
/// `check::bond::invalid_staking_actions` lets through, so the validator and the commit
/// path are checked against each other: a block the validator accepts must push cleanly.
#[cfg(test)]
mod staking_pool_fuzz {
    use rand::{seq::IndexedRandom, Rng, RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use zcash_primitives::{
        bft::{BondSalt, FinalizerAddress},
        transaction::{StakingAction, StakingActionKind},
    };
    use zebra_chain::{
        amount::DeferredPoolBalanceChange, block::Block, parameters::NetworkUpgrade,
        serialization::ZcashDeserializeInto, transaction::LockTime,
    };

    use super::*;
    use crate::{
        arbitrary::Prepare,
        request::FinalizedBlock,
        service::finalized_state::{DiskWriteBatch, FinalizedState},
        Config,
    };

    const LONG_RUNS: u32 = 2;
    const SHORT_RUNS: u32 = 150;

    #[derive(Debug, Default)]
    struct Seen {
        creates: u32,
        unbonds: u32,
        withdrawals: u32,
        withdrawals_of_bonds_created_in_run: u32,
        redelegates: u32,
        conversions: u32,
        rejected: u32,
        burned_bonds: u32,
        burned_banks: u32,
        popped_tips: u32,
        finalized_blocks: u32,
        blocks_burning_dust: u32,
        blocks_paying_nobody: u32,
        withdrawals_held_by_finality: u32,
    }

    /// A value up to `max`, with every bit length as likely as any other.
    fn log_uniform(rng: &mut ChaCha20Rng, max: u64) -> u64 {
        let bits = rng.random_range(0..=64 - max.leading_zeros());
        if bits == 0 {
            return 0;
        }
        rng.random_range(0..=(u64::MAX >> (64 - bits))).min(max)
    }

    fn random_key(rng: &mut ChaCha20Rng) -> BondKey {
        let mut key = [0u8; BondKey::BLINCS_KEY_BYTES];
        rng.fill_bytes(&mut key);
        BondKey::from_blincs(key)
    }

    fn zats(amount: u64) -> Amount<NonNegative> {
        Amount::try_from(amount).expect("the fuzzer keeps amounts below MAX_MONEY")
    }

    /// The template's coinbase at `height` on top of `parent`, followed by `staking`.
    fn block_at(template: &Block, height: Height, parent: block::Hash, staking: Vec<Arc<Transaction>>) -> Arc<Block> {
        let mut block = template.clone();
        let coinbase = Transaction::clone(&block.transactions.remove(0));
        let mut inputs = coinbase.inputs();
        match &mut inputs[0] {
            transparent::Input::Coinbase { height: coinbase_height, .. } => *coinbase_height = height,
            _ => panic!("the template's first transaction is its coinbase"),
        }
        let coinbase = Arc::new(coinbase.with_transparent_inputs(inputs));
        block.transactions = std::iter::once(coinbase).chain(staking).collect();
        Arc::make_mut(&mut block.header).previous_block_hash = parent;
        Arc::new(block)
    }

    /// The coins of `coins` that `block` spends.
    fn spent_coins(
        block: &Block,
        coins: &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
    ) -> HashMap<transparent::OutPoint, transparent::OrderedUtxo> {
        block
            .transactions
            .iter()
            .flat_map(|transaction| transaction.spent_outpoints())
            .map(|outpoint| (outpoint, coins[&outpoint].clone()))
            .collect()
    }

    /// The bonded, unbonded and finalizer reward totals the chain's bonds and banks are worth.
    fn backed_pools(chain: &Chain) -> (u64, u64, u64) {
        let (mut bonded, mut unbonded) = (0u64, 0u64);
        for (key, (bond, status)) in &chain.bonds {
            match status {
                BondStatusInChain::Active => bonded += chain.staking_pool.value(*key),
                BondStatusInChain::Unbonding { .. } => unbonded += u64::from(bond.amount),
            }
        }
        let banked = chain.staking_pool.stakes().into_iter().map(|(finalizer, _)| chain.staking_pool.bank(finalizer)).sum();
        (bonded, unbonded, banked)
    }

    /// Asserts the staking pools are what the chain's staking pool holds for its holders, and
    /// that each covers what its bonds or banks are worth.
    fn assert_pools_cover_holders(chain: &Chain, context: &str) {
        let values = chain.staking_pool.pool_values();
        let tracked = tracked_pools(&chain.chain_value_pools);
        assert_eq!(tracked, (values.delegated, values.unbonding, values.banks), "{context}: the pools are not the staking pool's");
        let backed = backed_pools(chain);
        assert!(
            tracked.0 >= backed.0 && tracked.1 == backed.1 && tracked.2 >= backed.2,
            "{context}: the (delegated, undelegated, finalizer rewards) pools {tracked:?} do not cover the bonds and banks {backed:?}",
        );
    }

    fn tracked_pools(pools: &ValueBalance<NonNegative>) -> (u64, u64, u64) {
        (
            u64::from(pools.staking_delegated_amount()),
            u64::from(pools.staking_undelegated_amount()),
            u64::from(pools.finalizer_rewards_amount()),
        )
    }

    /// The bonds in `status`, the one whose last action is oldest first.
    fn bonds_by_age(chain: &Chain, wanted: fn(&BondStatusInChain) -> bool) -> Vec<BondKey> {
        let mut bonds: Vec<(Height, BondKey)> = chain
            .bonds
            .iter()
            .filter(|(_, (_, status))| wanted(status))
            .map(|(key, (bond, status))| match status {
                BondStatusInChain::Unbonding { unbonded_at } => (unbonded_at.height, *key),
                _ => (bond.created_at.height, *key),
            })
            .collect();
        bonds.sort();
        bonds.into_iter().map(|(_, key)| key).collect()
    }

    /// Twenty finalizer addresses whose work stamp passes on `network`, ground once per test
    /// process: a stamp takes about a million hashes, too many to grind for every run.
    fn address_pool(network: &Network) -> &'static [FinalizerAddress] {
        static POOL: std::sync::OnceLock<Vec<FinalizerAddress>> = std::sync::OnceLock::new();
        POOL.get_or_init(|| {
            let chain_id = network.genesis_hash().0;
            (0..20u8)
                .map(|i| {
                    let cold_key_hash = [i; 32];
                    let (_, intent_secret) = zcash_primitives::bft::identity::grind_intent_secret(&[i; 32], &chain_id, &cold_key_hash);
                    FinalizerAddress { cold_key_hash, intent_secret }
                })
                .collect()
        })
    }

    /// Asserts that `chain`, its tip popped, is the chain `before` that block.
    fn assert_undone(chain: &Chain, before: &Chain, context: &str) {
        assert!(
            chain.eq_internal_state(before),
            "{context} did not restore the chain: bonds equal {}, staking pool equal {}, pools equal {}",
            chain.bonds == before.bonds,
            chain.staking_pool == before.staking_pool,
            chain.chain_value_pools == before.chain_value_pools,
        );
    }

    struct BlockContext<'a> {
        chain: &'a Chain,
        finalizers: &'a [FinalizerAddress],
        keys: Vec<BondKey>,
        active: Vec<BondKey>,
        unbonding: Vec<BondKey>,
    }

    /// One staking action: usually one the chain should accept, sometimes one with a wrong
    /// amount, key, finalizer or bond txid.
    fn candidate(rng: &mut ChaCha20Rng, block: &BlockContext, in_block_txids: &HashMap<BondKey, TxId>) -> StakingAction {
        let BlockContext { chain, finalizers, .. } = *block;
        let finalizer = |rng: &mut ChaCha20Rng| -> FinalizerAddress {
            let address = *finalizers.choose(rng).expect("every run has a finalizer");
            if rng.random_ratio(1, 25) {
                FinalizerAddress { intent_secret: [9; 16], ..address }
            } else {
                address
            }
        };
        // Leans towards the oldest bonds, the ones past the staking action delay.
        let pick = |rng: &mut ChaCha20Rng, preferred: &[BondKey]| -> BondKey {
            let from = if !preferred.is_empty() && rng.random_ratio(4, 5) { preferred } else { &block.keys[..] };
            if from.is_empty() || rng.random_ratio(1, 30) {
                return random_key(rng);
            }
            let limit = rng.random_range(0..from.len());
            from[rng.random_range(0..=limit)]
        };
        let spends = |rng: &mut ChaCha20Rng, key: BondKey| -> TxId {
            let current = in_block_txids.get(&key).copied().or_else(|| chain.bonds.get(&key).map(|(bond, _status)| bond.bond_txid));
            match current {
                Some(current) if !rng.random_ratio(1, 25) => current,
                _ => TxId::from_bytes(rng.random()),
            }
        };
        let signature = None;
        let bond_salt = BondSalt([0; 32]);

        match rng.random_range(0..100) {
            0..=24 => {
                let amount_zats = if !rng.random_ratio(1, 20) {
                    10u64.pow(rng.random_range(0..=10))
                } else {
                    log_uniform(rng, 10u64.pow(10))
                };
                let unique_pubkey = if rng.random_ratio(1, 30) { pick(rng, &block.keys) } else { random_key(rng) };
                StakingAction::Create { amount_zats, unique_pubkey, bond_salt, tag: zcash_primitives::bft::BondTag([0; 32]), target_finalizer: finalizer(rng), signature }
            }
            25..=44 => {
                let unique_pubkey = pick(rng, &block.active);
                StakingAction::Unbond { unique_pubkey, signature, spends: spends(rng, unique_pubkey) }
            }
            45..=64 => {
                let unique_pubkey = pick(rng, &block.unbonding);
                let amount = chain.bonds.get(&unique_pubkey).map_or(0, |(bond, _status)| u64::from(bond.amount));
                let amount_zats = match rng.random_range(0..20) {
                    0 => amount + 1,
                    1 => amount.saturating_sub(1),
                    _ => amount,
                };
                StakingAction::Withdraw { amount_zats, unique_pubkey, signature, spends: spends(rng, unique_pubkey) }
            }
            65..=79 => {
                let unique_pubkey = pick(rng, &block.active);
                let target = chain.bonds.get(&unique_pubkey).map(|(bond, _status)| bond.target_finalizer);
                let from_finalizer = match finalizers.iter().find(|address| Some(address.identity(&chain.network().genesis_hash().0)) == target) {
                    Some(address) if !rng.random_ratio(1, 15) => *address,
                    _ => finalizer(rng),
                };
                StakingAction::Redelegate {
                    unique_pubkey,
                    signature,
                    from_finalizer,
                    to_finalizer: finalizer(rng),
                    spends: spends(rng, unique_pubkey),
                }
            }
            _ => {
                let this_finalizer = finalizers.choose(rng).expect("every run has a finalizer").identity(&chain.network().genesis_hash().0);
                let bank = chain.staking_pool.bank(this_finalizer);
                let amount_zats = match rng.random_range(0..10) {
                    0 => bank + 1,
                    1 => 0,
                    2..=4 => bank,
                    _ => rng.random_range(0..=bank),
                };
                StakingAction::ConvertFinalizerReward {
                    unique_pubkey: random_key(rng),
                    signature,
                    bond_salt,
                    tag: zcash_primitives::bft::BondTag([0; 32]),
                    this_finalizer,
                    amount_zats,
                    last_conversion: chain.last_conversions.get(&this_finalizer).copied().unwrap_or(TxId::NULL),
                    finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
                }
            }
        }
    }

    /// After every block, every popped tip and every finalized root, each staking pool equals
    /// the sum of the bonds or banks it backs, and no block pays out more than its staking
    /// share of the subsidy. A slash moves what it burns to the NSM value balance. Popping the tip restores the chain exactly, and the finalized
    /// state's pools after a block equal the chain's pools after that block.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn staking_pools_equal_the_bonds_and_banks_they_back() {
        let _init_guard = zebra_test::init();

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);

        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_slow_start_interval(Height::MIN)
            .with_crosslink_parameters(zcash_primitives::bft::ZcashCrosslinkParameters {
                bootstrap: zcash_primitives::bft::BftBootstrap::Supplied,
                ..Network::new_default_testnet().crosslink_parameters()
            })
            .expect("the default parameters are valid with BFT supplied")
            .to_network()
            .expect("the default Testnet is valid with BFT supplied");
        let template: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
            .zcash_deserialize_into()
            .expect("the block vector deserializes");
        // The fuzz writes staking state into a database with no genesis block, which no node's
        // could be, so the format checks the database runs at shutdown would refuse it.
        let finalized_state = FinalizedState::new_with_debug(
            &Config::ephemeral(),
            &network,
            true,
            false,
        )
        .expect("opening an ephemeral database should succeed");
        let db = &finalized_state.db;

        let pos_start = network.pos_issuance_start_height().expect("Testnet pays staking issuance").0;
        let delay = network.crosslink_parameters().staking.action_delay;
        let mut seen = Seen::default();

        for run in 0..LONG_RUNS + SHORT_RUNS {
            // A long run outlasts two staking action delays, so a bond it creates can unbond
            // and withdraw inside it.
            let long = run < LONG_RUNS;
            let steps: u32 = if long { rng.random_range(5 * delay..=5 * delay + 1_000) } else { rng.random_range(10..=150) };

            let start = rng.random_range(pos_start + 1..pos_start + 1_000_000);
            let context = format!("seed {seed} run {run} start {start}");

            let finalizers_n = rng.random_range(1..=20);
            let finalizers: Vec<FinalizerAddress> = address_pool(&network)
                .sample(&mut rng, finalizers_n)
                .copied()
                .collect();

            let (mut bonded, mut unbonded) = (0u64, 0u64);
            let mut bonds = Vec::new();
            for _ in 0..rng.random_range(0..=40) {
                let key = random_key(&mut rng);
                let past = |rng: &mut ChaCha20Rng| {
                    let height = start.saturating_sub(rng.random_range(1..=2 * delay)).max(1);
                    TransactionLocation::from_usize(Height(height), rng.random_range(1..4))
                };
                let amount = log_uniform(&mut rng, 10u64.pow(13));
                let target = finalizers.choose(&mut rng).expect("every run has a finalizer").identity(&network.genesis_hash().0);
                let bond = disk_format::Bond::new(zats(amount), target, past(&mut rng), TxId::from_bytes(rng.random()));
                let status = match rng.random_range(0..8) {
                    0..=4 => {
                        bonded += amount;
                        disk_format::BondStatus::Active
                    }
                    _ => {
                        unbonded += amount;
                        disk_format::BondStatus::Unbonding { unbonded_at: past(&mut rng) }
                    }
                };
                bonds.push((key, bond, status));
            }
            let mut banks: Vec<(PubKeyID, u64)> = Vec::new();
            for address in &finalizers {
                if rng.random_bool(0.5) {
                    banks.push((address.identity(&network.genesis_hash().0), log_uniform(&mut rng, 10u64.pow(12))));
                }
            }

            let mut pools = ValueBalance::<NonNegative>::zero();
            pools.set_staking_delegated_amount(zats(bonded));
            pools.set_staking_undelegated_amount(zats(unbonded));
            pools.set_finalizer_rewards_amount(zats(banks.iter().map(|(_, bank)| bank).sum()));
            // The coins that the run's new bonds are paid from.
            pools.set_transparent_value_balance(ValueBalance::from_transparent_amount(zats(10u64.pow(15))));

            // Past Heartwood a chain extends its finalized tip's history tree, so the tip gets one.
            let trees = NoteCommitmentTrees::default();
            let history_tree = HistoryTree::from_block(
                &network,
                block_at(&template, Height(start - 1), block::Hash([0; 32]), Vec::new()),
                BlockCommitmentTreeRoots { sapling: &trees.sapling.root(), orchard: &trees.orchard.root(), ironwood: &trees.ironwood.root() },
            )
            .expect("a history tree starts from any block");
            let pool = crate::service::staking_pool::ChainStakingPool::seeded(&network, bonds.clone(), banks.clone());
            let mut chain = Chain::new(&network, Height(start - 1), trees, Arc::new(history_tree), pools, bonds, pool, Vec::new());
            assert_eq!(tracked_pools(&chain.chain_value_pools), backed_pools(&chain), "{context}: seeded");
            assert_pools_cover_holders(&chain, &format!("{context}: seeded"));

            let mut tip = start - 1;
            let mut tip_hash = block::Hash([0; 32]);
            let mut undo: Vec<(Chain, block::Hash)> = Vec::new();
            let mut pools_after: BTreeMap<Height, ValueBalance<NonNegative>> = BTreeMap::new();
            let mut finalized_pools = pools;
            let mut created_in_run: HashSet<BondKey> = HashSet::new();
            let mut unique = 0u32;
            let mut coins: HashMap<transparent::OutPoint, transparent::OrderedUtxo> = HashMap::new();

            for _ in 0..steps {
                let len = chain.blocks.len();
                let op = rng.random_range(0..100);

                if len >= 2 && (op < 8 || len > 30) {
                    let (block, treestate, staking) = chain.pop_root();
                    let height = block.height;
                    let finalized = FinalizedBlock::from_contextually_verified(
                        Arc::unwrap_or_clone(block),
                        treestate,
                        DeferredPoolBalanceChange::zero(),
                        staking,
                    );
                    let spent = spent_coins(&finalized.block, &coins).into_iter().map(|(outpoint, coin)| (outpoint, coin.utxo)).collect();
                    let mut batch = DiskWriteBatch::new();
                    batch.insert_header_and_transactions(db, &finalized);
                    batch
                        .prepare_chain_value_pools_batch(db, &finalized, spent, finalized_pools)
                        .unwrap_or_else(|error| panic!("{context}: the finalized state refused the pools of {height:?}: {error:?}"));
                    db.write_batch(batch).expect("writing to an ephemeral database should succeed");
                    finalized_pools = db.finalized_value_pool();
                    assert_eq!(
                        finalized_pools,
                        pools_after.remove(&height).expect("every pushed block's pools are recorded"),
                        "{context}: the finalized pools after {height:?} differ from the chain's",
                    );
                    undo.clear();
                    seen.finalized_blocks += 1;
                } else if len >= 2 && !undo.is_empty() && op < 14 {
                    let (before, hash_before) = undo.pop().expect("checked above");
                    chain.pop_tip();
                    assert_undone(&chain, &before, &format!("{context}: popping {tip}"));
                    tip_hash = hash_before;
                    pools_after.remove(&Height(tip));
                    tip -= 1;
                    seen.popped_tips += 1;
                } else {
                    let height = Height(tip + 1);
                    let before = (chain.clone(), tip_hash);
                    let parent_pools = chain.chain_value_pools;

                    // The live path burns before it validates the block's actions, and files
                    // the burns under the block once it is pushed.
                    let mut burns = SlashBurnReverts::default();
                    if rng.random_ratio(1, 25) {
                        let chance = rng.random_range(0.02..0.5);
                        let burn_set: BTreeSet<BondKey> = bonds_by_age(&chain, |_| true)
                            .into_iter()
                            .filter(|_| rng.random_bool(chance))
                            .collect();
                        let slashed: Vec<PubKeyID> = finalizers
                            .iter()
                            .filter(|_| rng.random_bool(chance))
                            .map(|address| address.identity(&network.genesis_hash().0))
                            .collect();
                        burns = chain.burn(&burn_set, &slashed);
                        seen.burned_bonds += burns.bonds.len() as u32;
                        seen.burned_banks += burns.banks.len() as u32;
                    }

                    let block_context = BlockContext {
                        chain: &chain,
                        finalizers: &finalizers,
                        keys: bonds_by_age(&chain, |_| true),
                        active: bonds_by_age(&chain, |status| matches!(status, BondStatusInChain::Active)),
                        unbonding: bonds_by_age(&chain, |status| matches!(status, BondStatusInChain::Unbonding { .. })),
                    };
                    let lag = if rng.random_ratio(1, 5) { 2 * delay } else { 20 };
                    let finalized_height = rng.random_ratio(9, 10).then(|| Height(tip.saturating_sub(rng.random_range(0..=lag))));
                    let mut in_block_txids: HashMap<BondKey, TxId> = HashMap::new();
                    let mut candidates = Vec::new();
                    let mut transactions = Vec::new();
                    let mut invalid = Vec::new();
                    for i in 0..rng.random_range(0..=6) {
                        let action = candidate(&mut rng, &block_context, &in_block_txids);
                        unique += 1;
                        let mut inputs = Vec::new();
                        if let StakingAction::Create { amount_zats, .. } = &action {
                            let mut hash = [0u8; 32];
                            hash[..4].copy_from_slice(&unique.to_le_bytes());
                            let outpoint = transparent::OutPoint { hash: transaction::Hash(hash), index: 0 };
                            let coin = transparent::Output::new(zats(*amount_zats), transparent::Script::new(&[]));
                            coins.insert(outpoint, transparent::OrderedUtxo::new(coin, Height(1), 1));
                            inputs.push(transparent::Input::PrevOut {
                                outpoint,
                                unlock_script: transparent::Script::new(&[]),
                                sequence: u32::MAX,
                            });
                        }
                        let transaction = Arc::new(Transaction::test_v7_with_staking(
                            NetworkUpgrade::Crosslink,
                            inputs,
                            Vec::new(),
                            LockTime::unlocked(),
                            Height(unique),
                            Some(action.clone()),
                        ));
                        let hash = transaction.hash();
                        let bond_key = action.bond_key().expect("this fuzzer makes only bond actions");
                        candidates.push((action, hash));
                        transactions.push(transaction);
                        invalid = check::bond::invalid_staking_actions_when_finalized(&candidates, height, finalized_height, &chain, db);
                        if !invalid.contains(&i) {
                            in_block_txids.insert(bond_key, TxId::from(hash));
                        }
                    }

                    seen.rejected += invalid.len() as u32;
                    let mut accepted = Vec::new();
                    // Value the block's actions bring into the staking pools, and take out of them.
                    let (mut deposited, mut withdrawn) = (0u64, 0u64);
                    for (i, ((action, _hash), transaction)) in candidates.iter().zip(transactions).enumerate() {
                        let key = action.bond_key().expect("this fuzzer makes only bond actions");
                        let held = match chain.bonds.get(&key) {
                            Some((_, BondStatusInChain::Unbonding { unbonded_at })) if action.kind() == StakingActionKind::Withdraw => {
                                finalized_height.is_none_or(|finalized| finalized <= unbonded_at.height)
                            }
                            _ => false,
                        };
                        seen.withdrawals_held_by_finality += held as u32;
                        if invalid.contains(&i) {
                            continue;
                        }
                        assert!(!held, "{context}: {height:?} withdraws a bond whose unbonding is not final");
                        match action.kind() {
                            StakingActionKind::Create => {
                                created_in_run.insert(key);
                                seen.creates += 1;
                                deposited += action.amount_zats();
                            }
                            StakingActionKind::Unbond => seen.unbonds += 1,
                            StakingActionKind::Withdraw => {
                                seen.withdrawals += 1;
                                withdrawn += action.amount_zats();
                                seen.withdrawals_of_bonds_created_in_run += created_in_run.contains(&key) as u32;
                            }
                            StakingActionKind::Redelegate => seen.redelegates += 1,
                            StakingActionKind::ConvertFinalizerReward => seen.conversions += 1,
                            StakingActionKind::Null | StakingActionKind::PublishHotKey => {}
                        }
                        accepted.push(transaction);
                    }

                    let block = block_at(&template, height, tip_hash, accepted);
                    let spent = spent_coins(&block, &coins);
                    let block = ContextuallyVerifiedBlock::with_block_and_spent_utxos(
                        block.prepare(),
                        spent,
                        DeferredPoolBalanceChange::zero(),
                        &network,
                        parent_pools,
                    )
                    .unwrap_or_else(|error| panic!("{context}: the pools of {height:?} have no change: {error:?}"));
                    tip_hash = block.hash;
                    // What the block's transactions put into the NSM value balance: the share of
                    // their fees that ZIP 235 removes from circulation.
                    let block_nsm = u64::try_from(i64::from(block.chain_value_pool_change.nsm_amount())).expect("a block only adds to the NSM value balance");
                    let staked = |chain: &Chain| {
                        let (bonded, unbonded, banked) = tracked_pools(&chain.chain_value_pools);
                        bonded + unbonded + banked
                    };
                    let nsm = |chain: &Chain| u64::from(chain.chain_value_pools.nsm_amount());
                    let (staked_before, nsm_before) = (staked(&chain), nsm(&chain));
                    let before_tracked = tracked_pools(&chain.chain_value_pools);
                    let burned_before = chain.staking_pool.ledger().burned;
                    chain = chain
                        .push(block)
                        .unwrap_or_else(|error| panic!("{context}: the chain refused a block its validator accepted at {height:?}: {error:?}"));
                    if burns != SlashBurnReverts::default() {
                        chain.record_slash_burns(burns);
                    }
                    assert_eq!(
                        chain.block_info(height.into()).map(|info| *info.value_pools()),
                        Some(chain.chain_value_pools),
                        "{context}: the pools recorded for {height:?} differ from the chain's",
                    );

                    // No value is created or lost: the staking pools and the NSM value balance
                    // together gain the staking share and the deposits, and lose the withdrawals.
                    // What the staking pool does not hold for a holder (dust, burns) is in the NSM.
                    let share = crate::service::pos_block_reward(height, &network, parent_pools).expect("the subsidy is valid at every height");
                    assert_eq!(
                        staked(&chain) + nsm(&chain),
                        staked_before + nsm_before + block_nsm + share + deposited - withdrawn,
                        "{context}: {height:?} created or lost value: staking pools {:?} to {:?}, NSM {nsm_before} to {} with {block_nsm} from the block, share {share}, deposited {deposited}, withdrawn {withdrawn}, actions {:?}",
                        before_tracked,
                        tracked_pools(&chain.chain_value_pools),
                        nsm(&chain),
                        chain.blocks.values().last().map(|block| block.block.transactions.iter().filter_map(|transaction| transaction.staking_action()).collect::<Vec<_>>()),
                    );
                    assert!(nsm(&chain) >= nsm_before, "{context}: {height:?} took value out of the NSM value balance");
                    seen.blocks_burning_dust += (nsm(&chain) - nsm_before > block_nsm) as u32;
                    seen.blocks_paying_nobody += (chain.staking_pool.ledger().burned > burned_before) as u32;

                    undo.push(before);
                    pools_after.insert(height, chain.chain_value_pools);
                    tip += 1;
                }

                assert_pools_cover_holders(&chain, &format!("{context}: tip {tip}"));
            }
        }

        eprintln!("{seen:?}");
        assert!(seen.creates >= 1, "{seen:?}");
    }

    /// Fuzzes replays: every staking action a run has made is offered again, in random orders, to
    /// every later block, across reorganizations and finalization.
    ///
    /// The bond keys, finalizers and delays are few and short, so a key comes back after its bond
    /// is withdrawn or burned and a reorganized chain takes the same actions in another order.
    mod replays {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, NODE_HOT_KEY_SCHEME},
            identity::ColdIdentity,
            scheme::{ColdSecretKey, SecretKey},
            sign_finalizer_reward_conversion, StakingParameters,
        };

        use super::*;

        const RUNS: u32 = 24;
        const BOND_KEYS: u8 = 5;
        const HOT_KEYS: u32 = 40;

        /// The thing an action uses up, which exists once on a chain.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        enum Spent {
            /// The coin a create is paid from, in the place of the Ironwood notes a wallet spends.
            Coin(transparent::OutPoint),
            Bond(TxId),
            Conversion(PubKeyID, TxId),
            HotKeyVersion(PubKeyID, u64),
        }

        struct Finalizer {
            address: FinalizerAddress,
            identity: PubKeyID,
            hot_keys: Vec<SecretKey>,
            certificates: Vec<Arc<HotKeyCertificate>>,
        }

        /// A transaction the run has made, whether or not a block took it.
        struct Made {
            transaction: Arc<Transaction>,
            hash: transaction::Hash,
            action: StakingAction,
            spent: Spent,
            taken_before: bool,
        }

        /// The staking state at a chain's tip or in the database.
        #[derive(Clone, Debug, PartialEq)]
        struct View {
            bonds: BTreeMap<BondKey, (disk_format::Bond, disk_format::BondStatus)>,
            /// The banks that hold value: a bank of zero is the same as none.
            banks: BTreeMap<PubKeyID, u64>,
            last_conversions: Vec<TxId>,
            hot_keys: Vec<Option<PublishedHotKey>>,
            pools: ValueBalance<NonNegative>,
        }

        /// A block of the non-finalized chain.
        struct Step {
            /// The chain before the block and its burns.
            before: Chain,
            parent: block::Hash,
            block: Arc<Block>,
            burned_bonds: BTreeSet<BondKey>,
            burned_banks: Vec<PubKeyID>,
            made: Vec<usize>,
            after: View,
            history_tree: Arc<HistoryTree>,
        }

        #[derive(Debug, Default)]
        struct Counts {
            taken: BTreeMap<String, u32>,
            replays_refused: BTreeMap<String, u32>,
            taken_again_after_a_reorg: BTreeMap<String, u32>,
            keys_used_again: u32,
            burned_bonds: u32,
            reorgs: u32,
            reorgs_to_the_finalized_tip: u32,
            finalized_blocks: u32,
            rebuilt_chains: u32,
        }

        fn network_with(staking: StakingParameters, active_roster_max_n: usize) -> Network {
            network_of(zcash_primitives::bft::ZcashCrosslinkParameters {
                bootstrap: zcash_primitives::bft::BftBootstrap::Supplied,
                staking,
                active_roster_max_n,
                ..Network::new_default_testnet().crosslink_parameters()
            })
        }

        fn network_of(crosslink: zcash_primitives::bft::ZcashCrosslinkParameters) -> Network {
            zebra_chain::parameters::testnet::Parameters::build()
                .with_slow_start_interval(Height::MIN)
                .with_crosslink_parameters(crosslink)
                .expect("the parameters are valid")
                .to_network()
                .expect("the network is valid")
        }

        /// `n` finalizers with `hot_keys_n` hot keys each. Each cold key signs one certificate, and
        /// the others are that one with another key and version: the state never checks the cold
        /// signature, which the transaction verifier does.
        fn make_finalizers(chain_id: &[u8; 32], n: u8, hot_keys_n: u32) -> Vec<Finalizer> {
            (0..n)
                .map(|i| {
                    let cold_seed = [0x60 + i; 32];
                    let cold = ColdSecretKey::from_cold_seed(&cold_seed);
                    let cold_identity = ColdIdentity::derive(&cold_seed, chain_id, &cold.public_key());
                    let hot_keys: Vec<SecretKey> = (0..hot_keys_n)
                        .map(|version| SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x70 + i; 32], version).expect("the scheme derives"))
                        .collect();
                    let signed = HotKeyCertificate::sign(*chain_id, 0, hot_keys[0].public_key(), &cold, cold_identity.intent_commitment)
                        .expect("the cold key signs");
                    let certificates = hot_keys
                        .iter()
                        .zip(0..)
                        .map(|(hot_key, key_version)| Arc::new(HotKeyCertificate { key_version, hot_key: hot_key.public_key(), ..signed.clone() }))
                        .collect();
                    Finalizer {
                        address: FinalizerAddress { cold_key_hash: cold_identity.cold_key_hash, intent_secret: cold_identity.intent_secret },
                        identity: PubKeyID(cold_identity.identity),
                        hot_keys,
                        certificates,
                    }
                })
                .collect()
        }

        fn view(chain: &Chain, db: &crate::service::finalized_state::ZebraDb, finalizers: &[Finalizer]) -> View {
            View {
                bonds: chain.bonds.iter().map(|(key, (bond, status))| (*key, (*bond, (*status).into()))).collect(),
                banks: chain.staking_pool.stakes().into_iter().map(|(key, _)| (key, chain.staking_pool.bank(key))).filter(|(_, bank)| *bank != 0).collect(),
                last_conversions: finalizers.iter().map(|f| check::bond::last_reward_conversion(&f.identity, Some(chain), db)).collect(),
                hot_keys: finalizers.iter().map(|f| check::bond::published_hot_key(&f.identity, Some(chain), db)).collect(),
                pools: chain.chain_value_pools,
            }
        }

        fn finalized_view(db: &crate::service::finalized_state::ZebraDb, finalizers: &[Finalizer]) -> View {
            View {
                bonds: db.all_bonds().map(|(key, bond, status)| (key, (bond, status))).collect(),
                banks: db.all_finalizer_rewards().into_iter().filter(|(_, bank)| *bank != 0).collect(),
                last_conversions: finalizers.iter().map(|f| check::bond::last_reward_conversion(&f.identity, None, db)).collect(),
                hot_keys: finalizers.iter().map(|f| check::bond::published_hot_key(&f.identity, None, db)).collect(),
                pools: db.finalized_value_pool(),
            }
        }

        fn burn(chain: &mut Chain, bonds: &BTreeSet<BondKey>, banks: &[PubKeyID]) -> SlashBurnReverts {
            chain.burn(bonds, banks)
        }

        /// `chain`, which `burns` has been taken from, extended by `block`.
        fn extend(
            chain: Chain,
            block: &Arc<Block>,
            burns: SlashBurnReverts,
            coins: &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
            context: &str,
        ) -> Chain {
            let network = chain.network();
            let block = ContextuallyVerifiedBlock::with_block_and_spent_utxos(
                block.clone().prepare(),
                spent_coins(block, coins),
                DeferredPoolBalanceChange::zero(),
                &network,
                chain.chain_value_pools,
            )
            .unwrap_or_else(|error| panic!("{context}: the block's pools have no change: {error:?}"));
            let mut chain = chain
                .push(block)
                .unwrap_or_else(|error| panic!("{context}: the chain refused a block its validator accepted: {error:?}"));
            if burns != SlashBurnReverts::default() {
                chain.record_slash_burns(burns);
            }
            chain
        }

        /// Moves `chain`'s root into the database, whose pools are `finalized_pools`, as the node
        /// finalizes a block.
        fn finalize_root(
            chain: &mut Chain,
            db: &crate::service::finalized_state::ZebraDb,
            coins: &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
            finalized_pools: ValueBalance<NonNegative>,
            context: &str,
        ) -> (Height, block::Hash) {
            let (block, treestate, staking) = chain.pop_root();
            let (height, hash) = (block.height, block.hash);
            let root = FinalizedBlock::from_contextually_verified(
                Arc::unwrap_or_clone(block),
                treestate,
                DeferredPoolBalanceChange::zero(),
                staking,
            );
            let root_coins = spent_coins(&root.block, coins).into_iter().map(|(outpoint, coin)| (outpoint, coin.utxo)).collect();
            let mut batch = DiskWriteBatch::new();
            batch.insert_header_and_transactions(db, &root);
            let overlay = batch
                .prepare_bonds_batch(db, &root, &height)
                .unwrap_or_else(|error| panic!("{context}: the finalized state refused the staking actions of {height:?}: {error:?}"));
            batch.prepare_aggregated_stakes_batch(db, &root, &overlay);
            batch
                .prepare_chain_value_pools_batch(db, &root, root_coins, finalized_pools)
                .unwrap_or_else(|error| panic!("{context}: the finalized state refused the pools of {height:?}: {error:?}"));
            db.write_batch(batch).expect("writing to an ephemeral database should succeed");
            (height, hash)
        }

        /// `stakes` with its finalizers in order, as a snapshot row's stakes come in any order.
        fn sorted(mut stakes: disk_format::AggregatedStakes) -> disk_format::AggregatedStakes {
            stakes.0.sort();
            stakes
        }

        /// A transaction carrying `action`, unlike any before it.
        fn make(action: StakingAction, coin: Option<transparent::OutPoint>, unique: &mut u32) -> Made {
            *unique += 1;
            let inputs = coin
                .iter()
                .map(|&outpoint| transparent::Input::PrevOut {
                    outpoint,
                    unlock_script: transparent::Script::new(&[]),
                    sequence: u32::MAX,
                })
                .collect();
            let transaction = Arc::new(Transaction::test_v7_with_staking(
                NetworkUpgrade::Crosslink,
                inputs,
                Vec::new(),
                LockTime::unlocked(),
                Height(*unique),
                Some(action.clone()),
            ));
            let spent = match &action {
                StakingAction::Create { .. } => Spent::Coin(coin.expect("a create is paid from a coin")),
                StakingAction::ConvertFinalizerReward { this_finalizer, last_conversion, .. } => Spent::Conversion(*this_finalizer, *last_conversion),
                StakingAction::PublishHotKey(certificate) => Spent::HotKeyVersion(PubKeyID(certificate.identity()), certificate.key_version),
                _ => Spent::Bond(action.spends().expect("an action on a bond spends its txid")),
            };
            Made { hash: transaction.hash(), transaction, action, spent, taken_before: false }
        }

        /// A conversion of `amount_zats` of `finalizer`'s bank into a bond with the key `bond_key`,
        /// signed by the finalizer's hot key at the chain's tip, or its first if it has none.
        fn conversion(
            chain: &Chain,
            db: &crate::service::finalized_state::ZebraDb,
            finalizer: &Finalizer,
            bond_key: BondKey,
            amount_zats: u64,
            in_block_conversions: &HashMap<PubKeyID, TxId>,
        ) -> StakingAction {
            let chain_id = chain.network().genesis_hash().0;
            let last_conversion = in_block_conversions
                .get(&finalizer.identity)
                .copied()
                .unwrap_or_else(|| check::bond::last_reward_conversion(&finalizer.identity, Some(chain), db));
            let version = check::bond::published_hot_key(&finalizer.identity, Some(chain), db).map_or(0, |published| published.key_version);
            let finalizer_signature = sign_finalizer_reward_conversion(
                &finalizer.hot_keys[version as usize],
                &chain_id,
                finalizer.identity,
                &bond_key,
                amount_zats,
                last_conversion,
            )
            .expect("a hot key signs");
            StakingAction::ConvertFinalizerReward {
                unique_pubkey: bond_key,
                signature: None,
                bond_salt: BondSalt([0; 32]),
                tag: zcash_primitives::bft::BondTag([0; 32]),
                this_finalizer: finalizer.identity,
                amount_zats,
                last_conversion,
                finalizer_signature,
            }
        }

        /// A staking action made for the chain's tip, which it mostly fits.
        fn fresh(
            rng: &mut ChaCha20Rng,
            chain: &Chain,
            db: &crate::service::finalized_state::ZebraDb,
            finalizers: &[Finalizer],
            bond_keys: u8,
            in_block: &HashMap<BondKey, (TxId, PubKeyID)>,
            in_block_conversions: &HashMap<PubKeyID, TxId>,
        ) -> StakingAction {
            let signature = None;
            let bond_salt = BondSalt([0; 32]);
            let finalizer = &finalizers[rng.random_range(0..finalizers.len())];
            let any_key = BondKey::from_blincs([rng.random_range(1..=bond_keys); BondKey::BLINCS_KEY_BYTES]);
            let live: Vec<BondKey> = (1..=bond_keys)
                .map(|i| BondKey::from_blincs([i; BondKey::BLINCS_KEY_BYTES]))
                .filter(|key| chain.bonds.contains_key(key) || in_block.contains_key(key))
                .collect();
            let bond_key = if rng.random_ratio(9, 10) { live.choose(rng).copied().unwrap_or(any_key) } else { any_key };
            let bond = chain.bonds.get(&bond_key).map(|(bond, _status)| *bond);
            let (spends, target) = in_block
                .get(&bond_key)
                .copied()
                .or_else(|| bond.map(|bond| (bond.bond_txid, bond.target_finalizer)))
                .unwrap_or_else(|| (TxId::from_bytes(rng.random()), finalizer.identity));

            match rng.random_range(0..6) {
                0 => StakingAction::Create {
                    amount_zats: 10u64.pow(rng.random_range(0..=12)),
                    unique_pubkey: any_key,
                    bond_salt,
                    tag: zcash_primitives::bft::BondTag([0; 32]),
                    target_finalizer: finalizer.address,
                    signature,
                },
                1 => StakingAction::Unbond { unique_pubkey: bond_key, signature, spends },
                2 => StakingAction::Withdraw {
                    amount_zats: bond.map_or(1, |bond| u64::from(bond.amount)),
                    unique_pubkey: bond_key,
                    signature,
                    spends,
                },
                3 => StakingAction::Redelegate {
                    unique_pubkey: bond_key,
                    signature,
                    from_finalizer: finalizers.iter().find(|f| f.identity == target).map_or(finalizer.address, |f| f.address),
                    to_finalizer: finalizer.address,
                    spends,
                },
                4 => {
                    let bank = chain.staking_pool.bank(finalizer.identity).max(1);
                    let amount_zats = if rng.random_bool(0.5) { bank } else { rng.random_range(1..=bank) };
                    conversion(chain, db, finalizer, any_key, amount_zats, in_block_conversions)
                }
                _ => {
                    let next = check::bond::published_hot_key(&finalizer.identity, Some(chain), db).map_or(0, |published| published.key_version + 1);
                    let version = if rng.random_ratio(9, 10) { next } else { next + rng.random_range(0..3) };
                    StakingAction::PublishHotKey(finalizer.certificates[(version as usize).min(finalizer.certificates.len() - 1)].clone())
                }
            }
        }

        /// No staking action applies twice on one chain, whatever order the actions come in and
        /// however the chain is reorganized and finalized, and undoing a block restores the chain
        /// it extended.
        ///
        /// Each action uses up one thing (`Spent`), and the test keeps what the chain's blocks have
        /// used up. The validator is not told, and must refuse every action whose thing is gone.
        /// The search for a repeated transaction is not called, so nothing but the staking rules
        /// refuses a replay. A create is the exception: its notes' nullifiers refuse it, which this
        /// test stands in for with a coin it checks itself.
        ///
        /// The database after a finalized block holds the staking state the chain had after it,
        /// and a chain begun again from the database and given the same blocks reaches the same
        /// states.
        ///
        /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
        #[test]
        fn no_staking_action_applies_twice_across_reorganizations() {
            let _init_guard = zebra_test::init();

            let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| rand::rng().next_u64());
            eprintln!("CROSSLINK_FUZZ_SEED={seed}");
            let mut rng = ChaCha20Rng::seed_from_u64(seed);

            let template: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
                .zcash_deserialize_into()
                .expect("the block vector deserializes");
            // Every network below has the default Testnet's genesis block, so one chain id.
            let finalizers = make_finalizers(&Network::new_default_testnet().genesis_hash().0, 3, HOT_KEYS);
            let mut counts = Counts::default();

            for run in 0..RUNS {
                let day_window = rng.random_range(1..=3);
                let staking = StakingParameters {
                    period: day_window + rng.random_range(0..=3),
                    day_window,
                    action_delay: day_window + rng.random_range(1..=4),
                };
                let network = network_with(staking, Network::new_default_testnet().crosslink_parameters().active_roster_max_n);
                assert_eq!(network.genesis_hash(), Network::new_default_testnet().genesis_hash());
                // The database has no genesis block, which the format checks at shutdown would refuse.
                let finalized_state = FinalizedState::new_with_debug(&Config::ephemeral(), &network, true, false)
                    .expect("opening an ephemeral database should succeed");
                let db = &finalized_state.db;

                let pos_start = network.pos_issuance_start_height().expect("Testnet pays staking issuance").0;
                let start = rng.random_range(pos_start + 1..pos_start + 1_000_000);

                let mut finalized_pools = ValueBalance::<NonNegative>::zero();
                finalized_pools.set_transparent_value_balance(ValueBalance::from_transparent_amount(zats(10u64.pow(15))));
                let trees = NoteCommitmentTrees::default();
                let mut finalized_tree = Arc::new(
                    HistoryTree::from_block(
                        &network,
                        block_at(&template, Height(start - 1), block::Hash([0; 32]), Vec::new()),
                        BlockCommitmentTreeRoots { sapling: &trees.sapling.root(), orchard: &trees.orchard.root(), ironwood: &trees.ironwood.root() },
                    )
                    .expect("a history tree starts from any block"),
                );
                let mut finalized_height = Height(start - 1);
                // A chain begun at the finalized tip, as the node begins one.
                let begin = |height: Height, tree: &Arc<HistoryTree>, pools: ValueBalance<NonNegative>| {
                    Chain::new(
                        &network,
                        height,
                        NoteCommitmentTrees::default(),
                        tree.clone(),
                        pools,
                        db.all_bonds(),
                        db.staking_pool(),
                        db.all_finalizer_hot_keys(),
                    )
                };
                let mut chain = begin(finalized_height, &finalized_tree, finalized_pools);
                let mut finalized = view(&chain, db, &finalizers);

                let mut tip = start - 1;
                let mut tip_hash = block::Hash([0; 32]);
                let mut steps: Vec<Step> = Vec::new();
                let mut made: Vec<Made> = Vec::new();
                let mut undone: Vec<usize> = Vec::new();
                let mut spent: HashSet<Spent> = HashSet::new();
                let mut ended_keys: HashSet<BondKey> = HashSet::new();
                let mut coins: HashMap<transparent::OutPoint, transparent::OrderedUtxo> = HashMap::new();
                let mut unique = 0u32;

                for step_n in 0..rng.random_range(50..=250) {
                    let context = format!("seed {seed} run {run} step {step_n} tip {tip}");
                    let op = rng.random_range(0..100);

                    if steps.len() >= 2 && (op < 12 || steps.len() > 12) {
                        // Finalize the root. The saved chains lose it too, as side chains do.
                        let stakes = chain.aggregated_stakes[0].clone();
                        let (height, hash) = finalize_root(&mut chain, db, &coins, finalized_pools, &context);

                        let step = steps.remove(0);
                        assert_eq!(finalized_view(db, &finalizers), step.after, "{context}: the database after {height:?} differs from the chain");
                        assert_eq!(
                            db.aggregated_snapshot(&hash).map(sorted),
                            Some(sorted(stakes)),
                            "{context}: the database's stakes after {height:?} differ from the chain's",
                        );
                        // The first saved chain would be empty, and an undo to there begins a chain
                        // from the database.
                        for later in steps.iter_mut().skip(1) {
                            later.before.pop_root();
                        }
                        finalized_height = height;
                        finalized_pools = step.after.pools;
                        finalized_tree = step.history_tree;
                        finalized = step.after;
                        counts.finalized_blocks += 1;
                    } else if !steps.is_empty() && op < 26 {
                        // Reorganize: undo blocks, whose actions later blocks take in other orders.
                        let depth = if rng.random_ratio(1, 4) { steps.len() } else { rng.random_range(1..=steps.len()) };
                        undone.clear();
                        for _ in 0..depth {
                            let step = steps.pop().expect("the depth is at most the length");
                            for &i in &step.made {
                                assert!(spent.remove(&made[i].spent), "{context}: {:?} was not used up", made[i].spent);
                            }
                            undone.extend(&step.made);
                            if steps.is_empty() {
                                chain = begin(finalized_height, &finalized_tree, finalized_pools);
                                counts.reorgs_to_the_finalized_tip += 1;
                            } else {
                                chain.pop_tip();
                                assert_undone(&chain, &step.before, &format!("{context}: popping {tip}"));
                            }
                            tip -= 1;
                            tip_hash = step.parent;
                            let expected = steps.last().map_or(&finalized, |step| &step.after);
                            assert_eq!(&view(&chain, db, &finalizers), expected, "{context}: undoing a block did not restore the state at {tip}");
                        }
                        counts.reorgs += 1;
                    } else if !steps.is_empty() && op < 30 {
                        let mut again = begin(finalized_height, &finalized_tree, finalized_pools);
                        for step in &steps {
                            let burns = burn(&mut again, &step.burned_bonds, &step.burned_banks);
                            again = extend(again, &step.block, burns, &coins, &context);
                            assert_eq!(view(&again, db, &finalizers), step.after, "{context}: the same blocks reached another state");
                        }
                        counts.rebuilt_chains += 1;
                    } else {
                        let height = Height(tip + 1);
                        let before = chain.clone();

                        let (mut burned_bonds, mut burned_banks) = (BTreeSet::new(), Vec::new());
                        if rng.random_ratio(1, 15) {
                            burned_bonds = chain.bonds.keys().copied().collect();
                            burned_bonds.retain(|_| rng.random_bool(0.4));
                            burned_banks = finalizers.iter().map(|f| f.identity).filter(|_| rng.random_bool(0.4)).collect();
                        }
                        let burns = burn(&mut chain, &burned_bonds, &burned_banks);
                        counts.burned_bonds += burns.bonds.len() as u32;
                        ended_keys.extend(&burned_bonds);

                        let bft_final = if rng.random_ratio(3, 4) { tip } else { tip.saturating_sub(rng.random_range(0..=12)) };
                        let bft_final = Some(Height(bft_final));
                        let mut in_block: HashMap<BondKey, (TxId, PubKeyID)> = HashMap::new();
                        let mut in_block_conversions: HashMap<PubKeyID, TxId> = HashMap::new();
                        let mut candidates = Vec::new();
                        let mut taken: Vec<usize> = Vec::new();

                        for _ in 0..rng.random_range(0..=8) {
                            let i = match rng.random_range(0..10) {
                                0..=2 if !undone.is_empty() => undone[rng.random_range(0..undone.len())],
                                3..=4 if !made.is_empty() => rng.random_range(0..made.len()),
                                5 if !made.is_empty() => {
                                    // The same action, or its authorization, in another transaction.
                                    let old = &made[rng.random_range(0..made.len())];
                                    let coin = match old.spent {
                                        Spent::Coin(coin) => Some(coin),
                                        _ => None,
                                    };
                                    let again = make(old.action.clone(), coin, &mut unique);
                                    made.push(again);
                                    made.len() - 1
                                }
                                _ => {
                                    let action = fresh(&mut rng, &chain, db, &finalizers, BOND_KEYS, &in_block, &in_block_conversions);
                                    let mut coin = None;
                                    if let StakingAction::Create { amount_zats, .. } = &action {
                                        let mut hash = [0u8; 32];
                                        hash[..4].copy_from_slice(&(unique + 1).to_le_bytes());
                                        let outpoint = transparent::OutPoint { hash: transaction::Hash(hash), index: 0 };
                                        let output = transparent::Output::new(zats(*amount_zats), transparent::Script::new(&[]));
                                        coins.insert(outpoint, transparent::OrderedUtxo::new(output, Height(1), 1));
                                        coin = Some(outpoint);
                                    }
                                    let new = make(action, coin, &mut unique);
                                    made.push(new);
                                    made.len() - 1
                                }
                            };

                            let kind = format!("{:?}", made[i].action.kind());
                            let gone = spent.contains(&made[i].spent);
                            if gone && matches!(made[i].spent, Spent::Coin(_)) {
                                *counts.replays_refused.entry(kind).or_default() += 1;
                                continue;
                            }
                            candidates.push((made[i].action.clone(), made[i].hash));
                            let invalid = check::bond::invalid_staking_actions_when_finalized(&candidates, height, bft_final, &chain, db);
                            if invalid.contains(&(candidates.len() - 1)) {
                                *counts.replays_refused.entry(kind).or_default() += u32::from(gone);
                                // A refused action leaves the ones after it as if it were not there.
                                candidates.pop();
                                continue;
                            }
                            assert!(spent.insert(made[i].spent), "{context}: {:?} applies twice: {:?}", made[i].spent, made[i].action);

                            // A hot-key certificate names no bond, and the arms that read `key`
                            // are of bond actions.
                            let key = made[i].action.bond_key().unwrap_or_default();
                            let txid = TxId::from(made[i].hash);
                            match made[i].action.kind() {
                                StakingActionKind::Create => counts.keys_used_again += u32::from(ended_keys.contains(&key)),
                                StakingActionKind::ConvertFinalizerReward => {
                                    counts.keys_used_again += u32::from(ended_keys.contains(&key));
                                    in_block_conversions.insert(made[i].action.target_finalizer(&network.genesis_hash().0), txid);
                                }
                                StakingActionKind::Withdraw => {
                                    ended_keys.insert(key);
                                }
                                _ => {}
                            }
                            match made[i].action.kind() {
                                StakingActionKind::Withdraw => {
                                    in_block.remove(&key);
                                }
                                StakingActionKind::Unbond | StakingActionKind::PublishHotKey | StakingActionKind::Null => {}
                                _ => {
                                    in_block.insert(key, (txid, made[i].action.target_finalizer(&network.genesis_hash().0)));
                                }
                            }
                            *counts.taken_again_after_a_reorg.entry(kind.clone()).or_default() += u32::from(made[i].taken_before);
                            *counts.taken.entry(kind).or_default() += 1;
                            made[i].taken_before = true;
                            taken.push(i);
                        }

                        let transactions = taken.iter().map(|&i| made[i].transaction.clone()).collect();
                        let block = block_at(&template, height, tip_hash, transactions);
                        chain = extend(chain, &block, burns, &coins, &context);
                        tip += 1;
                        let parent = std::mem::replace(&mut tip_hash, block.hash());
                        let after = view(&chain, db, &finalizers);
                        assert_pools_cover_holders(&chain, &context);
                        steps.push(Step {
                            before,
                            parent,
                            block,
                            burned_bonds,
                            burned_banks,
                            made: taken,
                            after,
                            history_tree: chain.history_block_commitment_tree(),
                        });
                    }

                    // Every action whose thing the chain has used up is refused at every tip.
                    for old in &made {
                        if spent.contains(&old.spent) && !matches!(old.spent, Spent::Coin(_)) {
                            let action = [(old.action.clone(), old.hash)];
                            let invalid = check::bond::invalid_staking_actions_when_finalized(&action, Height(tip + 1), Some(Height(tip)), &chain, db);
                            assert_eq!(invalid, vec![0], "{context}: {:?} would apply twice: {:?}", old.spent, old.action);
                        }
                    }
                }
            }

            eprintln!("{counts:?}");
            // Each kind is taken, refused as a replay, and taken again on another branch.
            for kinds in [&counts.taken, &counts.replays_refused, &counts.taken_again_after_a_reorg] {
                assert_eq!(kinds.values().filter(|&&n| n > 0).count(), 6, "{counts:?}");
            }
            assert!(counts.keys_used_again > 0 && counts.reorgs_to_the_finalized_tip > 0 && counts.rebuilt_chains > 0, "{counts:?}");
        }

        /// A block that every node of a test with several has taken, with the burns before it.
        struct Taken {
            parent: block::Hash,
            block: Arc<Block>,
            burned_bonds: BTreeSet<BondKey>,
            burned_banks: Vec<PubKeyID>,
            /// The history tree after the block.
            history_tree: Arc<HistoryTree>,
        }

        /// `chain` extended by a block, in the order the node commits one: the burns, the hot keys
        /// of the block's targets, the block.
        fn follow(
            mut chain: Chain,
            block: &Arc<Block>,
            burned_bonds: &BTreeSet<BondKey>,
            burned_banks: &[PubKeyID],
            db: &crate::service::finalized_state::ZebraDb,
            coins: &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
            context: &str,
        ) -> Chain {
            let burns = burn(&mut chain, burned_bonds, burned_banks);
            let targets = chain.targets_without_hot_key(block);
            chain.hold_hot_keys(&targets, |identity| db.finalizer_hot_key(identity));
            extend(chain, block, burns, coins, context)
        }

        /// The identity, hot key, key version and stake of each seat the roster at a snapshot has,
        /// built from its row as the node builds it.
        fn seats(row: &disk_format::AggregatedStakes, active_roster_max_n: usize) -> Vec<(PubKeyID, zcash_primitives::bft::scheme::PublicKey, u64, u64)> {
            let disk_format::AggregatedStakes(stakes, hot_keys) = row;
            let members: Vec<zcash_primitives::transaction::RosterMember> = stakes
                .iter()
                .map(|&(pub_key, voting_power)| zcash_primitives::transaction::RosterMember {
                    pub_key,
                    voting_power,
                    hot_key: hot_keys.iter().find(|(finalizer, _)| *finalizer == pub_key).and_then(|(_, hot_key)| hot_key.kept().cloned()),
                    ..Default::default()
                })
                .collect();
            crate::new_network::bft::tenderlink_roster_for(&members, &HashSet::new())
                .into_iter()
                .take(active_roster_max_n)
                .map(|member| (member.pub_key, member.hot_key, member.key_version, member.stake))
                .collect()
        }

        /// Takes out of `asleep` the identities `block` names, whose hot keys a chain takes in with
        /// it, and those whose stake reads a zat at `chain`'s tip, which it counts.
        fn count_woken(asleep: &mut BTreeSet<PubKeyID>, block: &Block, chain: &Chain) -> u32 {
            let chain_id = chain.network().genesis_hash().0;
            for action in block.transactions.iter().filter_map(|transaction| transaction.staking_action()) {
                if let Some(address) = action.target_finalizer_address() {
                    asleep.remove(&address.identity(&chain_id));
                }
                if let Some(certificate) = action.hot_key_certificate() {
                    asleep.remove(&PubKeyID(certificate.identity()));
                }
            }
            let row = chain.aggregated_stakes.last().expect("the chain holds the block");
            let before = asleep.len();
            asleep.retain(|identity| !row.0.iter().any(|(finalizer, _stake)| finalizer == identity));
            (before - asleep.len()) as u32
        }

        /// A block's snapshot row, and the roster built from it, are a function of the chain alone.
        /// After every step three nodes on one chain hold the same rows and rosters: one that ran
        /// throughout, one that began its chain again from the database at a random finalized tip,
        /// and one that left for a fork at a random block and came back. Each tip's row also names
        /// the hot key that validation reads for each staked finalizer.
        ///
        /// Finalizers often lose every bond and convert their whole bank, which leaves them a part of
        /// a zat that later rewards grow to one. A node that begins its chain in between must still
        /// name their hot keys.
        ///
        /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
        #[test]
        fn snapshot_rows_do_not_depend_on_when_a_node_began_its_chain() {
            const FINALIZERS: u8 = 8;
            const SMALL_BOND_KEYS: u8 = 12;
            const LARGE_STAKE: u64 = 100_000_000;
            const RAN_THROUGHOUT: usize = 0;
            const RESTARTED: usize = 1;
            const FORKED: usize = 2;
            const NAMES: [&str; 3] = ["the node that ran throughout", "the restarted node", "the node that forked"];

            #[derive(Debug, Default)]
            struct Counts {
                taken: BTreeMap<String, u32>,
                blocks: u32,
                finalized_blocks: u32,
                reorgs: u32,
                restarts: u32,
                forks: u32,
                burned_bonds: u32,
                burned_banks: u32,
                /// Finalizers with a hot key whose stake read 0 zats where the restarted node began
                /// and grew to a zat with no action naming them.
                woken: u32,
            }

            let _init_guard = zebra_test::init();

            let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| rand::rng().next_u64());
            eprintln!("CROSSLINK_FUZZ_SEED={seed}");
            let mut rng = ChaCha20Rng::seed_from_u64(seed);

            let template: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
                .zcash_deserialize_into()
                .expect("the block vector deserializes");
            // Every network below has the default Testnet's genesis block, so one chain id.
            let chain_id = Network::new_default_testnet().genesis_hash().0;
            let finalizers = make_finalizers(&chain_id, FINALIZERS, 12);
            let mut counts = Counts::default();

            // About four runs in five wake a finalizer. More than `RUNS` runs happen only until one
            // has, so the last assertion fails by chance less than once in a million even if only
            // one run in 17 does.
            let mut run = 0;
            while run < RUNS || (counts.woken == 0 && run < 10 * RUNS) {
                let day_window = rng.random_range(1..=3);
                let staking = StakingParameters {
                    period: day_window + rng.random_range(0..=3),
                    day_window,
                    action_delay: day_window + rng.random_range(1..=4),
                };
                // A part of a zat grows only in a seat of the roster, so most runs seat every finalizer.
                let active_roster_max_n = if rng.random_ratio(2, 3) {
                    usize::from(FINALIZERS) + rng.random_range(0..=8)
                } else {
                    rng.random_range(2..=5)
                };
                let network = network_with(staking, active_roster_max_n);
                assert_eq!(network.genesis_hash().0, chain_id);
                // The database has no genesis block, which the format checks at shutdown would refuse.
                let finalized_state = FinalizedState::new_with_debug(&Config::ephemeral(), &network, true, false)
                    .expect("opening an ephemeral database should succeed");
                let db = &finalized_state.db;

                let pos_start = network.pos_issuance_start_height().expect("Testnet pays staking issuance").0;
                let start = rng.random_range(pos_start + 1..pos_start + 1_000_000);

                let mut finalized_pools = ValueBalance::<NonNegative>::zero();
                finalized_pools.set_transparent_value_balance(ValueBalance::from_transparent_amount(zats(10u64.pow(15))));
                let trees = NoteCommitmentTrees::default();
                let mut finalized_tree = Arc::new(
                    HistoryTree::from_block(
                        &network,
                        block_at(&template, Height(start - 1), block::Hash([0; 32]), Vec::new()),
                        BlockCommitmentTreeRoots { sapling: &trees.sapling.root(), orchard: &trees.orchard.root(), ironwood: &trees.ironwood.root() },
                    )
                    .expect("a history tree starts from any block"),
                );
                let mut finalized_height = Height(start - 1);
                // A chain begun at the finalized tip, as `commit_new_chain` begins one.
                let begin = |height: Height, tree: &Arc<HistoryTree>, pools: ValueBalance<NonNegative>| {
                    let mut chain = Chain::new(
                        &network,
                        height,
                        NoteCommitmentTrees::default(),
                        tree.clone(),
                        pools,
                        db.all_bonds(),
                        db.staking_pool(),
                        std::iter::empty(),
                    );
                    chain.hold_staked_hot_keys(db);
                    chain
                };
                let asleep_in = |chain: &Chain| -> BTreeSet<PubKeyID> {
                    let stakes = chain.staking_pool.stakes().into_iter();
                    stakes.filter(|(finalizer, stake)| *stake == 0 && db.finalizer_hot_key(finalizer).is_some()).map(|(finalizer, _stake)| finalizer).collect()
                };

                let mut nodes: [Chain; 3] = std::array::from_fn(|_| begin(finalized_height, &finalized_tree, finalized_pools));
                let mut asleep: BTreeSet<PubKeyID> = BTreeSet::new();
                let mut tip = start - 1;
                let mut tip_hash = block::Hash([0; 32]);
                let mut steps: Vec<Taken> = Vec::new();
                let mut coins: HashMap<transparent::OutPoint, transparent::OrderedUtxo> = HashMap::new();
                let mut unique = 0u32;

                for step_n in 0..rng.random_range(100..=400) {
                    let context = format!("seed {seed} run {run} step {step_n} tip {tip}");
                    let op = rng.random_range(0..100);

                    if steps.len() >= 2 && (op < 25 || steps.len() > 12) {
                        let row = sorted(nodes[RAN_THROUGHOUT].aggregated_stakes[0].clone());
                        for node in [RESTARTED, FORKED] {
                            let (_block, _treestate, staking) = nodes[node].pop_root();
                            assert_eq!(sorted(staking.aggregated_stakes), row, "{context}: {} finalizes another row", NAMES[node]);
                        }
                        let (height, hash) = finalize_root(&mut nodes[RAN_THROUGHOUT], db, &coins, finalized_pools, &context);
                        assert_eq!(db.aggregated_snapshot(&hash).map(sorted), Some(row), "{context}: the database's row at {height:?} differs from the chain's");
                        finalized_height = height;
                        finalized_pools = db.finalized_value_pool();
                        finalized_tree = steps.remove(0).history_tree;
                        counts.finalized_blocks += 1;
                    } else if !steps.is_empty() && op < 32 {
                        // Reorganize: every node undoes blocks, and later steps build others.
                        let depth = if rng.random_ratio(1, 8) { steps.len() } else { rng.random_range(1..=steps.len()) };
                        for _ in 0..depth {
                            tip_hash = steps.pop().expect("the depth is at most the length").parent;
                            tip -= 1;
                            if steps.is_empty() {
                                nodes = std::array::from_fn(|_| begin(finalized_height, &finalized_tree, finalized_pools));
                                asleep = asleep_in(&nodes[RESTARTED]);
                            } else {
                                nodes.iter_mut().for_each(Chain::pop_tip);
                            }
                        }
                        counts.reorgs += 1;
                    } else if op < 38 {
                        let mut chain = begin(finalized_height, &finalized_tree, finalized_pools);
                        asleep = asleep_in(&chain);
                        for step in &steps {
                            chain = follow(chain, &step.block, &step.burned_bonds, &step.burned_banks, db, &coins, &context);
                            counts.woken += count_woken(&mut asleep, &step.block, &chain);
                        }
                        nodes[RESTARTED] = chain;
                        counts.restarts += 1;
                    } else if !steps.is_empty() && op < 44 {
                        // The blocks above the fork point go and come back.
                        let kept = rng.random_range(0..steps.len());
                        let mut chain = match kept.checked_sub(1) {
                            Some(last) => nodes[RAN_THROUGHOUT].fork(steps[last].block.hash()).expect("the chain holds its own blocks"),
                            None => begin(finalized_height, &finalized_tree, finalized_pools),
                        };
                        for step in &steps[kept..] {
                            chain = follow(chain, &step.block, &step.burned_bonds, &step.burned_banks, db, &coins, &context);
                        }
                        nodes[FORKED] = chain;
                        counts.forks += 1;
                    } else {
                        let height = Height(tip + 1);
                        // The state the block's actions are validated against.
                        let mut parent = nodes[RAN_THROUGHOUT].clone();
                        let (mut burned_bonds, mut burned_banks) = (BTreeSet::new(), Vec::new());
                        if rng.random_ratio(1, 25) {
                            burned_bonds = parent.bonds.keys().copied().collect();
                            burned_bonds.retain(|_| rng.random_bool(0.4));
                            burned_banks = finalizers.iter().map(|f| f.identity).filter(|_| rng.random_bool(0.4)).collect();
                        }
                        let burns = burn(&mut parent, &burned_bonds, &burned_banks);
                        counts.burned_bonds += burns.bonds.len() as u32;
                        counts.burned_banks += burns.banks.len() as u32;

                        let bft_final = if rng.random_ratio(3, 4) { tip } else { tip.saturating_sub(rng.random_range(0..=12)) };
                        let bft_final = Some(Height(bft_final));
                        let mut in_block: HashMap<BondKey, (TxId, PubKeyID)> = HashMap::new();
                        let mut in_block_conversions: HashMap<PubKeyID, TxId> = HashMap::new();
                        let mut candidates = Vec::new();
                        let mut transactions = Vec::new();

                        let mut planned = Vec::new();
                        // A large stake keeps the share price's growth slow, so a part of a zat
                        // lasts for some blocks. When its holder leaves, the next blocks' growth is
                        // fast. No random action picks its key.
                        let holder_leaves = rng.random_ratio(1, 10);
                        if holder_leaves || parent.staking_pool.pool_values().delegated < LARGE_STAKE {
                            planned.push(StakingAction::Create {
                                amount_zats: 10u64.pow(rng.random_range(8..=10)),
                                unique_pubkey: random_key(&mut rng),
                                bond_salt: BondSalt([0; 32]),
                                tag: zcash_primitives::bft::BondTag([0; 32]),
                                target_finalizer: finalizers[0].address,
                                signature: None,
                            });
                        }
                        // In key order, so that a seed replays.
                        let active_bonds_of = |finalizer: &Finalizer| -> BTreeMap<BondKey, TxId> {
                            let bonds = parent.bonds.iter();
                            bonds
                                .filter(|(_key, (bond, status))| bond.target_finalizer == finalizer.identity && matches!(status, BondStatusInChain::Active))
                                .map(|(key, (bond, _status))| (*key, bond.bond_txid))
                                .collect()
                        };
                        if holder_leaves {
                            for (unique_pubkey, spends) in active_bonds_of(&finalizers[0]) {
                                planned.push(StakingAction::Unbond { unique_pubkey, signature: None, spends });
                            }
                        }

                        // A finalizer converts its whole bank and loses every bond, that one too.
                        let mut moved: Vec<(BondKey, &Finalizer)> = Vec::new();
                        if rng.random_ratio(3, 10) {
                            let stakes = parent.staking_pool.stakes();
                            let staked: Vec<&Finalizer> =
                                finalizers[1..].iter().filter(|f| stakes.iter().any(|(identity, stake)| *identity == f.identity && *stake > 0)).collect();
                            if let Some(finalizer) = staked.choose(&mut rng).copied() {
                                moved.extend(active_bonds_of(finalizer).into_keys().map(|key| (key, finalizer)));
                                if check::bond::published_hot_key(&finalizer.identity, Some(&parent), db).is_none() {
                                    planned.push(StakingAction::PublishHotKey(finalizer.certificates[0].clone()));
                                }
                                let bank = parent.staking_pool.bank(finalizer.identity);
                                if bank > 0 {
                                    let key = random_key(&mut rng);
                                    planned.push(conversion(&parent, db, finalizer, key, bank, &in_block_conversions));
                                    moved.push((key, finalizer));
                                }
                            }
                        }

                        let mut planned = planned.into_iter();
                        let mut moved = moved.into_iter();
                        let mut actions_left = rng.random_range(0..=4);
                        loop {
                            let action = if let Some(action) = planned.next() {
                                action
                            } else if let Some((unique_pubkey, from)) = moved.next() {
                                let in_parent = || parent.bonds.get(&unique_pubkey).map(|(bond, _status)| bond.bond_txid);
                                // A refused conversion made no bond to move.
                                let Some(spends) = in_block.get(&unique_pubkey).map(|(txid, _target)| *txid).or_else(in_parent) else {
                                    continue;
                                };
                                StakingAction::Redelegate {
                                    unique_pubkey,
                                    signature: None,
                                    from_finalizer: from.address,
                                    to_finalizer: finalizers[0].address,
                                    spends,
                                }
                            } else if actions_left > 0 {
                                actions_left -= 1;
                                let mut action = fresh(&mut rng, &parent, db, &finalizers, SMALL_BOND_KEYS, &in_block, &in_block_conversions);
                                match &mut action {
                                    StakingAction::Create { amount_zats, .. } => {
                                        let power = if rng.random_ratio(1, 10) { rng.random_range(3..=9) } else { rng.random_range(0..=4) };
                                        *amount_zats = 10u64.pow(power);
                                    }
                                    // They would name most finalizers every few blocks.
                                    StakingAction::Redelegate { .. } if rng.random_ratio(3, 4) => continue,
                                    _ => {}
                                }
                                action
                            } else {
                                break;
                            };
                            let mut coin = None;
                            if let StakingAction::Create { amount_zats, .. } = &action {
                                let mut hash = [0u8; 32];
                                hash[..4].copy_from_slice(&(unique + 1).to_le_bytes());
                                let outpoint = transparent::OutPoint { hash: transaction::Hash(hash), index: 0 };
                                let output = transparent::Output::new(zats(*amount_zats), transparent::Script::new(&[]));
                                coins.insert(outpoint, transparent::OrderedUtxo::new(output, Height(1), 1));
                                coin = Some(outpoint);
                            }
                            let Made { transaction, hash, action, .. } = make(action, coin, &mut unique);
                            candidates.push((action.clone(), hash));
                            let invalid = check::bond::invalid_staking_actions_when_finalized(&candidates, height, bft_final, &parent, db);
                            if invalid.contains(&(candidates.len() - 1)) {
                                // A refused action leaves the ones after it as if it were not there.
                                candidates.pop();
                                continue;
                            }
                            transactions.push(transaction);
                            *counts.taken.entry(format!("{:?}", action.kind())).or_default() += 1;

                            let key = action.bond_key().unwrap_or_default();
                            match action.kind() {
                                StakingActionKind::Create | StakingActionKind::Redelegate => {
                                    in_block.insert(key, (TxId::from(hash), action.target_finalizer(&chain_id)));
                                }
                                StakingActionKind::ConvertFinalizerReward => {
                                    let target = action.target_finalizer(&chain_id);
                                    in_block.insert(key, (TxId::from(hash), target));
                                    in_block_conversions.insert(target, TxId::from(hash));
                                }
                                StakingActionKind::Withdraw => {
                                    in_block.remove(&key);
                                }
                                StakingActionKind::Unbond | StakingActionKind::PublishHotKey | StakingActionKind::Null => {}
                            }
                        }

                        let block = block_at(&template, height, tip_hash, transactions);
                        for node in &mut nodes {
                            *node = follow(std::mem::take(node), &block, &burned_bonds, &burned_banks, db, &coins, &context);
                        }
                        counts.woken += count_woken(&mut asleep, &block, &nodes[RESTARTED]);
                        tip += 1;
                        let parent = std::mem::replace(&mut tip_hash, block.hash());
                        let history_tree = nodes[RAN_THROUGHOUT].history_block_commitment_tree();
                        steps.push(Taken { parent, block, burned_bonds, burned_banks, history_tree });
                        counts.blocks += 1;
                    }

                    let rows_of = |node: usize| -> Vec<disk_format::AggregatedStakes> { nodes[node].aggregated_stakes.iter().cloned().map(sorted).collect() };
                    let expected = rows_of(RAN_THROUGHOUT);
                    assert_eq!(expected.len(), steps.len(), "{context}: the chain holds a row for each of its blocks");
                    for node in [RESTARTED, FORKED] {
                        let rows = rows_of(node);
                        assert_eq!(rows, expected, "{context}: {} holds other snapshot rows than {}", NAMES[node], NAMES[RAN_THROUGHOUT]);
                        for (row, expected) in rows.iter().zip(&expected) {
                            assert_eq!(
                                seats(row, active_roster_max_n),
                                seats(expected, active_roster_max_n),
                                "{context}: {} has another roster than {}",
                                NAMES[node],
                                NAMES[RAN_THROUGHOUT],
                            );
                        }
                    }
                    if let Some(disk_format::AggregatedStakes(stakes, hot_keys)) = expected.last() {
                        let in_force: Vec<(PubKeyID, u64)> = stakes
                            .iter()
                            .filter_map(|(finalizer, _stake)| {
                                let published = check::bond::published_hot_key(finalizer, Some(&nodes[RAN_THROUGHOUT]), db)?;
                                Some((*finalizer, published.key_version))
                            })
                            .collect();
                        let named: Vec<(PubKeyID, u64)> = hot_keys.iter().map(|(finalizer, hot_key)| (*finalizer, hot_key.key_version())).collect();
                        assert_eq!(named, in_force, "{context}: the tip's row does not name the hot keys in force");
                    }
                }
                run += 1;
            }

            eprintln!("{run} runs: {counts:?}");
            assert_eq!(counts.taken.len(), 6, "{counts:?}");
            assert!(counts.finalized_blocks > 0 && counts.reorgs > 0 && counts.restarts > 0 && counts.forks > 0, "{counts:?}");
            assert!(counts.burned_bonds > 0 && counts.burned_banks > 0 && counts.woken > 0, "{counts:?}");
        }

        /// A block whose staking share has no holder to receive it adds that share to the NSM value
        /// balance, and the chain goes on. Each run has a stretch of blocks with nothing at stake:
        /// one over the roster height and the finality height, one that begins between the two, or
        /// one that begins past both. Bonds made after it earn as any others do.
        ///
        /// After every step three nodes on one chain hold the same staking state: one that ran
        /// throughout, one that began its chain again from the database, and one that left for a
        /// fork and came back.
        ///
        /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
        #[test]
        fn a_staking_share_with_no_holder_goes_to_the_nsm_value_balance() {
            const RUNS: u32 = 30;
            const SMALL_BOND_KEYS: u8 = 6;
            const NAMES: [&str; 3] = ["the node that ran throughout", "the restarted node", "the node that forked"];

            #[derive(Debug, Default)]
            struct Counts {
                /// Runs by where the stretch with nothing at stake begins.
                runs: [u32; 3],
                blocks: u32,
                shares_with_no_holder: [u32; 3],
                shares_paid_after: [u32; 3],
                unbonded_to_nothing: u32,
                burned_to_nothing: u32,
                finalized_blocks: u32,
                reorgs: u32,
                restarts: u32,
                forks: u32,
            }

            let _init_guard = zebra_test::init();

            let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| rand::rng().next_u64());
            eprintln!("CROSSLINK_FUZZ_SEED={seed}");
            let mut rng = ChaCha20Rng::seed_from_u64(seed);

            let template: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
                .zcash_deserialize_into()
                .expect("the block vector deserializes");
            let defaults = Network::new_default_testnet().crosslink_parameters();
            let activation_height = defaults.bootstrap.activation_height().expect("the default Testnet starts BFT from its chain");
            // Every network below has the default Testnet's genesis block, so one chain id.
            let chain_id = Network::new_default_testnet().genesis_hash().0;
            let finalizers = make_finalizers(&chain_id, 5, 12);
            let mut counts = Counts::default();

            for run in 0..RUNS {
                let case = (run % 3) as usize;
                // Crosslink activates at the start of a staking day.
                let periods: Vec<u32> = (2..=8).filter(|period| activation_height % period == 0).collect();
                let period = *periods.choose(&mut rng).expect("the activation height has a small divisor");
                let day_window = rng.random_range(1..=period.min(3));
                let staking = StakingParameters { period, day_window, action_delay: day_window + rng.random_range(1..=4) };
                // A whole staking day passes up to the roster height, and after it every bond can
                // unbond by the finality height.
                let roster_offset = period + day_window + rng.random_range(0..=6);
                let finality_offset = roster_offset + staking.action_delay + period + rng.random_range(1..=6);
                let network = network_of(zcash_primitives::bft::ZcashCrosslinkParameters {
                    bootstrap: zcash_primitives::bft::BftBootstrap::FromChain { activation_height, roster_offset, finality_offset },
                    finality_wait: 1,
                    staking,
                    active_roster_max_n: rng.random_range(1..=8),
                    ..defaults
                });
                assert_eq!(network.genesis_hash().0, chain_id);
                let roster_height = activation_height + roster_offset;
                let finality_height = activation_height + finality_offset;
                assert_eq!(network.pos_issuance_start_height(), Some(Height(finality_height)));

                // Finalizers are bonded to up to `staked_until` and from `staked_again`. In between
                // nothing is at stake, from `empty_from` on.
                let burns_all = case == 2 || (case == 1 && run % 2 == 0);
                let (staked_until, empty_from) = match case {
                    0 => (activation_height, activation_height + 1),
                    1 if burns_all => {
                        let until = rng.random_range(roster_height..finality_height);
                        (until, until + 1)
                    }
                    1 => (roster_height, finality_height),
                    _ => {
                        let until = finality_height + rng.random_range(0..=20);
                        (until, until + 1)
                    }
                };
                let staked_again = empty_from.max(finality_height) + rng.random_range(3..=30);
                let end = staked_again + period + rng.random_range(5..=25);
                counts.runs[case] += 1;

                // The database has no genesis block, which the format checks at shutdown would refuse.
                let finalized_state = FinalizedState::new_with_debug(&Config::ephemeral(), &network, true, false)
                    .expect("opening an ephemeral database should succeed");
                let db = &finalized_state.db;

                let mut finalized_pools = ValueBalance::<NonNegative>::zero();
                finalized_pools.set_transparent_value_balance(ValueBalance::from_transparent_amount(zats(10u64.pow(15))));
                let trees = NoteCommitmentTrees::default();
                let mut finalized_tree = Arc::new(
                    HistoryTree::from_block(
                        &network,
                        block_at(&template, Height(activation_height), block::Hash([0; 32]), Vec::new()),
                        BlockCommitmentTreeRoots { sapling: &trees.sapling.root(), orchard: &trees.orchard.root(), ironwood: &trees.ironwood.root() },
                    )
                    .expect("a history tree starts from any block"),
                );
                let mut finalized_height = Height(activation_height);
                // A chain begun at the finalized tip, as `commit_new_chain` begins one.
                let begin = |height: Height, tree: &Arc<HistoryTree>, pools: ValueBalance<NonNegative>| {
                    let mut chain = Chain::new(
                        &network,
                        height,
                        NoteCommitmentTrees::default(),
                        tree.clone(),
                        pools,
                        db.all_bonds(),
                        db.staking_pool(),
                        std::iter::empty(),
                    );
                    chain.hold_staked_hot_keys(db);
                    chain
                };

                let mut nodes: [Chain; 3] = std::array::from_fn(|_| begin(finalized_height, &finalized_tree, finalized_pools));
                let mut tip = activation_height;
                let mut tip_hash = block::Hash([0; 32]);
                let mut steps: Vec<Taken> = Vec::new();
                let mut coins: HashMap<transparent::OutPoint, transparent::OrderedUtxo> = HashMap::new();
                let mut unique = 0u32;

                while tip < end {
                    let context = format!("seed {seed} run {run} tip {tip}, roster height {roster_height}, finality height {finality_height}");
                    let op = rng.random_range(0..100);

                    if steps.len() >= 2 && (op < 25 || steps.len() > 12) {
                        for node in &mut nodes[1..] {
                            node.pop_root();
                        }
                        let (height, _hash) = finalize_root(&mut nodes[0], db, &coins, finalized_pools, &context);
                        finalized_height = height;
                        finalized_pools = db.finalized_value_pool();
                        finalized_tree = steps.remove(0).history_tree;
                        counts.finalized_blocks += 1;
                    } else if !steps.is_empty() && op < 29 {
                        // Reorganize: every node undoes blocks, and later steps build others.
                        for _ in 0..rng.random_range(1..=steps.len()) {
                            tip_hash = steps.pop().expect("the depth is at most the length").parent;
                            tip -= 1;
                            if steps.is_empty() {
                                nodes = std::array::from_fn(|_| begin(finalized_height, &finalized_tree, finalized_pools));
                            } else {
                                nodes.iter_mut().for_each(Chain::pop_tip);
                            }
                        }
                        counts.reorgs += 1;
                    } else if op < 36 {
                        let mut chain = begin(finalized_height, &finalized_tree, finalized_pools);
                        for step in &steps {
                            chain = follow(chain, &step.block, &step.burned_bonds, &step.burned_banks, db, &coins, &context);
                        }
                        nodes[1] = chain;
                        counts.restarts += 1;
                    } else if !steps.is_empty() && op < 43 {
                        // The blocks above the fork point go and come back.
                        let kept = rng.random_range(0..steps.len());
                        let mut chain = match kept.checked_sub(1) {
                            Some(last) => nodes[0].fork(steps[last].block.hash()).expect("the chain holds its own blocks"),
                            None => begin(finalized_height, &finalized_tree, finalized_pools),
                        };
                        for step in &steps[kept..] {
                            chain = follow(chain, &step.block, &step.burned_bonds, &step.burned_banks, db, &coins, &context);
                        }
                        nodes[2] = chain;
                        counts.forks += 1;
                    } else {
                        let height = Height(tip + 1);
                        let staked = height.0 <= staked_until || height.0 >= staked_again;
                        let before = nodes[0].chain_value_pools;
                        // The state the block's actions are validated against.
                        let mut parent = nodes[0].clone();
                        let (mut burned_bonds, mut burned_banks) = (BTreeSet::new(), Vec::new());
                        if burns_all && height.0 == empty_from {
                            let bonds = parent.bonds.iter();
                            burned_bonds = bonds.filter(|(_key, (_bond, status))| matches!(status, BondStatusInChain::Active)).map(|(key, _)| *key).collect();
                            burned_banks = finalizers.iter().map(|f| f.identity).collect();
                        }
                        burn(&mut parent, &burned_bonds, &burned_banks);

                        // With no roster at the roster height, BFT never finalizes anything.
                        let bft_final = (case != 0).then(|| Height(tip.saturating_sub(rng.random_range(0..=6))));
                        let mut in_block: HashMap<BondKey, (TxId, PubKeyID)> = HashMap::new();
                        let mut in_block_conversions: HashMap<PubKeyID, TxId> = HashMap::new();
                        let mut candidates = Vec::new();
                        let mut transactions = Vec::new();
                        // Value the block's actions bring into the staking pools, and take out of them.
                        let (mut deposited, mut withdrawn) = (0u64, 0u64);

                        let mut planned = Vec::new();
                        if staked && parent.staking_pool.pool_values().delegated == 0 {
                            planned.push(StakingAction::Create {
                                amount_zats: 10u64.pow(rng.random_range(0..=10)),
                                unique_pubkey: random_key(&mut rng),
                                bond_salt: BondSalt([0; 32]),
                                tag: zcash_primitives::bft::BondTag([0; 32]),
                                target_finalizer: finalizers[rng.random_range(0..finalizers.len())].address,
                                signature: None,
                            });
                        } else if !staked {
                            // In key order, so that a seed replays.
                            let bonds = parent.bonds.iter();
                            let active: BTreeMap<BondKey, TxId> = bonds
                                .filter(|(_key, (_bond, status))| matches!(status, BondStatusInChain::Active))
                                .map(|(key, (bond, _status))| (*key, bond.bond_txid))
                                .collect();
                            planned.extend(active.into_iter().map(|(unique_pubkey, spends)| StakingAction::Unbond { unique_pubkey, signature: None, spends }));
                        }
                        for _ in 0..rng.random_range(0..=3) {
                            planned.push(fresh(&mut rng, &parent, db, &finalizers, SMALL_BOND_KEYS, &in_block, &in_block_conversions));
                        }

                        for action in planned {
                            match action.kind() {
                                StakingActionKind::Create if !staked => continue,
                                // The stake lasts to the roster height.
                                StakingActionKind::Unbond if height.0 <= roster_height => continue,
                                _ => {}
                            }
                            let mut coin = None;
                            if let StakingAction::Create { amount_zats, .. } = &action {
                                let mut hash = [0u8; 32];
                                hash[..4].copy_from_slice(&(unique + 1).to_le_bytes());
                                let outpoint = transparent::OutPoint { hash: transaction::Hash(hash), index: 0 };
                                let output = transparent::Output::new(zats(*amount_zats), transparent::Script::new(&[]));
                                coins.insert(outpoint, transparent::OrderedUtxo::new(output, Height(1), 1));
                                coin = Some(outpoint);
                            }
                            let Made { transaction, hash, action, .. } = make(action, coin, &mut unique);
                            candidates.push((action.clone(), hash));
                            let invalid = check::bond::invalid_staking_actions_when_finalized(&candidates, height, bft_final, &parent, db);
                            if invalid.contains(&(candidates.len() - 1)) {
                                // A refused action leaves the ones after it as if it were not there.
                                candidates.pop();
                                continue;
                            }
                            transactions.push(transaction);

                            let key = action.bond_key().unwrap_or_default();
                            match action.kind() {
                                StakingActionKind::Create | StakingActionKind::Redelegate => {
                                    if action.kind() == StakingActionKind::Create {
                                        deposited += action.amount_zats();
                                    }
                                    in_block.insert(key, (TxId::from(hash), action.target_finalizer(&chain_id)));
                                }
                                StakingActionKind::ConvertFinalizerReward => {
                                    let target = action.target_finalizer(&chain_id);
                                    in_block.insert(key, (TxId::from(hash), target));
                                    in_block_conversions.insert(target, TxId::from(hash));
                                }
                                StakingActionKind::Withdraw => {
                                    withdrawn += action.amount_zats();
                                    in_block.remove(&key);
                                }
                                StakingActionKind::Unbond | StakingActionKind::PublishHotKey | StakingActionKind::Null => {}
                            }
                        }

                        let block = block_at(&template, height, tip_hash, transactions);
                        // What the block's transactions put into the NSM value balance: the share of
                        // their fees that ZIP 235 removes from circulation.
                        let change = ContextuallyVerifiedBlock::with_block_and_spent_utxos(
                            block.clone().prepare(),
                            spent_coins(&block, &coins),
                            DeferredPoolBalanceChange::zero(),
                            &network,
                            before,
                        )
                        .unwrap_or_else(|error| panic!("{context}: the block's pools have no change: {error:?}"))
                        .chain_value_pool_change;
                        let fees_removed = u64::try_from(i64::from(change.nsm_amount())).expect("a block only adds to the NSM value balance");
                        let share = crate::service::pos_block_reward(height, &network, before).expect("the subsidy is valid at every height");
                        assert_eq!(share > 0, height.0 >= finality_height, "{context}: a block pays a staking share from the finality height");

                        for node in &mut nodes {
                            *node = follow(std::mem::take(node), &block, &burned_bonds, &burned_banks, db, &coins, &context);
                        }

                        let after = nodes[0].chain_value_pools;
                        let held = |pools: &ValueBalance<NonNegative>| {
                            let (bonded, unbonded, banked) = tracked_pools(pools);
                            bonded + unbonded + banked
                        };
                        let nsm = |pools: &ValueBalance<NonNegative>| u64::from(pools.nsm_amount());
                        assert_eq!(
                            held(&after) + nsm(&after),
                            held(&before) + nsm(&before) + fees_removed + share + deposited - withdrawn,
                            "{context}: the block created or lost value",
                        );
                        let (bonded, _unbonded, banked) = tracked_pools(&after);
                        if (empty_from..staked_again).contains(&height.0) {
                            assert_eq!((bonded, banked), (0, 0), "{context}: nothing is at stake");
                            assert!(nsm(&after) >= nsm(&before) + fees_removed + share, "{context}: the share is not in the NSM value balance");
                            counts.shares_with_no_holder[case] += (share > 0) as u32;
                            counts.burned_to_nothing += !burned_bonds.is_empty() as u32;
                            counts.unbonded_to_nothing += (case == 1 && !burns_all && height.0 == finality_height) as u32;
                        } else if case != 0 && height.0 == roster_height {
                            assert!(bonded > 0, "{context}: a finalizer has stake at the roster height");
                        } else if height.0 >= staked_again && bonded > 0 {
                            assert!(nsm(&after) < nsm(&before) + fees_removed + share, "{context}: the bonds earned nothing");
                            counts.shares_paid_after[case] += 1;
                        }

                        tip += 1;
                        let parent = std::mem::replace(&mut tip_hash, block.hash());
                        let history_tree = nodes[0].history_block_commitment_tree();
                        steps.push(Taken { parent, block, burned_bonds, burned_banks, history_tree });
                        counts.blocks += 1;
                    }

                    let rows_of = |chain: &Chain| -> Vec<disk_format::AggregatedStakes> { chain.aggregated_stakes.iter().cloned().map(sorted).collect() };
                    let (expected, expected_rows) = (view(&nodes[0], db, &finalizers), rows_of(&nodes[0]));
                    for (node, name) in nodes.iter().zip(NAMES).skip(1) {
                        assert_eq!(view(node, db, &finalizers), expected, "{context}: {name} holds another staking state than {}", NAMES[0]);
                        assert_eq!(rows_of(node), expected_rows, "{context}: {name} holds other snapshot rows than {}", NAMES[0]);
                    }
                    assert_pools_cover_holders(&nodes[0], &context);
                }
            }

            eprintln!("{counts:?}");
            assert!(counts.shares_with_no_holder.iter().chain(&counts.shares_paid_after).all(|&n| n > 0), "{counts:?}");
            assert!(counts.burned_to_nothing > 0 && counts.unbonded_to_nothing > 0,"{counts:?}");
            assert!(counts.finalized_blocks > 0 && counts.reorgs > 0 && counts.restarts > 0 && counts.forks > 0, "{counts:?}");
        }
    }
}
