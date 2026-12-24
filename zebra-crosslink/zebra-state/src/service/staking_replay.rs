//! Rebuilding staking state from blocks, with the rules of the live commit path.
//!
//! Anything that reconstructs bonds from blocks instead of reading them from a `Chain`
//! uses this, as the issuance scan in zebrad does. The live path applies the same three steps in the same order: at a
//! rule's activation height the slashfork slash burns come first, then
//! `Chain::update_chain_tip_with_block_except_trees` applies each transaction's staking
//! action and then the block reward if the block pays one. A replay that pays the reward per
//! transaction or skips the burns drifts from the stored stakes from the first
//! multi-transaction block on.
//!
//! Whether a block pays the reward depends on the BFT certificate it carries, which the
//! callers see differently, so they decide it and pass it in.
//!
//! The coarse entry point is [`StakingReplay::apply_block`]. Callers that already hold
//! transaction hashes, or that cannot read the slash window synchronously, use the
//! per-step calls instead.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use zcash_primitives::{
    bft::PubKeyID,
    transaction::{zip248::LockboxId, StakingAction, StakingActionKind, TxId},
};
use zebra_chain::{
    amount::{Amount, NonNegative, MAX_MONEY},
    block::{Block, Height},
    parameters::{
        subsidy::{block_subsidy, pos_subsidy},
        Network, SlashForkSchedule,
    },
    transaction,
    value_balance::ValueBalance,
};

use crate::{
    service::{
        burn_bonds, burn_finalizer_banks,
        finalized_state::{
            disk_format::{BondKey, Bond, TransactionLocation},
            slashing::slash_burn_set,
        },
        non_finalized_state::BondStatusInChain,
        update_bonds_with_pos_issuance, update_chain_tip_with_bond,
    },
    ValidateContextError,
};

/// Bonds and finalizer reward banks advanced one block at a time from genesis, with the
/// slashfork slash rules they are subject to.
// No `Default`: a defaulted `slash_analysis_window` of 0 would silently empty every slash window.
#[derive(Clone, Debug)]
pub struct StakingReplay {
    /// Every bond ever created, with its current amount and status.
    pub bonds: HashMap<BondKey, (Bond, BondStatusInChain)>,
    /// Each finalizer's commission bank, a virtual bond on that finalizer.
    pub finalizer_rewards: HashMap<PubKeyID, u64>,
    /// Each identity's hot key in force: what its newest published certificate names.
    pub hot_keys: HashMap<PubKeyID, zcash_primitives::bft::hot_key::PublishedHotKey>,
    /// The txid of each finalizer's last conversion.
    pub last_conversions: HashMap<PubKeyID, TxId>,
    /// `(activation, terminated finalizers)` for every slashfork rule that slashes.
    slash_rules: Vec<(Height, BTreeSet<PubKeyID>)>,
    /// The network's slash analysis window, in blocks.
    slash_analysis_window: u32,
    /// The chain's genesis block hash, which finalizer addresses name identities on.
    chain_id: [u8; 32],
}

/// A slashfork slash applied by the replay.
#[derive(Clone, Debug, Default)]
pub struct SlashBurns {
    /// The finalizers the slashfork terminated.
    pub finalizers: BTreeSet<PubKeyID>,
    /// The bonds burned for delegating to one of them inside the slash window.
    pub burned: BTreeSet<BondKey>,
    /// Their reward banks the slash emptied, with the balance each held.
    pub banks: Vec<(PubKeyID, u64)>,
}

impl StakingReplay {
    /// An empty replay subject to the slash rules of `slashfork_schedule`, which must be the
    /// node's canonical schedule, and the network's `slash_analysis_window`, on the chain whose
    /// genesis block hash is `chain_id`.
    pub fn new(chain_id: [u8; 32], slashfork_schedule: &SlashForkSchedule, slash_analysis_window: u32) -> Self {
        let slash_rules = slashfork_schedule
            .rules()
            .iter()
            .filter(|rule| !rule.terminated_finalizers.is_empty())
            .map(|rule| {
                let activation = Height::try_from(rule.pow_activation_height).expect("activation heights fit a block height");
                (activation, rule.terminated_finalizers.iter().copied().collect())
            })
            .collect();
        Self { bonds: HashMap::new(), finalizer_rewards: HashMap::new(), hot_keys: HashMap::new(), last_conversions: HashMap::new(), slash_rules, slash_analysis_window, chain_id }
    }

