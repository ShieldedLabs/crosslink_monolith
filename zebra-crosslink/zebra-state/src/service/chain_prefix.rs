//! A prefix of the chain: the PoW blocks from genesis to a height, and the decided TFCs
//! that go with them, in the order a node would have met them.
//!
//! The finalized database commits blocks and cannot take them back, so the way to return a node
//! to an earlier chain state is to rebuild it from a prefix of the chain it held. This module
//! reads such a prefix out of the state and decides which BFT decisions belong to it; writing it
//! to a file and loading it back are the test format's business (`zebra-crosslink`).

use std::{collections::HashMap, fmt, str::FromStr, sync::Arc};

use zcash_primitives::bft::{TFC, BftHeight64, TFCHash, FatPointerToTFC, PubKeyID, SlashForkConfig, TMSig};
use zebra_chain::block::{self, Block, Height};

use crate::service::finalized_state::zebra_db::bft::StoredDecision;

/// Which decided TFCs go with a PoW prefix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BftCutoff {
    /// The BFT chain as the PoW chain sees it: up to and including the newest TFC that a
    /// PoW block in the prefix cites. Decisions made after that, which no prefix block points at
    /// yet, are left out.
    #[default]
    Cited,
    /// Every decided TFC whose snapshot is in the prefix: everything a node holding exactly
    /// these PoW blocks could validate. Validation needs the snapshot, not the carried headers,
    /// which may lie on a branch the prefix does not hold.
    Supported,
    /// The first `n` decided TFCs, whatever the prefix supports. Any whose snapshot is not
    /// in the prefix are placed after every PoW block, where loading them is refused.
    Count(u32),
    /// No TFCs.
    None,
}

impl FromStr for BftCutoff {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "cited" => Ok(BftCutoff::Cited),
            "supported" => Ok(BftCutoff::Supported),
            "none" => Ok(BftCutoff::None),
            _ => s.parse::<u32>().map(BftCutoff::Count).map_err(|_| {
                format!("unknown BFT cutoff {s:?}: expected cited, supported, none, or a count of TFCs")
            }),
        }
    }
}

impl fmt::Display for BftCutoff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BftCutoff::Cited => write!(f, "cited"),
            BftCutoff::Supported => write!(f, "supported"),
            BftCutoff::Count(n) => write!(f, "{n}"),
            BftCutoff::None => write!(f, "none"),
        }
    }
}

/// One decided BFT height, as the database holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BftDecision {
    /// The decided block.
    pub block: TFC,
    /// The fat pointer to it: the precommit signatures that decided it.
    pub fat_pointer: FatPointerToTFC,
    /// The proposer's signature on each chunk of the proposal, empty if the round had no proposer.
    pub proposal_sigs: Vec<TMSig>,
    /// The valid round the proposal was sent in, which `proposal_sigs` cover; -1 for none.
    pub valid_round: i64,
}

impl From<StoredDecision> for BftDecision {
    /// A row stored without its valid round, by format 31 or fetched from a peer that did not send
    /// it, has -1 until [`BftDecision::recover_valid_round`] finds the one the signatures were made in.
    fn from(stored: StoredDecision) -> Self {
        BftDecision {
            block: stored.block,
            fat_pointer: stored.fat_pointer,
            proposal_sigs: stored.proposal_sigs,
            valid_round: stored.valid_round.unwrap_or(-1),
        }
    }
}

impl BftDecision {
    /// The valid round the proposal signatures were made in, read back from the signatures.
    ///
    /// The database keeps the signatures but not the valid round they cover, and a decision
    /// loaded with the wrong one is refused. The signatures settle it: they verify under only the
    /// proposer's key, the height's vote namespace and the round they were sent in. The proposer is
    /// almost always among the certificate's signers, the namespace is one of the few this height
    /// can have (with or without FeaturenetUpgrade2's strict quorum, and with or without the
    /// slashfork schedule, which BFT did not apply before #420), and a valid round is below the
    /// decided round, so the search is small, and at round 0 there is nothing to search.
    ///
    /// `None` when no combination verifies: a decision whose proposer did not sign the
    /// certificate, decided after round 0. [Self::recover_valid_round_under] the keys that could
    /// have proposed it resolves that.
    pub fn recover_valid_round(&self, slashforks: &[SlashForkConfig]) -> Option<i64> {
        self.recover_valid_round_under(slashforks, self.fat_pointer.signatures.iter().map(|sig| sig.pub_key))
    }

