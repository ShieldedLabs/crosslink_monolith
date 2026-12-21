use std::{cmp::max, fmt};

use zebra_chain::{
    block,
    parameters::{
        Network::{self, *},
        NetworkUpgrade::{self, *},
    },
};

use crate::constants::{self, CURRENT_NETWORK_PROTOCOL_VERSION};

#[cfg(any(test, feature = "proptest-impl"))]
use proptest_derive::Arbitrary;

/// A protocol version number.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Version(pub u32);

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string())
    }
}

impl Version {
    /// Returns the minimum remote node network protocol version for `network` and
    /// `height`. Zebra disconnects from peers with lower versions.
    ///
    /// # Panics
    ///
    /// If we are incompatible with our own minimum remote protocol version.
    pub fn min_remote_for_height(
        network: &Network,
        height: impl Into<Option<block::Height>>,
    ) -> Version {
        let height = height.into().unwrap_or(block::Height(0));
        let min_spec = Version::min_specified_for_height(network, height);

        // shut down if our own version is too old
        assert!(
            constants::CURRENT_NETWORK_PROTOCOL_VERSION >= min_spec,
            "Zebra does not implement the minimum specified {:?} protocol version for {:?} at {:?}",
            NetworkUpgrade::current(network, height),
            network,
            height,
        );

        max(min_spec, Version::initial_min_for_network(network))
    }

    /// Returns the minimum supported network protocol version for `network`.
    ///
    /// This is the minimum peer version when Zebra is significantly behind current tip:
    /// - during the initial block download,
    /// - after Zebra restarts, and
    /// - after Zebra's local network is slow or shut down.
    fn initial_min_for_network(network: &Network) -> Version {
        *constants::INITIAL_MIN_NETWORK_PROTOCOL_VERSION
            .get(&network.kind())
            .expect("We always have a value for testnet or mainnet")
    }

    /// Returns the minimum specified network protocol version for `network` and
    /// `height`.
    ///
    /// This is the minimum peer version when Zebra is close to the current tip.
    fn min_specified_for_height(network: &Network, height: block::Height) -> Version {
        let network_upgrade = NetworkUpgrade::current(network, height);
        Version::min_specified_for_upgrade(network, network_upgrade)
    }

    /// Returns the minimum specified network protocol version for `network` and
    /// `network_upgrade`.
    ///
    /// ## ZIP-253
    ///
    /// > Nodes compatible with a network upgrade activation MUST advertise a network protocol
    /// > version that is greater than or equal to the MIN_NETWORK_PROTOCOL_VERSION for that
    /// > activation.
    ///
    /// <https://zips.z.cash/zip-0253>
    ///
    /// ### Notes
    ///
    /// - The citation above is a generalization of a statement in ZIP-253 since that ZIP is
    ///   concerned only with NU6 on Mainnet and Testnet.
    pub(crate) fn min_specified_for_upgrade(
        network: &Network,
        network_upgrade: NetworkUpgrade,
    ) -> Version {
        Version(match (network, network_upgrade) {
            (_, Genesis) | (_, BeforeOverwinter) => 170_002,
            (Testnet(params), Overwinter) if params.is_default_testnet() => 170_003,
            (Mainnet, Overwinter) => 170_005,
            (Testnet(params), Sapling) if params.is_default_testnet() => 170_007,
            (Testnet(params), Sapling) if params.is_regtest() => 170_006,
            (Mainnet, Sapling) => 170_007,
            (Testnet(params), Blossom) if params.is_default_testnet() || params.is_regtest() => {
                170_008
            }
            (Mainnet, Blossom) => 170_009,
            (Testnet(params), Heartwood) if params.is_default_testnet() || params.is_regtest() => {
                170_010
            }
            (Mainnet, Heartwood) => 170_011,
            (Testnet(params), Canopy) if params.is_default_testnet() || params.is_regtest() => {
                170_012
            }
            (Mainnet, Canopy) => 170_013,
            (Testnet(params), Nu5) if params.is_default_testnet() || params.is_regtest() => 170_050,
            (Mainnet, Nu5) => 170_100,
            (Testnet(params), Nu6) if params.is_default_testnet() || params.is_regtest() => 170_110,
            (Mainnet, Nu6) => 170_120,
            (Testnet(params), Nu6_1) if params.is_default_testnet() || params.is_regtest() => {
                170_130
            }
            (Mainnet, Nu6_1) => 170_140,
            (Testnet(params), Nu6_2) if params.is_default_testnet() || params.is_regtest() => {
                170_150
            }
            (Mainnet, Nu6_2) => 170_150,
            // TODO: these NU6.3 (Ironwood) and Nu7 protocol versions are provisional, bumped above
            // Nu6_2's 170_150. Update them when the real values are specified.
            (Testnet(params), Nu6_3) if params.is_default_testnet() || params.is_regtest() => {
                170_160
            }
            (Mainnet, Nu6_3) => 170_160,
            (Testnet(params), FeaturenetUpgrade1)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_165
            }
            (Mainnet, FeaturenetUpgrade1) => 170_165,
            (Testnet(params), FeaturenetUpgrade2)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_166
            }
            (Mainnet, FeaturenetUpgrade2) => 170_166,
            (Testnet(params), FeaturenetUpgrade3)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_167
            }
            (Mainnet, FeaturenetUpgrade3) => 170_167,
            (Testnet(params), FeaturenetUpgrade4)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_168
            }
            (Mainnet, FeaturenetUpgrade4) => 170_168,
            (Testnet(params), FeaturenetUpgrade5)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_169
            }
            (Mainnet, FeaturenetUpgrade5) => 170_169,
            (Testnet(params), FeaturenetUpgrade6)
                if params.is_default_testnet() || params.is_regtest() =>
            {
                170_170
            }
            (Mainnet, FeaturenetUpgrade6) => 170_170,
            (Testnet(params), Nu7) if params.is_default_testnet() || params.is_regtest() => 170_170,
            (Mainnet, Nu7) => 170_180,

            // The Crosslink testnet is a custom testnet. It keeps peers from before each featurenet
            // upgrade until that upgrade activates, so nodes can be upgraded ahead of the fork.
            (Testnet(_), upgrade) if upgrade < FeaturenetUpgrade1 => 170_160,
            (Testnet(_), FeaturenetUpgrade1) => 170_165,
            (Testnet(_), FeaturenetUpgrade2) => 170_166,
            (Testnet(_), FeaturenetUpgrade3) => 170_167,
            (Testnet(_), FeaturenetUpgrade4) => 170_168,
            (Testnet(_), FeaturenetUpgrade5) => 170_169,
            // It should be fine to reject peers with earlier network protocol versions on custom testnets for now.
            (Testnet(_), _) => CURRENT_NETWORK_PROTOCOL_VERSION.0,

            #[cfg(zcash_unstable = "zfuture")]
            (Mainnet, ZFuture) => {
                panic!("ZFuture network upgrade should not be active on Mainnet")
            }
        })
    }
}

