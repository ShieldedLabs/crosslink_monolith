use chrono::Duration;
use proptest::prelude::*;

use crate::{
    block,
    chain_tip::{mock::MockChainTip, ChainTip},
    parameters::{Network, NetworkUpgrade},
    serialization::arbitrary::datetime_u32,
};

const NU_BEFORE_BLOSSOM: NetworkUpgrade = NetworkUpgrade::Sapling;

proptest! {
    /// Test network chain tip height estimation.
    ///
    /// Given two heights in either order, compare with the exact spacing schedule.
    #[test]
    fn network_chain_tip_height_estimation_is_correct(
        network in any::<Network>(),
        block_heights in any::<[block::Height; 2]>(),
        current_block_time in datetime_u32(),
        time_displacement_nanos in any::<u64>(),
    ) {
        let (chain_tip, mock_chain_tip_sender) = MockChainTip::new();
        let blossom_activation_height = NetworkUpgrade::Blossom
            .activation_height(&network)
            .expect("Blossom activation height is missing");
        let blossom_parent_height = (blossom_activation_height - 1)
            .expect("Blossom activates after genesis");
        let nu7_parent_height = NetworkUpgrade::Nu7
            .activation_height(&network)
            .map(|height| height.previous().expect("NU7 activates after genesis"))
            .unwrap_or(block::Height::MAX);

        let current_height = block_heights[0];
        let network_height = block_heights[1];

        mock_chain_tip_sender.send_best_tip_height(current_height);
        mock_chain_tip_sender.send_best_tip_block_time(current_block_time);

        let estimated_time_difference =
            // Estimate time difference for heights before Blossom activation.
            estimate_time_difference(
                current_height.min(blossom_parent_height),
                network_height.min(blossom_parent_height),
                NU_BEFORE_BLOSSOM,
            )
            // Include the interval ending at Blossom activation in the new spacing.
            + estimate_time_difference(
                current_height.max(blossom_parent_height).min(nu7_parent_height),
                network_height.max(blossom_parent_height).min(nu7_parent_height),
                NetworkUpgrade::Blossom,
            )
            // The interval ending at NU7 activation uses its 25-second spacing.
            + estimate_time_difference(
                current_height.max(nu7_parent_height),
                network_height.max(nu7_parent_height),
                NetworkUpgrade::Nu7,
            );

        let time_displacement = calculate_time_displacement(
            time_displacement_nanos,
            NetworkUpgrade::current(&network, (network_height + 1).unwrap_or(network_height)),
        );

        let mock_local_time = current_block_time + estimated_time_difference + time_displacement;

        assert_eq!(
            chain_tip.estimate_network_chain_tip_height(&network, mock_local_time),
            Some(network_height)
        );
    }
}

/// Estimate the time necessary for the chain to progress from `start_height` to `end_height`,
/// assuming each block is produced at exactly the number of seconds of the target spacing for the
/// `active_network_upgrade`.
fn estimate_time_difference(
    start_height: block::Height,
    end_height: block::Height,
    active_network_upgrade: NetworkUpgrade,
) -> Duration {
    let spacing_seconds = active_network_upgrade.target_spacing().num_seconds();
    let height_difference = end_height - start_height;

    Duration::seconds(height_difference * spacing_seconds)
}

/// Use `displacement` to get a displacement duration below the target spacing of the
/// specified `network_upgrade`.
///
/// This is used to "displace" the time used in the test so that the test inputs aren't exact
/// multiples of the target spacing.
fn calculate_time_displacement(displacement: u64, network_upgrade: NetworkUpgrade) -> Duration {
    let target_spacing = network_upgrade.target_spacing();

    let nanoseconds = target_spacing
        .num_nanoseconds()
        .expect("Target spacing nanoseconds fit in a i64");

    let displaced_nanoseconds = displacement % u64::try_from(nanoseconds).unwrap();

    Duration::nanoseconds(i64::try_from(displaced_nanoseconds).unwrap())
}