    /// Readies a decision for a chain prefix. It takes the round the signatures recover under the
    /// certificate's signers, then under the keys `staked` at the parent's snapshot, read only
    /// when needed. When signatures verify under none, it keeps the certificate alone, which a
    /// node importing the prefix accepts on a quorum it verifies, and returns false. A decision
    /// with no signatures stays with its certificate alone and returns true: there is nothing to
    /// recover.
    pub fn recover_for_export(&mut self, slashforks: &[SlashForkConfig], staked: impl FnOnce() -> Option<Vec<PubKeyID>>) -> bool {
        let valid_round = self
            .recover_valid_round(slashforks)
            .or_else(|| self.recover_valid_round_under(slashforks, staked()?.into_iter()));
        match valid_round {
            Some(valid_round) => {
                self.valid_round = valid_round;
                true
            }
            None => {
                self.valid_round = -1;
                self.proposal_sigs.clear();
                false
            }
        }
    }

    /// [Self::recover_valid_round], with `proposers` as the keys the proposer may be. The keys
    /// staked at the parent decision's snapshot hold the height's roster, so they hold the
    /// proposer of every round.
    pub fn recover_valid_round_under(
        &self,
        slashforks: &[SlashForkConfig],
        proposers: impl Iterator<Item = PubKeyID> + Clone,
    ) -> Option<i64> {
        use crate::new_network::bft::namespace_for_bft_height;

        let round = self.fat_pointer.get_vote_template().round;
        if self.proposal_sigs.is_empty() || round <= 0 {
            return Some(-1);
        }
        let value = self.block.zcash_serialize_to_vec().ok()?;
        if self.proposal_sigs.len() != tenderlink::proposal_chunks_n(value.len()) {
            return None;
        }
        let height = BftHeight64::from(self.block.height);
        let value_id = tenderlink::ValueId::from(self.fat_pointer.points_at_block_hash());
        // The height's namespaces under the schedule, then without slashforks: decisions signed
        // before BFT applied the schedule (#420) were signed under those.
        let mut namespaces =
            [false, true].map(|strict| namespace_for_bft_height(slashforks, height, strict)).to_vec();
        for strict in [false, true] {
            let unscheduled = namespace_for_bft_height(&[], height, strict);
            if !namespaces.contains(&unscheduled) {
                namespaces.push(unscheduled);
            }
        }
        // A non-negative i32 round fits u32.
        let round_u32 = round as u32;
        (-1..i64::from(round)).find(|&valid_round| {
            namespaces.iter().any(|namespace| {
                proposers.clone().any(|proposer| {
                    tenderlink::first_bad_proposal_chunk_sig(
                        proposer,
                        &value,
                        value_id,
                        height,
                        round_u32,
                        valid_round,
                        namespace,
                        &self.proposal_sigs,
                    )
                    .is_none()
                })
            })
        })
    }
}

/// One step of a prefix, in replay order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainPrefixItem {
    /// A PoW block, to be submitted as if mined or received.
    Pow(Arc<Block>),
    /// A decided TFC, to be stored as if tenderlink had decided it.
    Bft(BftDecision),
}

/// The best chain from genesis to some height, and the whole decided BFT chain beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainPrefix {
    /// PoW blocks at heights `0..=tip`, each the child of the one before.
    pub blocks: Vec<Arc<Block>>,
    /// Decided TFCs at heights `0..`, unfiltered: [`ChainPrefix::items`] picks the ones
    /// that belong with `blocks`.
    pub decisions: Vec<BftDecision>,
}

