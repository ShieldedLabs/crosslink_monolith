use chrono::{Duration, TimeZone, Utc};

use crate::{
    block,
    chain_tip::{
        mock::MockChainTip, ChainTip, NetworkChainTipHeightEstimator, AT_OR_NEAR_TIP_MAX_AGE,
    },
    parameters::{
        testnet::{ConfiguredActivationHeights, Parameters},
        Network, NetworkUpgrade,
    },
};

/// Freshness uses elapsed time, including the boundary and future timestamps.
#[test]
fn at_or_near_network_tip_uses_tip_age() {
    let now = Utc.timestamp_opt(1_600_000_000, 0).unwrap();
    let (chain_tip, sender) = MockChainTip::new();
    assert!(!chain_tip.is_at_or_near_network_tip(now));
    sender.send_best_tip_height(block::Height(2_500_000));

    for (age, near_tip) in [
        (-Duration::hours(1), true),
        (Duration::hours(8), true),
        (AT_OR_NEAR_TIP_MAX_AGE, true),
        (AT_OR_NEAR_TIP_MAX_AGE + Duration::seconds(1), false),
    ] {
        sender.send_best_tip_block_time(now - age);
        assert_eq!(chain_tip.is_at_or_near_network_tip(now), near_tip);
    }
}

/// A spacing change applies to the interval ending at the activation block.
#[test]
fn spacing_transition_intervals_use_candidate_height() {
    let network = Parameters::build()
        .with_activation_heights(ConfiguredActivationHeights {
            blossom: Some(100),
            nu7: Some(200),
            ..Default::default()
        })
        .expect("activation heights are valid")
        .with_funding_streams(Vec::new())
        .with_slow_start_interval(block::Height(0))
        .to_network()
        .expect("configured Testnet parameters are valid");
    let start_time = Utc.timestamp_opt(1_600_000_000, 0).unwrap();

    for upgrade in [NetworkUpgrade::Blossom, NetworkUpgrade::Nu7] {
        let activation = upgrade.activation_height(&network).unwrap();
        let parent = (activation - 1).unwrap();
        let old_spacing = NetworkUpgrade::target_spacing_for_height(&network, parent).num_seconds();
        let new_spacing = upgrade.target_spacing().num_seconds();

        for (start_height, elapsed, expected_height) in [
            (
                (parent - 1).unwrap(),
                old_spacing - 1,
                (parent - 1).unwrap(),
            ),
            ((parent - 1).unwrap(), old_spacing, parent),
            ((parent - 1).unwrap(), old_spacing + new_spacing - 1, parent),
            ((parent - 1).unwrap(), old_spacing + new_spacing, activation),
            (parent, new_spacing - 1, parent),
            (parent, new_spacing, activation),
            (parent, 3 * new_spacing, (activation + 2).unwrap()),
            (activation, 0, activation),
            (activation, new_spacing, (activation + 1).unwrap()),
            (activation, -1, parent),
            (activation, -new_spacing, parent),
            (activation, -new_spacing - 1, (parent - 1).unwrap()),
            (
                activation,
                -new_spacing - old_spacing,
                (parent - 1).unwrap(),
            ),
            (
                (activation + 2).unwrap(),
                -3 * new_spacing - old_spacing,
                (parent - 1).unwrap(),
            ),
        ] {
            assert_eq!(
                NetworkChainTipHeightEstimator::new(start_time, start_height, &network)
                    .estimate_height_at(start_time + Duration::seconds(elapsed)),
                expected_height,
                "{upgrade:?}, starting at {start_height:?}, after {elapsed} seconds",
            );
        }

        // Fractional timestamps on either side of the first old-spacing block must floor
        // consistently after crossing the activation interval backwards.
        for (nanoseconds, expected_height) in [
            (-1, (parent - 2).unwrap()),
            (0, (parent - 1).unwrap()),
            (1, (parent - 1).unwrap()),
        ] {
            assert_eq!(
                NetworkChainTipHeightEstimator::new(start_time, activation, &network)
                    .estimate_height_at(
                        start_time - Duration::seconds(new_spacing + old_spacing)
                            + Duration::nanoseconds(nanoseconds),
                    ),
                expected_height,
                "{upgrade:?}, fractional offset {nanoseconds}ns",
            );
        }
    }

    // From NU7 at height 200, cross its 25-second interval, 100 Blossom intervals,
    // and one 150-second pre-Blossom interval to reach height 98.
    for (elapsed, expected_height) in [
        (Duration::seconds(-7_675), block::Height(98)),
        (
            Duration::seconds(-7_675) - Duration::nanoseconds(1),
            block::Height(97),
        ),
        (Duration::days(-1), block::Height(0)),
    ] {
        assert_eq!(
            NetworkChainTipHeightEstimator::new(start_time, block::Height(200), &network)
                .estimate_height_at(start_time + elapsed),
            expected_height,
        );
    }
}

