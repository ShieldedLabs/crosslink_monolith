//! The staking pool: every active bond's and finalizer bank's value, as shares of one total that
//! each block's PoS issuance grows, so a block that changes no bond writes O(1) state.
//!
//! The rules live in `bond_accel::share_pool`; this module fixes the node's policy and options,
//! maps staking actions onto the pool, and derives the three staking value pools from it.

use bond_accel::{
    lifecycle::Unbonding,
    share_pool::{BlockRows, Bond as PoolBond, Fin, Options, PoolRow, PoolValues, SharePool},
    Policy,
};
use zcash_primitives::{
    bft::PubKeyID,
    transaction::{StakingAction, StakingActionKind},
};
use zebra_chain::{
    amount::{Amount, NonNegative},
    parameters::Network,
    value_balance::ValueBalance,
};

use crate::service::finalized_state::disk_format::BondKey;

/// The node's staking pool, keyed by bond key and finalizer identity.
pub type StakingPool = SharePool<BondKey, PubKeyID>;

/// What one block left in the staking pool, for the finalized state to store.
pub type StakingRows = BlockRows<BondKey, PubKeyID>;

/// The stored pool row.
pub type StakingPoolRow = PoolRow<PubKeyID>;

/// A stored active bond: its shares, their unit, and its finalizer.
pub type StakingPoolBond = PoolBond<PubKeyID>;

/// A stored finalizer: its bonds' shares and its bank.
pub type StakingPoolFin = Fin;

/// The node's pool options: 40-bit shares rescaled 8 bits at a time, a total kept to 2^-32 zat,
/// dust burned, roster banks held as shares under one roster index, commission paid as shares.
pub fn staking_pool_options() -> Options {
    Options::node()
}

/// The node's payout rule, with the network's roster size.
pub fn staking_pool_policy(network: &Network) -> Policy {
    Policy { roster_n: network.crosslink_parameters().active_roster_max_n, ..Policy::NODE }
}

/// An empty pool, journaling each block so a reorg can undo it.
pub fn new_staking_pool(network: &Network) -> StakingPool {
    let mut pool = StakingPool::with_keys(staking_pool_policy(network), staking_pool_options());
    pool.enable_journal();
    pool
}

/// The pool stored rows describe, journaling each block from here on. With no pool row nothing
/// has been stored, and the pool is empty.
pub fn staking_pool_from_rows(
    network: &Network,
    pool: Option<StakingPoolRow>,
    bonds: impl IntoIterator<Item = (BondKey, StakingPoolBond)>,
    fins: impl IntoIterator<Item = (PubKeyID, StakingPoolFin)>,
    unbondings: impl IntoIterator<Item = (BondKey, u64, PubKeyID)>,
) -> StakingPool {
    let Some(row) = pool else {
        return new_staking_pool(network);
    };
    let unbondings = unbondings.into_iter().map(|(bond_key, value, fin)| (bond_key, Unbonding { value, fin }));
    let mut pool = StakingPool::from_rows(staking_pool_policy(network), staking_pool_options(), row, bonds, fins, unbondings);
    pool.enable_journal();
    pool
}

/// Applies one staking action's effect on value to the pool. Contextual validation has checked
/// the action against the chain: its bond exists in the status the kind needs, and a conversion's
/// bank covers it. Returns the value an `Unbond` fixes, which the bond keeps until withdrawal.
pub fn apply_staking_action(pool: &mut StakingPool, chain_id: &[u8; 32], action: &StakingAction) -> Option<u64> {
    // A hot-key certificate names no bond and moves no value.
    let bond_key = action.bond_key()?;
    match action.kind() {
        StakingActionKind::Create => {
            pool.create(bond_key, action.amount_zats(), action.target_finalizer(chain_id));
            None
        }
        StakingActionKind::Unbond => Some(pool.unbond(bond_key)),
        StakingActionKind::Withdraw => {
            pool.withdraw(bond_key);
            None
        }
        StakingActionKind::Redelegate => {
            pool.redelegate(bond_key, action.target_finalizer(chain_id));
            None
        }
        StakingActionKind::ConvertFinalizerReward => {
            pool.convert(bond_key, action.target_finalizer(chain_id), action.amount_zats());
            None
        }
        StakingActionKind::PublishHotKey | StakingActionKind::Null => None,
    }
}

/// Whether anything earns a block's PoS issuance: an active bond or a non-empty bank.
pub fn anything_at_stake(pool: &StakingPool) -> bool {
    let values = pool.pool_values();
    values.delegated > 0 || values.banks > 0
}

