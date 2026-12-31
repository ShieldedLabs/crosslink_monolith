# Feature Net Upgrades

A Feature Net Upgrade (FNU) is a small network upgrade on the featurenet: a consensus rule change that switches on at a block height. `FeaturenetUpgradeN` is its name in the code.

1. A human prompts an AI agent to add a new Feature Net Upgrade (FNU), naming the rule change it carries.
2. The AI agent adds `FeaturenetUpgradeN` to both `NetworkUpgrade` enums: `librustzcash/components/zcash_protocol/src/consensus.rs` and `zebra-crosslink/zebra-chain/src/parameters/network_upgrade.rs`.
3. The AI agent gives it a consensus branch ID, the ASCII bytes of `FNUN` (FNU1 is `0x464e5531`), the same in both files.
4. The AI agent adds `TESTNET_FEATURENET_UPGRADE_N_HEIGHT`, set to `None`, and reads it into the testnet schedule and into `ConfiguredActivationHeights` (`zebra-chain/src/parameters/network/testnet.rs`), so a config file can set the height too.
5. The AI agent raises `CURRENT_NETWORK_PROTOCOL_VERSION` by one (`zebra-network/src/constants.rs`) and makes it the minimum peer version from the upgrade's height (`zebra-network/src/protocol/external/types.rs`), so nodes drop peers that lack the upgrade once it activates.
6. The AI agent adds the new variant to every `match` on network upgrades that the compiler then reports, giving it the previous FNU's behaviour: transaction versions, Orchard verifying keys, the history tree, the mempool, the wallet's transaction builder.
7. The AI agent puts the rule change behind a check that the upgrade is active at the block's height, so every earlier block still validates under the old rule.
8. The AI agent extends the tests: the activation-order and branch ID tests, the peer version test, and a test of the rule on both sides of the activation height.
9. The AI agent commits this with the upgrade unscheduled, and a release ships it. Nodes run the code without activating it.
10. A human prompts the AI agent to schedule the upgrade.
11. The AI agent sets `TESTNET_FEATURENET_UPGRADE_N_HEIGHT` to a height after the end of support of the last release that lacks the upgrade, so every node still running at that height has the code.
12. The AI agent updates the tests that pin the schedule, and commits.
13. A human ships the release that carries the height, following `release-process.md`, and names the height in the release notes.
