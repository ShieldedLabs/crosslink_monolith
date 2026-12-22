//! [`Chain`] implements a single non-finalized blockchain,
//! starting at the finalized tip.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::{Deref, DerefMut, RangeInclusive},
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
    primitives::Groth16Proof,
    sapling,
    serialization::ZcashSerialize as _,
    sprout,
    subtree::{NoteCommitmentSubtree, NoteCommitmentSubtreeData, NoteCommitmentSubtreeIndex},
    transaction::{
        self,
        Transaction::{self, *},
    },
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
    },
    ContextuallyVerifiedBlock, HashOrHeight, OutputLocation, TransactionLocation,
    ValidateContextError,
};

#[cfg(feature = "indexer")]
use crate::request::Spend;

use self::index::TransparentTransfers;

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
}

/// Spending transaction id type when the `indexer` feature is selected.
#[cfg(feature = "indexer")]
pub(crate) type SpendingTransactionId = transaction::Hash;

/// Spending transaction id type when the `indexer` feature is not selected.
#[cfg(not(feature = "indexer"))]
pub(crate) type SpendingTransactionId = ();

/// The status of a delegation bond in the non-finalized chain.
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
    /// Bond has been withdrawn (second transaction completed).
    Withdrawn {
        /// The transaction location where withdrawal occurred.
        withdrawn_at: disk_format::TransactionLocation,
        /// Where unbonding began, so a reverted withdrawal can restore it. `None` only for
        /// bonds loaded already withdrawn from finalized state, which are never reverted.
        unbonded_at: Option<disk_format::TransactionLocation>,
    },
    /// Bond was burned by a social slashing fork
    Burned,
}

/// The status as the finalized state stores it, which keeps no unbonding location for a
/// withdrawn bond.
impl From<BondStatusInChain> for disk_format::BondStatus {
    fn from(status: BondStatusInChain) -> Self {
        match status {
            BondStatusInChain::Active => disk_format::BondStatus::Active,
            BondStatusInChain::Unbonding { unbonded_at } => disk_format::BondStatus::Unbonding { unbonded_at },
            BondStatusInChain::Withdrawn { withdrawn_at, .. } => disk_format::BondStatus::Withdrawn { withdrawn_at },
            BondStatusInChain::Burned => disk_format::BondStatus::Burned,
        }
    }
}

/// What a slashfork's slash burns took at its activation block, for a revert to restore.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashBurnReverts {
    /// Each burned bond's status before the burn.
    pub bonds: Vec<(disk_format::BondKey, BondStatusInChain)>,
    /// Each emptied reward bank's balance before the burn.
    pub banks: Vec<(PubKeyID, u64)>,
}

