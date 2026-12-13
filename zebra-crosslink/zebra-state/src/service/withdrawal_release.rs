//! Withdrawals and their release into the Ironwood tree.
//!
//! A bond leaves the stake in one transaction, which unbonds it and carries its payout as the
//! outputs of an Ironwood bundle. Those outputs are written to the chain in the withdrawal's
//! block, but their note commitments enter the Ironwood note commitment tree only at the start of
//! the block that releases the withdrawal, before that block's own commitments. Every Ironwood anchor is the root of the tree at the end of some block, so no
//! anchor reaches the notes, and nobody can spend them, until the release. The value they hold
//! stays in the unbonded pool until the release moves it to the Ironwood pool.
//!
//! A withdrawal is released exactly one staking period after its block, or later on a chain that
//! has not yet finalized what the withdrawal finality rule asks, at the first block that has. A
//! release at the start of the next staking day instead would pay every withdrawal of a day at
//! once, so a bond would earn most by withdrawing in the day's last block and would stay
//! slashable for the shortest time. All withdrawals that are due are released together, in the
//! order of their withdrawals. Until then the bond is unbonding, so a slash burns it as it burns
//! any unbonding bond, and a burned withdrawal is never released.

use std::sync::Arc;

use zebra_chain::{
    amount::{Amount, NonNegative},
    block::Height,
    ironwood::NoteCommitmentX,
    parameters::{Network, NetworkUpgrade},
    transaction::Transaction,
};

use crate::service::finalized_state::disk_format::{BondKey, TransactionIndex, TransactionLocation};

/// A withdrawal an unbond carries, from its unbond until its release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingWithdrawal {
    /// The bond it withdraws.
    pub bond_key: BondKey,
    /// The unbond transaction that carries it.
    pub unbonded_at: TransactionLocation,
    /// The total of its Ironwood outputs, which the release moves from the unbonded pool to the
    /// Ironwood pool.
    pub value: Amount<NonNegative>,
    /// Its Ironwood note commitments, in the order of the bundle's actions.
    pub note_commitments: Arc<[NoteCommitmentX]>,
}

impl PendingWithdrawal {
    /// The withdrawal `transaction` carries, if its staking action defers its Ironwood outputs.
    /// `unbonded_at` is where the transaction is in the chain.
    pub fn of_transaction(transaction: &Transaction, unbonded_at: TransactionLocation) -> Option<Self> {
        let staking_action = transaction.staking_action().filter(|action| action.defers_ironwood_outputs())?;
        // Consensus requires the bundle's spends to be disabled, so its value balance is minus
        // the total of its outputs.
        let value = (-transaction.ironwood_value_balance().ironwood_amount())
            .constrain::<NonNegative>()
            .expect("a bundle with spends disabled has a value balance of at most zero");
        Some(Self {
            bond_key: staking_action.bond_key(),
            unbonded_at,
            value,
            note_commitments: transaction.ironwood_note_commitments().copied().collect(),
        })
    }
}

/// Where a released bond is recorded as withdrawn: the releasing block, at an index no
/// transaction can have, because no transaction withdrew it.
pub fn release_location(height: Height) -> TransactionLocation {
    TransactionLocation::from_parts(height, TransactionIndex::MAX)
}

/// Whether a withdrawal unbonded at `unbonded_at` is due at the start of the block at `height`.
///
/// `chain_finalized_height` gives the finalized height of the chain that block extends; it is
/// called only when the finality rule decides, because reading it costs a BFT chain lookup.
pub fn is_due(
    network: &Network,
    height: Height,
    unbonded_at: Height,
    chain_finalized_height: impl FnOnce() -> Option<Height>,
) -> bool {
    let staking = network.crosslink_parameters().staking;
    if height.0 < unbonded_at.0.saturating_add(staking.period) {
        return false;
    }
    let finality = zcash_primitives::bft::WITHDRAWAL_FINALITY.filter(|_| {
        NetworkUpgrade::FeaturenetUpgrade4
            .activation_height(network)
            .is_some_and(|activation_height| height >= activation_height)
    });
    match finality {
        None => true,
        Some(rule) => {
            let required = Height(staking.withdrawal_required_finalized(rule, unbonded_at.0));
            chain_finalized_height().is_some_and(|finalized| finalized >= required)
        }
    }
}