bitflags! {
    /// A bitflag describing services advertised by a node in the network.
    ///
    /// Note that bits 24-31 are reserved for temporary experiments; other
    /// service bits should be allocated via the ZIP process.
    #[derive(Copy, Clone, Debug, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
    pub struct PeerServices: u64 {
        /// NODE_NETWORK means that the node is a full node capable of serving
        /// blocks, as opposed to a light client that makes network requests but
        /// does not provide network services.
        const NODE_NETWORK = 1;
    }
}

/// A nonce used in the networking layer to identify messages.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(test, feature = "proptest-impl"), derive(Arbitrary))]
pub struct Nonce(pub u64);

impl Default for Nonce {
    fn default() -> Self {
        use rand::{thread_rng, Rng};
        Self(thread_rng().gen())
    }
}

/// A random value to add to the seed value in a hash function.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(test, feature = "proptest-impl"), derive(Arbitrary))]
pub struct Tweak(pub u32);

impl Default for Tweak {
    fn default() -> Self {
        use rand::{thread_rng, Rng};
        Self(thread_rng().gen())
    }
}

/// A Bloom filter consisting of a bit field of arbitrary byte-aligned
/// size, maximum size is 36,000 bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(test, feature = "proptest-impl"), derive(Arbitrary))]
pub struct Filter(pub Vec<u8>);

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn version_extremes_mainnet() {
        version_extremes(&Mainnet)
    }

    #[test]
    fn version_extremes_testnet() {
        version_extremes(&Network::new_default_testnet())
    }

    /// Test the min_specified_for_upgrade and min_specified_for_height functions for `network` with
    /// extreme values.
    fn version_extremes(network: &Network) {
        let _init_guard = zebra_test::init();

        assert_eq!(
            Version::min_specified_for_height(network, block::Height(0)),
            Version::min_specified_for_upgrade(network, BeforeOverwinter),
        );

        // We assume that the last version we know about continues forever
        // (even if we suspect that won't be true)
        assert_ne!(
            Version::min_specified_for_height(network, block::Height::MAX),
            Version::min_specified_for_upgrade(network, BeforeOverwinter),
        );
    }

    #[test]
    fn version_consistent_mainnet() {
        version_consistent(&Mainnet)
    }

    #[ignore] // [ACTIVATION HEIGHT PROBLEM]
    #[test]
    fn version_consistent_testnet() {
        version_consistent(&Network::new_default_testnet())
    }

    #[test]
    fn custom_testnet_keeps_older_peers_until_featurenet_upgrade() {
        let _init_guard = zebra_test::init();

        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_network_magic(zebra_chain::parameters::Magic([b'C', b'l', b'T', b'1']))
            .expect("magic is not reserved")
            .to_network()
            .expect("parameters are valid");
        let activation = FeaturenetUpgrade1
            .activation_height(&network)
            .expect("custom testnets schedule the featurenet upgrade by default");

        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation.0 - 1)),
            Version(170_160)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, activation),
            Version(170_165)
        );
    }

    #[test]
    fn custom_testnet_keeps_older_peers_until_featurenet_upgrade_2() {
        let _init_guard = zebra_test::init();

        let activation = 100;
        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_network_magic(zebra_chain::parameters::Magic([b'C', b'l', b'T', b'1']))
            .expect("magic is not reserved")
            .with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
                nu6_3: Some(1),
                featurenet_upgrade_1: Some(activation - 50),
                featurenet_upgrade_2: Some(activation),
                ..Default::default()
            })
            .expect("activation heights are in order")
            .to_network()
            .expect("parameters are valid");

        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation - 1)),
            Version(170_165)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation)),
            Version(170_166)
        );
    }

    #[test]
    fn custom_testnet_keeps_older_peers_until_featurenet_upgrade_3() {
        let _init_guard = zebra_test::init();

        let activation = 100;
        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_network_magic(zebra_chain::parameters::Magic([b'C', b'l', b'T', b'1']))
            .expect("magic is not reserved")
            .with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
                nu6_3: Some(1),
                featurenet_upgrade_1: Some(activation - 50),
                featurenet_upgrade_2: Some(activation - 25),
                featurenet_upgrade_3: Some(activation),
                ..Default::default()
            })
            .expect("activation heights are in order")
            .to_network()
            .expect("parameters are valid");

        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation - 1)),
            Version(170_166)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation)),
            Version(170_167)
        );
    }

    #[test]
    fn custom_testnet_keeps_older_peers_until_featurenet_upgrade_4() {
        let _init_guard = zebra_test::init();

        let activation = 100;
        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_network_magic(zebra_chain::parameters::Magic([b'C', b'l', b'T', b'1']))
            .expect("magic is not reserved")
            .with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
                nu6_3: Some(1),
                featurenet_upgrade_1: Some(activation - 75),
                featurenet_upgrade_2: Some(activation - 50),
                featurenet_upgrade_3: Some(activation - 25),
                featurenet_upgrade_4: Some(activation),
                ..Default::default()
            })
            .expect("activation heights are in order")
            .to_network()
            .expect("parameters are valid");

        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation - 1)),
            Version(170_167)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation)),
            Version(170_168)
        );
    }

    #[test]
    fn custom_testnet_keeps_older_peers_until_each_history_upgrade() {
        let _init_guard = zebra_test::init();

        let activation = 100;
        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_network_magic(zebra_chain::parameters::Magic([b'C', b'l', b'T', b'1']))
            .expect("magic is not reserved")
            .with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
                nu6_3: Some(1),
                featurenet_upgrade_1: Some(activation - 80),
                featurenet_upgrade_2: Some(activation - 60),
                featurenet_upgrade_3: Some(activation - 40),
                featurenet_upgrade_4: Some(activation - 20),
                featurenet_upgrade_5: Some(activation),
                featurenet_upgrade_6: Some(activation + 10),
                ..Default::default()
            })
            .expect("activation heights are in order")
            .to_network()
            .expect("parameters are valid");

        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation - 1)),
            Version(170_168)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation)),
            Version(170_169)
        );
        assert_eq!(
            Version::min_remote_for_height(&network, block::Height(activation + 10)),
            CURRENT_NETWORK_PROTOCOL_VERSION
        );
    }

    /// Check that the min_specified_for_upgrade and min_specified_for_height functions
    /// are consistent for `network`.
    fn version_consistent(network: &Network) {
        let _init_guard = zebra_test::init();

        let highest_network_upgrade = NetworkUpgrade::current(network, block::Height::MAX);
        assert!(
            matches!(
                highest_network_upgrade,
                Nu6 | Nu6_1 | Nu6_2 | Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2
                    | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 | Nu7
            ),
            "expected coverage of all network upgrades: \
            add the new network upgrade to the list in this test"
        );

        for &network_upgrade in &[
            BeforeOverwinter,
            Overwinter,
            Sapling,
            Blossom,
            Heartwood,
            Canopy,
            Nu5,
            Nu6,
            Nu6_1,
            Nu6_2,
            Nu6_3,
            FeaturenetUpgrade1,
            FeaturenetUpgrade2,
            FeaturenetUpgrade3,
            FeaturenetUpgrade4,
            FeaturenetUpgrade5,
            FeaturenetUpgrade6,
            Nu7,
        ] {
            let height = network_upgrade.activation_height(network);
            if let Some(height) = height {
                assert_eq!(
                    Version::min_specified_for_upgrade(network, network_upgrade),
                    Version::min_specified_for_height(network, height)
                );
            }
        }
    }
}