impl ChainPrefix {
    /// Build a prefix, checking that `blocks` start at genesis and each is its predecessor's
    /// child.
    pub fn new(blocks: Vec<Arc<Block>>, decisions: Vec<BftDecision>) -> Result<Self, String> {
        for (i, block) in blocks.iter().enumerate() {
            // A height that does not fit u32 is not a height in the chain at all.
            let expected = Height(u32::try_from(i).map_err(|_| "too many blocks".to_string())?);
            if block.coinbase_height() != Some(expected) {
                return Err(format!(
                    "block {} has height {:?}, expected {}",
                    block.hash(),
                    block.coinbase_height(),
                    expected.0,
                ));
            }
            if i > 0 && block.header.previous_block_hash != blocks[i - 1].hash() {
                return Err(format!(
                    "block {} at height {i} is not the child of the block before it",
                    block.hash()
                ));
            }
        }
        Ok(ChainPrefix { blocks, decisions })
    }

    /// The prefix's last PoW block.
    pub fn tip(&self) -> Option<(Height, block::Hash)> {
        let tip = self.blocks.last()?;
        Some((tip.coinbase_height()?, tip.hash()))
    }

    /// How many decided TFCs `cutoff` keeps.
    pub fn bft_count(&self, cutoff: BftCutoff) -> usize {
        match cutoff {
            BftCutoff::None => 0,
            BftCutoff::Count(n) => self.decisions.len().min(n as usize),
            BftCutoff::Cited => {
                let index = self.decision_index();
                self.blocks
                    .iter()
                    .filter_map(|block| {
                        index.get(
                            &block
                                .header
                                .fat_pointer_to_tfc
                                .points_at_block_hash(),
                        )
                    })
                    .max()
                    .map_or(0, |newest| newest + 1)
            }
            BftCutoff::Supported => {
                let heights = self.pow_heights();
                self.decisions
                    .iter()
                    .take_while(|decision| snapshot_height(&heights, &decision.block).is_some())
                    .count()
            }
        }
    }

    /// The prefix in replay order: every PoW block, with each kept BFT decision placed as early
    /// as a live node could have decided it -- directly after the PoW block that is its newest
    /// carried header, or after its snapshot if those headers are on a branch the prefix does not
    /// hold -- and in any case before the first PoW block citing it. Decisions keep their order.
    pub fn items(&self, cutoff: BftCutoff) -> Vec<ChainPrefixItem> {
        let kept = self.bft_count(cutoff);
        let heights = self.pow_heights();
        let index = self.decision_index();
        let ready: Vec<Option<usize>> = self.decisions[..kept]
            .iter()
            .map(|decision| {
                top_header_height(&heights, &decision.block)
                    .or_else(|| snapshot_height(&heights, &decision.block))
            })
            .collect();

        let mut items = Vec::with_capacity(self.blocks.len() + kept);
        let mut next = 0;
        for (height, block) in self.blocks.iter().enumerate() {
            if let Some(&cited) = index.get(
                &block
                    .header
                    .fat_pointer_to_tfc
                    .points_at_block_hash(),
            ) {
                while next <= cited && next < kept {
                    items.push(ChainPrefixItem::Bft(self.decisions[next].clone()));
                    next += 1;
                }
            }
            items.push(ChainPrefixItem::Pow(block.clone()));
            while next < kept && ready[next].is_some_and(|ready| ready <= height) {
                items.push(ChainPrefixItem::Bft(self.decisions[next].clone()));
                next += 1;
            }
        }
        items.extend(
            self.decisions[next..kept]
                .iter()
                .cloned()
                .map(ChainPrefixItem::Bft),
        );
        items
    }

    fn pow_heights(&self) -> HashMap<block::Hash, usize> {
        self.blocks
            .iter()
            .enumerate()
            .map(|(height, block)| (block.hash(), height))
            .collect()
    }

    fn decision_index(&self) -> HashMap<TFCHash, usize> {
        self.decisions
            .iter()
            .enumerate()
            .map(|(i, decision)| (decision.block.blake3_hash(), i))
            .collect()
    }
}

/// The height in the prefix of the newest PoW header `block` carries, if it is there.
fn top_header_height(heights: &HashMap<block::Hash, usize>, block: &TFC) -> Option<usize> {
    let top = block.headers.last()?;
    heights
        .get(&block::Hash(zcash_primitives::block::BlockHash::from_header_data(top).0))
        .copied()
}

