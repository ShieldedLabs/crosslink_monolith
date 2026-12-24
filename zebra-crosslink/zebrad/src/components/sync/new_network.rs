//! Sync lengths for [`SyncStatus`](super::SyncStatus) where `zebra_state::new_network` downloads the
//! blocks.
//!
//! Zebra's syncer reports how many unknown blocks its peers offered in each sync round. Here a
//! round's length is how far the tip that downloads head for is past ours.

use std::time::Instant;

use zebra_state::new_network::flyclient::{SyncSignal, SyncTarget, SLACK_BLOCKS};

use super::BLOCK_VERIFY_TIMEOUT;

/// Our tip rising by this many blocks in one round shows that we are catching up. Mining alone
/// raises it by about one block every two rounds.
const CATCH_UP_BLOCKS: u32 = 8;

/// Turns the sync loop's signal into a sync length for each round.
#[derive(Debug, Default)]
pub(super) struct SyncLengths {
    /// Our tip in the previous round.
    our_tip_height: u32,

    /// How long a tip that no proof stands behind counts. A peer can state any height, so without
    /// a limit one lying peer could keep every miner on the network waiting.
    trust_claims_until: Option<Instant>,
}

impl SyncLengths {
    /// Returns the sync length of the round at `now`, or `None` while no peer has stated a tip.
    /// Like Zebra's syncer, a node without peers reports no lengths, so its status stays as it was.
    pub(super) fn next(&mut self, signal: SyncSignal, now: Instant) -> Option<usize> {
        let risen = signal.our_tip_height.saturating_sub(self.our_tip_height);
        self.our_tip_height = signal.our_tip_height;

        if signal.peers_with_tips == 0 {
            return None;
        }

        if self.trust_claims_until.is_none() || risen >= CATCH_UP_BLOCKS {
            self.trust_claims_until = Some(now + BLOCK_VERIFY_TIMEOUT);
        }
        let trust_claims = self.trust_claims_until.is_some_and(|until| now < until);

        // A proof of work leaves the last `SLACK_BLOCKS` below its tip unchecked.
        let (claimed, proven) = match signal.target {
            SyncTarget::AtTip => (0, 0),
            SyncTarget::Proven {
                height,
                proven_tip_height,
            } => (height, proven_tip_height.saturating_sub(SLACK_BLOCKS)),
            SyncTarget::Claimed { height, .. } => (height, 0),
        };
        let target = if trust_claims { claimed } else { proven };

        // This cast can't truncate, because usize is at least 32 bits on every platform Zebra supports.
        Some(target.saturating_sub(signal.our_tip_height) as usize)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use rand::{Rng, RngExt, SeedableRng};

    use zebra_chain::chain_sync_status::ChainSyncStatus;
    use zebra_state::new_network::flyclient::{Unproven, AT_TIP_BLOCKS};

    use super::*;
    use crate::components::sync::SyncStatus;

    /// Zebra's threshold, `SyncStatus::MIN_DIST_FROM_TIP`.
    const CLOSE: u32 = 20;

    /// One round, as the checks below look back on it.
    struct Round {
        now: Instant,
        /// How far ahead the peers' highest tip was, and how far ahead the proven part of it.
        ahead: u32,
        proven_ahead: u32,
        caught_up: bool,
    }

    /// Random nodes, from their start: peers come and go, state true or false tips with or without
    /// proofs, and blocks arrive or don't. Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED`
    /// to replay one). A real `SyncStatus` takes the lengths.
    #[test]
    fn a_node_is_synced_when_level_with_its_peers_and_no_claim_holds_it_forever() {
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let mut counts: HashMap<&str, u32> = HashMap::new();

        for _ in 0..3_000 {
            let (status, mut recent_syncs) = SyncStatus::new();
            let mut lengths = SyncLengths::default();
            let mut now = Instant::now();
            let mut our_tip: u32 = if rng.random_bool(0.3) {
                0
            } else {
                rng.random_range(0..1_000_000)
            };
            let mut last_tip = 0;
            // The rounds in which some peer had stated a tip.
            let mut rounds: Vec<Round> = Vec::new();
            let mut have_peers = rng.random_bool(0.5);
            let (mut max_rise, mut max_ahead, mut proves) = (0, 0, false);

            for step in 0..rng.random_range(1..250) {
                if step == 0 || rng.random_bool(0.03) {
                    max_rise = [0, 2, CATCH_UP_BLOCKS - 1, 300][rng.random_range(0..4usize)];
                    max_ahead = [0, AT_TIP_BLOCKS, CLOSE - 1, 200, 5 * SLACK_BLOCKS]
                        [rng.random_range(0..5usize)];
                    proves = rng.random_bool(0.4);
                }
                if rng.random_bool(0.04) {
                    have_peers = !have_peers;
                }
                now += Duration::from_millis(rng.random_range(1_000..30_000));
                our_tip += rng.random_range(0..=max_rise);

                let height = our_tip + rng.random_range(max_ahead / 2..=max_ahead);
                let proven_tip_height = height - rng.random_range(0..=height.min(SLACK_BLOCKS));
                let target = if height <= our_tip + AT_TIP_BLOCKS {
                    SyncTarget::AtTip
                } else if proves {
                    SyncTarget::Proven {
                        height,
                        proven_tip_height,
                    }
                } else {
                    SyncTarget::Claimed {
                        height,
                        why: Unproven::Near,
                    }
                };
                let signal = SyncSignal {
                    peers_with_tips: if have_peers {
                        rng.random_range(1..20)
                    } else {
                        0
                    },
                    our_tip_height: our_tip,
                    target,
                    heavier_fork_height: None,
                };

                let was_close = status.is_close_to_tip();
                let length = lengths.next(signal, now);
                if let Some(length) = length {
                    recent_syncs.push_obtain_tips_length(length);
                }
                let is_close = status.is_close_to_tip();
                let caught_up = our_tip - last_tip >= CATCH_UP_BLOCKS;
                last_tip = our_tip;

                let mut saw = |case| *counts.entry(case).or_default() += 1;
                assert_eq!(length.is_some(), have_peers);
                if !have_peers {
                    assert_eq!(is_close, was_close, "losing every peer changes nothing");
                    if rounds.is_empty() {
                        assert!(!is_close, "a node that never had a peer is not synced");
                        saw("never had a peer");
                    }
                    continue;
                }

                let proven_ahead = match target {
                    SyncTarget::Proven { .. } => {
                        proven_tip_height.saturating_sub(our_tip + SLACK_BLOCKS)
                    }
                    _ => 0,
                };
                rounds.push(Round {
                    now,
                    ahead: height - our_tip,
                    proven_ahead,
                    caught_up,
                });

                // Whether an unproven tip counted in round `i`, read from the whole history.
                let trusted = |i: usize| {
                    rounds[..=i].iter().enumerate().any(|(j, round)| {
                        (j == 0 || round.caught_up)
                            && rounds[i].now < round.now + BLOCK_VERIFY_TIMEOUT
                    })
                };
                let recent = rounds.len().saturating_sub(3)..rounds.len();
                let all = |test: &dyn Fn(usize) -> bool| recent.clone().all(test);

                if all(&|i| rounds[i].ahead < CLOSE) {
                    assert!(is_close, "a node level with its peers is synced");
                    saw("level");
                }
                if all(&|i| rounds[i].ahead >= CLOSE && trusted(i)) {
                    assert!(!is_close, "a node that is catching up is not synced");
                    saw("catching up");
                }
                if all(&|i| rounds[i].proven_ahead >= CLOSE) {
                    assert!(!is_close, "a node behind proven work is not synced");
                    saw("behind proven work");
                    if all(&|i| !trusted(i)) {
                        saw("behind proven work, long stuck");
                    }
                }
                if all(&|i| !trusted(i) && rounds[i].proven_ahead == 0) {
                    assert!(is_close, "a claim alone holds no node for good");
                    if all(&|i| rounds[i].ahead >= CLOSE) {
                        saw("outlasted a claim");
                    }
                }
            }
        }

        eprintln!("{counts:?}");
        for case in [
            "never had a peer",
            "level",
            "catching up",
            "behind proven work",
            "behind proven work, long stuck",
            "outlasted a claim",
        ] {
            assert!(counts.contains_key(case), "never tried: {case}");
        }
    }
}