/// The chain value pools at the end of a block, from `accounted`: the pools after the block's
/// value changes, with the block's PoS issuance added to the delegated pool.
///
/// Each staking pool becomes the value the staking pool holds for its holders, rounded down:
/// `values`. The three together never exceed what `accounted` holds in them, so no block can
/// create value; what they fall short by (dust each block rounds away, and the value a slash
/// burns) goes to the NSM value balance. An `Err` names the excess, which a valid block cannot
/// have.
pub fn settle_staking_value_pools(
    accounted: ValueBalance<NonNegative>,
    values: PoolValues,
) -> Result<ValueBalance<NonNegative>, String> {
    let zats = |amount: Amount<NonNegative>| u64::from(amount);
    let held = zats(accounted.staking_delegated_amount()) as u128
        + zats(accounted.staking_undelegated_amount()) as u128
        + zats(accounted.finalizer_rewards_amount()) as u128;
    let owed = values.delegated as u128 + values.unbonding as u128 + values.banks as u128;
    if owed > held {
        return Err(format!(
            "the staking pools would hold {owed} zatoshis for their holders, more than the {held} that entered them: {values:?}"
        ));
    }
    let amount = |value: u64| Amount::<NonNegative>::try_from(value).expect("a staking pool is within the supply");
    let mut settled = accounted;
    settled.set_staking_delegated_amount(amount(values.delegated));
    settled.set_staking_undelegated_amount(amount(values.unbonding));
    settled.set_finalizer_rewards_amount(amount(values.banks));
    let dust = u64::try_from(held - owed).expect("within the supply");
    settled.set_nsm_amount((accounted.nsm_amount() + amount(dust)).expect("all issued value is within the supply"));
    Ok(settled)
}

/// `pools` with `reward` added to the delegated pool: what a block's PoS issuance brings in.
pub fn with_pos_issuance(mut pools: ValueBalance<NonNegative>, reward: u64) -> ValueBalance<NonNegative> {
    let reward = Amount::<NonNegative>::try_from(reward).expect("a block's issuance is within the supply");
    pools.set_staking_delegated_amount((pools.staking_delegated_amount() + reward).expect("all issued value is within the supply"));
    pools
}

/// What the chain computed for one block's staking, which the finalized state stores as it is
/// when the block is finalized.
#[derive(Clone)]
pub struct FinalizedStaking {
    /// The rows the block left in the staking pool.
    pub rows: StakingRows,
    /// The chain value pools at the end of the block, the staking pools settled.
    pub value_pools: ValueBalance<NonNegative>,
    /// The stakes and hot keys as of the block: its roster snapshot.
    pub aggregated_stakes: crate::service::finalized_state::disk_format::AggregatedStakes,
    /// The bonds a slash fork burned at the start of the block.
    pub bond_burns: Vec<BondKey>,
}

/// A chain's staking pool: two are equal when they hold the same state, whatever their journals.
#[derive(Clone, Debug)]
pub struct ChainStakingPool(pub StakingPool);

impl PartialEq for ChainStakingPool {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_state(&other.0)
    }
}

impl Eq for ChainStakingPool {}

impl Default for ChainStakingPool {
    /// An empty pool under the node's rule with its default roster size.
    fn default() -> Self {
        let mut pool = StakingPool::with_keys(Policy::NODE, staking_pool_options());
        pool.enable_journal();
        ChainStakingPool(pool)
    }
}

impl std::ops::Deref for ChainStakingPool {
    type Target = StakingPool;
    fn deref(&self) -> &StakingPool {
        &self.0
    }
}

impl std::ops::DerefMut for ChainStakingPool {
    fn deref_mut(&mut self) -> &mut StakingPool {
        &mut self.0
    }
}

impl ChainStakingPool {
    /// A pool of `network` holding `bonds` at their recorded amounts and `banks`, as a chain seeded with them
    /// and never paid holds them: for tests that build a chain from bond records.
    #[cfg(any(test, feature = "proptest-impl"))]
    pub fn seeded(
        network: &Network,
        bonds: impl IntoIterator<Item = (BondKey, crate::service::finalized_state::disk_format::Bond, crate::service::finalized_state::disk_format::BondStatus)>,
        banks: impl IntoIterator<Item = (PubKeyID, u64)>,
    ) -> StakingPool {
        let mut pool = new_staking_pool(network);
        for (bond_key, bond, status) in bonds {
            pool.create(bond_key, u64::from(bond.amount), bond.target_finalizer);
            if status.is_unbonding() {
                pool.unbond(bond_key);
            }
        }
        for (finalizer, bank) in banks {
            pool.seed_bank(finalizer, bank);
        }
        pool
    }
}
