//! End of support checking task.

use std::time::Duration;

use chrono::{DateTime, Utc};
use color_eyre::Report;

use zebra_chain::{
    block::Height,
    chain_tip::{ChainTip, NetworkChainTipHeightEstimator},
    parameters::{Network, POST_NU7_POW_TARGET_SPACING},
};

use crate::application::release_version;

/// The estimated height that this release will be published. The release that starts a chain is
/// published at height 0.
pub const ESTIMATED_RELEASE_HEIGHT: u32 = 0;

/// The number of blocks per day, with the 25-second block time that starts at NU7.
pub const ESTIMATED_BLOCKS_PER_DAY: u32 = 24 * 60 * 60 / POST_NU7_POW_TARGET_SPACING;

/// The number of days after [`ESTIMATED_RELEASE_HEIGHT`] that this release supports: 2 weeks.
pub const EOS_PANIC_AFTER: u32 = 14;

/// The last block this release supports.
///
/// Zebra runs up to and including this height, and halts with an end of support panic when the
/// tip goes past it.
pub const EOS_HEIGHT: Height =
    Height(ESTIMATED_RELEASE_HEIGHT + EOS_PANIC_AFTER * ESTIMATED_BLOCKS_PER_DAY);

/// The number of days before [`EOS_HEIGHT`] when Zebra starts displaying end of support warnings.
pub const EOS_WARN_DAYS: u32 = 7;

/// A string which is part of the panic that will be displayed if Zebra halts.
pub const EOS_PANIC_MESSAGE_HEADER: &str = "Zebra refuses to run";

/// A string which is part of the warning that will be displayed if Zebra release is close to halting.
pub const EOS_WARN_MESSAGE_HEADER: &str = "Your Zebra release is too old and it will stop running";

/// The amount of time between end of support checks.
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Wait a few seconds at startup so `best_tip_height` is always `Some`.
const INITIAL_WAIT: Duration = Duration::from_secs(10);

/// Start the end of support checking task. It is not enforced on Regtest.
pub async fn start(
    network: Network,
    latest_chain_tip: impl ChainTip + std::fmt::Debug,
) -> Result<(), Report> {
    info!("Starting end of support task");

    tokio::time::sleep(INITIAL_WAIT).await;

    loop {
        if !network.is_regtest() {
            if let Some(tip_height) = latest_chain_tip.best_tip_height() {
                check(tip_height, &network);
            }
        } else {
            info!("Release always valid in Regtest");
        }
        tokio::time::sleep(CHECK_INTERVAL).await;
    }
}

/// Returns the last supported height for this release, or `None` on networks where end of
/// support is not enforced.
///
/// The node runs up to and including this height, and halts with an end of support panic when
/// the tip goes past it. This matches zcashd, where `end_of_service.block_height` is also the
/// threshold rather than the first halted block.
pub fn end_of_support_height(network: &Network) -> Option<Height> {
    (!network.is_regtest()).then_some(EOS_HEIGHT)
}

/// Returns the height after which Zebra warns about the end of support: the estimated height
/// [`EOS_WARN_DAYS`] days before [`EOS_HEIGHT`] on `network`, following the target block spacing
/// in force at each height.
pub fn warn_height(network: &Network) -> Height {
    // Only the elapsed time matters, so any reference time works.
    let eos_time = DateTime::<Utc>::UNIX_EPOCH;
    NetworkChainTipHeightEstimator::new(eos_time, EOS_HEIGHT, network)
        .estimate_height_at(eos_time - chrono::Duration::days(EOS_WARN_DAYS.into()))
}

/// Check if the current release is too old and panic if so.
pub fn check(tip_height: Height, network: &Network) {
    info!("Checking if Zebra release is inside support range ...");

    if tip_height > EOS_HEIGHT {
        panic!(
            "{EOS_PANIC_MESSAGE_HEADER} after block {}. \
            \nRelease name: {} \
            \nHint: Download and install the latest release from: https://github.com/ShieldedLabs/crosslink_monolith/releases/latest",
            EOS_HEIGHT.0,
            release_version()
        );
    } else if tip_height > warn_height(network) {
        warn!(
            "{EOS_WARN_MESSAGE_HEADER} after block {}. \
            \nRelease name: {} \
            \nHint: Download and install the latest release from: https://github.com/ShieldedLabs/crosslink_monolith/releases/latest",
            EOS_HEIGHT.0,
            release_version()
        );
    } else {
        info!("Zebra release is supported until block {}, please report bugs at https://github.com/ShieldedLabs/crosslink_monolith/issues", EOS_HEIGHT.0);
    }
}
