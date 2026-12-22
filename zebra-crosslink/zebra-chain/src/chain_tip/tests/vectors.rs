use crate::{
    block,
    chain_tip::{mock::MockChainTip, ChainTip, AT_OR_NEAR_TIP_THRESHOLD},
    parameters::Network,
};

/// Check that the at-or-near-tip threshold is inclusive.
#[test]
fn at_or_near_network_tip_threshold_is_inclusive() {
    let network = Network::Mainnet;
    let (chain_tip, mock_chain_tip_sender) = MockChainTip::new();

    mock_chain_tip_sender.send_best_tip_height(block::Height(2_500_000));
    mock_chain_tip_sender.send_estimated_distance_to_network_chain_tip(AT_OR_NEAR_TIP_THRESHOLD);

    assert!(chain_tip.is_at_or_near_network_tip(&network));

    mock_chain_tip_sender
        .send_estimated_distance_to_network_chain_tip(AT_OR_NEAR_TIP_THRESHOLD + 1);

    assert!(!chain_tip.is_at_or_near_network_tip(&network));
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
    let before = NetworkUpgrade::Sapling.target_spacing().num_seconds();
    let after = NetworkUpgrade::Blossom.target_spacing().num_seconds();
    let clock = |height: u32| {
        i64::from(height.min(blossom)) * before + i64::from(height.saturating_sub(blossom)) * after
    };
    let heights = [
        0,
        1,
        blossom - 1,
        blossom,
        blossom + 1,
        blossom + 3,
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
            let spacing = if target < blossom { before } else { after };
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