/// The height in the prefix of the block `block` finalizes, if it is there.
fn snapshot_height(heights: &HashMap<block::Hash, usize>, block: &TFC) -> Option<usize> {
    // A decided block always carries headers; `snapshot_block_hash` panics on one that does not.
    if block.headers.is_empty() {
        return None;
    }
    heights.get(&block::Hash(block.snapshot_block_hash().0)).copied()
}

impl crate::ReadStateService {
    /// The best chain from genesis to `max_height` (the best tip if `None`), and the decided BFT
    /// chain from the database.
    ///
    /// The non-finalized state is read once, so the blocks all come from one best chain even if
    /// the node moves on while they are read.
    pub fn chain_prefix(&self, max_height: Option<Height>) -> Result<ChainPrefix, String> {
        let best_chain = self.latest_best_chain();
        let non_finalized = self.latest_non_finalized_state();
        let tip = super::read::best_tip(&non_finalized, &self.db)
            .ok_or_else(|| "the state holds no blocks".to_string())?;
        let height = max_height.unwrap_or(tip.0);
        if height > tip.0 {
            return Err(format!(
                "height {} is above the best tip at {}",
                height.0, tip.0 .0
            ));
        }

        // A u32 height fits in usize on every platform Zebra builds for.
        let mut blocks = Vec::with_capacity(height.0 as usize + 1);
        for h in 0..=height.0 {
            let block = super::read::block(best_chain.as_ref(), &self.db, Height(h).into())
                .ok_or_else(|| format!("no block at height {h}, below the best tip"))?;
            blocks.push(block);
        }
        let slashforks = non_finalized.slashfork_schedule.rules();
        // A proposer outside the certificate is found among the keys staked at the parent's
        // snapshot: the newest earlier decision whose snapshot has stakes, as the roster falls back
        // to the last non-empty one. Those are read only for the rare decision that needs them.
        let mut decisions: Vec<BftDecision> = Vec::new();
        for stored in self.db.bft_chain() {
            // A row stored with its valid round needs no search.
            let stored_round = stored.valid_round.is_some();
            let mut decision = BftDecision::from(stored);
            if stored_round {
                decisions.push(decision);
                continue;
            }
            let staked = || {
                decisions.iter().rev().find_map(|parent| {
                    let snapshot = block::Hash(parent.block.snapshot_block_hash().0);
                    non_finalized
                        .aggregated_stakes_at(snapshot)
                        .or_else(|| self.db.aggregated_stakes(&snapshot))
                        .filter(|stakes| !stakes.is_empty())
                        .map(|stakes| stakes.iter().map(|(key, _)| *key).collect())
                })
            };
            if !decision.recover_for_export(slashforks, staked) {
                tracing::warn!(
                    "chain prefix: TFC height {}'s proposal signatures verify under no valid round \
                     with any certificate signer or staked key as proposer; writing the decision \
                     with its certificate only",
                    decision.block.height,
                );
            }
            decisions.push(decision);
        }
        ChainPrefix::new(blocks, decisions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zcash_primitives::bft::{
        finalizer_key_from_seed, TFCAndFatPointerToIt, BftHeight, BlockHeight64, FatPointerSignature, VoteNamespace,
    };

    /// A decision at BFT height 3, decided in `round`, its certificate signed by `signer`.
    fn decision_signed_by(signer: zcash_primitives::bft::PubKeyID, round: u32) -> BftDecision {
        let block = TFC {
            version: 1,
            height: BftHeight(3),
            previous_block_fat_ptr: FatPointerToTFC::null(),
            headers: Vec::new(),
            slashforks: Vec::new(),
            do_not_include_until_bc_height: BlockHeight64(0),
        };
        let signature = FatPointerSignature {
            pub_key: signer,
            vote_signature: [0; 64],
        };
        let decided = TFCAndFatPointerToIt::from_parts(block, BftHeight64(3), round, &[signature]);
        BftDecision {
            block: decided.block,
            fat_pointer: decided.fat_ptr,
            proposal_sigs: Vec::new(),
            valid_round: -1,
        }
    }

    fn sign(
        decision: &mut BftDecision,
        key: &ed25519_zebra::SigningKey,
        round: u32,
        valid_round: i64,
        namespace: &VoteNamespace,
    ) {
        let value = decision.block.zcash_serialize_to_vec().unwrap();
        let value_id = tenderlink::ValueId::from(decision.block.blake3_hash());
        decision.proposal_sigs = tenderlink::proposal_chunk_sigs(
            key,
            &value,
            value_id,
            BftHeight64(3),
            round,
            valid_round,
            namespace,
        );
    }

    #[test]
    fn the_valid_round_is_read_back_from_the_proposal_signatures() {
        use crate::new_network::bft::namespace_for_bft_height;
        let (key, pub_key) = finalizer_key_from_seed(b"chain prefix proposer");
        let (other_key, other_pub_key) = finalizer_key_from_seed(b"chain prefix bystander");

        // Re-proposed in round 2 from a value locked in round 1, under either namespace.
        for strict in [false, true] {
            let namespace = namespace_for_bft_height(&[], BftHeight64(3), strict);
            let mut decision = decision_signed_by(pub_key, 2);
            sign(&mut decision, &key, 2, 1, &namespace);
            // Signed without a schedule, recovered under one that covers the height (#420).
            let historical_schedule = [SlashForkConfig {
                pow_activation_height: BlockHeight64(0),
                bft_certificate_height: BftHeight64(3),
                terminated_finalizers: vec![other_pub_key],
            }];
            assert_eq!(decision.recover_valid_round(&historical_schedule), Some(1));
            assert_eq!(
                decision.recover_valid_round(&[]),
                Some(1),
                "strict quorum {strict}"
            );

            // Proposed fresh in round 2.
            sign(&mut decision, &key, 2, -1, &namespace);
            assert_eq!(
                decision.recover_valid_round(&[]),
                Some(-1),
                "strict quorum {strict}"
            );
        }

        // A proposer who did not sign the certificate cannot be found among its signers.
        let mut decision = decision_signed_by(other_pub_key, 2);
        sign(
            &mut decision,
            &key,
            2,
            1,
            &namespace_for_bft_height(&[], BftHeight64(3), false),
        );
        assert_eq!(decision.recover_valid_round(&[]), None);
        // The keys staked at the parent's snapshot hold the proposer, and find it, as the exporter
        // looks; keys that do not hold it find nothing.
        assert_eq!(decision.recover_valid_round_under(&[], [other_pub_key, pub_key].into_iter()), Some(1));
        assert_eq!(decision.recover_valid_round_under(&[], [other_pub_key].into_iter()), None);
        // The exporter reads the staked keys only when the signers find nothing, and keeps the
        // round they find with the signatures.
        let mut exported = decision.clone();
        assert!(exported.recover_for_export(&[], || Some(vec![pub_key])));
        assert_eq!((exported.valid_round, exported.proposal_sigs.len()), (1, decision.proposal_sigs.len()));
        // When no key finds it, the decision goes with its certificate alone: no signatures,
        // valid round -1, never a guessed round with signatures it does not cover.
        let mut exported = decision.clone();
        assert!(!exported.recover_for_export(&[], || Some(vec![other_pub_key])));
        assert_eq!((exported.valid_round, exported.proposal_sigs.len()), (-1, 0));
        assert_eq!(exported.fat_pointer, decision.fat_pointer);

        // Round 0 has no earlier round to have locked a value in, and no proposer means no search.
        let mut decision = decision_signed_by(pub_key, 0);
        sign(
            &mut decision,
            &other_key,
            0,
            -1,
            &namespace_for_bft_height(&[], BftHeight64(3), false),
        );
        assert_eq!(decision.recover_valid_round(&[]), Some(-1));
        decision.proposal_sigs.clear();
        assert_eq!(decision.recover_valid_round(&[]), Some(-1));
    }

    #[test]
    fn cutoff_parses_what_it_prints() {
        for cutoff in [
            BftCutoff::Cited,
            BftCutoff::Supported,
            BftCutoff::None,
            BftCutoff::Count(7),
        ] {
            assert_eq!(cutoff.to_string().parse::<BftCutoff>(), Ok(cutoff));
        }
        assert!("sometimes".parse::<BftCutoff>().is_err());
    }
}
