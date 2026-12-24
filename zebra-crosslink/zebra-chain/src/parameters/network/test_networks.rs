//! Networks for tests that run the same checks on several networks.
//!
//! Pick the smallest set the property under test holds for:
//! - [`public`] for checks that depend on the public networks' blocks, checkpoints,
//!   proof of work, difficulty, or activation heights.
//! - [`all_kinds`] for checks that hold on every kind of network, such as pure subsidy
//!   or encoding rules.
//! - [`with_activations`] for a Regtest network with specific upgrade activation heights.
//! - [`zcash_testnet`] for vectors that come from Zcash's public Testnet, whose upgrades are far
//!   apart. The default Testnet is Crosslink's, which activates them together near genesis.

use super::{
    testnet::{ConfiguredActivationHeights, Parameters, RegtestParameters},
    Network,
};
use crate::parameters::constants::activation_heights::testnet as zcash;

/// Returns Mainnet and the default public Testnet.
pub fn public() -> [Network; 2] {
    [Network::Mainnet, Network::new_default_testnet()]
}

/// Returns Mainnet, the default public Testnet, and the default Regtest.
///
/// Regtest disables proof of work and has its own difficulty, halving, and peer rules,
/// so use this only for checks that don't depend on any of them.
pub fn all_kinds() -> [Network; 3] {
    [
        Network::Mainnet,
        Network::new_default_testnet(),
        Network::new_regtest(RegtestParameters::default()),
    ]
}

/// Returns a Regtest network with the provided upgrade activation heights.
///
/// Unset upgrades through Canopy inherit the preceding effective upgrade's height (starting at
/// height 1 if Overwinter is unset). An unset upgrade after Canopy activates with the next
/// configured upgrade, so configuring only NU6 at height 10 also activates NU5 at height 10.
pub fn with_activations(activation_heights: ConfiguredActivationHeights) -> Network {
    Network::new_regtest(activation_heights.into())
}

/// Returns the upgrade activation heights of Zcash's public Testnet, through NU8.
pub fn zcash_testnet_heights() -> ConfiguredActivationHeights {
    ConfiguredActivationHeights {
        before_overwinter: Some(zcash::BEFORE_OVERWINTER.0),
        overwinter: Some(zcash::OVERWINTER.0),
        sapling: Some(zcash::SAPLING.0),
        blossom: Some(zcash::BLOSSOM.0),
        heartwood: Some(zcash::HEARTWOOD.0),
        canopy: Some(zcash::CANOPY.0),
        nu5: Some(zcash::NU5.0),
        nu6: Some(zcash::NU6.0),
        nu6_1: Some(zcash::NU6_1.0),
        nu6_2: Some(zcash::NU6_2.0),
        nu6_3: Some(zcash::NU6_3.0),
        nu7: Some(zcash::NU7.0),
        nu8: Some(zcash::NU8.0),
        ..Default::default()
    }
}

/// Returns a configured Testnet with the upgrade activation heights of Zcash's public Testnet.
pub fn zcash_testnet() -> Network {
    Parameters::build()
        .with_activation_heights(zcash_testnet_heights())
        .expect("Zcash Testnet's activation heights are in order")
        .to_network()
        .expect("Zcash Testnet's parameters are valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        block::Height,
        parameters::{NetworkKind, NetworkUpgrade},
    };

    /// Check that `test_networks` covers the expected network kinds, and that
    /// `with_activations` fills in unset upgrades.
    #[test]
    fn check_test_networks() {
        let kinds = |networks: &[Network]| networks.iter().map(Network::kind).collect::<Vec<_>>();
        assert_eq!(
            kinds(&public()),
            [NetworkKind::Mainnet, NetworkKind::Testnet]
        );
        assert!(public()[1].is_default_testnet());
        assert_eq!(
            kinds(&all_kinds()),
            [
                NetworkKind::Mainnet,
                NetworkKind::Testnet,
                NetworkKind::Regtest
            ]
        );

        let network = with_activations(ConfiguredActivationHeights {
            nu6: Some(10),
            ..Default::default()
        });
        assert!(network.is_regtest());
        assert_eq!(
            NetworkUpgrade::Canopy.activation_height(&network),
            Some(Height(1))
        );
        assert_eq!(
            NetworkUpgrade::Nu5.activation_height(&network),
            Some(Height(10))
        );
        assert_eq!(
            NetworkUpgrade::Nu6.activation_height(&network),
            Some(Height(10))
        );
        assert_eq!(NetworkUpgrade::Nu6_1.activation_height(&network), None);
    }
}
