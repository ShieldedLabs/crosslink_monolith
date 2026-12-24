//! Sync lengths for [`SyncStatus`](super::SyncStatus) where `zebra_state::new_network` downloads the
//! blocks.
//!
//! Zebra's syncer reports how many unknown blocks its peers offered in each sync round. Here a
//! round's length is how many blocks of work past our tip the peers have proven.

use zebra_state::new_network::flyclient::SyncSignal;

/// How many rounds in a row wait for a proof that a peer still owes. A peer that never answers
/// owes one for about two rounds, and the limit keeps peers that take turns from holding a node.
const MAX_ROUNDS_WAITING: u32 = 3;

/// Turns the sync loop's signal into a sync length for each round.
#[derive(Debug, Default)]
pub(super) struct SyncLengths {
    rounds_waited: u32,
}

impl SyncLengths {
    /// Returns the sync length of a round, or `None` while no peer has stated a tip or a peer's
    /// proof is on its way. Like Zebra's syncer, a node without peers reports no lengths, so its
    /// status stays as it was.
    pub(super) fn next(&mut self, signal: SyncSignal) -> Option<usize> {
        if signal.peers_with_tips == 0 {
            return None;
        }

        if !signal.asking_for_proof {
            self.rounds_waited = 0;
        } else if self.rounds_waited < MAX_ROUNDS_WAITING {
            self.rounds_waited += 1;
            return None;
        }

        // This cast can't truncate, because usize is at least 32 bits on every platform Zebra supports.
        Some(signal.blocks_behind as usize)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use rand::{Rng, RngExt, SeedableRng};

    use zebra_chain::chain_sync_status::ChainSyncStatus;
    use zebra_state::new_network::flyclient::BEHIND_BLOCKS;

    use super::*;
    use crate::components::sync::SyncStatus;

    /// Random nodes, from their start: peers come and go, prove that we are behind, and owe proofs
    /// for any stretch of rounds. Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay
    /// one). A real `SyncStatus` takes the lengths.
    #[test]
    fn a_node_is_synced_unless_its_peers_prove_it_is_behind() {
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
            // How far behind the peers proved us to be, in each round that had peers.
            let mut rounds: Vec<u32> = Vec::new();
            let mut have_peers = rng.random_bool(0.5);
            let (mut max_behind, mut owes) = (0, 0.0);
            let mut rounds_without_length = 0;

            for step in 0..rng.random_range(1..250) {
                if step == 0 || rng.random_bool(0.03) {
                    max_behind =
                        [0, BEHIND_BLOCKS - 1, 200, 1_000_000][rng.random_range(0..4usize)];
                    owes = [0.0, 0.5, 1.0][rng.random_range(0..3usize)];
                }
                if rng.random_bool(0.04) {
                    have_peers = !have_peers;
                }
                let blocks_behind = rng.random_range(max_behind / 2..=max_behind);
                let signal = SyncSignal {
                    peers_with_tips: if have_peers {
                        rng.random_range(1..20)
                    } else {
                        0
                    },
                    blocks_behind,
                    asking_for_proof: blocks_behind < BEHIND_BLOCKS && rng.random_bool(owes),
                    ..SyncSignal::default()
                };

                let was_close = status.is_close_to_tip();
                let length = lengths.next(signal);
                if let Some(length) = length {
                    recent_syncs.push_obtain_tips_length(length);
                }
                let is_close = status.is_close_to_tip();
                let mut saw = |case| *counts.entry(case).or_default() += 1;

                if !have_peers {
                    assert_eq!(length, None);
                    assert_eq!(is_close, was_close, "losing every peer changes nothing");
                    if rounds.is_empty() {
                        assert!(!is_close, "a node that never had a peer is not synced");
                        saw("never had a peer");
                    }
                    continue;
                }

                rounds.push(blocks_behind);
                if length.is_none() {
                    assert!(signal.asking_for_proof, "only an owed proof holds a round");
                    rounds_without_length += 1;
                    saw("waited for a proof");
                } else {
                    rounds_without_length = 0;
                }
                assert!(rounds_without_length <= MAX_ROUNDS_WAITING);

                // Three lengths fill the status, and each may take a full wait.
                let recent = |count: usize| &rounds[rounds.len().saturating_sub(count)..];
                let three_lengths = 3 * (MAX_ROUNDS_WAITING as usize + 1);
                if recent(3).iter().all(|&behind| behind >= BEHIND_BLOCKS) {
                    assert!(!is_close, "a node behind proven work is not synced");
                    saw("behind proven work");
                }
                if rounds.len() >= three_lengths
                    && recent(three_lengths)
                        .iter()
                        .all(|&behind| behind < BEHIND_BLOCKS)
                {
                    assert!(is_close, "claims without a proof hold no node");
                    saw("level");
                    if signal.asking_for_proof && length.is_some() {
                        saw("outlasted peers that owe proofs");
                    }
                }
            }
        }

        eprintln!("{counts:?}");
        for case in [
            "never had a peer",
            "waited for a proof",
            "behind proven work",
            "level",
            "outlasted peers that owe proofs",
        ] {
            assert!(counts.contains_key(case), "never tried: {case}");
        }
    }
}
