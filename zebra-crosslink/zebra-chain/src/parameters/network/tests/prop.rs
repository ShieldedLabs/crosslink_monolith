use proptest::prelude::*;

use super::super::Network;
use crate::{
    block::Height,
    parameters::{constants::magics, testnet, NetworkUpgrade, TESTNET_MAX_TIME_START_HEIGHT},
};

proptest! {
    /// Check that the mandatory checkpoint is immediately before Canopy activation.
    #[test]
    fn mandatory_checkpoint_is_immediately_before_canopy(network in any::<Network>()) {
        let _init_guard = zebra_test::init();

        let pre_canopy_activation = NetworkUpgrade::Canopy
            .activation_height(&network)
            .expect("Canopy activation height is set")
            .previous()
            .expect("Canopy activation should be above min height");

        assert!(network.mandatory_checkpoint_height() >= pre_canopy_activation);
    }
    #[test]
    /// Asserts that the block maximum time rule starts at the right height on each network.
    fn max_block_times_correct_enforcement(height in prop_oneof![any::<Height>(), (0..5u32).prop_map(Height)]) {
        let _init_guard = zebra_test::init();

        assert!(Network::Mainnet.is_max_block_time_enforced(height));
        assert_eq!(Network::new_default_testnet().is_max_block_time_enforced(height), TESTNET_MAX_TIME_START_HEIGHT <= height);
        assert_eq!(Network::new_regtest(Default::default()).is_max_block_time_enforced(height), TESTNET_MAX_TIME_START_HEIGHT <= height);
        let nightly = testnet::Parameters::build()
            .with_network_magic(magics::CROSSLINK_NIGHTLYNET)
            .expect("the nightly magic is not reserved")
            .to_network()
            .expect("the nightly parameters are valid");
        assert_eq!(nightly.is_max_block_time_enforced(height), Height(2) <= height);
    }
}
