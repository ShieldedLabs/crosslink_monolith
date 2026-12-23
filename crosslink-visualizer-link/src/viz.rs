//! The visualizer's messages: what the GUI asks the node for ([RequestToZebra]) and what the
//! node answers ([ResponseFromZebra]), with every type they carry. Moved here from
//! the GUI's viz_gui.rs unchanged apart from their serde, so that a node and a wallet app
//! that are separate programs can exchange them over STP.

use crate::raw::raw32;
use crate::WalletRosterMember;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zcash_primitives::bft::{BftHeight, BftHeight64, BlockHeight64, PubKeyID, TFCHash, TFLRecencyStatus};
use zcash_primitives::block::BlockHash;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequestToZebra {
    pub want_to_inspect_block: BlockId,
    pub bc_ack_height: u64,
    /// While set, this node proposes no new TFCs.
    pub bft_pause: bool,
    /// Path of a .zeccltf test-format file for zebra to load. Empty = nothing to load.
    pub load_instrs_path: String,
    /// Path for zebra to serialize its current chains to as a .zeccltf. Empty = no request.
    pub serialize_instrs_path: String,
    /// Path of a .zeccltf test-format file to *view* rather than load: its blocks are
    /// drawn straight from the file, without the node accepting them. Empty = no request.
    pub view_instrs_path: String,
    /// Leave view mode and go back to drawing the node's own chains.
    pub view_exit: bool,
    pub bc_want_below: u64, // camera can see missing best-chain coverage: serve a page of best-chain blocks below this height; 0 = nothing wanted
    pub bft_want_height: u64, // PoS jump or BFT fill: serve the PoW page around this BFT height's finalization candidate, pulling that BFT era with it; u64::MAX = nothing wanted
}
impl RequestToZebra {
    pub fn _0() -> Self {
        RequestToZebra {
            want_to_inspect_block: BlockId::None,
            bc_ack_height: 0,
            bft_pause: false,
            load_instrs_path: String::new(),
            serialize_instrs_path: String::new(),
            view_instrs_path: String::new(),
            view_exit: false,
            bc_want_below: 0,
            bft_want_height: u64::MAX,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub enum BlockInspection {
    #[default]
    None,
    Pow(PowBlockInspection),
    Bft(TFCInspection),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PowBlockInspection {
    #[serde(with = "raw32")]
    pub hash: BlockHash,
    pub height: Option<u64>,
    #[serde(with = "raw32")]
    pub parent_hash: BlockHash,
    pub time: i64,
    pub fat_pointer: String,
    pub transactions: Vec<TxInspection>,
    /// Canonical zcash serialization of the whole block, hex-encoded, for feeding
    /// the block to other tools from the inspector's copy button.
    pub serialized_hex: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TFCInspection {
    #[serde(with = "raw32")]
    pub hash: TFCHash,
    pub version: u32,
    pub height: BftHeight,
    #[serde(with = "raw32")]
    pub previous_hash: TFCHash,
    pub finalization_candidate_height: u32,
    pub do_not_include_until_bc_height: BlockHeight64,
    pub slashforks: Vec<SlashForkInspection>,
    pub pow_headers: Vec<BftPowHeaderInspection>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SlashForkInspection {
    pub pow_activation_height: BlockHeight64,
    pub bft_certificate_height: BftHeight64,
    pub terminated_finalizers: Vec<PubKeyID>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BftPowHeaderInspection {
    pub height: u32,
    #[serde(with = "raw32")]
    pub hash: BlockHash,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TxInspection {
    pub hash: String,
    pub is_coinbase: bool,
    pub staking_action: Option<String>,
}

impl BlockInspection {
    pub fn to_display_string(&self) -> String {
        match self {
            BlockInspection::None => String::new(),
            BlockInspection::Pow(pow) => {
                let mut s = String::from("PoW Block\n");
                s.push_str(&format!("  Hash: {}\n", pow.hash));
                if let Some(h) = pow.height {
                    s.push_str(&format!("  Height: {h}\n"));
                }
                s.push_str(&format!("  Parent: {}\n", pow.parent_hash));
                s.push_str(&format!("  Time: {}\n", DateTime::<Utc>::from_timestamp_secs(pow.time).unwrap_or(DateTime::<Utc>::MAX_UTC).to_string()));
                s.push_str(&format!("  BFT pointer: {}\n", pow.fat_pointer));
                s.push_str(&format!("  Transactions: {}\n", pow.transactions.len()));
                for (i, tx) in pow.transactions.iter().enumerate() {
                    s.push_str(&format!("  [{i}] {}", tx.hash));
                    if tx.is_coinbase {
                        s.push_str(" (coinbase)");
                    }
                    if let Some(sa) = &tx.staking_action {
                        s.push_str(&format!(" {sa}"));
                    }
                    s.push('\n');
                }
                s
            }
            BlockInspection::Bft(bft) => {
                let mut s = String::from("BFT Block\n");
                s.push_str(&format!("  Hash: {}\n", bft.hash));
                s.push_str(&format!("  Version: {}\n", bft.version));
                s.push_str(&format!("  Height: {}\n", bft.height));
                s.push_str(&format!("  Previous: {}\n", bft.previous_hash));
                if bft.do_not_include_until_bc_height > BlockHeight64(0) {
                    s.push_str(&format!("  Do not include until BC height: {}\n", bft.do_not_include_until_bc_height));
                }
                for hf in &bft.slashforks {
                    s.push_str("  Slashfork:\n");
                    s.push_str(&format!("    PoW activation height: {}\n", hf.pow_activation_height));
                    s.push_str(&format!("    BFT certificate height: {}\n", hf.bft_certificate_height));
                    s.push_str(&format!("    Terminated finalizers ({}):\n", hf.terminated_finalizers.len()));
                    for id in &hf.terminated_finalizers {
                        s.push_str(&format!("      {id}\n"));
                    }
                }
                s.push_str("  PoW headers:\n");
                for hdr in &bft.pow_headers {
                    s.push_str(&format!("    [{}] - {}\n", hdr.height, hdr.hash));
                }
                s
            }
        }
    }
}

/// Where the node's block downloads are headed, as its sync loop last saw. The node fills it
/// from its FlyClient peer state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSync {
    pub our_tip_height: u64,
    pub target: SyncTarget,
    /// Set while a peer has proved a chain with clearly more work than ours that splits from ours
    /// at this height or below, deeper than the node rolls back: under the reorg limit or under
    /// finality, whichever is higher. Compare it with `bc_finalized_tip_height` to tell which.
    pub heavier_fork_below: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncTarget {
    /// No peer the node downloads from, or waits on, is more than a block or two ahead.
    #[default]
    AtTip,
    /// Toward the tip at `height` a peer states. The peer proved, by sampled blocks, that its
    /// chain holds more work than ours, with the proven tip at `proven_tip_height`.
    Proven { height: u64, proven_tip_height: u64 },
    /// Toward the tip at `height` a peer states, with no proof of more work than ours behind it.
    Claimed { height: u64, why: Unproven },
}

impl SyncTarget {
    /// The height downloads head for, and whether a proof backs it; None at the tip.
    pub fn height(&self) -> Option<(u64, bool)> {
        match *self {
            SyncTarget::AtTip => None,
            SyncTarget::Proven { height, .. } => Some((height, true)),
            SyncTarget::Claimed { height, .. } => Some((height, false)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unproven {
    /// The peers ahead are close enough to our tip that no proof is asked of them.
    Near,
    /// A peer ahead proved its chain's work, but not that it is more than ours: the proof shows no
    /// more, or the node does not know its own chain's work yet.
    NoMoreThanOurs,
    /// No peer ahead can give a proof, so blocks come from peers that cannot.
    Unprovable,
    /// The peers ahead were asked for a proof and none has given one yet.
    Asking,
}

#[derive(Serialize, Deserialize)]
pub struct ResponseFromZebra {
    pub bc_tip_height: u64,
    pub bc_finalized_tip_height: u64,
    pub bft_tip_height: u64,
    pub bc_blocks: Vec<BcBlock>,
    #[serde(with = "crate::raw::attested")]
    pub bc_attested: Vec<(BlockHash, BlockHash, u64)>, // blocks peers claim that we haven't seen: (hash, claimed parent hash, claimed height)
    pub tfcs: Vec<TFC>,
    pub what_block_it_is: BlockId,
    pub block_inspection: BlockInspection,
    pub start_bc_height: u64,

    pub ironwood_pool_balance: i64,
    pub staking_delegated_pool_balance: i64,
    pub staking_undelegated_pool_balance: i64,
    /// Every finalizer's unconverted commission, (finalizer key, zatoshis), sorted by key.
    pub finalizer_banks: Vec<(PubKeyID, u64)>,

    pub peer_strings: Vec<String>,

    /// Peers this node is connected to on NewNet. The BFT peer count is
    /// `peer_strings.len()`.
    pub pow_peer_count: usize,
    pub node_sync: NodeSync,

    /// One display line per mempool transaction: truncated txid plus any staking action.
    pub mempool_tx_strings: Vec<String>,
    /// One display line per instruction in the last-loaded test-format file.
    pub instr_strings: Vec<String>,
    /// How many of those instructions have completed.
    pub instr_done_n: usize,
    /// (instruction index, message) for each failed test check.
    pub instr_failed: Vec<(usize, String)>,
    /// Public keys of the finalizers whose signatures are on the fat pointer to the BFT tip.
    pub pos_tip_signers: Vec<PubKeyID>,
    /// Validator set at the current PoW tip. Not the BFT roster: stake at the tip block itself.
    pub bc_tip_roster: Vec<WalletRosterMember>,
    /// Public keys that signed the fat pointer the PoW tip block carries, in block order.
    pub bc_tip_signers: Vec<PubKeyID>,

    pub bft_recency: TFLRecencyStatus,

    /// 32-byte ids of finalizers terminated by a user-led slashfork (the rolling
    /// blacklist). The right-hand pane excludes these from the normal list and
    /// shows them at the bottom with a cancel (X) icon.
    pub blacklisted_finalizers: Vec<PubKeyID>,

    /// Drop every block currently on screen before merging this message. Sent when the
    /// source of the picture changes -- entering or leaving view mode -- because the two
    /// sources describe unrelated chains and merging them by hash would interleave them.
    pub reset_blocks: bool,
    /// This message describes a .zeccltf file rather than the node's own chains.
    pub view_mode: bool,
}
impl ResponseFromZebra {
    pub fn _0() -> Self {
        ResponseFromZebra {
            bc_tip_height: 0,
            bc_finalized_tip_height: 0,
            bft_tip_height: 0,
            bc_blocks: Vec::new(),
            bc_attested: Vec::new(),
            tfcs: Vec::new(),
            what_block_it_is: BlockId::None,
            block_inspection: BlockInspection::None,
            start_bc_height: 0,
            ironwood_pool_balance: 0,
            staking_delegated_pool_balance: 0,
            staking_undelegated_pool_balance: 0,
            finalizer_banks: Vec::new(),
            peer_strings: Vec::new(),
            pow_peer_count: 0,
            node_sync: NodeSync::default(),
            mempool_tx_strings: Vec::new(),
            instr_strings: Vec::new(),
            instr_done_n: 0,
            instr_failed: Vec::new(),
            pos_tip_signers: Vec::new(),
            bc_tip_roster: Vec::new(),
            bc_tip_signers: Vec::new(),
            bft_recency: TFLRecencyStatus::default(),
            blacklisted_finalizers: Vec::new(),
            reset_blocks: false,
            view_mode: false,
        }
    }
}

/// Best knowledge we have of a PoW block, ordered so merging is a `max`.
/// HeaderSeen implies BFT attestation: TFCs are currently our only source
/// of headers without bodies; split the variant if headers ever arrive alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum BcKnowledge {
    PeerAttested, // hash + claimed height announced by a peer; nothing else known
    HeaderSeen,   // full header known (from a TFC): parent/time/work are real; txs/size unknown
    FullBlock,    // we hold the block
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BcBlock {
    #[serde(with = "raw32")]
    pub this_hash: BlockHash,
    #[serde(with = "raw32")]
    pub parent_hash: BlockHash,
    pub this_height: u64,
    pub txs_n: usize,
    pub is_best_chain: bool,
    pub is_finalized: bool,
    pub knowledge: BcKnowledge,
    #[serde(with = "raw32")]
    pub points_at_tfc: TFCHash,
    /// Height of the TFC whose finalization candidate this block is
    /// (u64::MAX = none/unknown). Server-derived: how the GUI notices that a
    /// loaded PoW block should have a TFC hanging beside it, so it can
    /// fetch eras the block's own page response missed.
    pub pointed_at_by_bft_height: u64,
    // #[cfg(debug_assertions)]
    pub work: u64,
    pub utc: i64,
    pub serialized_size: usize,
    /// This block is at a user-led slashfork's PoW activation height. Many forked
    /// blocks may share that height, so each one carries the flag and gets the
    /// slashfork-activation marker drawn below it.
    pub is_slashfork_activation: bool,
}
impl Default for BcBlock {
    fn default() -> Self {
        BcBlock {
            this_hash: NO_POW,
            parent_hash: NO_POW,
            this_height: 0,
            txs_n: 0,
            is_best_chain: false,
            is_finalized: false,
            knowledge: BcKnowledge::PeerAttested,
            points_at_tfc: NO_BFT,
            pointed_at_by_bft_height: u64::MAX,
            // #[cfg(debug_assertions)]
            work: 0,
            utc: 0,
            serialized_size: 0,
            is_slashfork_activation: false,
        }
    }
}

/// A PoW header carried inside a TFC (a confirmation header above the
/// finalization candidate). Real header data: lets the GUI show blocks it has
/// never received the body of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ProvingHeader {
    #[serde(with = "raw32")]
    pub hash: BlockHash,
    #[serde(with = "raw32")]
    pub parent_hash: BlockHash,
    pub utc: i64,
    pub work: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TFC {
    #[serde(with = "raw32")]
    pub this_hash: TFCHash,
    #[serde(with = "raw32")]
    pub parent_hash: TFCHash,
    pub this_height: u64,
    #[serde(with = "raw32")]
    pub points_at_bc_block: BlockHash,
    pub points_at_bc_height: u64, // the snapshot's BC height (0 = unknown): positions the TFC even before its PoW block arrives
    pub proving_blocks: Vec<ProvingHeader>,
    /// The *next* TFC (this block's successor) activates a user-led
    /// slashfork. We mark this block so the GUI can signal that a slashfork is
    /// imminent — i.e. that the block about to be built is special.
    pub next_block_is_slashfork: bool,
}
impl Default for TFC {
    fn default() -> Self {
        TFC {
            this_hash: NO_BFT,
            parent_hash: NO_BFT,
            this_height: 0,
            points_at_bc_block: NO_POW,
            points_at_bc_height: 0,
            proving_blocks: Vec::with_capacity(0),
            next_block_is_slashfork: false,
        }
    }
}

/// A block on the map, by the hash its own chain names it by: a PoW block's [BlockHash], shown
/// byte-reversed as the RPCs show it, or a TFC's [TFCHash], shown in stored order as
/// the node's logs show it. The hover and the block inspector take either kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug, Serialize, Deserialize)]
pub enum BlockId {
    #[default]
    None,
    Pow(#[serde(with = "raw32")] BlockHash),
    Bft(#[serde(with = "raw32")] TFCHash),
}

impl std::fmt::Display for BlockId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockId::None => Ok(()),
            BlockId::Pow(hash) => hash.fmt(f),
            BlockId::Bft(hash) => hash.fmt(f),
        }
    }
}

/// No PoW block: the parent of genesis, or a block that points at no TFC.
pub const NO_POW: BlockHash = BlockHash([0; 32]);
/// No TFC: the parent of BFT genesis, or a PoW block that points at none.
pub const NO_BFT: TFCHash = TFCHash([0; 32]);
