//! Slashfork slash burns.
//!
//! To burn the bonds of a finalizer `T` slashed at activation height `A`, we must
//! find every bond delegated to `T` at the end of any block in the window `[A - W, A)`. This
//! includes bonds still pointing at `T` (sitting ducks) and bonds that redelegated
//! or unbonded away from `T` inside the window (cockroaches/fleers).
//!
//! Because a Redelegate action names both its `from` and `to` finalizers, the whole
//! computation is lazy and local: just before the activation block's staking
//! actions, combine the current bond state (which names every bond still parked on,
//! or unbonding from, a terminated finalizer) with a read of the blocks after `A - W`
//! and below `A` (whose Redelegate `from`s name every bond that left one inside the window).
//! No genesis scan, no persistent index, no background catch-up.
//!
//! @Note: Unbond names no `from`, so an unbonding bond is found through its status instead,
//! which keeps the target and dates the unbond. Adding `from` to Unbond, to find it in the
//! scan like Redelegate, was tried and dropped: it changes the wire format and adds a
//! consensus rule, and the Unbonding status can't go anyway. Issuance and the roster need
//! to know which bonds are active, and the withdrawal delay needs the unbond height;
//! finding that height by scanning back for the unbond would cost a node an unbounded scan
//! per withdrawal, triggered for free by withdrawals that turn out invalid.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use zcash_primitives::bft::PubKeyID;
use zebra_chain::block::{Block, Height};

use crate::service::{
    finalized_state::disk_format::{BondKey, Bond, TransactionLocation},
    non_finalized_state::BondStatusInChain,
};

/// The heights of the blocks whose staking actions decide the burns of a slash
/// activating at `activation`: `(activation - W, activation)`, where `W` is the network's
/// `slash_analysis_window`. An action there can move a bond off a finalizer it was on at the
/// end of a block in the window. The activation block is not among them, because the burn
/// lands before its staking actions.
pub fn slash_window(activation: Height, slash_analysis_window: u32) -> impl Iterator<Item = Height> {
    slash_window_heights(activation, slash_analysis_window).map(Height)
}

fn slash_window_heights(activation: Height, slash_analysis_window: u32) -> std::ops::Range<u32> {
    activation.0.saturating_sub(slash_analysis_window) + 1..activation.0
}

