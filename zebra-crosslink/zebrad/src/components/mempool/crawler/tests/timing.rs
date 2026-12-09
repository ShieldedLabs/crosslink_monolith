//! Timing tests for the mempool crawler.

use zebra_chain::parameters::POST_BLOSSOM_POW_TARGET_SPACING;

use crate::components::mempool::crawler::RATE_LIMIT_DELAY;

#[test]
fn ensure_timing_consistent() {
    assert!(
        RATE_LIMIT_DELAY.as_secs() < POST_BLOSSOM_POW_TARGET_SPACING.into(),
        "a mempool crawl should complete before most new blocks"
    );

    // Zebra also kept the peer address crawl (`DEFAULT_CRAWL_NEW_PEER_INTERVAL`, 61s) plus a
    // handshake shorter than this crawl, so new peers would usually be connected before a
    // mempool crawl. Crosslink crawls the mempool every 17s instead of 73s, to gossip
    // transactions sooner with 25s blocks (dcc52bb1), and gives up that ordering, which only
    // made a crawl more likely to find new peers.
}
