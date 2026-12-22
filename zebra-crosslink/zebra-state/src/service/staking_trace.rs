//! Observations at O1, O2 and O4. No extra database lookups, no reads of local finality.

use network_trace::staking::record;
use zcash_primitives::{bft::FatPointerToTFC, transaction::TxId};
use zebra_chain::{
    block::{Hash, Height},
    parameters::{
        subsidy::{block_subsidy, founders_reward, funding_stream_values, miner_subsidy},
        NetworkUpgrade, SlashForkSchedule,
    },
};

use super::non_finalized_state::{BondStatusInChain, Chain};
use crate::SemanticallyVerifiedBlock;

fn list(items: impl Iterator<Item = String>) -> String {
    let text = items.collect::<Vec<_>>().join(",");
    if text.is_empty() { "-".into() } else { text }
}

/// O1. Record the chain after any burns and the staking transactions before
/// the validator sees them. Its first rejection can leave an unchecked suffix.
pub(super) fn begin(block: &SemanticallyVerifiedBlock, chain: &Chain, schedule: &SlashForkSchedule) {
    network_trace::citation::record(|| {
        let header = &block.block.header;
        let pointer = crate::new_network::fin::pointer_id(&block.block.fat_pointer_to_tfc);
        format!("Stake {} {} {} {pointer}", block.height.0, block.hash, header.previous_block_hash)
    });
    record(|| {
        let h = block.height.0;
        let mut row = String::new();
        if h == 1 {
            let network = chain.network();
            let p = network.crosslink_parameters();
            let activation = |u: NetworkUpgrade| u.activation_height(&network).map_or_else(|| "-".into(), |v| v.0.to_string());
            let burns = list(schedule.rules().iter().flat_map(|r| r.terminated_finalizers.iter()
                .map(move |key| format!("{}:{}", r.pow_activation_height.0, blake3::hash(&key.0)))));
            row = format!("Rules {} {} {} {} {} {} {} {} {} {burns}\n",
                          p.staking.period, p.staking.day_window, p.staking.action_delay, p.active_roster_max_n,
                          p.bootstrap.staking_height().unwrap_or(0), p.bootstrap.activation_height().unwrap_or(0),
                          activation(NetworkUpgrade::FeaturenetUpgrade1), activation(NetworkUpgrade::FeaturenetUpgrade3),
                          activation(NetworkUpgrade::FeaturenetUpgrade4));
        }
        let actions = list(block.block.transactions.iter().zip(block.transaction_hashes.iter()).enumerate()
            .filter(|(_, (tx, _))| tx.staking_action().is_some())
            .map(|(index, (_, hash))| format!("{index}:{}", TxId::from(*hash))));
        let header = &block.block.header;
        let pointer = &block.block.fat_pointer_to_tfc;
        let cited = if *pointer == FatPointerToTFC::null() { "-".into() } else { hex::encode(pointer.points_at_block_hash().0) };
        format!("{row}Begin {} {} {h} {cited} {actions} {}", block.hash, header.previous_block_hash, balances(chain))
    });
}

/// O2. Observe the Zcash inputs separately from the staking share passed
/// to the payout code. A failed subsidy calculation invalidates the trace.
pub(super) fn after_actions(chain: &Chain, hash: Hash, height: Height) {
    record(|| {
        let network = chain.network();
        let inputs = (|| {
            let subsidy = block_subsidy(height, &network).ok()?;
            let streams = funding_stream_values(height, &network, subsidy).ok()?;
            let deductions = u64::from(founders_reward(&network, height)) + streams.values().map(|v| u64::from(*v)).sum::<u64>();
            let miner = miner_subsidy(height, &network, subsidy).ok()?;
            Some(format!("{} {deductions} {}", u64::from(subsidy), u64::from(miner)))
        })().unwrap_or_else(|| "error".into());
        format!("Actions {hash} {inputs} {}", balances(chain))
    });
}

pub(super) fn after_rewards(chain: &Chain, hash: Hash) {
    record(|| format!("Rewards {hash} {}", balances(chain)));
}

/// The order of these rows carries the raw, big-endian key order, independently
/// of the payout sorter. Include targets with an empty bank for the same reason.
fn balances(chain: &Chain) -> String {
    let mut bonds = chain.delegation_bonds.iter().collect::<Vec<_>>();
    bonds.sort_unstable_by_key(|(key, _)| key.0);
    let mut targets = chain.finalizer_rewards.keys().copied().collect::<Vec<_>>();
    let entries = list(bonds.into_iter().map(|(key, (bond, state))| {
        targets.push(bond.target_finalizer);
        let status = match state {
            BondStatusInChain::Active => "A".to_owned(),
            BondStatusInChain::Unbonding { unbonded_at } => format!("U{}", unbonded_at.height.0),
            BondStatusInChain::Withdrawn { withdrawn_at, .. } => format!("W{}", withdrawn_at.height.0),
            BondStatusInChain::Burned => "B".to_owned(),
        };
        let tx = bond.bond_txid.map_or_else(|| "-".into(), |id| id.to_string());
        format!("{}:{}:{}:{}:{}:{tx}:{status}", blake3::hash(&key.0), u64::from(bond.amount),
                blake3::hash(&bond.target_finalizer.0), bond.created_at.height.0, bond.created_at.index.as_usize())
    }));
    targets.sort_unstable_by_key(|key| key.0);
    targets.dedup();
    let banks = list(targets.into_iter().map(|key| {
        format!("{}:{}", blake3::hash(&key.0), chain.finalizer_rewards.get(&key).copied().unwrap_or(0))
    }));
    let pools = &chain.chain_value_pools;
    format!("{entries} {banks} {}:{}:{}", u64::from(pools.staking_bonded_amount()),
            u64::from(pools.staking_unbonded_amount()), u64::from(pools.finalizer_rewards_amount()))
}