/// The burn set for a slashfork activating at `activation`: every bond delegated
/// to a finalizer in `slashed` at the end of any block in `[activation - W, activation)`.
///
/// `bonds` is the bond state at the end of block `activation - 1`, before any of the
/// activation block's staking actions, and `window_blocks` yields the blocks at
/// [`slash_window`]`(activation)`, in any order — no state is threaded between them.
/// A bond that leaves `T` in block `activation - W` itself is spared: it is no longer
/// on `T` at the end of that block.
///
/// Every stretch of a bond on a slashed finalizer is caught by exactly one of
/// two checks:
/// - the stretch reaches the present: the bond still targets `T` in `bonds`, either
///   Active, or Unbonding with its unbond in one of the [`slash_window`] blocks
///   (unbonding keeps the target, and `unbonded_at` dates the stretch's end);
/// - the stretch ended with a Redelegate in one of the [`slash_window`] blocks: that
///   action's `from` is `T`.
///
/// Both read the same heights, so the window has one fencepost.
/// A stretch that *began* in the window needs no check of its own — it either
/// still stands (first case) or ended by redelegate (second) or by unbonding
/// (first, via the kept target).
///
/// `bonds` holds live bonds alone, so a Redelegate counts only for the bond it moved, which was
/// created before it: its bond key may since name a bond created after that one was withdrawn or
/// burned. No withdrawn bond escapes: the slash analysis window is sized so that a bond still delegated at the end of the window's first block can't
/// withdraw before the activation block, and the activation block's actions see it
/// already burned. That holds on any calendar `StakingParameters::is_valid` accepts, with
/// `activation` at the start of a staking day.
pub fn slash_burn_set(
    chain_id: &[u8; 32],
    bonds: &HashMap<BondKey, (Bond, BondStatusInChain)>,
    window_blocks: impl IntoIterator<Item = Arc<Block>>,
    slashed: &BTreeSet<PubKeyID>,
    activation: Height,
    slash_analysis_window: u32,
) -> BTreeSet<BondKey> {
    use zcash_primitives::transaction::StakingAction;

    let window_heights = slash_window_heights(activation, slash_analysis_window);
    let mut burned = BTreeSet::new();

    for (bond_key, (bond, status)) in bonds {
        if !slashed.contains(&bond.target_finalizer) {
            continue;
        }
        let in_window = match status {
            BondStatusInChain::Active => true,
            BondStatusInChain::Unbonding { unbonded_at } => window_heights.contains(&unbonded_at.height.0),
        };
        if in_window {
            burned.insert(*bond_key);
        }
    }

    for block in window_blocks {
        let height = block.coinbase_height().expect("a block on a chain has a height");
        for (tx_index, tx) in block.transactions.iter().enumerate() {
            if let Some(StakingAction::Redelegate { unique_pubkey, from_finalizer, .. }) =
                tx.staking_action()
            {
                let redelegated_at = TransactionLocation::from_usize(height, tx_index);
                let moved_a_live_bond = bonds.get(&unique_pubkey).is_some_and(|(bond, _status)| bond.created_at < redelegated_at);
                if moved_a_live_bond && slashed.contains(&from_finalizer.identity(chain_id)) {
                    burned.insert(unique_pubkey);
                }
            }
        }
    }

    burned
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use zcash_primitives::transaction::{StakingAction, TxId};
    use zebra_chain::{
        amount::{Amount, NonNegative},
        block::Height,
        parameters::Network,
        parallel::tree::NoteCommitmentTrees,
        transaction,
        value_balance::ValueBalance,
    };

    use super::slash_burn_set;
    use zcash_primitives::bft::{BondSignature, PubKeyID};
    use crate::service::{
        burn_bonds,
        finalized_state::disk_format::{BondKey, BondStatus, Bond, TransactionLocation},
        non_finalized_state::{BondStatusInChain, Chain},
        update_chain_tip_with_bond,
    };

    // Heights on the prototype calendar, so the tests follow it when it changes. The window is
    // [WINDOW_START, ACTIVATION), and activation heights are multiples of the staking period.
    const PERIOD: u32 = zcash_primitives::bft::PROTOTYPE_STAKING.period;
    const ACTIVATION: u32 = 7 * PERIOD;
    const WINDOW_START: u32 = ACTIVATION - WINDOW;
    const INSIDE: u32 = 6 * PERIOD;
    const BEFORE: u32 = 5 * PERIOD;
    const SLASHED: PubKeyID = PubKeyID([7; 32]);
    const OTHER: PubKeyID = PubKeyID([8; 32]);
    const BOND_ZATS: u64 = 1000;
    const SPENT: TxId = TxId::from_bytes([9; 32]);

    fn loc(height: u32) -> TransactionLocation {
        TransactionLocation::from_usize(Height(height), 1)
    }

    fn bond(target: PubKeyID, created: u32) -> Bond {
        Bond::new(Amount::try_from(BOND_ZATS).unwrap(), target, loc(created), SPENT)
    }

    fn burn_set(bonds: &HashMap<BondKey, (Bond, BondStatusInChain)>) -> BTreeSet<BondKey> {
        slash_burn_set(&[0; 32], bonds, std::iter::empty(), &BTreeSet::from([SLASHED]), Height(ACTIVATION), WINDOW)
    }

    const WINDOW: u32 = zcash_primitives::bft::PROTOTYPE_STAKING.slash_analysis_window();

    #[test]
    fn slash_window_is_the_blocks_after_the_window_start_and_below_activation() {
        let heights: Vec<u32> = super::slash_window(Height(ACTIVATION), WINDOW).map(|h| h.0).collect();
        assert_eq!((heights[0], *heights.last().unwrap()), (WINDOW_START + 1, ACTIVATION - 1));
    }
    #[test]
    fn bond_created_before_window_and_unbonded_inside_it_is_burned() {
        let key = BondKey([1; 32]);
        let mut bonds = HashMap::from([(key, (bond(SLASHED, 100), BondStatusInChain::Active))]);
        let mut pool = crate::service::staking_pool::ChainStakingPool::seeded(
            &Network::Mainnet,
            bonds.iter().map(|(key, (bond, _))| (*key, *bond, BondStatus::Active)),
            [],
        );

        update_chain_tip_with_bond(
            &mut bonds,
            &mut pool,
            &[0; 32],
            &StakingAction::Unbond { unique_pubkey: key, signature: BondSignature::NIL, spends: SPENT },
            &transaction::Hash([0; 32]),
            loc(INSIDE),
        )
        .unwrap();

        let unbonding = BondStatusInChain::Unbonding { unbonded_at: loc(INSIDE) };
        let unbonded = Bond { bond_txid: TxId::from_bytes([0; 32]), ..bond(SLASHED, 100) };
        assert_eq!(bonds[&key], (unbonded, unbonding));

        let burned = burn_set(&bonds);
        assert_eq!(burned, BTreeSet::from([key]));

        let reverts = burn_bonds(&mut bonds, &burned);
        assert!(bonds.is_empty());
        assert_eq!(reverts, vec![(key, (unbonded, unbonding))]);
    }

    #[test]
    fn bond_loaded_from_finalized_state_unbonded_inside_window_is_burned() {
        let key = BondKey([1; 32]);
        let chain = Chain::new(
            &Network::Mainnet,
            Height(INSIDE + 50),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(key, bond(SLASHED, 100), BondStatus::Unbonding { unbonded_at: loc(INSIDE) })],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(key, bond(SLASHED, 100), BondStatus::Unbonding { unbonded_at: loc(INSIDE) })], []),
            std::iter::empty(),
        );

        assert_eq!(burn_set(&chain.bonds), BTreeSet::from([key]));
    }

    #[test]
    fn burn_set_covers_exactly_the_bonds_on_the_slashed_finalizer_in_window() {
        let active = BondKey([1; 32]);
        let unbonded_just_inside = BondKey([2; 32]);
        let unbonded_at_window_start = BondKey([3; 32]);
        let unbonded_before_window = BondKey([4; 32]);
        let active_elsewhere = BondKey([5; 32]);
        let unbonding_elsewhere = BondKey([6; 32]);

        let bonds = HashMap::from([
            (active, (bond(SLASHED, 100), BondStatusInChain::Active)),
            (unbonded_just_inside, (bond(SLASHED, 100), BondStatusInChain::Unbonding { unbonded_at: loc(WINDOW_START + 1) })),
            (unbonded_at_window_start, (bond(SLASHED, 100), BondStatusInChain::Unbonding { unbonded_at: loc(WINDOW_START) })),
            (unbonded_before_window, (bond(SLASHED, 100), BondStatusInChain::Unbonding { unbonded_at: loc(BEFORE) })),
            (active_elsewhere, (bond(OTHER, 100), BondStatusInChain::Active)),
            (unbonding_elsewhere, (bond(OTHER, 100), BondStatusInChain::Unbonding { unbonded_at: loc(INSIDE) })),
        ]);

        assert_eq!(burn_set(&bonds), BTreeSet::from([active, unbonded_just_inside]));
    }

    /// The first bond on `staking` that unbonds inside a slash window and could still withdraw
    /// before the activation, as `(unbonded, withdrawn, activation)`. `slash_burn_set` relies on
    /// there being none, with every activation at the start of a staking day.
    fn early_withdrawal(staking: zcash_primitives::bft::StakingParameters) -> Option<(u32, u32, u32)> {
        let is_staking_day = |h: u32| h % staking.period < staking.day_window;
        let earliest_withdrawal = |unbonded: u32| (unbonded + staking.action_delay..).find(|&h| is_staking_day(h)).unwrap();
        for activation in (2..10).map(|k| k * staking.period) {
            let window_start = activation - staking.slash_analysis_window();
            for unbonded in (window_start + 1..activation).filter(|&h| is_staking_day(h)) {
                let withdrawn = earliest_withdrawal(unbonded);
                if withdrawn < activation {
                    return Some((unbonded, withdrawn, activation));
                }
            }
        }
        None
    }

    #[test]
    fn no_bond_delegated_inside_window_can_withdraw_before_activation() {
        use zcash_primitives::bft::PROTOTYPE_STAKING as P;

        assert_eq!(early_withdrawal(P), None);

        // On the prototype the window is also no wider than it has to be: the earlier staking day
        // ends just below it, and it had to stay out.
        let is_staking_day = |h: u32| h % P.period < P.day_window;
        let earliest_withdrawal = |unbonded: u32| (unbonded + P.action_delay..).find(|&h| is_staking_day(h)).unwrap();
        for activation in (2..10).map(|k| k * P.period) {
            let window_start = activation - P.slash_analysis_window();
            assert!(!is_staking_day(window_start) && is_staking_day(window_start - 1));
            assert!(earliest_withdrawal(window_start - 1) < activation);
        }
    }

    /// A test network's shrunk calendar keeps the guarantee whenever `is_valid` accepts it, and
    /// the delay rule `is_valid` enforces is what keeps it.
    #[test]
    fn shrunk_calendars_keep_the_withdrawal_guarantee() {
        use zcash_primitives::bft::StakingParameters;

        for (period, day_window, action_delay) in [(10, 5, 6), (10, 5, 20), (10, 10, 11), (7, 3, 4), (2, 1, 2)] {
            let staking = StakingParameters { period, day_window, action_delay };
            assert!(staking.is_valid(), "{staking:?}");
            assert_eq!(early_withdrawal(staking), None, "{staking:?}");
        }

        let short_delay = StakingParameters { period: 10, day_window: 5, action_delay: 2 };
        assert!(!short_delay.is_valid());
        assert!(early_withdrawal(short_delay).is_some(), "a delay shorter than the day window lets a bond withdraw before activation");
    }
}
