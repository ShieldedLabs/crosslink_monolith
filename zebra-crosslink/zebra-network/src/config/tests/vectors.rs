//! Fixed test vectors for zebra-network configuration.

use static_assertions::const_assert;
use zebra_chain::{
    block::Height,
    parameters::{
        testnet::{self, ConfiguredFundingStreams},
        Network, NetworkUpgrade,
    },
};

use crate::{
    constants::{INBOUND_PEER_LIMIT_MULTIPLIER, OUTBOUND_PEER_LIMIT_MULTIPLIER},
    Config,
};

#[test]
fn parse_config_listen_addr() {
    let _init_guard = zebra_test::init();

    let fixtures = vec![
        ("listen_addr = '0.0.0.0'", "0.0.0.0:8233"),
        ("listen_addr = '0.0.0.0:9999'", "0.0.0.0:9999"),
        (
            "listen_addr = '0.0.0.0'\nnetwork = 'Testnet'",
            "0.0.0.0:18233",
        ),
        (
            "listen_addr = '0.0.0.0:8233'\nnetwork = 'Testnet'",
            "0.0.0.0:8233",
        ),
        ("listen_addr = '[::]'", "[::]:8233"),
        ("listen_addr = '[::]:9999'", "[::]:9999"),
        ("listen_addr = '[::]'\nnetwork = 'Testnet'", "[::]:18233"),
        (
            "listen_addr = '[::]:8233'\nnetwork = 'Testnet'",
            "[::]:8233",
        ),
        ("listen_addr = '[::1]:8233'", "[::1]:8233"),
        ("listen_addr = '[2001:db8::1]:8233'", "[2001:db8::1]:8233"),
    ];

    for (config, value) in fixtures {
        let config: Config = toml::from_str(config).unwrap();
        assert_eq!(config.listen_addr.to_string(), value);
    }
}

/// The legacy network is off unless a config turns it on, and the setting survives a round trip.
#[test]
fn legacy_network_is_opt_in() {
    let _init_guard = zebra_test::init();

    assert!(!Config::default().legacy_network);
    let unset: Config = toml::from_str("listen_addr = '[::]:8233'").unwrap();
    assert!(!unset.legacy_network, "a config written before the option leaves it off");
    let on: Config = toml::from_str("legacy_network = true").unwrap();
    assert!(on.legacy_network);
    let round_trip: Config = toml::from_str(&toml::to_string(&on).unwrap()).unwrap();
    assert!(round_trip.legacy_network);
}

/// Make sure the peer connection limits are consistent with each other.
#[test]
fn ensure_peer_connection_limits_consistent() {
    let _init_guard = zebra_test::init();

    // Zebra should allow more inbound connections, to avoid connection exhaustion
    const_assert!(INBOUND_PEER_LIMIT_MULTIPLIER > OUTBOUND_PEER_LIMIT_MULTIPLIER);

    let config = Config::default();

    assert!(
        config.peerset_inbound_connection_limit() - config.peerset_outbound_connection_limit()
            >= 50,
        "default config should allow more inbound connections, to avoid connection exhaustion",
    );
}

/// Config input must be rejected before derived limits overflow or exceed the
/// bounded channels used by network initialization.
#[test]
fn oversized_peer_targets_are_rejected_before_channel_sizing() {
    let multiplier = INBOUND_PEER_LIMIT_MULTIPLIER + OUTBOUND_PEER_LIMIT_MULTIPLIER;
    let max_target = tokio::sync::Semaphore::MAX_PERMITS / multiplier;
    for target in [
        usize::MAX / 2,
        usize::MAX / OUTBOUND_PEER_LIMIT_MULTIPLIER + 1,
        usize::MAX / INBOUND_PEER_LIMIT_MULTIPLIER + 1,
        usize::MAX / multiplier + 1,
        max_target + 1,
    ] {
        let parsed = toml::from_str::<Config>(&format!("peerset_initial_target_size = {target}"));
        match parsed {
            Ok(config) => {
                // Exercise the same derived limit used to size startup channels.
                let total = config.peerset_total_connection_limit();
                panic!("accepted unsupported target {target}, derived channel capacity {total}");
            }
            Err(error) => assert!(error.to_string().contains("peerset_initial_target_size")),
        }
    }

    for target in [1, Config::default().peerset_initial_target_size, max_target] {
        let config: Config =
            toml::from_str(&format!("peerset_initial_target_size = {target}")).unwrap();
        let exact = u128::try_from(target).unwrap() * u128::try_from(multiplier).unwrap();
        assert_eq!(
            u128::try_from(config.peerset_total_connection_limit()).unwrap(),
            exact
        );
        assert!(config.peerset_total_connection_limit() <= tokio::sync::Semaphore::MAX_PERMITS);
    }
}

#[ignore] // [ACTIVATION HEIGHT PROBLEM]
#[test]
fn testnet_params_serialization_roundtrip() {
    let _init_guard = zebra_test::init();

    let config = Config {
        network: testnet::Parameters::build()
            .with_disable_pow(true)
            .to_network()
            .expect("failed to build configured network"),
        initial_testnet_peers: [].into(),
        ..Config::default()
    };

    let serialized = toml::to_string(&config).unwrap();
    let deserialized: Config = toml::from_str(&serialized).unwrap();

    assert_eq!(config, deserialized);
}

#[test]
fn default_config_uses_ipv6() {
    let _init_guard = zebra_test::init();
    let config = Config::default();

    assert_eq!(config.listen_addr.to_string(), "[::]:8233");
    assert!(config.listen_addr.is_ipv6());
}

