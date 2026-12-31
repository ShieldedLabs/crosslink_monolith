//! The node runs the share pool itself (`zebra_state::service::staking_pool`); these check the
//! constants the models share with it.

/// The models' commission split is the node's.
#[test]
fn commission_divisor_is_the_nodes() {
    assert_eq!(bond_accel::policy::COMMISSION_DIVISOR, zebra_state::constants::FINALIZER_COMMISSION_DIVISOR);
}

/// The node's pool is the share pool under the node's rule and options.
#[test]
fn the_nodes_pool_is_the_share_pool() {
    let network = zebra_chain::parameters::Network::new_regtest(Default::default());
    let policy = zebra_state::staking_pool::staking_pool_policy(&network);
    assert_eq!(policy, bond_accel::Policy { roster_n: policy.roster_n, ..bond_accel::Policy::NODE });
    assert_eq!(zebra_state::staking_pool::staking_pool_options(), bond_accel::share_pool::Options::node());
}