/// Exact and fractional past times floor to the preceding height without an extra block.
#[test]
fn height_estimates_floor_time_and_saturate() {
    let network = Network::Mainnet;
    let start_time = Utc.timestamp_opt(1_600_000_000, 0).unwrap();
    let start_height = block::Height(1_000_000);

    for (nanoseconds, height_difference) in [
        (-75_000_000_001, -2),
        (-75_000_000_000, -1),
        (-1, -1),
        (0, 0),
        (74_999_999_999, 0),
        (75_000_000_000, 1),
    ] {
        assert_eq!(
            NetworkChainTipHeightEstimator::new(start_time, start_height, &network)
                .estimate_height_at(start_time + Duration::nanoseconds(nanoseconds)),
            (start_height + height_difference).unwrap(),
        );
    }

    for (height, offset) in [
        (block::Height(0), Duration::nanoseconds(-1)),
        (block::Height::MAX, Duration::days(1)),
    ] {
        assert_eq!(
            NetworkChainTipHeightEstimator::new(start_time, height, &network)
                .estimate_height_at(start_time + offset),
            height,
        );
    }
}

/// Compare estimation in either direction with an exact piecewise clock.
/// Include integral block boundaries and fractions on both sides of them.
#[test]
fn height_estimates_match_the_spacing_schedule_in_both_directions() {
    use crate::parameters::NetworkUpgrade;
    use chrono::{DateTime, Duration};

    let network = Network::Mainnet;
    let blossom = NetworkUpgrade::Blossom
        .activation_height(&network)
        .unwrap()
        .0;
    let nu7 = NetworkUpgrade::Nu7.activation_height(&network).unwrap().0;
    let before = NetworkUpgrade::Sapling.target_spacing().num_seconds();
    let after = NetworkUpgrade::Blossom.target_spacing().num_seconds();
    let after_nu7 = NetworkUpgrade::Nu7.target_spacing().num_seconds();
    // The interval that ends at the activation block uses the new spacing.
    let last_before = blossom - 1;
    let last_before_nu7 = nu7 - 1;
    let clock = |height: u32| {
        i64::from(height.min(last_before)) * before
            + i64::from(height.min(last_before_nu7).saturating_sub(last_before)) * after
            + i64::from(height.saturating_sub(last_before_nu7)) * after_nu7
    };
    let heights = [
        0,
        1,
        blossom - 1,
        blossom,
        blossom + 1,
        blossom + 3,
        nu7 - 1,
        nu7,
        nu7 + 1,
        nu7 + 3,
        block::Height::MAX.0,
    ];
    let now = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let mut errors = Vec::new();
    for current in heights {
        let (tip, sender) = MockChainTip::new();
        sender.send_best_tip_height(block::Height(current));
        sender.send_best_tip_block_time(now);
        for (at, expected) in [
            (DateTime::<chrono::Utc>::MIN_UTC, block::Height::MIN),
            (DateTime::<chrono::Utc>::MAX_UTC, block::Height::MAX),
        ] {
            assert_eq!(
                tip.estimate_network_chain_tip_height(&network, at),
                Some(expected)
            );
        }
        for target in heights {
            let spacing = if target < last_before {
                before
            } else if target < last_before_nu7 {
                after
            } else {
                after_nu7
            };
            for jitter in [
                Duration::zero(),
                -Duration::nanoseconds(1),
                Duration::seconds(spacing) - Duration::nanoseconds(1),
            ] {
                let at = now + Duration::seconds(clock(target) - clock(current)) + jitter;
                let expected = if jitter < Duration::zero() {
                    target.saturating_sub(1)
                } else {
                    target
                };
                let actual = tip.estimate_network_chain_tip_height(&network, at);
                if actual != Some(block::Height(expected)) {
                    errors.push(format!(
                        "current {current}, target {target}, jitter {jitter}: \
                        expected {expected}, got {actual:?}"
                    ));
                }
            }
        }
    }
    assert!(
        errors.is_empty(),
        "{} mismatches:\n{}",
        errors.len(),
        errors.join("\n")
    );
}
