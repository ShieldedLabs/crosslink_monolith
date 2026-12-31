//! Context-free Tail Confirmation checks against historical mainnet headers.

use super::{bc_hdr_to_lrz, header_from_lrz, header_pow_is_valid};
use zebra_chain::{block::Block, parameters::Network, serialization::ZcashDeserialize};
use zebra_test::vectors::MAINNET_BLOCKS;

#[test]
fn mainnet_carried_headers_match_historical_work() {
    let network = Network::Mainnet;
    assert!(!network.disable_pow());
    let block = |height| Block::zcash_deserialize(MAINNET_BLOCKS[&height]).unwrap();
    let mut previous = block(0).hash();
    for height in 1..=10 {
        let original = block(height);
        assert_eq!(original.header.previous_block_hash, previous);
        let carried = bc_hdr_to_lrz(&original.header);
        let reconstructed = header_from_lrz(&carried).unwrap();
        assert_eq!(reconstructed.hash(), original.hash());
        header_pow_is_valid(&carried, &network).expect("historical mainnet work");
        previous = original.hash();

        let mut invalid_threshold = carried.clone();
        invalid_threshold.bits = 0;
        assert!(header_pow_is_valid(&invalid_threshold, &network)
            .unwrap_err()
            .contains("invalid difficulty threshold"));

        let mut changed_nonce = carried;
        changed_nonce.nonce[0] ^= 1;
        assert!(header_pow_is_valid(&changed_nonce, &network).is_err());
    }
}