    /// Applies one block: any slashfork slash burns activating at `height`, then its staking
    /// actions in transaction order, then the block reward if `pays_reward`. `block_at` must
    /// return the block at any height in [`slash_window`]`(height)`.
    ///
    /// Genesis carries no staking state and the live path skips it, so height 0 is a no-op.
    pub fn apply_block(
        &mut self,
        network: &Network,
        height: Height,
        block: &Block,
        pays_reward: bool,
        block_at: impl FnMut(Height) -> Arc<Block>,
    ) -> Result<Option<SlashBurns>, ValidateContextError> {
        if height.0 == 0 {
            return Ok(None);
        }

        let slash = if self.slash_activates_at(height) {
            self.apply_slash_burns(height, slash_window(height, self.slash_analysis_window).map(block_at))
        } else {
            None
        };

        for (transaction_index, transaction) in block.transactions.iter().enumerate() {
            if let Some(staking_action) = transaction.staking_action() {
                self.apply_staking_action(
                    &staking_action,
                    &transaction.hash(),
                    TransactionLocation::from_usize(height, transaction_index),
                )?;
            }
        }

        if pays_reward {
            self.apply_block_reward(network, height, block)?;
        }
        Ok(slash)
    }

    /// Applies one transaction's staking action. Call for every staking transaction of a
    /// block, in block order, after [`StakingReplay::apply_slash_burns`] and before
    /// [`StakingReplay::apply_block_reward`].
    pub fn apply_staking_action(
        &mut self,
        staking_action: &StakingAction,
        transaction_hash: &transaction::Hash,
        location: TransactionLocation,
    ) -> Result<(), ValidateContextError> {
        // A replay tracks no value pools. Unbonding debits the delegated pool, so seed it with
        // enough balance that the debit cannot fail and abort the replay.
        let mut pools: ValueBalance<NonNegative> = ValueBalance::zero();
        pools.set_staking_delegated_amount(Amount::try_from(MAX_MONEY).expect("constant is in range"));
        // Redelegates are recorded only so a reorg can revert them, and a replay never reverts.
        let mut redelegates = vec![HashMap::new()];

        // As the commit paths do: a certificate takes effect only above the version in force.
        if let Some(certificate) = staking_action.hot_key_certificate() {
            let identity = PubKeyID(certificate.identity());
            if zcash_primitives::bft::hot_key::supersedes(certificate.key_version, self.hot_keys.get(&identity).map(|key| key.key_version)) {
                self.hot_keys.insert(identity, certificate.published());
            }
        }

        if staking_action.kind() == StakingActionKind::ConvertFinalizerReward {
            self.last_conversions.insert(staking_action.target_finalizer(&self.chain_id), TxId::from(*transaction_hash));
        }

        update_chain_tip_with_bond(
            &mut pools,
            &mut self.bonds,
            &mut redelegates,
            &mut self.finalizer_rewards,
            &self.chain_id,
            staking_action,
            transaction_hash,
            location,
        )
    }

    /// Pays the staking reward of `block`, the `pos_subsidy` at `height`. Call once per paying
    /// non-genesis block, after all of its staking actions.
    ///
    /// A replay tracks no value pools, and the subsidy depends on them once the NSM reissues. A
    /// version 7 coinbase transaction states the staking share, so the replay reads it there.
    pub fn apply_block_reward(&mut self, network: &Network, height: Height, block: &Block) -> Result<(), ValidateContextError> {
        let stated = block.transactions.first().and_then(|coinbase| {
            let deposits = coinbase.coinbase_bundle()?.lockbox_deposits();
            Some(deposits.iter().find(|(id, _)| *id == LockboxId::STAKING).map_or(0, |(_, value)| u64::from(*value)))
        });
        let reward = match stated {
            Some(reward) => reward,
            None => block_subsidy(height, network)
                .and_then(|subsidy| Ok(pos_subsidy(height, network, subsidy)?.into()))
                .map_err(|subsidy_error| ValidateContextError::InvalidSubsidy {
                    subsidy_error: subsidy_error.into(),
                    height,
                    block_hash: block.hash(),
                })?,
        };
        update_bonds_with_pos_issuance(network, reward, &mut self.bonds, &mut self.finalizer_rewards);
        Ok(())
    }

    /// Whether a slashfork slash activates at `height`, so the caller must read its window.
    pub fn slash_activates_at(&self, height: Height) -> bool {
        self.slash_rules.iter().any(|(activation, _)| *activation == height)
    }

    /// Burns the bonds and empties the reward banks of every slashfork activating exactly at
    /// `height`. `window_blocks`
    /// must yield the blocks at [`slash_window`]`(height)`, in any order. Call before the
    /// block's staking actions, so the bonds are those at the end of the previous block.
    pub fn apply_slash_burns(
        &mut self,
        height: Height,
        window_blocks: impl IntoIterator<Item = Arc<Block>>,
    ) -> Option<SlashBurns> {
        let mut finalizers = BTreeSet::new();
        for (activation, rule_finalizers) in &self.slash_rules {
            if *activation == height {
                finalizers.extend(rule_finalizers.iter().copied());
            }
        }
        if finalizers.is_empty() {
            return None;
        }
        let burned = slash_burn_set(&self.chain_id, &self.bonds, window_blocks, &finalizers, height, self.slash_analysis_window);
        burn_bonds(&mut self.bonds, &burned);
        let banks = burn_finalizer_banks(&mut self.finalizer_rewards, &finalizers);
        Some(SlashBurns { finalizers, burned, banks })
    }
}

pub use crate::service::finalized_state::slashing::slash_window;
