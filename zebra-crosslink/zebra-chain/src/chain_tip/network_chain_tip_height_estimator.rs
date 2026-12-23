//! A module with helper code to estimate the network chain tip's height.

use chrono::{DateTime, Duration, Utc};

use crate::{
    block,
    parameters::{Network, NetworkUpgrade},
};

/// A type used to estimate the chain tip height at a given time.
///
/// The estimation is based on a known block time and height for a block. The estimator will then
/// handle any target spacing changes to extrapolate the provided information into a target time
/// and obtain an estimation for the height at that time.
///
/// # Usage
///
/// 1. Use [`NetworkChainTipHeightEstimator::new`] to create and initialize a new instance with the
///    information about a known block.
/// 2. Use [`NetworkChainTipHeightEstimator::estimate_height_at`] to obtain a height estimation for
///    a given instant.
#[derive(Debug)]
pub struct NetworkChainTipHeightEstimator {
    current_block_time: DateTime<Utc>,
    current_height: block::Height,
    target_spacings: Vec<(block::Height, Duration)>,
}

impl NetworkChainTipHeightEstimator {
    /// Create a [`NetworkChainTipHeightEstimator`] and initialize it with the information to use
    /// for calculating a chain height estimate.
    ///
    /// The provided information (`current_block_time`, `current_height` and `network`) **must**
    /// refer to the same block.
    pub fn new(
        current_block_time: DateTime<Utc>,
        current_height: block::Height,
        network: &Network,
    ) -> Self {
        let target_spacings: Vec<_> = NetworkUpgrade::target_spacings(network).collect();
        assert!(!target_spacings.is_empty(), "No target spacings were set");

        NetworkChainTipHeightEstimator {
            current_block_time,
            current_height,
            target_spacings,
        }
    }

    /// Estimate the network chain tip height at the provided `target_time`.
    ///
    /// # Implementation details
    ///
    /// Project the known block onto the spacing schedule, then locate the last block boundary
    /// at or before `target_time`. Use durations so the projected genesis need not fit in a
    /// calendar timestamp. The same schedule applies to forward and backward estimates.
    pub fn estimate_height_at(self, target_time: DateTime<Utc>) -> block::Height {
        let mut elapsed = target_time - self.current_block_time;
        for (i, &(start, spacing)) in self.target_spacings.iter().enumerate() {
            let end = self
                .target_spacings
                .get(i + 1)
                .map_or(self.current_height, |&(height, _)| {
                    height.min(self.current_height)
                });
            if end > start {
                // Heights fit u32 and configured spacings are at most 150 seconds.
                elapsed += Duration::seconds((end - start) * spacing.num_seconds());
            }
        }

        for (i, &(start, spacing)) in self.target_spacings.iter().enumerate() {
            if let Some(&(end, _)) = self.target_spacings.get(i + 1) {
                let span = Duration::seconds((end - start) * spacing.num_seconds());
                if elapsed >= span {
                    elapsed -= span;
                    continue;
                }
            }

            // Chrono truncates whole seconds towards zero. Round only a negative
            // fractional second down before dividing by the positive spacing.
            let seconds = elapsed.num_seconds() - i64::from(elapsed.subsec_nanos() < 0);
            let blocks = seconds.div_euclid(spacing.num_seconds());
            return (start + blocks).unwrap_or(if blocks < 0 {
                block::Height::MIN
            } else {
                block::Height::MAX
            });
        }
        unreachable!("the last target-spacing segment always returns an estimate")
    }
}