/// The internal state of [`Chain`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ChainInner {
    // Blocks, heights, hashes, and transaction locations
    //
    /// The contextually valid blocks which form this non-finalized partial chain, in height order.
    pub(crate) blocks: BTreeMap<block::Height, ContextuallyVerifiedBlock>,

    /// An index of block heights for each block hash in `blocks`.
    pub height_by_hash: HashMap<block::Hash, block::Height>,

    /// An index of [`TransactionLocation`]s for each transaction hash in `blocks`.
    pub tx_loc_by_hash: HashMap<transaction::Hash, TransactionLocation>,

    // Transparent outputs and spends
    //
    /// The [`transparent::Utxo`]s created by `blocks`.
    ///
    /// Note that these UTXOs may not be unspent.
    /// Outputs can be spent by later transactions or blocks in the chain.
    //
    // TODO: replace OutPoint with OutputLocation?
    pub(crate) created_utxos: HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
    /// The spending transaction ids by [`transparent::OutPoint`]s spent by `blocks`,
    /// including spent outputs created by earlier transactions or blocks in the chain.
    ///
    /// Note: Spending transaction ids are only tracked when the `indexer` feature is selected.
    pub(crate) spent_utxos: HashMap<transparent::OutPoint, SpendingTransactionId>,

    // Delegation Bonds
    //
    /// Delegation bonds created or operated on by blocks in this chain.
    /// Maps BondKey -> (DelegationBond, BondStatusInChain).
    /// We store the full bond data and status to support chain reorgs.
    pub(crate) delegation_bonds:
        HashMap<disk_format::BondKey, (disk_format::DelegationBond, BondStatusInChain)>,

    /// Staking rewards distributed to each bond at each block height.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    /// Used for exact reverting without rounding issues.
    pub(crate) bond_rewards: Vec<Vec<(disk_format::BondKey, u64)>>,

    /// Finalizer reward banks: unconverted commission per finalizer key, seeded from
    /// the finalized state and updated by issuance and Convert actions in this chain.
    pub(crate) finalizer_rewards: HashMap<PubKeyID, u64>,

    /// Commission credited to each finalizer at each block height, the bank-side
    /// twin of `bond_rewards`, for exact reverting.
    pub(crate) finalizer_commissions: Vec<Vec<(PubKeyID, u64)>>,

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

    /// Pre-block target finalizers for bonds that were retargeted at each block height.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    /// Stores the target finalizer BEFORE the retarget, so we can restore it on revert.
    pub(crate) bond_retargets: Vec<HashMap<disk_format::BondKey, PubKeyID>>,

    /// Pre-block txids of bonds an action spent at each block height.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    /// Stores the stored bond txid BEFORE the block's first spend, so we can restore it on revert.
    pub(crate) bond_txids: Vec<HashMap<disk_format::BondKey, Option<TxId>>>,

    /// Pre-burn (key, status) per bond burned at each block height, to restore on revert.
    /// Indexed by block position in the chain (0 = first non-finalized block).
    pub(crate) bond_burns: Vec<Vec<(disk_format::BondKey, BondStatusInChain)>>,

    /// Prior balance per slashed finalizer's reward bank emptied at each block height, to
    /// add back on revert. Indexed by block position in the chain (0 = first non-finalized block).
    pub(crate) bank_burns: Vec<Vec<(PubKeyID, u64)>>,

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
    pub(crate) sprout_nullifiers: HashMap<sprout::Nullifier, SpendingTransactionId>,
    /// The Sapling nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) sapling_nullifiers: HashMap<sapling::Nullifier, SpendingTransactionId>,
    /// The Orchard nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) orchard_nullifiers: HashMap<orchard::Nullifier, SpendingTransactionId>,
    /// The Ironwood nullifiers revealed by `blocks` and, if the `indexer` feature is selected,
    /// the id of the transaction that revealed them.
    pub(crate) ironwood_nullifiers: HashMap<ironwood::Nullifier, SpendingTransactionId>,

    // Transparent Transfers
    // TODO: move to the transparent section
    //
    /// Partial transparent address index data from `blocks`.
    pub(super) partial_transparent_transfers: HashMap<transparent::Address, TransparentTransfers>,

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
        finalized_bonds: impl IntoIterator<Item = (disk_format::BondKey, disk_format::DelegationBond, disk_format::BondStatus)>,
        finalized_finalizer_rewards: impl IntoIterator<Item = (PubKeyID, u64)>,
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
        let delegation_bonds: HashMap<_, _> = finalized_bonds
            .into_iter()
            .map(|(key, bond, status)| {
                let chain_status = match status {
                    disk_format::BondStatus::Active => BondStatusInChain::Active,
                    disk_format::BondStatus::Unbonding { unbonded_at } => BondStatusInChain::Unbonding { unbonded_at },
                    disk_format::BondStatus::Withdrawn { withdrawn_at } => BondStatusInChain::Withdrawn { withdrawn_at, unbonded_at: None },
                    disk_format::BondStatus::Burned => BondStatusInChain::Burned,
                };
                (key, (bond, chain_status))
            })
            .collect();

        let inner = ChainInner {
            blocks: Default::default(),
            height_by_hash: Default::default(),
            tx_loc_by_hash: Default::default(),
            created_utxos: Default::default(),
            spent_utxos: Default::default(),
            delegation_bonds,
            bond_rewards: Vec::new(),
            finalizer_rewards: finalized_finalizer_rewards.into_iter().collect(),
            finalizer_commissions: Vec::new(),
            aggregated_stakes: Vec::new(),
            hot_keys: finalized_hot_keys.into_iter().collect(),
            hot_key_reverts: Vec::new(),
            bond_retargets: Vec::new(),
            bond_txids: Vec::new(),
            bond_burns: Vec::new(),
            bank_burns: Vec::new(),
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
            partial_transparent_transfers: Default::default(),
            partial_cumulative_work: Default::default(),
            history_trees_by_height: Default::default(),
            chain_value_pools: finalized_tip_chain_value_pools,
            block_info_by_height: Default::default(),
        };

        let mut chain = Self {
            network: network.clone(),
            inner,
            last_fork_height: None,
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
    /// Note: a [`ContextuallyVerifiedBlock`] isn't actually contextually valid until
    /// [`Self::update_chain_tip_with`] returns success.
    #[instrument(level = "debug", skip(self, block), fields(block = %block.block))]
    pub fn push(mut self, block: ContextuallyVerifiedBlock) -> Result<Chain, ValidateContextError> {
        // update cumulative data members
        self.update_chain_tip_with(&block)?;

        tracing::debug!(block = %block.block, "adding block to chain");
        self.blocks.insert(block.height, block);

        Ok(self)
    }

    /// Pops the lowest height block of the non-finalized portion of a chain,
    /// and returns it with its associated treestate, bond rewards, finalizer commissions,
    /// burned bonds, and unbonding amounts for that block.
    #[instrument(level = "debug", skip(self))]
    pub(crate) fn pop_root(&mut self) -> (ContextuallyVerifiedBlock, Treestate, Vec<(BondKey, u64)>, Vec<(PubKeyID, u64)>, Vec<BondKey>, Vec<PubKeyID>, Vec<(BondKey, u64)>) {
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

        // Extract bond rewards for this block BEFORE revert_chain_with discards them
        let bond_rewards = if !self.bond_rewards.is_empty() {
            self.bond_rewards.remove(0)
        } else {
            Vec::new()
        };
        let finalizer_commissions = if !self.finalizer_commissions.is_empty() {
            self.finalizer_commissions.remove(0)
        } else {
            Vec::new()
        };

        if !self.aggregated_stakes.is_empty() {
            self.aggregated_stakes.remove(0);
        }
        if !self.hot_key_reverts.is_empty() {
            self.hot_key_reverts.remove(0);
        }

        // Discard bond retargets for this block (not needed for finalized state)
        if !self.bond_retargets.is_empty() {
            self.bond_retargets.remove(0);
        }
        if !self.bond_txids.is_empty() {
            self.bond_txids.remove(0);
        }

        // Extract burned bond keys BEFORE revert_chain_with discards them (the burn is now permanent on finalization)
        let bond_burns: Vec<BondKey> = if !self.bond_burns.is_empty() {
            self.bond_burns.remove(0).into_iter().map(|(bond_key, _prev_status)| bond_key).collect()
        } else {
            Vec::new()
        };
        let bank_burns: Vec<PubKeyID> = if !self.bank_burns.is_empty() {
            self.bank_burns.remove(0).into_iter().map(|(finalizer, _prior)| finalizer).collect()
        } else {
            Vec::new()
        };

        // Extract full bond amounts for bonds that will be unbonded in this block
        // (needed for finalized state pool accounting)
        use zcash_primitives::transaction::StakingActionKind;
        let mut unbonding_amounts: Vec<(BondKey, u64)> = Vec::new();
        for tx in block.block.transactions.iter() {
            if let Some(staking_action) = tx.staking_action() {
                if staking_action.kind() == StakingActionKind::BeginDelegationUnbonding {
                    let bond_key = staking_action.bond_key();
                    let (bond, _status) = self.delegation_bonds.get(&bond_key)
                        .expect("bond must exist when unbonding");
                    unbonding_amounts.push((bond_key, bond.amount.into()));
                }
            }
        }

        // Update cumulative data members (this no longer discards bond_rewards since we extracted them above)
        self.revert_chain_with(&block, RevertPosition::Root);

        (block, treestate, bond_rewards, finalizer_commissions, bond_burns, bank_burns, unbonding_amounts)
    }

    /// Returns the block at the provided height and all of its descendant blocks.
    pub fn child_blocks(&self, block_height: &block::Height) -> Vec<ContextuallyVerifiedBlock> {
        self.blocks
            .range(block_height..)
            .map(|(_h, b)| b.clone())
            .collect()
    }

    /// Returns a new chain without the invalidated block or its descendants.
    pub fn invalidate_block(
        &self,
        block_hash: block::Hash,
    ) -> Option<(Self, Vec<ContextuallyVerifiedBlock>)> {
        let block_height = self.height_by_hash(block_hash)?;
        let mut new_chain = self.fork(block_hash)?;
        new_chain.pop_tip();
        new_chain.last_fork_height = self.last_fork_height.min(Some(block_height));
        Some((new_chain, self.child_blocks(&block_height)))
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

        self.blocks.get(&height)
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
    #[allow(dead_code)]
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

        self.revert_chain_with(&block, RevertPosition::Tip);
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
        self.blocks.values().next_back()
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

    /// Returns the unspent transaction outputs (UTXOs) in this non-finalized chain.
    ///
    /// Callers should also check the finalized state for available UTXOs.
    /// If UTXOs remain unspent when a block is finalized, they are stored in the finalized state,
    /// and removed from the relevant chain(s).
    pub fn unspent_utxos(&self) -> HashMap<transparent::OutPoint, transparent::OrderedUtxo> {
        let mut unspent_utxos = self.created_utxos.clone();
        unspent_utxos.retain(|outpoint, _utxo| !self.spent_utxos.contains_key(outpoint));

        unspent_utxos
    }

    /// Returns the [`transparent::Utxo`] pointed to by the given
    /// [`transparent::OutPoint`] if it was created by this chain.
    ///
    /// UTXOs are returned regardless of whether they have been spent.
    pub fn created_utxo(&self, outpoint: &transparent::OutPoint) -> Option<transparent::Utxo> {
        self.created_utxos
            .get(outpoint)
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

    // Address index queries

    /// Returns the transparent transfers for `addresses` in this non-finalized chain.
    ///
    /// If none of the addresses have an address index, returns an empty iterator.
    ///
    /// # Correctness
    ///
    /// Callers should apply the returned indexes to the corresponding finalized state indexes.
    ///
    /// The combined result will only be correct if the chains match.
    /// The exact type of match varies by query.
    pub fn partial_transparent_indexes<'a>(
        &'a self,
        addresses: &'a HashSet<transparent::Address>,
    ) -> impl Iterator<Item = &'a TransparentTransfers> {
        addresses
            .iter()
            .flat_map(|address| self.partial_transparent_transfers.get(address))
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
        let (balance, received) = self.partial_transparent_indexes(addresses).fold(
            (Ok(Amount::zero()), 0u64),
            |(balance, received), transfers| {
                let balance = balance + transfers.balance();
                // Saturate: each per-address `received()` can already reach `u64::MAX`, so
                // summing several of them could overflow. Matches the finalized path (#10556).
                (balance, received.saturating_add(transfers.received()))
            },
        );

        (balance.expect("unexpected amount overflow"), received)
    }

    /// Returns the transparent UTXO changes for `addresses` in this non-finalized chain.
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
    pub fn partial_transparent_utxo_changes(
        &self,
        addresses: &HashSet<transparent::Address>,
    ) -> (
        BTreeMap<OutputLocation, transparent::Output>,
        BTreeSet<OutputLocation>,
    ) {
        let created_utxos = self
            .partial_transparent_indexes(addresses)
            .flat_map(|transfers| transfers.created_utxos())
            .map(|(out_loc, output)| (*out_loc, output.clone()))
            .collect();

        let spent_utxos = self
            .partial_transparent_indexes(addresses)
            .flat_map(|transfers| transfers.spent_utxos())
            .cloned()
            .collect();

        (created_utxos, spent_utxos)
    }

    /// Returns the [`transaction::Hash`]es used by `addresses` to receive or spend funds,
    /// in the non-finalized chain, filtered using the `query_height_range`.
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
    ) -> BTreeMap<TransactionLocation, transaction::Hash> {
        self.partial_transparent_indexes(addresses)
            .flat_map(|transfers| {
                transfers.tx_ids(&self.tx_loc_by_hash, query_height_range.clone())
            })
            .collect()
    }

    /// Update the chain tip with the `contextually_valid` block,
    /// running note commitment tree updates in parallel with other updates.
    ///
    /// Used to implement `update_chain_tip_with::<ContextuallyVerifiedBlock>`.
    #[instrument(skip(self, contextually_valid), fields(block = %contextually_valid.block))]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with_block_parallel(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        let height = contextually_valid.height;

        // Prepare data for parallel execution
        let mut nct = NoteCommitmentTrees {
            sprout: self.sprout_note_commitment_tree_for_tip(),
            sapling: self.sapling_note_commitment_tree_for_tip(),
            sapling_subtree: self.sapling_subtree_for_tip(),
            orchard: self.orchard_note_commitment_tree_for_tip(),
            orchard_subtree: self.orchard_subtree_for_tip(),
            ironwood: self.ironwood_note_commitment_tree_for_tip(),
            ironwood_subtree: self.ironwood_subtree_for_tip(),
        };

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

    /// Process a delegation bond from a staking action.
    ///
    /// Updates the chain's delegation bond state based on the staking action kind:
    /// - CreateNewDelegationBond: creates new bond
    /// - BeginDelegationUnbonding: looks up bond from self.delegation_bonds, updates status,
    ///   decreases staking_bonded pool, increases staking_unbonded pool
    /// - WithdrawDelegationBond: looks up bond from self.delegation_bonds and updates status
    fn update_chain_tip_with_delegation_bond(
        &mut self,
        staking_action: &zcash_primitives::transaction::StakingAction,
        _transaction_hash: &transaction::Hash,
        transaction_location: disk_format::TransactionLocation,
    ) -> Result<(), ValidateContextError> {
        let chain_id = self.network().genesis_hash().0;
        let ChainInner { chain_value_pools, delegation_bonds, bond_retargets, bond_txids, finalizer_rewards, hot_keys, hot_key_reverts, .. } = &mut self.inner;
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
        if staking_action.spends().is_some() {
            if let Some((bond, _status)) = delegation_bonds.get(&staking_action.bond_key()) {
                bond_txids
                    .last_mut()
                    .expect("bond_txids should have been initialized for this block")
                    .entry(staking_action.bond_key())
                    .or_insert(bond.bond_txid);
            }
        }
        crate::service::update_chain_tip_with_delegation_bond(
            chain_value_pools,
            delegation_bonds,
            bond_retargets,
            finalizer_rewards,
            &chain_id,
            staking_action,
            _transaction_hash,
            transaction_location
        )
    }

    /// Revert a delegation bond operation when a block is removed from the chain.
    ///
    /// This reverses the state changes made by `update_chain_tip_with_delegation_bond`:
    /// - CreateNewDelegationBond: removes bond from delegation_bonds
    /// - BeginDelegationUnbonding: changes status back from Unbonding to Active
    /// - WithdrawDelegationBond: changes status back from Withdrawn to Unbonding
    /// - RetargetDelegationBond: handled at block level via bond_retargets, not here
    fn revert_delegation_bond(
        &mut self,
        staking_action: &zcash_primitives::transaction::StakingAction,
        position: RevertPosition,
    ) {
        if position == RevertPosition::Root { return; }
        use zcash_primitives::transaction::StakingActionKind;

        let bond_key = staking_action.bond_key();

        match staking_action.kind() {
            StakingActionKind::CreateNewDelegationBond => {
                // Remove the bond that was created
                assert!(
                    self.delegation_bonds.remove(&bond_key).is_some(),
                    "bond must be present if it was added to chain"
                );
            }
            StakingActionKind::BeginDelegationUnbonding => {
                // Change status back from Unbonding to Active
                let (bond, status) = self.delegation_bonds.get_mut(&bond_key).expect(
                    "bond must be present if unbonding was added to chain"
                );
                assert!(matches!(*status, BondStatusInChain::Unbonding { .. }),
                    "bond should be unbonding if unbonding was added to chain");
                *status = BondStatusInChain::Active;
                let bond_amount = bond.amount;

                // Revert pool balances: move value back from unbonded to bonded
                let current_bonded = self.chain_value_pools.staking_bonded_amount();
                let new_bonded = (current_bonded + bond_amount)
                    .expect("reverting unbonding should not overflow bonded pool");
                self.chain_value_pools.set_staking_bonded_amount(new_bonded);

                let current_unbonded = self.chain_value_pools.staking_unbonded_amount();
                let new_unbonded = (current_unbonded - bond_amount)
                    .expect("reverting unbonding should not underflow unbonded pool");
                self.chain_value_pools.set_staking_unbonded_amount(new_unbonded);
            }
            StakingActionKind::WithdrawDelegationBond => {
                // Change status back from Withdrawn to Unbonding
                let (_bond, status) = self.delegation_bonds.get_mut(&bond_key).expect(
                    "bond must be present if withdrawal was added to chain"
                );
                let BondStatusInChain::Withdrawn { unbonded_at: Some(unbonded_at), .. } = *status else {
                    panic!("bond should be withdrawn, with a known unbonding location, if withdrawal was added to chain");
                };
                *status = BondStatusInChain::Unbonding { unbonded_at };
            }
            StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
                // Remove the bond and refund the bank; pools revert through the
                // transaction's value balance like every other tx.
                assert!(
                    self.delegation_bonds.remove(&bond_key).is_some(),
                    "bond must be present if it was added to chain"
                );
                let chain_id = self.network().genesis_hash().0;
                *self.finalizer_rewards.entry(staking_action.target_finalizer(&chain_id)).or_insert(0)
                    += staking_action.amount_zats();
            }
            // Hot keys are restored at block level, via hot_key_reverts.
            StakingActionKind::RetargetDelegationBond | StakingActionKind::PublishHotKey | StakingActionKind::Null => {}
        }
    }

    #[instrument(skip(self, contextually_valid), fields(block = %contextually_valid.block))]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with_block_except_trees(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        let (
            block,
            hash,
            height,
            new_outputs,
            spent_outputs,
            transaction_hashes,
            chain_value_pool_change,
            pos_payout,
        ) = (
            contextually_valid.block.as_ref(),
            contextually_valid.hash,
            contextually_valid.height,
            &contextually_valid.new_outputs,
            &contextually_valid.spent_outputs,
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

        // Initialize empty retargets map for this block (will be populated if any retargets occur)
        self.bond_retargets.push(HashMap::new());
        self.bond_txids.push(HashMap::new());
        self.bond_burns.push(Vec::new());
        self.bank_burns.push(Vec::new());
        self.hot_key_reverts.push(Vec::new());

        // for each transaction in block
        for (transaction_index, (transaction, transaction_hash)) in block
            .transactions
            .iter()
            .zip(transaction_hashes.iter().cloned())
            .enumerate()
        {
            let (
                inputs,
                outputs,
                joinsplit_data,
                sapling_shielded_data_per_spend_anchor,
                sapling_shielded_data_shared_anchor,
                orchard_shielded_data,
                ironwood_shielded_data,
            ) = match transaction.deref() {
                V4 {
                    inputs,
                    outputs,
                    joinsplit_data,
                    sapling_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    joinsplit_data,
                    sapling_shielded_data,
                    &None,
                    None,
                    None,
                ),
                V5 {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref(),
                    None,
                ),
                V6 {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ironwood_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref().map(|data| data.data()),
                    ironwood_shielded_data.as_ref(),
                ),

                // Crosslink carries the v6 body, so its bundles have the same shapes as V6.
                VCrosslink {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ironwood_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref().map(|data| data.data()),
                    ironwood_shielded_data.as_ref(),
                ),

                V1 { .. } | V2 { .. } | V3 { .. } => unreachable!(
                    "older transaction versions only exist in finalized blocks, because of the mandatory canopy checkpoint",
                ),
            };

            // Shielded-data updates run before the transparent updates and
            // the `tx_loc_by_hash` insert so that a duplicate transaction
            // (same hash → same nullifiers) is rejected with a clean
            // `Duplicate{Sprout|Sapling|Orchard}Nullifier` error by
            // `add_to_non_finalized_chain_unique` before reaching the
            // defense-in-depth assertions on `tx_loc_by_hash`,
            // `created_utxos`, and `spent_utxos` below.
            {
                #[cfg(not(feature = "indexer"))]
                let transaction_hash = ();

                self.update_chain_tip_with(&(joinsplit_data, &transaction_hash))?;
                self.update_chain_tip_with(&(
                    sapling_shielded_data_per_spend_anchor,
                    &transaction_hash,
                ))?;
                self.update_chain_tip_with(&(
                    sapling_shielded_data_shared_anchor,
                    &transaction_hash,
                ))?;
                self.update_chain_tip_with(&(orchard_shielded_data, &transaction_hash))?;

                // The Ironwood pool reuses orchard::ShieldedData, so its nullifiers are applied
                // through a distinct UpdateWith impl keyed on the ironwood::ShieldedData newtype
                // (which doesn't collide with the Orchard impl). It flows through the version match
                // above so a new tx version cannot silently skip it.
                self.update_chain_tip_with(&(ironwood_shielded_data, &transaction_hash))?;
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

            // add the utxos this produced
            self.update_chain_tip_with(&(outputs, &transaction_hash, new_outputs))?;
            // delete the utxos this consumed
            self.update_chain_tip_with(&(inputs, &transaction_hash, spent_outputs))?;

            // process delegation bonds if this transaction has a staking action
            if let Some(staking_action) = transaction.staking_action() {
                self.update_chain_tip_with_delegation_bond(
                    staking_action,
                    &transaction_hash,
                    transaction_location,
                )?;
            }

        }

        // update the chain value pool balances
        let size = block.zcash_serialized_size();
        self.update_chain_tip_with(&(*chain_value_pool_change, height, size))?;

        // PoS issuance is paid by EVERY block (zero before the Crosslink activation height):
        // the staking share goes 90/10 to bonds and their finalizers' banks.
        //
        // VARIABLE REWARD DISABLED. It paid only a block that advanced finality promptly, as
        // decided by the crosslink fat-pointer gate (`pos_payout`: cert changed vs the parent's,
        // carried no more than sigma + FINALITY_LIVENESS_ALLOWANCE above what it finalizes):
        //     let (bond_rewards, commissions) = if pos_payout { ... } else { (Vec::new(), Vec::new()) };
        // A block that pays nothing still pushes empty reward/commission entries, because both
        // logs are positional twins of the block list and `pop_tip` pops one entry per block.
        //
        // Nothing at stake (no active bond, every bank empty) means no issuance this
        // block; the two logs then hold empty entries.
        //
        // The amount is the staking share the consensus check already withheld from the
        // coinbase (`pos_subsidy`); a block that does not pay it burns it. No value pool moves
        // for a burn: the share was never issued.
        {
            crate::service::staking_trace::after_actions(self, hash, height);
            let ChainInner { delegation_bonds, finalizer_rewards, chain_value_pools, .. } = &mut self.inner;
            let _ = pos_payout; // variable reward disabled; see above
            let (bond_rewards, commissions) = if height.0 > 0 {
                let reward = crate::service::pos_block_reward(height, &self.network);
                network_trace::staking::record(|| format!("Issue {hash} {reward}"));
                crate::service::update_bonds_with_pos_issuance(&self.network, height, reward, delegation_bonds, finalizer_rewards)
            } else {
                (Vec::new(), Vec::new())
            };
            let to_bonds: u64 = bond_rewards.iter().map(|(_, r)| r).sum();
            let commission_total: u64 = commissions.iter().map(|(_, c)| c).sum();
            chain_value_pools.set_staking_bonded_amount((chain_value_pools.staking_bonded_amount() + Amount::new(to_bonds as i64)).unwrap());
            chain_value_pools.set_finalizer_rewards_amount((chain_value_pools.finalizer_rewards_amount() + Amount::new(commission_total as i64)).unwrap());
            self.bond_rewards.push(bond_rewards);
            self.finalizer_commissions.push(commissions);
            crate::service::staking_trace::after_rewards(self, hash);
        }

        // The validator set as of this block, taken once its bond state is final. `Chain` is the
        // only place that knows it for a block the finalized state does not hold yet.
        let active_bonds = self.delegation_bonds
            .values()
            .filter(|(_, status)| matches!(status, BondStatusInChain::Active))
            .map(|(bond, _)| (bond.target_finalizer, u64::from(bond.amount)));
        let banks = self.finalizer_rewards.iter().map(|(finalizer, bank)| (*finalizer, *bank));
        if network_trace::roster::enabled() {
            crate::new_network::bft::trace_stake_inputs(hash, height, active_bonds.clone(), banks.clone());
        }
        let stakes = crate::service::finalized_state::zebra_db::delegation::aggregate_stakes(active_bonds, banks);
        let hot_keys = crate::service::finalized_state::zebra_db::delegation::snapshot_hot_keys(
            &stakes,
            |finalizer| self.hot_keys.get(finalizer).cloned(),
            self.network.crosslink_parameters().active_roster_max_n,
        );
        self.aggregated_stakes.push(disk_format::AggregatedStakes(stakes, hot_keys));
        Ok(())
    }

    /// The identities this chain's snapshot rows may name: every target of an active bond, and
    /// every finalizer with a non-empty bank.
    pub(crate) fn staked_identities(&self) -> Vec<PubKeyID> {
        let mut identities: Vec<PubKeyID> = self
            .delegation_bonds
            .values()
            .filter(|(_, status)| matches!(status, BondStatusInChain::Active))
            .map(|(bond, _)| bond.target_finalizer)
            .chain(self.finalizer_rewards.iter().filter(|(_, bank)| **bank != 0).map(|(finalizer, _)| *finalizer))
            .collect();
        identities.sort();
        identities.dedup();
        identities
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
                .or_else(|| db.block(crate::HashOrHeight::Height(height)))
                .expect("every height below activation is finalized or in this chain")
        });

        slash_burn_set(&self.network().genesis_hash().0, &self.inner.delegation_bonds, window_blocks, &slashed_finalizers, activation, slash_analysis_window)
    }

    // Burns before the activation block is pushed: the bonds in the slash window and the
    // slashed finalizers' reward banks. Returns what they held for `record_slash_burns` to
    // file under that block once it is pushed.
    pub(crate) fn apply_slash_burns(&mut self, db: &crate::service::finalized_state::ZebraDb, finalizers: &[PubKeyID], activation: Height) -> SlashBurnReverts {
        let burn_set = self.slash_window_burns(db, finalizers, activation);
        let bonds = crate::service::burn_delegation_bonds(&mut self.inner.delegation_bonds, &burn_set);
        let banks = crate::service::burn_finalizer_banks(&mut self.inner.finalizer_rewards, finalizers);
        SlashBurnReverts { bonds, banks }
    }

    pub(crate) fn record_slash_burns(&mut self, reverts: SlashBurnReverts) {
        self.inner.bond_burns.last_mut().expect("the activation block was just pushed").extend(reverts.bonds);
        self.inner.bank_burns.last_mut().expect("the activation block was just pushed").extend(reverts.banks);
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
    #[instrument(skip(self, contextually_valid), fields(block = %contextually_valid.block))]
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
    ) -> Result<(), ValidateContextError> {
        self.update_chain_tip_with_block_parallel(contextually_valid)
    }

    #[instrument(skip(self, contextually_valid), fields(block = %contextually_valid.block))]
    fn revert_chain_with(
        &mut self,
        contextually_valid: &ContextuallyVerifiedBlock,
        position: RevertPosition,
    ) {
        // Revert staking rewards FIRST, before reverting transactions
        if position == RevertPosition::Root {
            // Block being finalized - rewards already extracted by pop_root, nothing to do here
        } else {
            // Block being reverted from tip, reverse the rewards
            self.aggregated_stakes.pop();

            // Revert hot keys - restore each one a certificate replaced, last first
            let hot_key_reverts = self.hot_key_reverts.pop().expect("hot key reverts must exist for tip block");
            for (identity, previous) in hot_key_reverts.into_iter().rev() {
                match previous {
                    Some(previous) => self.hot_keys.insert(identity, previous),
                    None => self.hot_keys.remove(&identity),
                };
            }
            let rewards = self.bond_rewards.pop().expect("rewards must exist for tip block");
            for (bond_key, reward_amount) in rewards {
                // Subtract reward from bond amount
                let (bond, _status) = self.delegation_bonds.get_mut(&bond_key)
                    .expect("bond must exist if it received rewards");
                bond.amount = (bond.amount - Amount::try_from(reward_amount as i64).unwrap())
                    .expect("reverting reward should not underflow bond amount");

                // Subtract from staking_bonded pool
                let current_bonded = self.chain_value_pools.staking_bonded_amount();
                let new_bonded = (current_bonded - Amount::try_from(reward_amount as i64).unwrap())
                    .expect("reverting reward should not underflow bonded pool");
                self.chain_value_pools.set_staking_bonded_amount(new_bonded);
            }

            // Revert finalizer commissions from the banks and the pool
            let commissions = self.finalizer_commissions.pop().expect("commissions must exist for tip block");
            for (finalizer, commission) in commissions {
                let bank = self.finalizer_rewards.get_mut(&finalizer)
                    .expect("finalizer must have a bank if it was paid commission");
                *bank = bank.checked_sub(commission)
                    .expect("reverting commission should not underflow the finalizer bank");

                let current = self.chain_value_pools.finalizer_rewards_amount();
                let reverted = (current - Amount::try_from(commission as i64).unwrap())
                    .expect("reverting commission should not underflow finalizer_rewards pool");
                self.chain_value_pools.set_finalizer_rewards_amount(reverted);
            }

            // Revert bond retargets - restore old target_finalizer values
            let retargets = self.bond_retargets.pop().expect("retargets must exist for tip block");
            for (bond_key, old_target) in retargets {
                let (bond, _status) = self.delegation_bonds.get_mut(&bond_key)
                    .expect("bond must exist if it was retargeted");
                bond.target_finalizer = old_target;
            }

            // Revert bond txids - restore the stored bond txid from before the block's spends
            let bond_txids = self.bond_txids.pop().expect("bond txids must exist for tip block");
            for (bond_key, old_bond_txid) in bond_txids {
                let (bond, _status) = self.delegation_bonds.get_mut(&bond_key)
                    .expect("bond must exist if its txid was spent");
                bond.bond_txid = old_bond_txid;
            }

            // Revert slash burns - restore each bond's pre-burn status
            let burns = self.bond_burns.pop().expect("burns must exist for tip block");
            for (bond_key, prev_status) in burns {
                if let Some((_bond, status)) = self.delegation_bonds.get_mut(&bond_key) {
                    *status = prev_status;
                }
            }

            // Revert slash bank burns. The commission revert above already took this block's
            // credits back out, so adding the prior balance restores the pre-block bank.
            let bank_burns = self.bank_burns.pop().expect("bank burns must exist for tip block");
            for (finalizer, prior) in bank_burns {
                *self.finalizer_rewards.entry(finalizer).or_insert(0) += prior;
            }
        }

        let (
            block,
            hash,
            height,
            new_outputs,
            spent_outputs,
            transaction_hashes,
            chain_value_pool_change,
        ) = (
            contextually_valid.block.as_ref(),
            contextually_valid.hash,
            contextually_valid.height,
            &contextually_valid.new_outputs,
            &contextually_valid.spent_outputs,
            &contextually_valid.transaction_hashes,
            &contextually_valid.chain_value_pool_change,
        );

        // remove the blocks hash from `height_by_hash`
        assert!(
            self.height_by_hash.remove(&hash).is_some(),
            "hash must be present if block was added to chain"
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
            let (
                inputs,
                outputs,
                joinsplit_data,
                sapling_shielded_data_per_spend_anchor,
                sapling_shielded_data_shared_anchor,
                orchard_shielded_data,
                ironwood_shielded_data,
            ) = match transaction.deref() {
                V4 {
                    inputs,
                    outputs,
                    joinsplit_data,
                    sapling_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    joinsplit_data,
                    sapling_shielded_data,
                    &None,
                    None,
                    None,
                ),
                V5 {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref(),
                    None,
                ),
                V6 {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ironwood_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref().map(|data| data.data()),
                    ironwood_shielded_data.as_ref(),
                ),

                // Crosslink carries the v6 body, so its bundles have the same shapes as V6.
                VCrosslink {
                    inputs,
                    outputs,
                    sapling_shielded_data,
                    orchard_shielded_data,
                    ironwood_shielded_data,
                    ..
                } => (
                    inputs,
                    outputs,
                    &None,
                    &None,
                    sapling_shielded_data,
                    orchard_shielded_data.as_ref().map(|data| data.data()),
                    ironwood_shielded_data.as_ref(),
                ),

                V1 { .. } | V2 { .. } | V3 { .. } => unreachable!(
                    "older transaction versions only exist in finalized blocks, because of the mandatory canopy checkpoint",
                ),
            };

            // remove the utxos this produced
            self.revert_chain_with(&(outputs, transaction_hash, new_outputs), position);
            // reset the utxos this consumed
            self.revert_chain_with(&(inputs, transaction_hash, spent_outputs), position);

            // revert delegation bonds if this transaction had a staking action
            if let Some(staking_action) = transaction.staking_action() {
                self.revert_delegation_bond(staking_action, position);
            }

            // TODO: move this to the history tree UpdateWith.revert...()?
            // remove `transaction.hash` from `tx_loc_by_hash`
            assert!(
                self.tx_loc_by_hash.remove(transaction_hash).is_some(),
                "transactions must be present if block was added to chain"
            );

            // remove the shielded data

            #[cfg(not(feature = "indexer"))]
            let transaction_hash = &();

            self.revert_chain_with(&(joinsplit_data, transaction_hash), position);
            self.revert_chain_with(
                &(sapling_shielded_data_per_spend_anchor, transaction_hash),
                position,
            );
            self.revert_chain_with(
                &(sapling_shielded_data_shared_anchor, transaction_hash),
                position,
            );
            self.revert_chain_with(&(orchard_shielded_data, transaction_hash), position);

            // Revert the Ironwood nullifiers through the matching UpdateWith impl (see
            // `update_chain_tip_with_block_except_trees`). It flows through the version match above
            // so the revert stays in lockstep with the update for every tx version.
            self.revert_chain_with(&(ironwood_shielded_data, transaction_hash), position);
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

// Created UTXOs
//
// TODO: replace arguments with a struct
impl
    UpdateWith<(
        // The outputs from a transaction in this block
        &Vec<transparent::Output>,
        // The hash of the transaction that the outputs are from
        &transaction::Hash,
        // The UTXOs for all outputs created by this transaction (or block)
        &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
    )> for Chain
{
    #[allow(clippy::unwrap_in_result)]
    fn update_chain_tip_with(
        &mut self,
        &(created_outputs, creating_tx_hash, block_created_outputs): &(
            &Vec<transparent::Output>,
            &transaction::Hash,
            &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
        ),
    ) -> Result<(), ValidateContextError> {
        for output_index in 0..created_outputs.len() {
            let outpoint = transparent::OutPoint {
                hash: *creating_tx_hash,
                index: output_index.try_into().expect("valid indexes fit in u32"),
            };
            let created_utxo = block_created_outputs
                .get(&outpoint)
                .expect("new_outputs contains all created UTXOs");

            // Update the chain's created UTXOs
            let previous_entry = self.created_utxos.insert(outpoint, created_utxo.clone());
            assert_eq!(
                previous_entry, None,
                "unexpected created output: duplicate update or duplicate UTXO",
            );

            // Update the address index with this UTXO
            if let Some(receiving_address) = created_utxo.utxo.output.address(&self.network) {
                let address_transfers = self
                    .partial_transparent_transfers
                    .entry(receiving_address)
                    .or_default();

                address_transfers.update_chain_tip_with(&(&outpoint, created_utxo))?;
            }
        }

        Ok(())
    }

    fn revert_chain_with(
        &mut self,
        &(created_outputs, creating_tx_hash, block_created_outputs): &(
            &Vec<transparent::Output>,
            &transaction::Hash,
            &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
        ),
        position: RevertPosition,
    ) {
        for output_index in 0..created_outputs.len() {
            let outpoint = transparent::OutPoint {
                hash: *creating_tx_hash,
                index: output_index.try_into().expect("valid indexes fit in u32"),
            };
            let created_utxo = block_created_outputs
                .get(&outpoint)
                .expect("new_outputs contains all created UTXOs");

            // Revert the chain's created UTXOs
            let removed_entry = self.created_utxos.remove(&outpoint);
            assert!(
                removed_entry.is_some(),
                "unexpected revert of created output: duplicate revert or duplicate UTXO",
            );

            // Revert the address index for this UTXO
            if let Some(receiving_address) = created_utxo.utxo.output.address(&self.network) {
                let address_transfers = self
                    .partial_transparent_transfers
                    .get_mut(&receiving_address)
                    .expect("block has previously been applied to the chain");

                address_transfers.revert_chain_with(&(&outpoint, created_utxo), position);

                // Remove this transfer if it is now empty
                if address_transfers.is_empty() {
                    self.partial_transparent_transfers
                        .remove(&receiving_address);
                }
            }
        }
    }
}

// Transparent inputs
//
// TODO: replace arguments with a struct
impl
    UpdateWith<(
        // The inputs from a transaction in this block
        &Vec<transparent::Input>,
        // The hash of the transaction that the inputs are from
        // (not the transaction the spent output was created by)
        &transaction::Hash,
        // The outputs for all inputs spent in this transaction (or block)
        &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
    )> for Chain
{
    fn update_chain_tip_with(
        &mut self,
        &(spending_inputs, spending_tx_hash, spent_outputs): &(
            &Vec<transparent::Input>,
            &transaction::Hash,
            &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
        ),
    ) -> Result<(), ValidateContextError> {
        for spending_input in spending_inputs.iter() {
            let spent_outpoint = if let Some(spent_outpoint) = spending_input.outpoint() {
                spent_outpoint
            } else {
                continue;
            };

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

            // TODO: fix tests to supply correct spent outputs, then turn this into an expect()
            let spent_output = if let Some(spent_output) = spent_outputs.get(&spent_outpoint) {
                spent_output
            } else if !cfg!(test) {
                panic!("unexpected missing spent output: all spent outputs must be indexed");
            } else {
                continue;
            };

            // Index the spent output for the address
            if let Some(spending_address) = spent_output.utxo.output.address(&self.network) {
                let address_transfers = self
                    .partial_transparent_transfers
                    .entry(spending_address)
                    .or_default();

                address_transfers.update_chain_tip_with(&(
                    spending_input,
                    spending_tx_hash,
                    spent_output,
                ))?;
            }
        }

        Ok(())
    }

    fn revert_chain_with(
        &mut self,
        &(spending_inputs, spending_tx_hash, spent_outputs): &(
            &Vec<transparent::Input>,
            &transaction::Hash,
            &HashMap<transparent::OutPoint, transparent::OrderedUtxo>,
        ),
        position: RevertPosition,
    ) {
        for spending_input in spending_inputs.iter() {
            let spent_outpoint = if let Some(spent_outpoint) = spending_input.outpoint() {
                spent_outpoint
            } else {
                continue;
            };

            // Revert the spent outpoint in the chain
            let was_spent_outpoint_removed = self.spent_utxos.remove(&spent_outpoint).is_some();
            assert!(
                was_spent_outpoint_removed,
                "spent_utxos must be present if block was added to chain"
            );

            // TODO: fix tests to supply correct spent outputs, then turn this into an expect()
            let spent_output = if let Some(spent_output) = spent_outputs.get(&spent_outpoint) {
                spent_output
            } else if !cfg!(test) {
                panic!(
                    "unexpected missing reverted spent output: all spent outputs must be indexed"
                );
            } else {
                continue;
            };

            // Revert the spent output for the address
            if let Some(receiving_address) = spent_output.utxo.output.address(&self.network) {
                let address_transfers = self
                    .partial_transparent_transfers
                    .get_mut(&receiving_address)
                    .expect("block has previously been applied to the chain");

                address_transfers
                    .revert_chain_with(&(spending_input, spending_tx_hash, spent_output), position);

                // Remove this transfer if it is now empty
                if address_transfers.is_empty() {
                    self.partial_transparent_transfers
                        .remove(&receiving_address);
                }
            }
        }
    }
}

impl
    UpdateWith<(
        &Option<transaction::JoinSplitData<Groth16Proof>>,
        &SpendingTransactionId,
    )> for Chain
{
    #[instrument(skip(self, joinsplit_data))]
    fn update_chain_tip_with(
        &mut self,
        &(joinsplit_data, revealing_tx_id): &(
            &Option<transaction::JoinSplitData<Groth16Proof>>,
            &SpendingTransactionId,
        ),
    ) -> Result<(), ValidateContextError> {
        if let Some(joinsplit_data) = joinsplit_data {
            // We do note commitment tree updates in parallel rayon threads.

            check::nullifier::add_to_non_finalized_chain_unique(
                &mut self.sprout_nullifiers,
                joinsplit_data.nullifiers().copied(),
                *revealing_tx_id,
            )?;
        }
        Ok(())
    }

    /// # Panics
    ///
    /// Panics if any nullifier is missing from the chain when we try to remove it.
    ///
    /// See [`check::nullifier::remove_from_non_finalized_chain`] for details.
    #[instrument(skip(self, joinsplit_data))]
    fn revert_chain_with(
        &mut self,
        &(joinsplit_data, _revealing_tx_id): &(
            &Option<transaction::JoinSplitData<Groth16Proof>>,
            &SpendingTransactionId,
        ),
        _position: RevertPosition,
    ) {
        if let Some(joinsplit_data) = joinsplit_data {
            // Note commitments are removed from the Chain during a fork,
            // by removing trees above the fork height from the note commitment index.
            // This happens when reverting the block itself.

            check::nullifier::remove_from_non_finalized_chain(
                &mut self.sprout_nullifiers,
                joinsplit_data.nullifiers().copied(),
            );
        }
    }
}

impl<AnchorV>
    UpdateWith<(
        &Option<sapling::ShieldedData<AnchorV>>,
        &SpendingTransactionId,
    )> for Chain
where
    AnchorV: sapling::AnchorVariant + Clone,
{
    #[instrument(skip(self, sapling_shielded_data))]
    fn update_chain_tip_with(
        &mut self,
        &(sapling_shielded_data, revealing_tx_id): &(
            &Option<sapling::ShieldedData<AnchorV>>,
            &SpendingTransactionId,
        ),
    ) -> Result<(), ValidateContextError> {
        if let Some(sapling_shielded_data) = sapling_shielded_data {
            // We do note commitment tree updates in parallel rayon threads.

            check::nullifier::add_to_non_finalized_chain_unique(
                &mut self.sapling_nullifiers,
                sapling_shielded_data.nullifiers().copied(),
                *revealing_tx_id,
            )?;
        }
        Ok(())
    }

    /// # Panics
    ///
    /// Panics if any nullifier is missing from the chain when we try to remove it.
    ///
    /// See [`check::nullifier::remove_from_non_finalized_chain`] for details.
    #[instrument(skip(self, sapling_shielded_data))]
    fn revert_chain_with(
        &mut self,
        &(sapling_shielded_data, _revealing_tx_id): &(
            &Option<sapling::ShieldedData<AnchorV>>,
            &SpendingTransactionId,
        ),
        _position: RevertPosition,
    ) {
        if let Some(sapling_shielded_data) = sapling_shielded_data {
            // Note commitments are removed from the Chain during a fork,
            // by removing trees above the fork height from the note commitment index.
            // This happens when reverting the block itself.

            check::nullifier::remove_from_non_finalized_chain(
                &mut self.sapling_nullifiers,
                sapling_shielded_data.nullifiers().copied(),
            );
        }
    }
}

impl UpdateWith<(Option<&orchard::ShieldedData>, &SpendingTransactionId)> for Chain {
    #[instrument(skip(self, orchard_shielded_data))]
    fn update_chain_tip_with(
        &mut self,
        &(orchard_shielded_data, revealing_tx_id): &(
            Option<&orchard::ShieldedData>,
            &SpendingTransactionId,
        ),
    ) -> Result<(), ValidateContextError> {
        if let Some(orchard_shielded_data) = orchard_shielded_data {
            // We do note commitment tree updates in parallel rayon threads.

            check::nullifier::add_to_non_finalized_chain_unique(
                &mut self.orchard_nullifiers,
                orchard_shielded_data.nullifiers().copied(),
                *revealing_tx_id,
            )?;
        }
        Ok(())
    }

    /// # Panics
    ///
    /// Panics if any nullifier is missing from the chain when we try to remove it.
    ///
    /// See [`check::nullifier::remove_from_non_finalized_chain`] for details.
    #[instrument(skip(self, orchard_shielded_data))]
    fn revert_chain_with(
        &mut self,
        (orchard_shielded_data, _revealing_tx_id): &(
            Option<&orchard::ShieldedData>,
            &SpendingTransactionId,
        ),
        _position: RevertPosition,
    ) {
        if let Some(orchard_shielded_data) = orchard_shielded_data {
            // Note commitments are removed from the Chain during a fork,
            // by removing trees above the fork height from the note commitment index.
            // This happens when reverting the block itself.

            check::nullifier::remove_from_non_finalized_chain(
                &mut self.orchard_nullifiers,
                orchard_shielded_data.nullifiers().copied(),
            );
        }
    }
}

impl UpdateWith<(Option<&ironwood::ShieldedData>, &SpendingTransactionId)> for Chain {
    #[instrument(skip(self, ironwood_shielded_data))]
    fn update_chain_tip_with(
        &mut self,
        &(ironwood_shielded_data, revealing_tx_id): &(
            Option<&ironwood::ShieldedData>,
            &SpendingTransactionId,
        ),
    ) -> Result<(), ValidateContextError> {
        if let Some(ironwood_shielded_data) = ironwood_shielded_data {
            // The Ironwood pool reuses orchard::ShieldedData but commits to a disjoint nullifier
            // set, so its nullifiers are wrapped in the ironwood::Nullifier newtype.
            check::nullifier::add_to_non_finalized_chain_unique(
                &mut self.ironwood_nullifiers,
                ironwood_shielded_data
                    .data()
                    .nullifiers()
                    .map(|nullifier| ironwood::Nullifier::from(*nullifier)),
                *revealing_tx_id,
            )?;
        }
        Ok(())
    }

    /// # Panics
    ///
    /// Panics if any nullifier is missing from the chain when we try to remove it.
    ///
    /// See [`check::nullifier::remove_from_non_finalized_chain`] for details.
    #[instrument(skip(self, ironwood_shielded_data))]
    fn revert_chain_with(
        &mut self,
        (ironwood_shielded_data, _revealing_tx_id): &(
            Option<&ironwood::ShieldedData>,
            &SpendingTransactionId,
        ),
        _position: RevertPosition,
    ) {
        if let Some(ironwood_shielded_data) = ironwood_shielded_data {
            check::nullifier::remove_from_non_finalized_chain(
                &mut self.ironwood_nullifiers,
                ironwood_shielded_data
                    .data()
                    .nullifiers()
                    .map(|nullifier| ironwood::Nullifier::from(*nullifier)),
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

    /// Revert the chain state using a block chain value pool change.
    ///
    /// When forking from the tip, subtract the block's chain value pool change.
    ///
    /// When finalizing the root, leave the chain value pool balances unchanged.
    /// [`ChainInner::chain_value_pools`] tracks the chain value pools for all finalized blocks, and
    /// the non-finalized blocks in this chain. So finalizing the root doesn't change the set of
    /// blocks it tracks.
    ///
    /// # Panics
    ///
    /// Panics if the chain pool value balance is invalid after we subtract the block value pool
    /// change.
    fn revert_chain_with(
        &mut self,
        (block_value_pool_change, height, _size): &(ValueBalance<NegativeAllowed>, Height, usize),
        position: RevertPosition,
    ) {
        use std::ops::Neg;

        if position == RevertPosition::Tip {
            self.chain_value_pools = self
                .chain_value_pools
                .add_chain_value_pool_change(block_value_pool_change.neg())
                .expect("reverting the tip will leave the pools in a previously valid state");
        }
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

#[cfg(test)]
mod bond_status_tests {
    use zcash_primitives::transaction::StakingAction;

    use super::*;
    use zcash_primitives::bft::BondSignature;

    #[test]
    fn reverting_bond_actions_restores_their_locations() {
        let key = BondKey([1; 32]);
        let loc = |height| disk_format::TransactionLocation::from_usize(Height(height), 1);
        let bond = disk_format::DelegationBond::new(Amount::try_from(1000u64).unwrap(), PubKeyID([7; 32]), loc(100));
        let mut pools = ValueBalance::<NonNegative>::zero();
        pools.set_staking_bonded_amount(bond.amount);
        let mut chain = Chain::new(
            &Network::Mainnet,
            Height(100),
            NoteCommitmentTrees::default(),
            Default::default(),
            pools,
            [(key, bond, disk_format::BondStatus::Active)],
            std::iter::empty(),
            std::iter::empty(),
        );

        let unbond = StakingAction::BeginDelegationUnbonding { unique_pubkey: key, signature: BondSignature::NIL, spends: None };
        let withdraw = StakingAction::WithdrawDelegationBond { amount_zats: 1000, unique_pubkey: key, signature: BondSignature::NIL, spends: None };
        let hash = transaction::Hash([0; 32]);

        chain.update_chain_tip_with_delegation_bond(&unbond, &hash, loc(200)).unwrap();
        chain.update_chain_tip_with_delegation_bond(&withdraw, &hash, loc(300)).unwrap();
        assert_eq!(
            chain.delegation_bonds[&key],
            (bond, BondStatusInChain::Withdrawn { withdrawn_at: loc(300), unbonded_at: Some(loc(200)) })
        );

        chain.revert_delegation_bond(&withdraw, RevertPosition::Tip);
        assert_eq!(chain.delegation_bonds[&key], (bond, BondStatusInChain::Unbonding { unbonded_at: loc(200) }));

        chain.revert_delegation_bond(&unbond, RevertPosition::Tip);
        assert_eq!(chain.delegation_bonds[&key], (bond, BondStatusInChain::Active));
    }
}

/// Fuzzes the staking value pools against the bonds and banks they back.
///
/// Each run seeds a chain with random bonds and banks, then pushes blocks, pops the tip and
/// finalizes the root at random. A block carries the random staking actions that
/// `check::delegation::invalid_staking_actions` lets through, so the validator and the commit
/// path are checked against each other: a block the validator accepts must push cleanly.
#[cfg(test)]
mod staking_pool_fuzz {
    use rand::{seq::SliceRandom, Rng, RngCore, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use zcash_primitives::{
        bft::{BondSalt, BondSignature, FinalizerAddress},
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
        service::finalized_state::{DiskWriteBatch, FinalizedState, ZebraDb},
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
        retargets: u32,
        conversions: u32,
        rejected: u32,
        burned_bonds: u32,
        popped_tips: u32,
        pops_leaving_an_empty_bank: u32,
        finalized_blocks: u32,
        blocks_paying_bonds: u32,
        blocks_paying_banks: u32,
        blocks_paying_before_featurenet_upgrade_1: u32,
        accepted_spends_of_bond_txids: u32,
    }

    /// A value up to `max`, with every bit length as likely as any other.
    fn log_uniform(rng: &mut ChaCha20Rng, max: u64) -> u64 {
        let bits = rng.gen_range(0..=64 - max.leading_zeros());
        if bits == 0 {
            return 0;
        }
        rng.gen_range(0..=(u64::MAX >> (64 - bits))).min(max)
    }

    fn random_key(rng: &mut ChaCha20Rng) -> BondKey {
        let mut key = [0u8; 32];
        rng.fill_bytes(&mut key);
        BondKey(key)
    }

    fn zats(amount: u64) -> Amount<NonNegative> {
        Amount::try_from(amount).expect("the fuzzer keeps amounts below MAX_MONEY")
    }

    /// The template's coinbase at `height` on top of `parent`, followed by `staking`.
    fn block_at(template: &Block, height: Height, parent: block::Hash, staking: Vec<Arc<Transaction>>) -> Arc<Block> {
        let mut block = template.clone();
        let mut coinbase = block.transactions.remove(0);
        let input = match Arc::make_mut(&mut coinbase) {
            V1 { inputs, .. } => &mut inputs[0],
            V2 { inputs, .. } => &mut inputs[0],
            V3 { inputs, .. } => &mut inputs[0],
            V4 { inputs, .. } => &mut inputs[0],
            V5 { inputs, .. } => &mut inputs[0],
            V6 { inputs, .. } => &mut inputs[0],
            VCrosslink { inputs, .. } => &mut inputs[0],
        };
        match input {
            transparent::Input::Coinbase { height: coinbase_height, .. } => *coinbase_height = height,
            _ => panic!("the template's first transaction is its coinbase"),
        }
        block.transactions = std::iter::once(coinbase).chain(staking).collect();
        Arc::make_mut(&mut block.header).previous_block_hash = parent;
        Arc::new(block)
    }

    /// The bonded, unbonded and finalizer reward totals the chain's bonds and banks account
    /// for. A burned bond's value stays in the pool it was burned in, which `burned_from` holds.
    fn backed_pools(chain: &Chain, burned_from: &HashMap<BondKey, BondStatusInChain>) -> (u64, u64, u64) {
        let (mut bonded, mut unbonded) = (0u64, 0u64);
        for (key, (bond, status)) in chain.delegation_bonds.iter() {
            let status = match status {
                BondStatusInChain::Burned => burned_from.get(key).expect("the fuzzer records every burn"),
                status => status,
            };
            match status {
                BondStatusInChain::Active => bonded += u64::from(bond.amount),
                BondStatusInChain::Unbonding { .. } => unbonded += u64::from(bond.amount),
                BondStatusInChain::Withdrawn { .. } | BondStatusInChain::Burned => {}
            }
        }
        (bonded, unbonded, chain.finalizer_rewards.values().sum())
    }

    fn tracked_pools(pools: &ValueBalance<NonNegative>) -> (u64, u64, u64) {
        (
            u64::from(pools.staking_bonded_amount()),
            u64::from(pools.staking_unbonded_amount()),
            u64::from(pools.finalizer_rewards_amount()),
        )
    }

    /// The bonds in `status`, the one whose last action is oldest first.
    fn bonds_by_age(chain: &Chain, wanted: fn(&BondStatusInChain) -> bool) -> Vec<BondKey> {
        let mut bonds: Vec<(Height, BondKey)> = chain
            .delegation_bonds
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

    struct BlockContext<'a> {
        chain: &'a Chain,
        db: &'a ZebraDb,
        finalizers: &'a [FinalizerAddress],
        power_of_10: bool,
        spending: bool,
        keys: Vec<BondKey>,
        active: Vec<BondKey>,
        unbonding: Vec<BondKey>,
    }

    /// One staking action: usually one the chain should accept, sometimes one with a wrong
    /// amount, key, finalizer or bond txid.
    fn candidate(rng: &mut ChaCha20Rng, block: &BlockContext, in_block_txids: &HashMap<BondKey, TxId>) -> StakingAction {
        let BlockContext { chain, db, finalizers, .. } = *block;
        let finalizer = |rng: &mut ChaCha20Rng| -> FinalizerAddress {
            let address = *finalizers.choose(rng).expect("every run has a finalizer");
            if rng.gen_ratio(1, 25) {
                FinalizerAddress { intent_secret: [9; 16], ..address }
            } else {
                address
            }
        };
        // Leans towards the oldest bonds, the ones past the staking action delay.
        let pick = |rng: &mut ChaCha20Rng, preferred: &[BondKey]| -> BondKey {
            let from = if !preferred.is_empty() && rng.gen_ratio(4, 5) { preferred } else { &block.keys[..] };
            if from.is_empty() || rng.gen_ratio(1, 30) {
                return random_key(rng);
            }
            let limit = rng.gen_range(0..from.len());
            from[rng.gen_range(0..=limit)]
        };
        let spends = |rng: &mut ChaCha20Rng, key: BondKey| -> Option<TxId> {
            let current = if block.spending {
                in_block_txids.get(&key).copied().or_else(|| {
                    chain.delegation_bonds.get(&key).map(|(bond, _status)| check::delegation::bond_txid(bond, Some(chain), db))
                })
            } else {
                None
            };
            match rng.gen_range(0..25) {
                0 => Some(TxId::from_bytes(random_key(rng).0)),
                1 => None,
                _ => current,
            }
        };
        let signature = BondSignature::NIL;
        let bond_salt = BondSalt([0; 32]);

        match rng.gen_range(0..100) {
            0..=24 => {
                let amount_zats = if block.power_of_10 && !rng.gen_ratio(1, 20) {
                    10u64.pow(rng.gen_range(0..=10))
                } else {
                    log_uniform(rng, 10u64.pow(10))
                };
                let unique_pubkey = if rng.gen_ratio(1, 30) { pick(rng, &block.keys) } else { random_key(rng) };
                StakingAction::CreateNewDelegationBond { amount_zats, unique_pubkey, bond_salt, target_finalizer: finalizer(rng), signature }
            }
            25..=44 => {
                let unique_pubkey = pick(rng, &block.active);
                StakingAction::BeginDelegationUnbonding { unique_pubkey, signature, spends: spends(rng, unique_pubkey) }
            }
            45..=64 => {
                let unique_pubkey = pick(rng, &block.unbonding);
                let amount = chain.delegation_bonds.get(&unique_pubkey).map_or(0, |(bond, _status)| u64::from(bond.amount));
                let amount_zats = match rng.gen_range(0..20) {
                    0 => amount + 1,
                    1 => amount.saturating_sub(1),
                    _ => amount,
                };
                StakingAction::WithdrawDelegationBond { amount_zats, unique_pubkey, signature, spends: spends(rng, unique_pubkey) }
            }
            65..=79 => {
                let unique_pubkey = pick(rng, &block.active);
                let target = chain.delegation_bonds.get(&unique_pubkey).map(|(bond, _status)| bond.target_finalizer);
                let from_finalizer = match finalizers.iter().find(|address| Some(address.identity(&chain.network().genesis_hash().0)) == target) {
                    Some(address) if !rng.gen_ratio(1, 15) => *address,
                    _ => finalizer(rng),
                };
                StakingAction::RetargetDelegationBond {
                    unique_pubkey,
                    signature,
                    from_finalizer,
                    to_finalizer: finalizer(rng),
                    spends: spends(rng, unique_pubkey),
                }
            }
            _ => {
                let this_finalizer = finalizers.choose(rng).expect("every run has a finalizer").identity(&chain.network().genesis_hash().0);
                let bank = chain.finalizer_rewards.get(&this_finalizer).copied().unwrap_or(0);
                let amount_zats = match rng.gen_range(0..10) {
                    0 => bank + 1,
                    1 => 0,
                    2..=4 => bank,
                    _ => rng.gen_range(0..=bank),
                };
                StakingAction::ConvertFinalizerRewardToDelegationBond {
                    unique_pubkey: random_key(rng),
                    signature,
                    bond_salt,
                    this_finalizer,
                    amount_zats,
                    finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
                }
            }
        }
    }

    /// After every block, every popped tip and every finalized root, each staking pool equals
    /// the sum of the bonds or banks it backs, and no block pays out more than its staking
    /// share of the subsidy. Popping the tip restores the chain exactly, and the finalized
    /// state's pools after a block equal the chain's pools after that block.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn staking_pools_equal_the_bonds_and_banks_they_back() {
        let _init_guard = zebra_test::init();

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);

        let network = Network::new_default_testnet();
        let template: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
            .zcash_deserialize_into()
            .expect("the block vector deserializes");
        let finalized_state = FinalizedState::new(
            &Config::ephemeral(),
            &network,
            #[cfg(feature = "elasticsearch")]
            false,
        )
        .expect("opening an ephemeral database should succeed");
        let db = &finalized_state.db;

        let activation = |upgrade: NetworkUpgrade| upgrade.activation_height(&network).expect("Testnet schedules the upgrade").0;
        let fnu1 = activation(NetworkUpgrade::FeaturenetUpgrade1);
        let fnu3 = activation(NetworkUpgrade::FeaturenetUpgrade3);
        let fnu4 = activation(NetworkUpgrade::FeaturenetUpgrade4);
        let pos_start = network.pos_issuance_start_height().expect("Testnet pays staking issuance").0;
        let delay = network.crosslink_parameters().staking.action_delay;
        let mut seen = Seen::default();

        for run in 0..LONG_RUNS + SHORT_RUNS {
            // A long run outlasts two staking action delays, so a bond it creates can unbond
            // and withdraw inside it.
            let long = run < LONG_RUNS;
            let steps: u32 = if long { rng.gen_range(5 * delay..=5 * delay + 1_000) } else { rng.gen_range(10..=150) };

            // Before FeaturenetUpgrade1, across it, between it and FeaturenetUpgrade3, across
            // that, and from it on. A long run finalizes as it goes, so it stays below
            // FeaturenetUpgrade3, where a bond's txid is read from blocks the test database
            // does not hold.
            let era = if long { [0, 2][run as usize % 2] } else { rng.gen_range(0..5) };
            let start = match era {
                0 if pos_start + 2 + steps < fnu1 => rng.gen_range(pos_start + 1..fnu1 - steps),
                1 => fnu1 - rng.gen_range(1..=steps),
                3 => fnu3 - rng.gen_range(1..=steps),
                4 => rng.gen_range(fnu3..fnu4 - steps),
                _ => rng.gen_range(fnu1..fnu3 - steps),
            }
            .max(1);
            let can_finalize = start + steps < fnu3;
            let context = format!("seed {seed} run {run} start {start}");

            let finalizers_n = rng.gen_range(1..=20);
            let finalizers: Vec<FinalizerAddress> = address_pool(&network)
                .choose_multiple(&mut rng, finalizers_n)
                .copied()
                .collect();

            let mut burned_from: HashMap<BondKey, BondStatusInChain> = HashMap::new();
            let (mut bonded, mut unbonded) = (0u64, 0u64);
            let mut bonds = Vec::new();
            for _ in 0..rng.gen_range(0..=40) {
                let key = random_key(&mut rng);
                let past = |rng: &mut ChaCha20Rng| {
                    let height = start.saturating_sub(rng.gen_range(1..=2 * delay)).max(1);
                    TransactionLocation::from_usize(Height(height), rng.gen_range(1..4))
                };
                let amount = log_uniform(&mut rng, 10u64.pow(13));
                let target = finalizers.choose(&mut rng).expect("every run has a finalizer").identity(&network.genesis_hash().0);
                let bond = disk_format::DelegationBond {
                    bond_txid: Some(TxId::from_bytes(random_key(&mut rng).0)),
                    ..disk_format::DelegationBond::new(zats(amount), target, past(&mut rng))
                };
                let status = match rng.gen_range(0..10) {
                    0..=4 => {
                        bonded += amount;
                        disk_format::BondStatus::Active
                    }
                    5..=7 => {
                        unbonded += amount;
                        disk_format::BondStatus::Unbonding { unbonded_at: past(&mut rng) }
                    }
                    8 => disk_format::BondStatus::Withdrawn { withdrawn_at: past(&mut rng) },
                    _ => {
                        bonded += amount;
                        burned_from.insert(key, BondStatusInChain::Active);
                        disk_format::BondStatus::Burned
                    }
                };
                bonds.push((key, bond, status));
            }
            let mut banks: Vec<(PubKeyID, u64)> = Vec::new();
            for address in &finalizers {
                if rng.gen_bool(0.5) {
                    banks.push((address.identity(&network.genesis_hash().0), log_uniform(&mut rng, 10u64.pow(12))));
                }
            }

            let mut pools = ValueBalance::<NonNegative>::zero();
            pools.set_staking_bonded_amount(zats(bonded));
            pools.set_staking_unbonded_amount(zats(unbonded));
            pools.set_finalizer_rewards_amount(zats(banks.iter().map(|(_, bank)| bank).sum()));

            // Past Heartwood a chain extends its finalized tip's history tree, so the tip gets one.
            let trees = NoteCommitmentTrees::default();
            let history_tree = HistoryTree::from_block(
                &network,
                block_at(&template, Height(start - 1), block::Hash([0; 32]), Vec::new()),
                BlockCommitmentTreeRoots { sapling: &trees.sapling.root(), orchard: &trees.orchard.root(), ironwood: &trees.ironwood.root() },
            )
            .expect("a history tree starts from any block");
            let mut chain = Chain::new(&network, Height(start - 1), trees, Arc::new(history_tree), pools, bonds, banks, Vec::new());
            assert_eq!(tracked_pools(&chain.chain_value_pools), backed_pools(&chain, &burned_from), "{context}: seeded");

            let mut tip = start - 1;
            let mut tip_hash = block::Hash([0; 32]);
            let mut undo: Vec<(Chain, HashMap<BondKey, BondStatusInChain>, block::Hash)> = Vec::new();
            let mut pools_after: BTreeMap<Height, ValueBalance<NonNegative>> = BTreeMap::new();
            let mut finalized_pools = pools;
            let mut created_in_run: HashSet<BondKey> = HashSet::new();
            let mut unique = 0u32;

            for _ in 0..steps {
                let len = chain.blocks.len();
                let op = rng.gen_range(0..100);

                if can_finalize && len >= 2 && (op < 8 || len > 30) {
                    let (block, treestate, bond_rewards, commissions, burns, bank_burns, unbonding_amounts) = chain.pop_root();
                    let height = block.height;
                    let finalized = FinalizedBlock::from_contextually_verified(
                        block,
                        treestate,
                        DeferredPoolBalanceChange::zero(),
                        bond_rewards,
                        commissions,
                        burns,
                        bank_burns,
                        unbonding_amounts,
                    );
                    let mut batch = DiskWriteBatch::new();
                    batch
                        .prepare_chain_value_pools_batch(db, &finalized, HashMap::new(), finalized_pools)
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
                    let (before, burned_before, hash_before) = undo.pop().expect("checked above");
                    chain.pop_tip();
                    if !chain.eq_internal_state(&before) {
                        // Undoing a finalizer's first commission leaves it a bank of zero where
                        // it had none. That holds no value, so it is the one difference allowed.
                        let live_banks = |chain: &Chain| -> BTreeMap<PubKeyID, u64> {
                            chain.finalizer_rewards.iter().filter(|(_, bank)| **bank != 0).map(|(finalizer, bank)| (*finalizer, *bank)).collect()
                        };
                        let mut with_banks_before = chain.clone();
                        with_banks_before.finalizer_rewards = before.finalizer_rewards.clone();
                        assert!(
                            live_banks(&chain) == live_banks(&before) && with_banks_before.eq_internal_state(&before),
                            "{context}: popping {tip} did not restore the chain: bonds equal {}, banks with value equal {}, pools equal {}",
                            chain.delegation_bonds == before.delegation_bonds,
                            live_banks(&chain) == live_banks(&before),
                            chain.chain_value_pools == before.chain_value_pools,
                        );
                        seen.pops_leaving_an_empty_bank += 1;
                    }
                    burned_from = burned_before;
                    tip_hash = hash_before;
                    pools_after.remove(&Height(tip));
                    tip -= 1;
                    seen.popped_tips += 1;
                } else {
                    let height = Height(tip + 1);
                    let before = (chain.clone(), burned_from.clone(), tip_hash);

                    // The live path burns before it validates the block's actions, and files
                    // the burns under the block once it is pushed.
                    let mut burns = Vec::new();
                    if rng.gen_ratio(1, 25) {
                        let chance = rng.gen_range(0.02..0.5);
                        let burn_set: BTreeSet<BondKey> = bonds_by_age(&chain, |status| {
                            matches!(status, BondStatusInChain::Active | BondStatusInChain::Unbonding { .. })
                        })
                        .into_iter()
                        .filter(|_| rng.gen_bool(chance))
                        .collect();
                        burns = crate::service::burn_delegation_bonds(&mut chain.inner.delegation_bonds, &burn_set);
                        burned_from.extend(burns.iter().copied());
                        seen.burned_bonds += burns.len() as u32;
                    }

                    let block_context = BlockContext {
                        chain: &chain,
                        db,
                        finalizers: &finalizers,
                        power_of_10: height.0 >= fnu1,
                        spending: height.0 >= fnu3,
                        keys: bonds_by_age(&chain, |_| true),
                        active: bonds_by_age(&chain, |status| matches!(status, BondStatusInChain::Active)),
                        unbonding: bonds_by_age(&chain, |status| matches!(status, BondStatusInChain::Unbonding { .. })),
                    };
                    let mut in_block_txids: HashMap<BondKey, TxId> = HashMap::new();
                    let mut candidates = Vec::new();
                    let mut transactions = Vec::new();
                    let mut invalid = Vec::new();
                    for i in 0..rng.gen_range(0..=6) {
                        let action = candidate(&mut rng, &block_context, &in_block_txids);
                        unique += 1;
                        let transaction = Arc::new(VCrosslink {
                            network_upgrade: NetworkUpgrade::Nu6,
                            lock_time: LockTime::unlocked(),
                            expiry_height: Height(unique),
                            inputs: Vec::new(),
                            outputs: Vec::new(),
                            sapling_shielded_data: None,
                            orchard_shielded_data: None,
                            ironwood_shielded_data: None,
                            staking_action: Some(action.clone()),
                        });
                        let hash = transaction.hash();
                        let bond_key = action.bond_key();
                        candidates.push((action, hash));
                        transactions.push(transaction);
                        invalid = check::delegation::invalid_staking_actions(&candidates, height, &chain, db);
                        if !invalid.contains(&i) {
                            in_block_txids.insert(bond_key, TxId::from(hash));
                        }
                    }

                    seen.rejected += invalid.len() as u32;
                    let mut accepted = Vec::new();
                    for (i, ((action, _hash), transaction)) in candidates.iter().zip(transactions).enumerate() {
                        if invalid.contains(&i) {
                            continue;
                        }
                        let key = action.bond_key();
                        match action.kind() {
                            StakingActionKind::CreateNewDelegationBond => {
                                created_in_run.insert(key);
                                seen.creates += 1;
                            }
                            StakingActionKind::BeginDelegationUnbonding => seen.unbonds += 1,
                            StakingActionKind::WithdrawDelegationBond => {
                                seen.withdrawals += 1;
                                seen.withdrawals_of_bonds_created_in_run += created_in_run.contains(&key) as u32;
                            }
                            StakingActionKind::RetargetDelegationBond => seen.retargets += 1,
                            StakingActionKind::ConvertFinalizerRewardToDelegationBond => seen.conversions += 1,
                            StakingActionKind::Null | StakingActionKind::PublishHotKey => {}
                        }
                        seen.accepted_spends_of_bond_txids += action.spends().is_some() as u32;
                        accepted.push(transaction);
                    }

                    let block = block_at(&template, height, tip_hash, accepted).prepare().test_with_zero_spent_utxos();
                    tip_hash = block.hash;
                    chain = chain
                        .push(block)
                        .unwrap_or_else(|error| panic!("{context}: the chain refused a block its validator accepted at {height:?}: {error:?}"));
                    if !burns.is_empty() {
                        chain.record_slash_burns(SlashBurnReverts { bonds: burns, banks: Vec::new() });
                    }

                    let paid_bonds: u64 = chain.bond_rewards.last().expect("a pushed block has a rewards entry").iter().map(|(_, reward)| reward).sum();
                    let paid_banks: u64 =
                        chain.finalizer_commissions.last().expect("a pushed block has a commissions entry").iter().map(|(_, commission)| commission).sum();
                    assert!(
                        paid_bonds + paid_banks <= crate::service::pos_block_reward(height, &network),
                        "{context}: {height:?} paid {paid_bonds} to bonds and {paid_banks} to banks, more than its staking share",
                    );
                    seen.blocks_paying_bonds += (paid_bonds > 0) as u32;
                    seen.blocks_paying_banks += (paid_banks > 0) as u32;
                    seen.blocks_paying_before_featurenet_upgrade_1 += (paid_bonds + paid_banks > 0 && height.0 < fnu1) as u32;

                    undo.push(before);
                    pools_after.insert(height, chain.chain_value_pools);
                    tip += 1;
                }

                assert_eq!(
                    tracked_pools(&chain.chain_value_pools),
                    backed_pools(&chain, &burned_from),
                    "{context}: the (bonded, unbonded, finalizer rewards) pools differ from the bonds and banks at tip {tip}",
                );
            }
        }

        eprintln!("{seen:?}");
        assert!(seen.creates >= 1, "{seen:?}");
    }
}