#[ignore] // [ACTIVATION HEIGHT PROBLEM]
#[test]
fn funding_streams_serialization_roundtrip() {
    let _init_guard = zebra_test::init();

    let fs = testnet::Parameters::default()
        .funding_streams()
        .iter()
        .map(ConfiguredFundingStreams::from)
        .collect();

    let config = Config {
        network: testnet::Parameters::build()
            .with_funding_streams(fs)
            .to_network()
            .expect("failed to build configured network"),
        initial_testnet_peers: [].into(),
        ..Config::default()
    };

    let serialized = toml::to_string(&config).unwrap();
    let deserialized: Config = toml::from_str(&serialized).unwrap();

    assert_eq!(config, deserialized);
}

/// Checks that a configured Testnet's temporary Orchard-disabling soft fork height
/// survives a serialization round-trip.
#[test]
fn temporary_orchard_disabling_soft_fork_height_serialization_roundtrip() {
    let _init_guard = zebra_test::init();

    let soft_fork_height = Height(2_000_000);

    let config = Config {
        network: testnet::Parameters::build()
            .with_temporary_orchard_disabling_soft_fork_height(soft_fork_height)
            .to_network()
            .expect("failed to build configured network"),
        initial_testnet_peers: [].into(),
        ..Config::default()
    };

    let serialized = toml::to_string(&config).unwrap();
    let deserialized: Config = toml::from_str(&serialized).unwrap();

    assert_eq!(config, deserialized);

    // The configured height must be preserved through the round-trip.
    let Network::Testnet(params) = &deserialized.network else {
        panic!("deserialized network must be a Testnet");
    };
    assert_eq!(
        params.temporary_orchard_disabling_soft_fork_height(),
        Some(soft_fork_height),
    );
}

/// Checks that a Regtest configured to forbid unshielded coinbase spends survives a
/// serialization round-trip, and that the flag does not change the network's identity.
#[test]
fn regtest_should_allow_unshielded_coinbase_spends_serialization_roundtrip() {
    let _init_guard = zebra_test::init();

    let config = Config {
        network: Network::new_regtest(testnet::RegtestParameters {
            should_allow_unshielded_coinbase_spends: Some(false),
            ..Default::default()
        }),
        initial_testnet_peers: [].into(),
        ..Config::default()
    };

    // Forbidding unshielded coinbase spends must not stop the network from being Regtest.
    assert!(config.network.is_regtest());

    let serialized = toml::to_string(&config).unwrap();
    let deserialized: Config = toml::from_str(&serialized).unwrap();

    assert_eq!(config, deserialized);
    assert!(deserialized.network.is_regtest());

    let Network::Testnet(params) = &deserialized.network else {
        panic!("deserialized network must be Regtest");
    };
    assert!(!params.should_allow_unshielded_coinbase_spends());
}

/// Checks that a configured Testnet's minimum-difficulty start height survives a serialization
/// round-trip, both moved and switched off, and that a word other than "never" is refused.
#[test]
fn minimum_difficulty_start_height_serialization_roundtrip() {
    let _init_guard = zebra_test::init();

    for start_height in [Some(Height(400_000)), None] {
        let config = Config {
            network: testnet::Parameters::build()
                .with_minimum_difficulty_start_height(start_height)
                .to_network()
                .expect("failed to build configured network"),
            initial_testnet_peers: [].into(),
            ..Config::default()
        };

        let serialized = toml::to_string(&config).unwrap();
        let deserialized: Config = toml::from_str(&serialized).unwrap();

        assert_eq!(config, deserialized);
        let Network::Testnet(params) = &deserialized.network else {
            panic!("deserialized network must be a Testnet");
        };
        assert_eq!(params.minimum_difficulty_start_height(), start_height);
    }

    let toml = "network = 'Testnet'\ninitial_testnet_peers = []\n\n[testnet_parameters]\nminimum_difficulty_start_height = 'later'\n";
    let err = toml::from_str::<Config>(toml).expect_err("only a height or \"never\" is accepted");
    assert!(err.to_string().contains("minimum_difficulty_start_height"), "unexpected error: {err}");
}

/// Checks that the Regtest-only `should_allow_unshielded_coinbase_spends` knob is rejected
/// on a configured Testnet rather than silently ignored.
#[test]
fn should_allow_unshielded_coinbase_spends_rejected_on_testnet() {
    let _init_guard = zebra_test::init();

    let toml = "network = 'Testnet'\n\n[testnet_parameters]\nshould_allow_unshielded_coinbase_spends = true\n";
    let err = toml::from_str::<Config>(toml)
        .expect_err("configured Testnet must reject the Regtest-only field");

    assert!(
        err.to_string()
            .contains("should_allow_unshielded_coinbase_spends"),
        "unexpected error: {err}"
    );
}

/// Checks that a configured Testnet schedules the featurenet upgrade when its activation heights
/// were written before the upgrade existed.
#[test]
fn configured_testnet_schedules_unnamed_featurenet_upgrade() {
    let _init_guard = zebra_test::init();

    let toml = "network = 'Testnet'\ninitial_testnet_peers = []\n\n[testnet_parameters]\nnetwork_magic = [67, 108, 84, 49]\n\n[testnet_parameters.activation_heights]\n'NU6.3' = 1\n";
    let config: Config = toml::from_str(toml).expect("configured Testnet parses");
    let scheduled =
        |network: &Network| NetworkUpgrade::FeaturenetUpgrade1.activation_height(network);

    assert!(scheduled(&config.network).is_some());
    assert_eq!(
        scheduled(&config.network),
        scheduled(&Network::new_default_testnet())
    );
}
