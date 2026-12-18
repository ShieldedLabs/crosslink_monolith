//! The eager baseline with `Dust::ToBiggest` is the node's payout: the same workload through
//! `zebra_state::update_bonds_with_pos_issuance` and through `Eager` leaves every bond and bank
//! the same after every block, under the FeaturenetUpgrade1 rule and the legacy rule.

use std::collections::HashMap;

use bond_accel::eager::Eager;
use bond_accel::workload::{Action, Spec};
use bond_accel::{Dust, FinId, Model, Policy};
use zebra_chain::amount::{Amount, NonNegative};
use zebra_chain::block::{Height, PubKeyID};
use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, RegtestParameters};
use zebra_chain::parameters::{Network, NetworkUpgrade};
use zebra_state::{BondKey, BondStatusInChain, DelegationBond, TransactionLocation};

/// Keys order as the ids do: a tag byte (bonds and finalizers never share a key in the node),
/// then the id big-endian.
fn key(tag: u8, id: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    k[0] = tag;
    k[1..5].copy_from_slice(&id.to_be_bytes());
    k
}
fn bond_key(id: u32) -> BondKey {
    BondKey(key(1, id))
}
fn fin_key(id: FinId) -> PubKeyID {
    PubKeyID(key(2, id))
}

fn network(featurenet_upgrade_1: u32) -> Network {
    let network = Network::new_regtest(RegtestParameters {
        activation_heights: ConfiguredActivationHeights { featurenet_upgrade_1: Some(featurenet_upgrade_1), ..Default::default() },
        crosslink: Some(zcash_primitives::bft::PROTOTYPE_PARAMETERS),
        ..Default::default()
    });
    assert_eq!(NetworkUpgrade::FeaturenetUpgrade1.activation_height(&network), Some(Height(featurenet_upgrade_1)));
    network
}

fn check(spec: &Spec, policy: Policy, network: &Network, first_height: u32) {
    assert_eq!(network.crosslink_parameters().active_roster_max_n, policy.roster_n, "the model ranks the roster the network does");
    let mut model = Eager::new(policy, Dust::ToBiggest);
    let mut bonds: HashMap<BondKey, (DelegationBond, BondStatusInChain)> = HashMap::new();
    let mut banks: HashMap<PubKeyID, u64> = HashMap::new();
    for (i, block) in spec.generate().iter().enumerate() {
        let height = Height(first_height + i as u32);
        for a in &block.actions {
            match *a {
                Action::Create { bond, amount, finalizer } => {
                    model.create(bond, amount, finalizer);
                    let created = DelegationBond {
                        amount: Amount::<NonNegative>::try_from(amount).expect("workload amounts are valid"),
                        target_finalizer: fin_key(finalizer),
                        created_at: TransactionLocation::from_usize(height, 0),
                        bond_txid: None,
                    };
                    bonds.insert(bond_key(bond), (created, BondStatusInChain::Active));
                }
                Action::Retarget { bond, to } => {
                    model.retarget(bond, to);
                    bonds.get_mut(&bond_key(bond)).expect("retargeted bonds exist").0.target_finalizer = fin_key(to);
                }
                // A removed bond is not Active, which is all the payout looks at.
                Action::Unbond { bond } => {
                    model.unbond(bond);
                    bonds.remove(&bond_key(bond));
                }
                Action::Burn { bond } => {
                    model.burn(bond);
                    bonds.remove(&bond_key(bond));
                }
                Action::Withdraw { bond } => {
                    model.withdraw(bond);
                }
                // As `ConvertFinalizerRewardToDelegationBond` applies it: the bank pays, and a new
                // bond aimed at the finalizer is created.
                Action::Convert { bond, finalizer, amount } => {
                    model.convert(bond, finalizer, amount);
                    let bank = banks.get_mut(&fin_key(finalizer)).expect("a converting finalizer has a bank");
                    *bank -= amount;
                    let created = DelegationBond {
                        amount: Amount::<NonNegative>::try_from(amount).expect("conversions are valid amounts"),
                        target_finalizer: fin_key(finalizer),
                        created_at: TransactionLocation::from_usize(height, 0),
                        bond_txid: None,
                    };
                    bonds.insert(bond_key(bond), (created, BondStatusInChain::Active));
                }
                Action::ConvertShare { .. } => unreachable!("resolved before running"),
            }
        }
        model.pay(block.pos_total);
        zebra_state::update_bonds_with_pos_issuance(network, height, block.pos_total, &mut bonds, &mut banks);

        for (k, (bond, _)) in &bonds {
            let id = u32::from_be_bytes(k.0[1..5].try_into().expect("4 bytes"));
            assert_eq!(model.value(id), bond.amount.zatoshis() as u64, "{}: bond {id} at block {i}", spec.name);
        }
        for (k, &bank) in &banks {
            let id = u32::from_be_bytes(k.0[1..5].try_into().expect("4 bytes"));
            assert_eq!(model.bank(id), bank, "{}: bank {id} at block {i}", spec.name);
        }
    }
}

fn specs() -> Vec<Spec> {
    Spec::presets(0.1).into_iter().map(|s| Spec { initial_bonds: s.initial_bonds.min(60), finalizers: s.finalizers.min(30), ..s }).collect()
}

#[test]
fn eager_matches_the_node_from_featurenet_upgrade_1() {
    let network = network(1);
    for spec in specs() {
        check(&spec, Policy::FU1, &network, 1);
    }
}

#[test]
fn eager_matches_the_node_before_featurenet_upgrade_1() {
    let network = network(1_000_000);
    for spec in specs() {
        check(&spec, Policy::LEGACY, &network, 1);
    }
}

/// The models' commission split is the node's.
#[test]
fn commission_divisor_is_the_nodes() {
    assert_eq!(bond_accel::policy::COMMISSION_DIVISOR, zebra_state::constants::FINALIZER_COMMISSION_DIVISOR);
}
