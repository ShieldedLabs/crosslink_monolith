#![allow(warnings)]

use std::{collections::HashMap, hash::Hash, sync::Mutex};

use chrono::{DateTime, Utc};
use wallet::BlockHeight;
use wallet::bft::{TFCHash, BftHeight, BftHeight64, BlockHeight64, PubKeyID};
use wallet::BlockHash;
// use twox_hash::XxHash3_64;
use crate::{keys::*, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};

use super::*;

pub static REQUESTS_TO_ZEBRA: Mutex<Option<std::sync::mpsc::Receiver<RequestToZebra>>> = Mutex::new(None);
pub static RESPONSES_FROM_ZEBRA: Mutex<Option<std::sync::mpsc::SyncSender<ResponseFromZebra>>> = Mutex::new(None);

pub struct RequestToZebra {
    pub want_to_inspect_block: BlockId,
    pub bft_ack_height: u64,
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
            bft_ack_height: 0,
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

#[derive(Clone, Debug, Default)]
pub enum BlockInspection {
    #[default]
    None,
    Pow(PowBlockInspection),
    Bft(TFCInspection),
}

#[derive(Clone, Debug)]
pub struct PowBlockInspection {
    pub hash: BlockHash,
    pub height: Option<u64>,
    pub parent_hash: BlockHash,
    pub time: i64,
    pub fat_pointer: String,
    pub transactions: Vec<TxInspection>,
    /// Canonical zcash serialization of the whole block, hex-encoded, for feeding
    /// the block to other tools from the inspector's copy button.
    pub serialized_hex: String,
}

#[derive(Clone, Debug)]
pub struct TFCInspection {
    pub hash: TFCHash,
    pub version: u32,
    pub height: BftHeight,
    pub previous_hash: TFCHash,
    pub finalization_candidate_height: u32,
    pub do_not_include_until_bc_height: BlockHeight64,
    pub slashforks: Vec<SlashForkInspection>,
    pub pow_headers: Vec<BftPowHeaderInspection>,
}

#[derive(Clone, Debug)]
pub struct SlashForkInspection {
    pub pow_activation_height: BlockHeight64,
    pub bft_certificate_height: BftHeight64,
    pub terminated_finalizers: Vec<PubKeyID>,
}

#[derive(Clone, Debug)]
pub struct BftPowHeaderInspection {
    pub height: u32,
    pub hash: BlockHash,
}

#[derive(Clone, Debug)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeSync {
    pub our_tip_height: u64,
    pub target: SyncTarget,
    /// Set while a peer has proved a chain with clearly more work than ours that splits from ours
    /// at this height or below, deeper than the node rolls back: under the reorg limit or under
    /// finality, whichever is higher. Compare it with `bc_finalized_tip_height` to tell which.
    pub heavier_fork_below: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

pub struct ResponseFromZebra {
    pub bc_tip_height: u64,
    pub bc_finalized_tip_height: u64,
    pub bft_tip_height: u64,
    pub bc_blocks: Vec<BcBlock>,
    pub bc_attested: Vec<(BlockHash, BlockHash, u64)>, // blocks peers claim that we haven't seen: (hash, claimed parent hash, claimed height)
    pub tfcs: Vec<TFC>,
    pub what_block_it_is: BlockId,
    pub block_inspection: BlockInspection,
    pub start_bc_height: u64,

    pub ironwood_pool_balance: i64,
    pub staking_bonded_pool_balance: i64,
    pub staking_unbonded_pool_balance: i64,
    /// Every finalizer's unconverted commission, (finalizer key, zatoshis), sorted by key.
    pub finalizer_banks: Vec<(wallet::PubKeyID, u64)>,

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
    pub bc_tip_roster: Vec<wallet::WalletRosterMember>,
    /// Public keys that signed the fat pointer the PoW tip block carries, in block order.
    pub bc_tip_signers: Vec<PubKeyID>,

    pub bft_recency: wallet::TFLRecencyStatus,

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
            staking_bonded_pool_balance: 0,
            staking_unbonded_pool_balance: 0,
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
            bft_recency: wallet::TFLRecencyStatus::default(),
            blacklisted_finalizers: Vec::new(),
            reset_blocks: false,
            view_mode: false,
        }
    }
}

/// Best knowledge we have of a PoW block, ordered so merging is a `max`.
/// HeaderSeen implies BFT attestation: TFCs are currently our only source
/// of headers without bodies; split the variant if headers ever arrive alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum BcKnowledge {
    PeerAttested, // hash + claimed height announced by a peer; nothing else known
    HeaderSeen,   // full header known (from a TFC): parent/time/work are real; txs/size unknown
    FullBlock,    // we hold the block
}

#[derive(Clone, Copy, PartialEq, Eq)] // , Serialize, Deserialize)]
pub struct BcBlock {
    pub this_hash: BlockHash,
    pub parent_hash: BlockHash,
    pub this_height: u64,
    pub txs_n: usize,
    pub is_best_chain: bool,
    pub is_finalized: bool,
    pub knowledge: BcKnowledge,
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
struct OnScreenBc {
    x: f32,
    y: f32,
    roundness: f32,
    darkness: f32,
    alpha: f32,
    bft_arrow_alpha: f32,
    finalized_alpha: f32,

    t_x: f32,
    t_y: f32,
    t_roundness: f32,
    t_darkness: f32,
    t_alpha: f32,
    t_bft_arrow_alpha: f32,
    t_finalized_alpha: f32,
    last_attested: Instant, // latest time peers attested this block; drives the stale-claim fade (PeerAttested only)
    block: BcBlock,
}
impl Default for OnScreenBc {
    fn default() -> Self {
        OnScreenBc {
            x: 0.0,
            y: 0.0,
            roundness: 1.0,
            darkness: 0.0,
            alpha: 1.0,
            bft_arrow_alpha: 1.0,
            finalized_alpha: 0.0,
            t_x: 0.0,
            t_y: 0.0,
            t_roundness: 1.0,
            t_darkness: 0.0,
            t_alpha: 1.0,
            t_bft_arrow_alpha: 1.0,
            t_finalized_alpha: 0.0,
            last_attested: Instant::now(),
            block: BcBlock::default(),
        }
    }
}

/// A PoW header carried inside a TFC (a confirmation header above the
/// finalization candidate). Real header data: lets the GUI show blocks it has
/// never received the body of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProvingHeader {
    pub hash: BlockHash,
    pub parent_hash: BlockHash,
    pub utc: i64,
    pub work: u64,
}

// use serde::{Serialize, Deserialize};
#[derive(Clone, PartialEq, Eq)] // , Serialize, Deserialize)]
pub struct TFC {
    pub this_hash: TFCHash,
    pub parent_hash: TFCHash,
    pub this_height: u64,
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
struct OnScreenBft {
    x: f32,
    y: f32,
    roundness: f32,
    darkness: f32,
    alpha: f32,

    t_x: f32,
    t_y: f32,
    t_roundness: f32,
    t_darkness: f32,
    t_alpha: f32,
    block: TFC,
}
impl Default for OnScreenBft {
    fn default() -> Self {
        OnScreenBft {
            x: 0.0,
            y: 0.0,
            roundness: 1.0,
            darkness: 0.0,
            alpha: 1.0,
            t_x: 0.0,
            t_y: 0.0,
            t_roundness: 1.0,
            t_darkness: 0.0,
            t_alpha: 1.0,
            block: TFC::default(),
        }
    }
}

const COLOR_BC:     u32 = 0x82ccc0;
const COLOR_NBC:    u32 = 0x808080;
const COLOR_BFT:    u32 = 0xdc4c4f;
const COLOR_ACCENT: u32 = 0x121212;
const COLOR_BRIGHT: u32 = 0xffffff;

// stale-claim fade: a PeerAttested block holds full claim alpha for FRESH_SECS after
// its last attestation, then fades to a greyed-out floor over FADE_SECS
const PEER_ATTEST_FRESH_SECS: f32 = 10.0;
const PEER_ATTEST_FADE_SECS:  f32 = 20.0;
const PEER_ATTEST_ALPHA_FRESH: f32 = 0.15;
const PEER_ATTEST_ALPHA_STALE: f32 = 0.04;

const COLOR_BC_LINK:    u32 = 0x4e7b73;
const COLOR_BFT_LINK:   u32 = 0x9a2d37;
const COLOR_CROSS_LINK: u32 = 0x4e7b73;
const COLOR_NBC_LINK:   u32 = 0x4f4f4f;

pub struct VizState {
    pub camera_x: f32,
    pub camera_y: f32,
    pub zoom: f32,
    /// Camera eases toward the PoW tip every frame. Any manual camera movement
    /// (pan, world scroll, minimap scrub, jump, click-to-recenter) switches it off.
    pub follow_tip: bool,
    /// Freeze ingestion from zebra so a moving chain can be inspected. The sync
    /// channel back-pressures harmlessly while set.
    pub pause_incoming: bool,
    pub bft_paused: bool,
    /// Path the user asked zebra to load a test-format file from; sent once, then cleared.
    pub load_instrs_path_pending: String,
    /// Path the user asked zebra to serialize its chains to; sent once, then cleared.
    pub serialize_instrs_path_pending: String,
    /// Path the user asked to view without the node accepting it; sent once, then cleared.
    pub view_instrs_path_pending: String,
    /// The user asked to leave view mode; sent once, then cleared.
    pub view_exit_pending: bool,
    /// The picture on screen came from a .zeccltf file, not from the node.
    pub view_mode: bool,
    pub instr_strings: Vec<String>,
    pub instr_done_n: usize,
    pub instr_failed: Vec<(usize, String)>,
    pub on_screen_bcs: HashMap<BlockHash, OnScreenBc, ahash::RandomState>,
    pub on_screen_bfts: HashMap<TFCHash, OnScreenBft, ahash::RandomState>,
    pub did_initial_tip_jump: bool, // "reset view" to the tip once, as soon as the first blocks load
    pub bc_best_heights: std::collections::HashSet<u64>, // heights with a best-chain full block on screen: the loaded-coverage set that camera paging fills in; coverage may be any number of disjoint islands
    pub bc_wanted_page_end: u64, // jump target: ask for the page of best-chain blocks ending at this height until it arrives; 0 = none
    pub bft_wanted_jump: u64, // PoS jump target: page in this BFT height's era and move the camera there once the block can hang from its candidate; u64::MAX = none
    pub bft_loaded_heights: std::collections::HashSet<u64>, // BFT heights with a block on screen (mirror of on_screen_bfts; never evicted, like it)
    pub bft_wanted_fill: u64, // BFT height being fetched because a visible PoW block is pointed at by it but it isn't loaded; recomputed every quiescent frame; u64::MAX = none
    pub send_to_zebra: std::sync::mpsc::SyncSender<RequestToZebra>,
    pub receive_from_zebra: std::sync::mpsc::Receiver<ResponseFromZebra>,

    // TODO: move to lightwallet_server
    pub bft_recency_status: wallet::TFLRecencyStatus,
    /// 32-byte ids of terminated finalizers (the rolling blacklist), used by the
    /// right-hand pane to move them to the bottom with a cancel (X) icon.
    pub terminated_finalizer_ids: std::collections::HashSet<wallet::PubKeyID>,

    pub time_since_last_animation: std::time::Instant,

    pub bc_tip_y: f32,

    pub bc_tip_height: u64,
    pub bc_finalized_tip_height: u64,
    pub bft_tip_height: u64,
    pub ui_hovered_height: Option<BlockHeight>,

    pub last_frame_hovered_hash: BlockId,

    pub inspecting_block_hash: BlockId,
    pub block_inspection: Option<BlockInspection>,

    pub should_reset_clay_text_cache: bool,

    pub inspecting_block_screen_x: f32,
    pub inspecting_block_screen_y: f32,

    pub bft_ack_height: u64,
    pub bc_ack_height: u64,

    pub ironwood_pool_balance: i64,
    pub staking_bonded_pool_balance: i64,
    pub staking_unbonded_pool_balance: i64,
    pub finalizer_banks: Vec<(wallet::PubKeyID, u64)>,

    pub peer_strings: Vec<String>,
    pub pow_peer_count: usize,
    pub node_sync: NodeSync,
    /// Our tip height when the node last started to sync, where its progress line starts.
    pub sync_from: u64,
    pub mempool_tx_strings: Vec<String>,
    pub pos_tip_signers: Vec<PubKeyID>,
    /// Validator set at the current PoW tip. Not the BFT roster.
    pub bc_tip_roster: Vec<wallet::WalletRosterMember>,
    /// Public keys that signed the fat pointer the PoW tip block carries.
    pub bc_tip_signers: Vec<PubKeyID>,

    /// The PoW and PoS height strips' frames, as the last layout placed them.
    pub height_strip_frames: [Option<(f32, f32, f32, f32)>; 2],
    pub map_origin_y: f32,
    pub map_screen_unit: f32,
}

impl VizState {
    pub fn pos_at_height(&self, height: BlockHeight) -> (f32, f32, bool) {
        if height.is_in_block() {
            (0.0, y_for_height(height.0 as f32), true) // @todo: should handle sidechain x-axis, maybe this should take a hash instead
        } else {
            (0.0, 0.0, false)
        }
    }

    fn camera_y_for_bft_hash(&self, mut bft_hash: TFCHash) -> Option<f32> {
        for _ in 0usize..65536 {
            let bft = self.on_screen_bfts.get(&bft_hash)?;
            if let Some(bc) = self.on_screen_bcs.get(&bft.block.points_at_bc_block) {
                return Some(bc.t_y - BLOCK_SPACING / 2.0);
            }
            if bft.block.parent_hash == NO_BFT {
                return None;
            }
            bft_hash = bft.block.parent_hash;
        }
        None
    }

    pub fn goto_pow_height(&mut self, h: u64) {
        self.follow_tip = false;
        self.camera_y = y_for_height(h as f32);
        self.zoom = 2.0;
        // An explicit jump supersedes the startup camera placement.
        self.did_initial_tip_jump = true;
        // The camera can point anywhere; the page holding the target is asked for
        // until it arrives (or the chain turns out not to reach it). A page is named
        // by the height it ends at, and the page ending at 1 includes genesis.
        if !self.bc_best_heights.contains(&h) {
            self.bc_wanted_page_end = h.max(1);
        }
    }

    pub fn goto_pos_height(&mut self, h: u64) -> bool {
        let Some(bft) = self
            .on_screen_bfts
            .values()
            .find(|b| b.block.this_height == h)
        else {
            return false;
        };
        let Some(cy) = self.camera_y_for_bft_hash(bft.block.this_hash) else {
            return false;
        };
        // self.camera_x = 5.0;
        self.follow_tip = false;
        self.camera_y = cy;
        // An explicit jump supersedes the startup camera placement.
        self.did_initial_tip_jump = true;
        true
    }

    /// Jump to a BFT height, paging its era in first if it isn't loaded.
    pub fn request_pos_height(&mut self, h: u64) {
        self.bft_wanted_jump = if self.goto_pos_height(h) { u64::MAX } else { h };
    }

    pub fn inspecting_block_is_bft(&self) -> bool {
        matches!(self.inspecting_block_hash, BlockId::Bft(hash) if self.on_screen_bfts.contains_key(&hash))
    }

    fn nearest_bft_height_to_camera_y(&self, camera_y: f32) -> u64 {
        let (fallback, _) = bft_minimap_height_span(self);
        let mut best: Option<(f32, u64)> = None;
        for bft in self.on_screen_bfts.values() {
            let y_ref = self
                .camera_y_for_bft_hash(bft.block.this_hash)
                .unwrap_or(bft.t_y);
            let d = (y_ref - camera_y).abs();
            best = Some(match best {
                None => (d, bft.block.this_height),
                Some((bd, bh)) if d < bd => (d, bft.block.this_height),
                Some(prev) => prev,
            });
        }
        best.map(|(_, h)| h).unwrap_or(fallback)
    }
}

pub fn bc_at_h(state: &VizState, height: u64) -> BlockHash {
    for pow in &state.on_screen_bcs {
        if pow.1.block.is_best_chain && pow.1.block.this_height == height {
            return pow.1.block.this_hash;
        }
    }
    NO_POW
}

// TODO(perf): can have a few ancestor backlinks that double in distance for O(log(n))
pub fn viz_block_lca(state: &VizState, bc_hash_0: BlockHash, bc_hash_1: BlockHash) -> Vec<BlockHash> {
    let Some(mut bc0) = state.on_screen_bcs.get(&bc_hash_0) else {
        return Vec::new()
    };
    let Some(mut bc1) = state.on_screen_bcs.get(&bc_hash_1) else {
        return Vec::new()
    };

    let mut res = Vec::new();
    loop {
        match bc0.block.this_height.cmp(&bc1.block.this_height) {
            std::cmp::Ordering::Less => {
                bc1 = match state.on_screen_bcs.get(&bc1.block.parent_hash) {
                    Some(v) => v,
                    None => return Vec::new(),
                };
                if res.len() == 0 || res.last().unwrap() != &bc1.block.this_hash {
                    res.push(bc1.block.this_hash);
                }
            },
            std::cmp::Ordering::Greater => {
                bc0 = match state.on_screen_bcs.get(&bc0.block.parent_hash) {
                    Some(v) => v,
                    None => return Vec::new(),
                };
                if res.len() == 0 || res.last().unwrap() != &bc0.block.this_hash {
                    res.push(bc0.block.this_hash);
                }
            },
            std::cmp::Ordering::Equal => {
                if bc0.block.this_hash == bc1.block.this_hash {
                    return res;
                }

                bc0 = match state.on_screen_bcs.get(&bc0.block.parent_hash) {
                    Some(v) => v,
                    None => return Vec::new(),
                };
                bc1 = match state.on_screen_bcs.get(&bc1.block.parent_hash) {
                    Some(v) => v,
                    None => return Vec::new(),
                };
                if res.len() == 0 || res.last().unwrap() != &bc0.block.this_hash {
                    res.push(bc0.block.this_hash);
                }
                if res.len() == 0 || res.last().unwrap() != &bc1.block.this_hash {
                    res.push(bc1.block.this_hash);
                }
            },
        }
    }
}

pub fn apply_viz_op(state: &VizState, block: BlockId, op: InteractiveVizOp) -> Vec<BlockId> {
    let bc = match block { BlockId::Pow(hash) => state.on_screen_bcs.get(&hash), _ => None };
    let bft = match block { BlockId::Bft(hash) => state.on_screen_bfts.get(&hash), _ => None };

    let mut res = Vec::new();

    if op.valid_for_bc() && bc.is_none() {
        // println!("no on-screen PoW block found for hash {block}");
        return res;
    }

    if op.valid_for_bft() && bft.is_none() {
        // println!("no on-screen TFC found for hash {block}");
        return Vec::new();
    }

    // A copy of `bc_confirmation_depth_sigma` that has to change with it.
    const TMP_SIGMA: u64 = 3;
    match op {
        InteractiveVizOp::None => {},

        InteractiveVizOp::LF => {
            res.push(BlockId::Bft(bc.unwrap().block.points_at_tfc));
            res.extend(apply_viz_op(state, res[0], InteractiveVizOp::bft_last_final));
        }
        InteractiveVizOp::candidate => {
            let lf = apply_viz_op(state, block, InteractiveVizOp::LF);
            if lf.len() == 0 {
                return Vec::new();
            }

            let snap = apply_viz_op(state, *lf.last().unwrap(), InteractiveVizOp::snapshot);
            if snap.len() == 0 {
                return Vec::new();
            }

            let sigma_block = bc_at_h(state, state.bc_tip_height.saturating_sub(TMP_SIGMA));

            let BlockId::Pow(snap_pow) = snap[0] else {
                return Vec::new();
            };
            let lca = viz_block_lca(state, snap_pow, sigma_block);
            if lca.len() == 0 {
                return Vec::new();
            }

            res.extend(lf);
            res.extend(snap);
            res.extend(lca.into_iter().map(BlockId::Pow));
        },

        InteractiveVizOp::tip => {
            res.push(BlockId::Pow(bft.unwrap().block.proving_blocks.last().map(|ph| ph.hash).unwrap_or(NO_POW)));
        }

        InteractiveVizOp::bft_last_final => res.push(BlockId::Bft(bft.unwrap().block.parent_hash)),
        InteractiveVizOp::origbft_last_final => todo!(),
        InteractiveVizOp::snapshot => {
            // `snapshot(B) := parent(B.headers_bc[0])`, which is the block the TFC points at.
            res.push(BlockId::Pow(bft.unwrap().block.points_at_bc_block));
        },
    }

    res
}


/// The made-up chain a run without a node starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FakeChain {
    None,
    /// Nine blocks from height 0, final up to 4.
    Short,
    /// The same nine blocks from height `FAKE_STALL_BASE`, with finality stuck
    /// `FAKE_STALL_LAG` blocks below them.
    Stalled,
    /// The stalled chain, with a heavier fork seen below the reorg limit but above finality.
    StalledForked,
    /// The same nine blocks from height `FAKE_SYNC_BASE`, final up to four above it, on a node
    /// that syncs toward `FAKE_SYNC_TARGET`, which a peer proved.
    SyncingProven,
    /// The same, with the target only claimed, and a heavier fork seen below the chain.
    SyncingClaimed,
    /// The short chain, at its tip, with a heavier fork seen below it.
    Forked,
}

/// A staking-day start, so the stalled chain's tip is in a staking day as the short one's is.
pub const FAKE_STALL_BASE: u64 = 3 * 10_368;
pub const FAKE_STALL_LAG: u64 = 4_000;
pub const FAKE_SYNC_BASE: u64 = 160_000;
pub const FAKE_SYNC_TARGET: u64 = 262_880;

pub fn viz_gui_init(fake_chain: FakeChain, same_every_run: bool) -> VizState {
    let fake_data = fake_chain != FakeChain::None;
    let fake_base = match fake_chain {
        FakeChain::Stalled | FakeChain::StalledForked => FAKE_STALL_BASE,
        FakeChain::SyncingProven | FakeChain::SyncingClaimed => FAKE_SYNC_BASE,
        _ => 0,
    };
    // Blocks are drawn in the maps' own order, so a run that must repeat exactly needs fixed keys.
    // A node keeps random ones: peers pick the hashes they announce.
    let block_hasher = if same_every_run { ahash::RandomState::with_seeds(1, 2, 3, 4) } else { ahash::RandomState::new() };
    let (me_send, zebra_receive) = std::sync::mpsc::sync_channel(128);
    let (zebra_send, me_receive) = std::sync::mpsc::sync_channel(128);

    *REQUESTS_TO_ZEBRA.lock().unwrap() = Some(zebra_receive);
    *RESPONSES_FROM_ZEBRA.lock().unwrap() = Some(zebra_send);

    let mut viz_state = VizState {
        camera_x: 0.0,
        camera_y: 0.0,
        zoom: 0.0,
        follow_tip: false,
        pause_incoming: false,
        bft_paused: false,
        load_instrs_path_pending: String::new(),
        serialize_instrs_path_pending: String::new(),
        view_instrs_path_pending: String::new(),
        view_exit_pending: false,
        view_mode: false,
        instr_strings: Vec::new(),
        instr_done_n: 0,
        instr_failed: Vec::new(),
        on_screen_bcs: HashMap::with_hasher(block_hasher.clone()),
        on_screen_bfts: HashMap::with_hasher(block_hasher),
        did_initial_tip_jump: false,
        bc_best_heights: std::collections::HashSet::new(),
        bc_wanted_page_end: 0,
        bft_wanted_jump: u64::MAX,
        bft_loaded_heights: std::collections::HashSet::new(),
        bft_wanted_fill: u64::MAX,
        send_to_zebra: me_send,
        receive_from_zebra: me_receive,
        bc_tip_height: 0,
        bc_finalized_tip_height: 0,
        bft_tip_height: 0,
        ui_hovered_height: None,

        bc_tip_y: 0.0,

        last_frame_hovered_hash: BlockId::None,

        inspecting_block_hash: BlockId::None,
        block_inspection: None,
        should_reset_clay_text_cache: false,

        inspecting_block_screen_x: 0.0,
        inspecting_block_screen_y: 0.0,

        time_since_last_animation: Instant::now(),

        bft_recency_status: wallet::TFLRecencyStatus::default(),
        terminated_finalizer_ids: std::collections::HashSet::new(),

        bft_ack_height: 0,
        bc_ack_height: 0,

        ironwood_pool_balance: 0,
        staking_bonded_pool_balance: 0,
        staking_unbonded_pool_balance: 0,
        finalizer_banks: Vec::new(),
        peer_strings: Vec::new(),
        pow_peer_count: 0,
        node_sync: NodeSync::default(),
        sync_from: 0,
        mempool_tx_strings: Vec::new(),
        pos_tip_signers: Vec::new(),
        bc_tip_roster: Vec::new(),
        bc_tip_signers: Vec::new(),
        height_strip_frames: [None; 2],
        map_origin_y: 0.0,
        map_screen_unit: 1.0,
    };

    if fake_data {
        // TODO: pull from binary test data
        let mut make_bc = |seq: &mut u64, parent_hash: BlockHash, points_at_tfc: TFCHash, txs_n: usize, is_best_chain: bool, is_finalized: bool| -> BlockHash {
            let this_height = if let Some(parent) = viz_state.on_screen_bcs.get(&parent_hash) {
                parent.block.this_height+1
            } else {
                fake_base
            };
            let is_finalized = is_finalized && !matches!(fake_chain, FakeChain::Stalled | FakeChain::StalledForked);

            if is_best_chain {
                viz_state.bc_tip_height = viz_state.bc_tip_height.max(this_height);
                if is_finalized {
                    viz_state.bc_finalized_tip_height = viz_state.bc_finalized_tip_height.max(this_height);
                }
            }

            *seq += 1;
            let this_hash = BlockHash(mock_hash_bytes(*seq));
            let block = OnScreenBc { block: BcBlock { this_hash, parent_hash, this_height, txs_n, is_best_chain, is_finalized, knowledge: BcKnowledge::FullBlock, points_at_tfc, pointed_at_by_bft_height: u64::MAX, work:1234, utc:0, serialized_size: 0, is_slashfork_activation: false }, ..Default::default() };
            viz_state.on_screen_bcs.insert(block.block.this_hash, block);
            this_hash
        };

        let mut bft_parent_hash = NO_BFT;
        let mut make_bft = |seq: &mut u64, points_at_bc_block: BlockHash| -> TFCHash {
            *seq += 1;
            let this_height = viz_state.on_screen_bfts.len() as u64;
            viz_state.bft_tip_height = this_height;

            let this_hash = TFCHash(mock_hash_bytes(*seq));
            let block = OnScreenBft { block: TFC { this_hash, parent_hash: bft_parent_hash, this_height, points_at_bc_block, points_at_bc_height: 0, proving_blocks: vec![], next_block_is_slashfork: false }, ..Default::default() };
            viz_state.on_screen_bfts.insert(block.block.this_hash, block);

            bft_parent_hash = this_hash;
            this_hash
        };

        let seq = &mut 0u64;


        let bc_0  = make_bc(seq, NO_POW, NO_BFT, 1, /*bc*/true, /*final*/true);
        let bft0  = make_bft(seq, bc_0);
        let bc_1  = make_bc(seq, bc_0,  bft0,    6, /*bc*/true,  /*final*/true);
        let bc_2  = make_bc(seq, bc_1,  bft0,    2, /*bc*/true,  /*final*/true);
        let bc_1a = make_bc(seq, bc_0,  bft0, 4256, /*bc*/false, /*final*/false);
        let bc_2a = make_bc(seq, bc_1,  bft0,   16, /*bc*/false, /*final*/false);
        let bc_2b = make_bc(seq, bc_1a, bft0,   15, /*bc*/false, /*final*/false);
        let bc_3b = make_bc(seq, bc_2b, bft0,    3, /*bc*/false, /*final*/false);

        let bft1  = make_bft(seq, bc_1);
        let bft2  = make_bft(seq, bc_2);

        let bc_3  = make_bc(seq, bc_2,  bft2,    3, /*bc*/true, /*final*/true);
        let bc_4  = make_bc(seq, bc_3,  bft2,    3, /*bc*/true, /*final*/true);
        let bc_5  = make_bc(seq, bc_4,  bft2,   18, /*bc*/true, /*final*/false);
        let bft3  = make_bft(seq, bc_4);

        let bc_6  = make_bc(seq, bc_5,  bft3,    5, /*bc*/true, /*final*/false);
        let bc_7  = make_bc(seq, bc_6,  bft3,    5, /*bc*/true, /*final*/false);
        let bc_8  = make_bc(seq, bc_7,  bft3,    5, /*bc*/true, /*final*/false);
        let bc_8a = make_bc(seq, bc_7,  bft3,    5, /*bc*/false, /*final*/false);

        if matches!(fake_chain, FakeChain::Stalled | FakeChain::StalledForked) {
            viz_state.bc_finalized_tip_height = FAKE_STALL_BASE - FAKE_STALL_LAG;
        }
        viz_state.node_sync = NodeSync {
            our_tip_height: viz_state.bc_tip_height,
            target: match fake_chain {
                FakeChain::SyncingProven => SyncTarget::Proven { height: FAKE_SYNC_TARGET, proven_tip_height: FAKE_SYNC_TARGET - 99 },
                FakeChain::SyncingClaimed => SyncTarget::Claimed { height: FAKE_SYNC_TARGET, why: Unproven::Asking },
                _ => SyncTarget::AtTip,
            },
            heavier_fork_below: match fake_chain {
                FakeChain::SyncingClaimed => Some(FAKE_SYNC_BASE - 1_800),
                FakeChain::Forked => Some(3),
                FakeChain::StalledForked => Some(FAKE_STALL_BASE - 200),
                _ => None,
            },
        };
    }

    viz_state
}

pub fn viz_gui_anything_happened_at_all(viz_state: &mut VizState) -> bool {
    let mut anything_happened = false;

    if viz_state.time_since_last_animation.elapsed().as_secs_f32() > 0.333 {
        anything_happened = true;
        viz_state.time_since_last_animation = Instant::now();
    }

    // A page requested by an explicit Jump To (PoW or PoS) height, or by a BFT fill,
    // lands as a burst of many blocks at once; fly/fade-in animation reads fine for
    // one new tip block but as a synchronized slide/fade across a whole loaded page.
    // Spawn those already at their resting look; only genuine near-tip arrivals animate in.
    let is_bulk_jump = viz_state.bc_wanted_page_end != 0
        || viz_state.bft_wanted_jump != u64::MAX
        || viz_state.bft_wanted_fill != u64::MAX;

    let mut new_blocks_n = 0usize;
    while let Ok(message) = viz_state.receive_from_zebra.try_recv() {
        if viz_state.pause_incoming {
            // Block ingestion frozen; only serve inspection so clicked blocks still resolve.
            if message.what_block_it_is == viz_state.inspecting_block_hash
                && message.what_block_it_is != BlockId::None
            {
                anything_happened = true;
                viz_state.should_reset_clay_text_cache = true;
                viz_state.block_inspection = Some(message.block_inspection);
            }
            continue;
        }

        // The two picture sources -- the node's own chains and a .zeccltf file being
        // viewed -- describe unrelated chains, so switching between them starts from an
        // empty screen rather than merging the two by hash. The mode is on every message,
        // not just the first one after the switch, so a message dropped while paused
        // cannot lose the transition.
        if message.reset_blocks || message.view_mode != viz_state.view_mode {
            anything_happened = true;
            viz_state.on_screen_bcs.clear();
            viz_state.on_screen_bfts.clear();
            viz_state.bc_best_heights.clear();
            viz_state.bft_loaded_heights.clear();
            viz_state.bc_ack_height = 0;
            viz_state.bft_ack_height = 0;
            viz_state.bc_wanted_page_end = 0;
            viz_state.bft_wanted_jump = u64::MAX;
            viz_state.bft_wanted_fill = u64::MAX;
            viz_state.inspecting_block_hash = BlockId::None;
            viz_state.block_inspection = None;
            viz_state.did_initial_tip_jump = false;
        }
        viz_state.view_mode = message.view_mode;

        anything_happened |= viz_state.bc_tip_height != message.bc_tip_height;
        viz_state.bc_tip_height = message.bc_tip_height;

        anything_happened |= viz_state.bft_recency_status != message.bft_recency;
        viz_state.bft_recency_status = message.bft_recency;

        let new_terminated: std::collections::HashSet<wallet::PubKeyID> =
            message.blacklisted_finalizers.iter().copied().collect();
        anything_happened |= viz_state.terminated_finalizer_ids != new_terminated;
        viz_state.terminated_finalizer_ids = new_terminated;

        anything_happened |= viz_state.bft_tip_height != message.bft_tip_height;
        viz_state.bft_tip_height = message.bft_tip_height;

        anything_happened |= viz_state.bc_finalized_tip_height != message.bc_finalized_tip_height;
        viz_state.bc_finalized_tip_height = message.bc_finalized_tip_height;

        viz_state.peer_strings = message.peer_strings;

        anything_happened |= viz_state.pow_peer_count != message.pow_peer_count;
        viz_state.pow_peer_count = message.pow_peer_count;

        if viz_state.node_sync.target.height().is_none() && message.node_sync.target.height().is_some() {
            viz_state.sync_from = message.node_sync.our_tip_height;
        }
        anything_happened |= viz_state.node_sync != message.node_sync;
        viz_state.node_sync = message.node_sync;

        anything_happened |= viz_state.mempool_tx_strings != message.mempool_tx_strings;
        viz_state.mempool_tx_strings = message.mempool_tx_strings;

        anything_happened |= viz_state.pos_tip_signers != message.pos_tip_signers;
        viz_state.pos_tip_signers = message.pos_tip_signers;

        anything_happened |= viz_state.bc_tip_roster != message.bc_tip_roster;
        viz_state.bc_tip_roster = message.bc_tip_roster;
        anything_happened |= viz_state.bc_tip_signers != message.bc_tip_signers;
        viz_state.bc_tip_signers = message.bc_tip_signers;

        anything_happened |= viz_state.instr_strings != message.instr_strings;
        viz_state.instr_strings = message.instr_strings;
        anything_happened |= viz_state.instr_done_n != message.instr_done_n;
        viz_state.instr_done_n = message.instr_done_n;
        anything_happened |= viz_state.instr_failed != message.instr_failed;
        viz_state.instr_failed = message.instr_failed;

        viz_state.ironwood_pool_balance = message.ironwood_pool_balance;
        viz_state.staking_bonded_pool_balance = message.staking_bonded_pool_balance;
        viz_state.staking_unbonded_pool_balance = message.staking_unbonded_pool_balance;
        viz_state.finalizer_banks = message.finalizer_banks.clone();

        // At each height this message ACTUALLY served a best-chain block for, the
        // message is authoritative: an on-screen block there is best iff the message
        // says so, which lets reorged-out blocks (re-served at the same heights under
        // new hashes) go gray instead of staying red forever. Membership is per
        // served HEIGHT, not the min..max span: one response can carry the window
        // plus a backfill page with an un-served gap between them, and a span test
        // grays out every real best-chain block in that gap (and previously loaded
        // pages). Heights the message did not serve keep their flags.
        let mut served_best_hashes: std::collections::HashSet<BlockHash> = std::collections::HashSet::new();
        let mut served_heights: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for bc in &message.bc_blocks {
            if bc.is_best_chain {
                served_best_hashes.insert(bc.this_hash);
                served_heights.insert(bc.this_height);
            }
        }
        if !served_heights.is_empty() {
            for on_screen in viz_state.on_screen_bcs.values_mut() {
                if served_heights.contains(&on_screen.block.this_height)
                    && !served_best_hashes.contains(&on_screen.block.this_hash) {
                    on_screen.block.is_best_chain = false;
                }
            }
        }

        if message.what_block_it_is == viz_state.inspecting_block_hash {
            viz_state.should_reset_clay_text_cache = true;
            viz_state.block_inspection = Some(message.block_inspection);
        }

        let zoom = ZOOM_FACTOR.powf(viz_state.zoom);
        // origin
        let screen_unit = SCREEN_UNIT_CONST * zoom;
        let spawn_y = viz_state.camera_y - 7000.0 / screen_unit;

        for bc in &message.bc_blocks {
            if let Some(r) = viz_state.on_screen_bcs.get_mut(&bc.this_hash) {
                let updated_block = if bc.knowledge > r.block.knowledge {
                    // strictly better knowledge: the incoming record's structural fields
                    // (parent, height, time, work, ...) supersede the old guesses/claims
                    // outright; only monotone display flags carry over
                    BcBlock {
                        is_best_chain:          r.block.is_best_chain          || bc.is_best_chain,
                        is_finalized:           r.block.is_finalized           || bc.is_finalized,
                        is_slashfork_activation: r.block.is_slashfork_activation || bc.is_slashfork_activation,
                        pointed_at_by_bft_height: if bc.pointed_at_by_bft_height != u64::MAX {
                            bc.pointed_at_by_bft_height
                        } else {
                            r.block.pointed_at_by_bft_height
                        },
                        ..*bc
                    }
                } else {
                    // equal (or worse) knowledge: merge field-wise to minimize info-loss
                    BcBlock {
                        // old-wins
                        this_hash:   r.block.this_hash,
                        parent_hash: r.block.parent_hash,
                        knowledge:   r.block.knowledge,

                        // OR-merging
                        is_best_chain:          r.block.is_best_chain          || bc.is_best_chain,
                        is_finalized:           r.block.is_finalized           || bc.is_finalized,
                        is_slashfork_activation: r.block.is_slashfork_activation || bc.is_slashfork_activation,

                        // max-merging (mostly avoiding 0s)
                        this_height:     bc.this_height.max(r.block.this_height),
                        txs_n:           bc.txs_n.max(r.block.txs_n),
                        work:            bc.work.max(r.block.work),
                        utc:             bc.utc.max(r.block.utc),
                        serialized_size: bc.serialized_size.max(r.block.serialized_size),

                        points_at_tfc: if bc.points_at_tfc != NO_BFT {
                            bc.points_at_tfc
                        } else {
                            r.block.points_at_tfc
                        },
                        pointed_at_by_bft_height: if bc.pointed_at_by_bft_height != u64::MAX {
                            bc.pointed_at_by_bft_height
                        } else {
                            r.block.pointed_at_by_bft_height
                        },
                    }
                };

                anything_happened |= r.block != updated_block;
                r.block = updated_block;
                if r.block.is_best_chain {
                    viz_state.bc_best_heights.insert(r.block.this_height);
                }
            } else {
                anything_happened |= true;
                new_blocks_n += 1;
                if bc.is_best_chain {
                    viz_state.bc_best_heights.insert(bc.this_height);
                }
                // spawn at the target height (fade in only): a fly-in from spawn_y is fine
                // for a few tip blocks, but bulk arrivals (pages, BFT catch-up bursts) streaking
                // across the whole chain read as screen-wide flashing
                let (x0, alpha0, finalized_alpha0) = if is_bulk_jump {
                    (-5.0, 1.0, if bc.is_finalized { 1.0 } else { 0.0 })
                } else {
                    (0.0, 0.0, 0.0)
                };
                viz_state.on_screen_bcs.insert(bc.this_hash, OnScreenBc { x: x0, y: y_for_height(bc.this_height as f32), block: *bc, alpha: alpha0, finalized_alpha: finalized_alpha0, ..Default::default() });
            }
        }
        for (hash, claimed_parent, claimed_height) in &message.bc_attested {
            if let Some(existing) = viz_state.on_screen_bcs.get_mut(hash) {
                // any real knowledge beats a peer claim; the re-attestation still counts
                // as fresh (only read while knowledge == PeerAttested)
                existing.last_attested = Instant::now();
                continue;
            }
            anything_happened |= true;
            let (x0, alpha0) = if is_bulk_jump { (-5.0, 1.0) } else { (0.0, 0.0) };
            viz_state.on_screen_bcs.insert(*hash, OnScreenBc { x: x0, y: y_for_height(*claimed_height as f32), alpha: alpha0, block: BcBlock {
                this_hash: *hash,
                parent_hash: *claimed_parent, // links up if we know (or learn) the parent
                this_height: *claimed_height,
                txs_n: 0,
                is_best_chain: false,
                is_finalized: false,
                knowledge: BcKnowledge::PeerAttested,
                points_at_tfc: NO_BFT,
                pointed_at_by_bft_height: u64::MAX,
                work: 0,
                utc: 0,
                serialized_size: 0,
                is_slashfork_activation: false,
            }, ..Default::default() });
        }

        for bft in message.tfcs {
            let mut missing = true;
            if let Some(bc) = viz_state.on_screen_bcs.get_mut(&bft.points_at_bc_block) {
                missing = false;
                // Only heights we know first-hand move the ack. A peer's claimed height is
                // unvalidated, and the ack decides which blocks the node keeps serving.
                if bc.block.knowledge > BcKnowledge::PeerAttested {
                    viz_state.bc_ack_height = viz_state.bc_ack_height.max(bc.block.this_height);
                }

                // BFT proving headers are real header data for blocks we may never have
                // received the body of. Headers are deepest-first: proving_blocks[i] sits
                // i+1 above the snapshot this TFC points at.
                let snapshot_height = bc.block.this_height;
                for (i, ph) in bft.proving_blocks.iter().enumerate() {
                    let header_block = BcBlock {
                        this_hash: ph.hash,
                        parent_hash: ph.parent_hash,
                        txs_n: 0,
                        this_height: snapshot_height + 1 + i as u64,
                        is_best_chain: false,
                        is_finalized: false,
                        knowledge: BcKnowledge::HeaderSeen,
                        points_at_tfc: NO_BFT,
                        pointed_at_by_bft_height: u64::MAX,
                        work: ph.work,
                        utc: ph.utc,
                        serialized_size: 0,
                        is_slashfork_activation: false,
                    };
                    match viz_state.on_screen_bcs.get_mut(&ph.hash) {
                        Some(existing) if existing.block.knowledge < BcKnowledge::HeaderSeen => {
                            anything_happened |= true;
                            existing.block = header_block;
                        }
                        Some(_) => {} // full block already known; a header adds nothing
                        None => {
                            anything_happened |= true;
                            let (x0, alpha0) = if is_bulk_jump { (-5.0, 1.0) } else { (0.0, 0.0) };
                            viz_state.on_screen_bcs.insert(ph.hash, OnScreenBc { x: x0, y: y_for_height(header_block.this_height as f32), alpha: alpha0, block: header_block, ..Default::default() });
                        }
                    }
                }
            }
            if let Some(r) = viz_state.on_screen_bfts.get_mut(&bft.this_hash) {
                anything_happened |= r.block != bft;
                r.block = bft;
            } else {
                if missing == false { viz_state.bft_ack_height = viz_state.bft_ack_height.max(bft.this_height); }
                anything_happened |= true;
                new_blocks_n += 1;
                let bft_spawn_y = if bft.points_at_bc_height > 0 { y_for_height(bft.points_at_bc_height as f32) - BLOCK_SPACING / 2.0 } else { spawn_y };
                let (x0, alpha0) = if is_bulk_jump { (5.0, 1.0) } else { (0.0, 0.0) };
                viz_state.bft_loaded_heights.insert(bft.this_height);
                viz_state.on_screen_bfts.insert(bft.this_hash, OnScreenBft { x: x0, block: bft, alpha: alpha0, y: bft_spawn_y, ..Default::default() });
            }
        }
    }

    // Once per drain, pitched-up hover blip. Large batches are sync catch-up, not news.
    if new_blocks_n >= 1 && new_blocks_n < 8 {
        play_sound(SOUND_UI_HOVER, 0.4, 1.6);
    }

    // jump to the tip once, as soon as the first blocks have loaded ("reset view" on startup)
    if !viz_state.did_initial_tip_jump && viz_state.bc_tip_height > 0 && !viz_state.on_screen_bcs.is_empty() {
        viz_state.did_initial_tip_jump = true;
        viz_state.camera_x = 0.0;
        viz_state.camera_y = y_for_height(viz_state.bc_tip_height as f32);
    }

    // A PoW jump target stops being asked for once its page has landed, or once the
    // chain turns out not to reach it.
    if viz_state.bc_wanted_page_end != 0
        && (viz_state.bc_best_heights.contains(&viz_state.bc_wanted_page_end)
            || (viz_state.bc_tip_height > 0 && viz_state.bc_tip_height < viz_state.bc_wanted_page_end))
    {
        viz_state.bc_wanted_page_end = 0;
    }

    // A pending PoS jump completes as soon as the target TFC can hang from an
    // on-screen candidate; a BFT chain that turns out not to reach it gives up.
    if viz_state.bft_wanted_jump != u64::MAX {
        if viz_state.goto_pos_height(viz_state.bft_wanted_jump) {
            viz_state.bft_wanted_jump = u64::MAX;
        } else if viz_state.bft_tip_height > 0 && viz_state.bft_tip_height < viz_state.bft_wanted_jump {
            viz_state.bft_wanted_jump = u64::MAX;
        }
    }

    if anything_happened == false {
        // The height span the camera can see, shared by both fill rules below. Only
        // while zoomed in enough that block detail is the point: fully zoomed out the
        // whole chain is visible and these would page everything down to 0.
        let screen_unit = SCREEN_UNIT_CONST * ZOOM_FACTOR.powf(viz_state.zoom);
        let camera_h = height_for_y(viz_state.camera_y);
        let half_span_h = (1500.0 / screen_unit) / BLOCK_SPACING; // ~half a viewport's worth, in heights
        let visible_span = if half_span_h < 4096.0 && viz_state.bc_tip_height > 0 {
            let lo = ((camera_h - half_span_h) as i64).clamp(0, viz_state.bc_tip_height as i64) as u64;
            let hi = ((camera_h + half_span_h) as i64).clamp(0, viz_state.bc_tip_height as i64) as u64;
            Some((lo, hi))
        } else {
            None
        };

        let bc_want_below = if viz_state.bc_wanted_page_end != 0 {
            // A jump target: ask for the page ending at the wanted height, so it
            // arrives in one response however far below the tip it is. Re-asked every
            // quiescent frame until the height shows up, since a page anchored on a
            // tip that has since moved comes back empty.
            viz_state.bc_wanted_page_end + 1
        } else if let Some((lo, hi)) = visible_span {
            // Ask for the highest missing best-chain height the camera can see: pages
            // extend downward from the height they end at, so the highest missing
            // height pulls in the most visible coverage per response. This one rule
            // pages in everything the old contiguous-coverage model did (backfill
            // below the loaded floor) plus what it could not: seams between
            // separately-loaded islands and the landing zones of arbitrary jumps.
            let mut want_below = 0;
            let mut h = hi;
            loop {
                if !viz_state.bc_best_heights.contains(&h) {
                    want_below = h + 1;
                    break;
                }
                if h == lo { break; }
                h -= 1;
            }
            want_below
        } else {
            0
        };

        // BFT fill: each loaded PoW block can name the TFC whose finalization
        // candidate it is (pointed_at_by_bft_height). If the camera can see such a
        // block whose pointing TFC isn't loaded, ask for that BFT height — the
        // highest one, since the PoW page served around its candidate extends
        // downward, mirroring the PoW rule. This is what re-fetches BFT eras whose
        // page response missed them: TFCs are otherwise only served as extents
        // over the fat pointers of the PoW blocks in the same response, and a block
        // pointing near the top of a page is referenced only by PoW blocks above it.
        // A pending PoS jump owns the request field this fill shares.
        viz_state.bft_wanted_fill = u64::MAX;
        if viz_state.bft_wanted_jump == u64::MAX {
            if let Some((lo, hi)) = visible_span {
                let mut fill = u64::MAX;
                for on_screen in viz_state.on_screen_bcs.values() {
                    let b = &on_screen.block;
                    if b.this_height >= lo && b.this_height <= hi
                        && b.pointed_at_by_bft_height != u64::MAX
                        && !viz_state.bft_loaded_heights.contains(&b.pointed_at_by_bft_height)
                        && (fill == u64::MAX || b.pointed_at_by_bft_height > fill)
                    {
                        fill = b.pointed_at_by_bft_height;
                    }
                }
                viz_state.bft_wanted_fill = fill;
            }
        }
        let bft_want_height = if viz_state.bft_wanted_jump != u64::MAX {
            viz_state.bft_wanted_jump
        } else {
            viz_state.bft_wanted_fill
        };

        let sent = viz_state.send_to_zebra.try_send(RequestToZebra {
            want_to_inspect_block: viz_state.inspecting_block_hash,
            bft_ack_height: viz_state.bft_ack_height,
            bc_ack_height: viz_state.bc_ack_height,
            bft_pause: viz_state.bft_paused,
            load_instrs_path: viz_state.load_instrs_path_pending.clone(),
            serialize_instrs_path: viz_state.serialize_instrs_path_pending.clone(),
            view_instrs_path: viz_state.view_instrs_path_pending.clone(),
            view_exit: viz_state.view_exit_pending,
            bc_want_below,
            bft_want_height,
        });
        if sent.is_ok() {
            viz_state.load_instrs_path_pending = String::new();
            viz_state.serialize_instrs_path_pending = String::new();
            viz_state.view_instrs_path_pending = String::new();
            viz_state.view_exit_pending = false;
        }
    }

    // animations
    const MARGIN : f32 = 0.001;
    anything_happened |= viz_state.follow_tip && (viz_state.camera_y - viz_state.bc_tip_y).abs() > MARGIN;
    for on_screen_bc in viz_state.on_screen_bcs.values() {
        anything_happened |= (on_screen_bc.t_x - on_screen_bc.x).abs() > MARGIN;
        anything_happened |= (on_screen_bc.t_y - on_screen_bc.y).abs() > MARGIN;
        anything_happened |= (on_screen_bc.t_roundness - on_screen_bc.roundness).abs() > MARGIN;
        anything_happened |= (on_screen_bc.t_darkness - on_screen_bc.darkness).abs() > MARGIN;
        anything_happened |= (on_screen_bc.t_alpha - on_screen_bc.alpha).abs() > MARGIN;
    }
    for on_screen_bft in viz_state.on_screen_bfts.values() {
        anything_happened |= (on_screen_bft.t_x - on_screen_bft.x).abs() > MARGIN;
        anything_happened |= (on_screen_bft.t_y - on_screen_bft.y).abs() > MARGIN;
        anything_happened |= (on_screen_bft.t_roundness - on_screen_bft.roundness).abs() > MARGIN;
        anything_happened |= (on_screen_bft.t_darkness - on_screen_bft.darkness).abs() > MARGIN;
        anything_happened |= (on_screen_bft.t_alpha - on_screen_bft.alpha).abs() > MARGIN;
    }

    anything_happened
}

fn e_lerp(from: f32, to: f32, dt: f32) -> f32 {
    let k = 10.0; // damping/smoothing rate; higher = faster response
    let delta = (to - from) * (1.0 - (-k * dt).exp());
    let next = from + delta;
    // Snap if we’re about to overshoot
    if (to - from).signum() != (to - next).signum() {
        to
    } else {
        next
    }
}

fn hovered_hash_in_world<T>(
    items: impl Iterator<Item = T>,
    world_mouse_x: f32,
    world_mouse_y: f32,
    sample: impl Fn(T) -> (f32, f32, BlockId),
) -> Option<BlockId> {
    let mut hovered = None;
    for item in items {
        let (x, y, hash) = sample(item);
        let dx = x - world_mouse_x;
        let dy = y - world_mouse_y;
        if (dx * dx + dy * dy).sqrt() < 1.0 {
            hovered = Some(hash);
        }
    }
    hovered
}

/// A block's ancestors and descendants among the blocks on screen of its own chain, itself
/// included. `blocks` gives each block's (parent, hash); `parent_on_screen` gives a block's parent
/// while the block is on screen, so the walk up ends one past the last block on screen.
fn chain_relatives<H: Copy + Eq + std::hash::Hash>(
    hovered: H,
    blocks: impl Iterator<Item = (H, H)>,
    parent_on_screen: impl Fn(&H) -> Option<H>,
) -> std::collections::HashSet<H> {
    let mut children = HashMap::<H, Vec<H>>::new();
    for (parent, this) in blocks { children.entry(parent).or_default().push(this); }
    let mut related = std::collections::HashSet::from([hovered]);
    let mut walk = hovered;
    while let Some(parent) = parent_on_screen(&walk) { walk = parent; related.insert(walk); }
    let mut stack = vec![hovered];
    while let Some(hash) = stack.pop() {
        for child in children.get(&hash).into_iter().flatten() { if related.insert(*child) { stack.push(*child); } }
    }
    related
}

fn animate_bc_towards_target(on_screen_bc: &mut OnScreenBc, dt: f32) {
    on_screen_bc.x = e_lerp(on_screen_bc.x, on_screen_bc.t_x, dt);
    on_screen_bc.y = e_lerp(on_screen_bc.y, on_screen_bc.t_y, dt);
    on_screen_bc.roundness = e_lerp(on_screen_bc.roundness, on_screen_bc.t_roundness, dt);
    on_screen_bc.darkness = e_lerp(on_screen_bc.darkness, on_screen_bc.t_darkness, dt);
    on_screen_bc.alpha = e_lerp(on_screen_bc.alpha, on_screen_bc.t_alpha, dt);
    on_screen_bc.bft_arrow_alpha = e_lerp(on_screen_bc.bft_arrow_alpha, on_screen_bc.t_bft_arrow_alpha, dt);
    on_screen_bc.finalized_alpha = e_lerp(on_screen_bc.finalized_alpha, on_screen_bc.t_finalized_alpha, dt);
}

fn animate_bft_towards_target(on_screen_bft: &mut OnScreenBft, dt: f32) {
    on_screen_bft.x = e_lerp(on_screen_bft.x, on_screen_bft.t_x, dt);
    on_screen_bft.y = e_lerp(on_screen_bft.y, on_screen_bft.t_y, dt);
    on_screen_bft.roundness = e_lerp(on_screen_bft.roundness, on_screen_bft.t_roundness, dt);
    on_screen_bft.darkness = e_lerp(on_screen_bft.darkness, on_screen_bft.t_darkness, dt);
    on_screen_bft.alpha = e_lerp(on_screen_bft.alpha, on_screen_bft.t_alpha, dt);
}

const ZOOM_FACTOR : f32 = 1.2;
const SCREEN_UNIT_CONST : f32 = 10.0;

/// World-units of y per block height; the chain runs along -y (tip at the top).
const BLOCK_SPACING: f32 = 10.0;
fn y_for_height(height: f32) -> f32 { -BLOCK_SPACING * height }
fn height_for_y(y: f32) -> f32 { -y / BLOCK_SPACING }

/// Zoom steps (exponent of ZOOM_FACTOR) per mouse-wheel click. Rolling the wheel away from
/// you zooms in, the map/browser convention.
const WHEEL_ZOOM_STEP: f32 = 0.4;
/// Zoom steps per unit of pinch (a pinch that doubles the finger spread is +1.0).
const PINCH_ZOOM_STEPS: f32 = 10.0;

/// Vertical travel over a minimap in logical pixels: a touchpad pans 1:1, a wheel steps
/// WHEEL_LINE per click. Both devices scrub; neither is guessed from the numbers.
fn effective_vertical_wheel_for_scrub(input_ctx: &InputCtx) -> f32 {
    input_ctx.scroll_delta.1 as f32 + input_ctx.wheel_delta.1 as f32 * crate::ui::WHEEL_LINE
}

pub const MINIMAP_POW: usize = 0;
pub const MINIMAP_POS: usize = 1;

/// The frame's margin, its title's height, its tick labels' height, and the bands above and
/// below the strip that hold the title and the legend.
fn minimap_metrics(s: f32) -> (f32, f32, f32, f32, f32) {
    let outer_pad = 4.0 * s;
    let title_h = (12.0 * s).max(9.0);
    let tick_h = (10.0 * s).ceil();
    let title_band = title_h + 6.0 * s;
    let legend_h = 2.0 * tick_h + 6.0 * s;
    (outer_pad, title_h, tick_h, title_band, legend_h)
}

fn minimap_strip_rect(frame: (f32, f32, f32, f32), s: f32) -> (f32, f32, f32, f32) {
    let (ox0, oy0, ox1, oy1) = frame;
    let (outer_pad, _, _, title_band, legend_h) = minimap_metrics(s);
    let y0 = oy0 + outer_pad + title_band;
    // In a window too short to hold the strip its bottom would lie above its top, and a clamp
    // between the two panics.
    let y1 = (oy1 - outer_pad - legend_h).max(y0);
    (ox0 + outer_pad, y0, ox1 - outer_pad, y1)
}

fn minimap_interaction_rect(mm_rect: (f32, f32, f32, f32), s: f32) -> (f32, f32, f32, f32) {
    let (x0, y0, x1, y1) = mm_rect;
    let px = 8.0 * s;
    let py_top = 46.0 * s;
    let py_bot = 26.0 * s;
    (x0 - px, y0 - py_top, x1 + px, y1 + py_bot)
}

fn chain_minimap_height_span(viz_state: &VizState) -> (u64, u64) {
    let mut h_min = u64::MAX;
    let mut h_max = 0u64;
    for bc in viz_state.on_screen_bcs.values() {
        if bc.block.is_best_chain {
            h_min = h_min.min(bc.block.this_height);
            h_max = h_max.max(bc.block.this_height);
        }
    }
    if h_min == u64::MAX {
        h_min = 0;
    }
    h_max = h_max.max(viz_state.bc_tip_height);
    if h_max < h_min {
        h_max = h_min;
    }
    (h_min, h_max)
}

fn bft_minimap_height_span(viz_state: &VizState) -> (u64, u64) {
    let mut h_min = u64::MAX;
    let mut h_max = 0u64;
    for bft in viz_state.on_screen_bfts.values() {
        h_min = h_min.min(bft.block.this_height);
        h_max = h_max.max(bft.block.this_height);
    }
    if h_min == u64::MAX {
        h_min = 0;
    }
    h_max = h_max.max(viz_state.bft_tip_height);
    if h_max < h_min {
        h_max = h_min;
    }
    (h_min, h_max)
}

fn apply_scrub_bft_height(viz: &mut VizState, mut h: u64) {
    let (lo, hi) = bft_minimap_height_span(viz);
    h = h.clamp(lo, hi);
    viz.request_pos_height(h);
    if viz.bft_wanted_jump == u64::MAX {
        return; // loaded: the camera has moved
    }
    // Not loaded yet: the era is paging in and the jump completes when it lands;
    // meanwhile snap to the nearest loaded height for immediate feedback.
    if let Some((_, bh)) = viz
        .on_screen_bfts
        .values()
        .map(|b| {
            let d = b.block.this_height.abs_diff(h);
            (d, b.block.this_height)
        })
        .min_by_key(|x| x.0)
    {
        let _ = viz.goto_pos_height(bh);
    }
}

fn apply_scrub_pow_height(viz: &mut VizState, h: f32, h_min: u64, h_max: u64) {
    let h_next = h.clamp(h_min as f32, h_max as f32);
    viz.follow_tip = false;
    viz.camera_y = y_for_height(h_next);
    // viz.camera_x = 0.0;
}

fn minimap_wheel_delta_height(dy: f32, strip_h: f32, span_h: f32) -> f32 {
    -(dy / strip_h.max(1.0)) * span_h * 0.45
}

fn chain_minimap_h_to_y(h: u64, h_min: u64, h_max: u64, y_top: f32, y_bot: f32) -> f32 {
    let span = h_max.saturating_sub(h_min).max(1) as f32;
    let t = (h.saturating_sub(h_min)) as f32 / span;
    y_top + (1.0 - t) * (y_bot - y_top)
}

fn chain_minimap_y_to_h(my: f32, h_min: u64, h_max: u64, y_top: f32, y_bot: f32) -> u64 {
    let span = h_max.saturating_sub(h_min).max(1) as f32;
    let t = 1.0 - ((my - y_top) / (y_bot - y_top).max(1.0)).clamp(0.0, 1.0);
    let hf = h_min as f32 + t * span;
    (hf.round() as u64).clamp(h_min, h_max)
}

fn chain_minimap_hf_to_y(hf: f32, h_min: u64, h_max: u64, y_top: f32, y_bot: f32) -> f32 {
    let span = h_max.saturating_sub(h_min).max(1) as f32;
    let t = ((hf - h_min as f32) / span).clamp(0.0, 1.0);
    y_top + (1.0 - t) * (y_bot - y_top)
}

/// Draws a height strip into the frame the layout gave it, so it moves with the panes in the
/// same frame. The block map's camera is the one this frame drew it with.
pub(crate) fn draw_minimap(viz_state: &VizState, s: f32, draw_ctx: &DrawCtx, lane: usize, frame: (f32, f32, f32, f32)) {
    let (origin_y, screen_unit) = (viz_state.map_origin_y, viz_state.map_screen_unit);
    if lane == MINIMAP_POW {
        draw_chain_minimap_overlay(viz_state, s, draw_ctx, origin_y, screen_unit, frame);
    } else {
        draw_pos_minimap_overlay(viz_state, s, draw_ctx, origin_y, screen_unit, frame);
    }
}

fn draw_chain_minimap_overlay(
    viz_state: &VizState,
    ds: f32,
    draw_ctx: &DrawCtx,
    origin_y: f32,
    screen_unit: f32,
    frame: (f32, f32, f32, f32),
) {
    let (mx0, my0, mx1, my1) = minimap_strip_rect(frame, ds);
    if my1 <= my0 + 8.0 || mx1 <= mx0 + 4.0 {
        return;
    }
    let (h_min, h_max) = chain_minimap_height_span(viz_state);
    if viz_state.on_screen_bcs.is_empty() && viz_state.bc_tip_height == 0 {
        return;
    }
    let track_l = mx0 + 3.5 * ds;
    let track_r = mx1 - 2.0 * ds;
    let xc = (track_l + track_r) * 0.5;
    let (outer_pad, title_h, tick_h, _, _) = minimap_metrics(ds);
    let (ox0, oy0, ox1, oy1) = frame;

    let frame_outer = 0xe01f2528_u32;
    let frame_mid = blend_u32(0xff131618, 0xff4e7b73, 48);
    let track_deep = blend_u32(0xff0c0e10, 0xff82ccc0, 22);
    let grid_col = 0x2882ccc0_u32;
    let viewport_fill = 0x3282ccc0_u32;
    let tick_final = blend_u32(0xff0e1214, 0xff5fdc8a, 210);
    let tick_open = blend_u32(0xff0e1214, 0xffdcb85f, 195);
    let side_mute = blend_u32(0xff101214, 0xff808080, 130);
    let title_col = 0xffdceeea_u32;
    let subtitle_col = blend_u32(0xffc8ddd9, 0xff4e7b73, 100);
    let label_mute = blend_u32(0xffb8ccc8, 0xff4e7b73, 115);

    draw_ctx.rectangle_r(ox0, oy0, ox1, oy1, 5, frame_outer);
    draw_ctx.rectangle_r(ox0 + 1.5, oy0 + 1.5, ox1 - 1.5, oy1 - 1.5, 4, frame_mid);
    draw_ctx.rectangle(mx0 - 0.5, my0 - 0.5, mx1 + 0.5, my1 + 0.5, track_deep);
    draw_ctx.rectangle(mx0, my0, mx0 + 2.5 * ds, my1, 0xff4e7b73);

    for q in 1..4 {
        let t = q as f32 / 4.0;
        let yy = my0 + (my1 - my0) * t;
        draw_ctx.rectangle(track_l, yy, track_r, yy + 1.0, grid_col);
    }

    let wy_top = (0.0 - origin_y) / screen_unit;
    let wy_bot = ((draw_ctx.window_height as f32) - origin_y) / screen_unit;
    let h_top = height_for_y(wy_top);
    let h_bot = height_for_y(wy_bot);
    let (hv_lo, hv_hi) = if h_top <= h_bot { (h_top, h_bot) } else { (h_bot, h_top) };
    let hv_lo = hv_lo.max(h_min as f32);
    let hv_hi = hv_hi.min(h_max as f32).max(hv_lo);
    let vy_a = chain_minimap_hf_to_y(hv_lo, h_min, h_max, my0, my1);
    let vy_b = chain_minimap_hf_to_y(hv_hi, h_min, h_max, my0, my1);
    let (vy0, vy1) = if vy_a <= vy_b { (vy_a, vy_b) } else { (vy_b, vy_a) };
    draw_ctx.rectangle(track_l, vy0, track_r, vy1, viewport_fill);
    draw_ctx.rectangle_r(track_l, vy0, track_r, vy1, 1, 0x5582ccc0_u32);

    let mut best_by_h: HashMap<u64, bool> = HashMap::new();
    for bc in viz_state.on_screen_bcs.values() {
        if !bc.block.is_best_chain {
            continue;
        }
        let fin = bc.block.is_finalized;
        best_by_h
            .entry(bc.block.this_height)
            .and_modify(|f| *f |= fin)
            .or_insert(fin);
    }
    let mut heights: Vec<u64> = best_by_h.keys().copied().collect();
    heights.sort_unstable();
    let step = (heights.len() / 900 + 1).max(1);
    for (i, &ht) in heights.iter().enumerate() {
        if i % step != 0 {
            continue;
        }
        let fin = *best_by_h.get(&ht).unwrap_or(&false);
        let yy = chain_minimap_h_to_y(ht, h_min, h_max, my0, my1);
        let col = if fin { tick_final } else { tick_open };
        draw_ctx.rectangle(xc - 2.5 * ds, yy - 0.8, xc + 2.5 * ds, yy + 0.8, col);
    }

    let mut n_side = 0usize;
    for bc in viz_state.on_screen_bcs.values() {
        if bc.block.is_best_chain {
            continue;
        }
        n_side += 1;
        if n_side > 400 {
            break;
        }
        let ht = bc.block.this_height.clamp(h_min, h_max);
        let yy = chain_minimap_h_to_y(ht, h_min, h_max, my0, my1);
        draw_ctx.rectangle(mx0 + 0.5 * ds, yy, mx0 + 3.0 * ds, yy + 1.2 * ds, side_mute);
    }

    let h_mid = h_min.saturating_add(h_max.saturating_sub(h_min) / 2);
    let s_top = format!("{}", h_max);
    let s_mid = format!("{}", h_mid);
    let s_bot = format!("{}", h_min);
    let max_lab_w = draw_ctx
        .measure_text_line(FontKind::Mono, tick_h, &s_top)
        .max(draw_ctx.measure_text_line(FontKind::Mono, tick_h, &s_mid))
        .max(draw_ctx.measure_text_line(FontKind::Mono, tick_h, &s_bot));
    let label_x = (track_r - 3.0 * ds - max_lab_w).max(track_l + 6.0 * ds);
    let y_top_lab = my0 - outer_pad - tick_h - 1.0 * ds;
    let y_mid_lab = chain_minimap_h_to_y(h_mid, h_min, h_max, my0, my1) - tick_h * 0.35;
    let y_bot_lab = chain_minimap_h_to_y(h_min, h_min, h_max, my0, my1) - tick_h;
    draw_ctx.text_line(FontKind::Mono, label_x, y_top_lab, tick_h, &s_top, label_mute);
    draw_ctx.text_line(FontKind::Mono, label_x, y_mid_lab, tick_h, &s_mid, label_mute);
    draw_ctx.text_line(FontKind::Mono, label_x, y_bot_lab, tick_h, &s_bot, label_mute);

    draw_ctx.text_line(FontKind::Mono, mx0, oy0 + 3.0 * ds, title_h, "PoW", title_col);

    let dot = 4.0 * ds;
    let leg_y = my1 + 5.0 * ds;
    draw_ctx.rectangle(mx0, leg_y, mx0 + dot, leg_y + dot, tick_final);
    draw_ctx.text_line(FontKind::Mono, mx0 + dot + 4.0 * ds, leg_y - 2.0 * ds, tick_h, "final", label_mute);
    let ly2 = leg_y + tick_h + 3.0 * ds;
    draw_ctx.rectangle(mx0, ly2, mx0 + dot, ly2 + dot, tick_open);
    draw_ctx.text_line(FontKind::Mono, mx0 + dot + 4.0 * ds, ly2 - 2.0 * ds, tick_h, "open", label_mute);
}

fn draw_pos_minimap_overlay(
    viz_state: &VizState,
    ds: f32,
    draw_ctx: &DrawCtx,
    origin_y: f32,
    screen_unit: f32,
    frame: (f32, f32, f32, f32),
) {
    let (mx0, my0, mx1, my1) = minimap_strip_rect(frame, ds);
    if my1 <= my0 + 8.0 || mx1 <= mx0 + 4.0 {
        return;
    }
    let (h_min, h_max) = bft_minimap_height_span(viz_state);
    if viz_state.on_screen_bfts.is_empty() && viz_state.bft_tip_height == 0 {
        return;
    }
    let track_l = mx0 + 3.5 * ds;
    let track_r = mx1 - 2.0 * ds;
    let xc = (track_l + track_r) * 0.5;
    let (outer_pad, title_h, tick_h, _, _) = minimap_metrics(ds);
    let (ox0, oy0, ox1, oy1) = frame;

    let frame_outer = 0xe01f2528_u32;
    let frame_mid = blend_u32(0xff131618, 0xffa24545, 56);
    let track_deep = blend_u32(0xff0c0e10, 0xffff8a8a, 24);
    let grid_col = 0x28ff8a8a_u32;
    let viewport_fill = 0x34ff8a8a_u32;
    let tick_col = blend_u32(0xff1a0f0f, 0xffff8a8a, 210);
    let title_col = 0xffffecec_u32;
    let subtitle_col = blend_u32(0xfff0d0d0, 0xffa24545, 96);
    let label_mute = blend_u32(0xffe8caca, 0xffa24545, 110);

    draw_ctx.rectangle_r(ox0, oy0, ox1, oy1, 5, frame_outer);
    draw_ctx.rectangle_r(ox0 + 1.5, oy0 + 1.5, ox1 - 1.5, oy1 - 1.5, 4, frame_mid);
    draw_ctx.rectangle(mx0 - 0.5, my0 - 0.5, mx1 + 0.5, my1 + 0.5, track_deep);
    draw_ctx.rectangle(mx1 - 2.5 * ds, my0, mx1, my1, 0xffa24545);

    for q in 1..4 {
        let t = q as f32 / 4.0;
        let yy = my0 + (my1 - my0) * t;
        draw_ctx.rectangle(track_l, yy, track_r, yy + 1.0, grid_col);
    }

    let wy_top = (0.0 - origin_y) / screen_unit;
    let wy_bot = ((draw_ctx.window_height as f32) - origin_y) / screen_unit;
    let y_lo = wy_top.min(wy_bot);
    let y_hi = wy_top.max(wy_bot);
    let mut in_view: Vec<u64> = viz_state
        .on_screen_bfts
        .values()
        .filter(|b| b.y >= y_lo && b.y <= y_hi)
        .map(|b| b.block.this_height)
        .collect();
    let (vy0, vy1) = if !in_view.is_empty() {
        let b_lo = *in_view.iter().min().unwrap();
        let b_hi = *in_view.iter().max().unwrap();
        let vy_a = chain_minimap_h_to_y(b_lo, h_min, h_max, my0, my1);
        let vy_b = chain_minimap_h_to_y(b_hi, h_min, h_max, my0, my1);
        if vy_a <= vy_b { (vy_a, vy_b) } else { (vy_b, vy_a) }
    } else {
        let hc = viz_state.nearest_bft_height_to_camera_y(viz_state.camera_y) as f32;
        let vy_a = chain_minimap_hf_to_y(hc - 0.5, h_min, h_max, my0, my1);
        let vy_b = chain_minimap_hf_to_y(hc + 0.5, h_min, h_max, my0, my1);
        if vy_a <= vy_b { (vy_a, vy_b) } else { (vy_b, vy_a) }
    };
    draw_ctx.rectangle(track_l, vy0, track_r, vy1, viewport_fill);
    draw_ctx.rectangle_r(track_l, vy0, track_r, vy1, 1, 0x55ff8a8a_u32);

    let mut heights: Vec<u64> = viz_state
        .on_screen_bfts
        .values()
        .map(|bft| bft.block.this_height)
        .collect();
    heights.sort_unstable();
    heights.dedup();
    let step = (heights.len() / 900 + 1).max(1);
    for (i, &ht) in heights.iter().enumerate() {
        if i % step != 0 {
            continue;
        }
        let yy = chain_minimap_h_to_y(ht, h_min, h_max, my0, my1);
        draw_ctx.rectangle(xc - 2.5 * ds, yy - 0.8, xc + 2.5 * ds, yy + 0.8, tick_col);
    }

    let h_mid = h_min.saturating_add(h_max.saturating_sub(h_min) / 2);
    let s_top = format!("{}", h_max);
    let s_mid = format!("{}", h_mid);
    let s_bot = format!("{}", h_min);
    let max_lab_w = draw_ctx
        .measure_text_line(FontKind::Mono, tick_h, &s_top)
        .max(draw_ctx.measure_text_line(FontKind::Mono, tick_h, &s_mid))
        .max(draw_ctx.measure_text_line(FontKind::Mono, tick_h, &s_bot));
    let label_x = (track_r - 3.0 * ds - max_lab_w).max(track_l + 6.0 * ds);
    let y_top_lab = my0 - outer_pad - tick_h - 1.0 * ds;
    let y_mid_lab = chain_minimap_h_to_y(h_mid, h_min, h_max, my0, my1) - tick_h * 0.35;
    let y_bot_lab = chain_minimap_h_to_y(h_min, h_min, h_max, my0, my1) - tick_h;
    draw_ctx.text_line(FontKind::Mono, label_x, y_top_lab, tick_h, &s_top, label_mute);
    draw_ctx.text_line(FontKind::Mono, label_x, y_mid_lab, tick_h, &s_mid, label_mute);
    draw_ctx.text_line(FontKind::Mono, label_x, y_bot_lab, tick_h, &s_bot, label_mute);

    draw_ctx.text_line(FontKind::Mono, mx0, oy0 + 3.0 * ds, title_h, "PoS", title_col);

    let dot = 4.0 * ds;
    let leg_y = my1 + 5.0 * ds;
    draw_ctx.rectangle(mx0, leg_y, mx0 + dot, leg_y + dot, tick_col);
    draw_ctx.text_line(FontKind::Mono, mx0 + dot + 4.0 * ds, leg_y - 2.0 * ds, tick_h, "BFT", label_mute);
}

pub(crate) fn viz_gui_draw_the_stuff_for_the_things(viz_state: &mut VizState, ui: &mut ui::Context, draw_ctx: &DrawCtx, dt: f32, input_ctx: &InputCtx) {
    ui.suppress_scroll_for_clay = false;
    // The strips are hit and scrubbed where the last layout put them, as every widget is.
    let s = ui.scale;
    let mx_scr = input_ctx.mouse_pos().0.clamp(0, draw_ctx.window_width) as f32;
    let my_scr = input_ctx.mouse_pos().1.clamp(0, draw_ctx.window_height) as f32;
    let strip = |lane: usize| viz_state.height_strip_frames[lane].map(|f| minimap_strip_rect(f, s));
    let inside = |strip: Option<(f32, f32, f32, f32)>| strip.is_some_and(|r| {
        let (x0, y0, x1, y1) = minimap_interaction_rect(r, s);
        mx_scr >= x0 && mx_scr <= x1 && my_scr >= y0 && my_scr <= y1
    });
    let (pow_strip, pos_strip) = (strip(MINIMAP_POW), strip(MINIMAP_POS));
    let (_, mm_y0, _, mm_y1) = pow_strip.unwrap_or_default();
    let (_, pos_mm_y0, _, pos_mm_y1) = pos_strip.unwrap_or_default();
    let inside_pow_minimap = inside(pow_strip);
    let inside_pos_minimap = inside(pos_strip);
    let inside_any_minimap = inside_pow_minimap || inside_pos_minimap;

    if !ui.capture {
        let dxm = (input_ctx.mouse_pos().0.clamp(0, draw_ctx.window_width) - draw_ctx.window_width/2) as f32;
        let dym = (input_ctx.mouse_pos().1.clamp(0, draw_ctx.window_height) - draw_ctx.window_height/2) as f32;
        let old_screen_unit = SCREEN_UNIT_CONST * (ZOOM_FACTOR.powf(viz_state.zoom) * ui.dpi_scale);
        viz_state.zoom += input_ctx.zoom_delta as f32 * PINCH_ZOOM_STEPS;
        if !inside_any_minimap {
            viz_state.zoom += input_ctx.wheel_delta.1 as f32 * WHEEL_ZOOM_STEP;
        }
        viz_state.zoom = viz_state.zoom.min(26.0);
        let new_screen_unit = SCREEN_UNIT_CONST * (ZOOM_FACTOR.powf(viz_state.zoom) * ui.dpi_scale);
        viz_state.camera_x += (dxm / old_screen_unit) - (dxm / new_screen_unit);
        viz_state.camera_y += (dym / old_screen_unit) - (dym / new_screen_unit);
    }

    let zoom = (ZOOM_FACTOR.powf(viz_state.zoom) * ui.dpi_scale);
    // origin
    let screen_unit = SCREEN_UNIT_CONST * zoom;
    let very_zoom_out = screen_unit < 0.16;

    if viz_state.follow_tip {
        viz_state.camera_y = e_lerp(viz_state.camera_y, viz_state.bc_tip_y, dt);
        viz_state.camera_x = e_lerp(viz_state.camera_x, 0.0, dt);
    }

    if ui.mouse_pressed_id == ui::Id::VIZ_GUI && input_ctx.mouse_held(BTN_LEFT) {
        if input_ctx.mouse_delta() != (0, 0) {
            viz_state.follow_tip = false;
        }
        viz_state.camera_x -= input_ctx.mouse_delta().0 as f32 / screen_unit;
        viz_state.camera_y -= input_ctx.mouse_delta().1 as f32 / screen_unit;
    }

    let mut minimap_wheel_scrubbed = false;
    if inside_any_minimap {
        let dy = effective_vertical_wheel_for_scrub(input_ctx);
        if dy.abs() > 1e-6 {
            if inside_pos_minimap {
                let (bft_min, bft_max) = bft_minimap_height_span(viz_state);
                let strip_h = (pos_mm_y1 - pos_mm_y0).max(1.0);
                let span_b = bft_max.saturating_sub(bft_min).max(1) as f32;
                let dh_b = minimap_wheel_delta_height(dy, strip_h, span_b);
                let h_cur = viz_state.nearest_bft_height_to_camera_y(viz_state.camera_y) as f32;
                let h_next = (h_cur + dh_b).round() as u64;
                apply_scrub_bft_height(viz_state, h_next);
                minimap_wheel_scrubbed = true;
            } else {
                let (h_min, h_max) = chain_minimap_height_span(viz_state);
                let strip_h = (mm_y1 - mm_y0).max(1.0);
                let span_h = h_max.saturating_sub(h_min).max(1) as f32;
                let dh = minimap_wheel_delta_height(dy, strip_h, span_h);
                let h_cur = height_for_y(viz_state.camera_y).clamp(h_min as f32, h_max as f32);
                apply_scrub_pow_height(viz_state, h_cur + dh, h_min, h_max);
                minimap_wheel_scrubbed = true;
            }
        }
    }

    // A touchpad pans the camera 1:1 with the fingers: scroll_delta is logical pixels and
    // screen_unit is physical pixels per world unit, so the dpi scale bridges them.
    // Over a pane or a modal the scroll belongs to the UI, as the wheel zoom above does.
    if !ui.capture {
        viz_state.camera_x -= input_ctx.scroll_delta.0 as f32 * ui.dpi_scale / screen_unit;
        if !inside_any_minimap || !minimap_wheel_scrubbed {
            if input_ctx.scroll_delta.1 != 0.0 {
                viz_state.follow_tip = false;
            }
            viz_state.camera_y -= input_ctx.scroll_delta.1 as f32 * ui.dpi_scale / screen_unit;
        }
    }

    let mut origin_x = (draw_ctx.window_width / 2) as f32 - viz_state.camera_x * screen_unit;
    let mut origin_y = (draw_ctx.window_height / 2) as f32 - viz_state.camera_y * screen_unit;

    let mut world_mouse_x = viz_state.camera_x + ((input_ctx.mouse_pos().0.clamp(0, draw_ctx.window_width) - draw_ctx.window_width/2) as f32) / screen_unit;
    let mut world_mouse_y = viz_state.camera_y + ((input_ctx.mouse_pos().1.clamp(0, draw_ctx.window_height) - draw_ctx.window_height/2) as f32) / screen_unit;

    let mut minimap_scrub_this_frame = false;
    if !ui.capture || inside_any_minimap {
        if (ui.mouse_pressed_id == ui::Id::CHAIN_MINIMAP_POW || ui.mouse_pressed_id == ui::Id::CHAIN_MINIMAP_POS)
            && input_ctx.mouse_held(BTN_LEFT)
        {
            if ui.mouse_pressed_id == ui::Id::CHAIN_MINIMAP_POS {
                let (bft_min, bft_max) = bft_minimap_height_span(viz_state);
                let ht = chain_minimap_y_to_h(
                    my_scr.clamp(pos_mm_y0, pos_mm_y1),
                    bft_min,
                    bft_max,
                    pos_mm_y0,
                    pos_mm_y1,
                );
                apply_scrub_bft_height(viz_state, ht);
                minimap_scrub_this_frame = true;
            } else {
                let (h_min, h_max) = chain_minimap_height_span(viz_state);
                let ht = chain_minimap_y_to_h(my_scr.clamp(mm_y0, mm_y1), h_min, h_max, mm_y0, mm_y1);
                apply_scrub_pow_height(viz_state, ht as f32, h_min, h_max);
                minimap_scrub_this_frame = true;
            }
        }
        if ui.mouse_pressed_id == ui::Id::default()
            && input_ctx.mouse_pressed(BTN_LEFT)
            && inside_pow_minimap
        {
            let (h_min, h_max) = chain_minimap_height_span(viz_state);
            let ht = chain_minimap_y_to_h(my_scr, h_min, h_max, mm_y0, mm_y1);
            apply_scrub_pow_height(viz_state, ht as f32, h_min, h_max);
            //viz_state.zoom = 2.0;
            ui.mouse_pressed_id = ui::Id::CHAIN_MINIMAP_POW;
            minimap_scrub_this_frame = true;
        }
        if ui.mouse_pressed_id == ui::Id::default()
            && input_ctx.mouse_pressed(BTN_LEFT)
            && inside_pos_minimap
        {
            let (bft_min, bft_max) = bft_minimap_height_span(viz_state);
            let ht = chain_minimap_y_to_h(my_scr, bft_min, bft_max, pos_mm_y0, pos_mm_y1);
            apply_scrub_bft_height(viz_state, ht);
            //viz_state.zoom = 2.0;
            ui.mouse_pressed_id = ui::Id::CHAIN_MINIMAP_POS;
            minimap_scrub_this_frame = true;
        }
    }
    if !ui.capture {
        if ui.mouse_pressed_id == ui::Id::default() && input_ctx.mouse_pressed(BTN_LEFT) && !inside_any_minimap {
            ui.mouse_pressed_id = ui::Id::VIZ_GUI;
        }
    }

    origin_x = (draw_ctx.window_width / 2) as f32 - viz_state.camera_x * screen_unit;
    origin_y = (draw_ctx.window_height / 2) as f32 - viz_state.camera_y * screen_unit;
    world_mouse_x = viz_state.camera_x + ((input_ctx.mouse_pos().0.clamp(0, draw_ctx.window_width) - draw_ctx.window_width/2) as f32) / screen_unit;
    world_mouse_y = viz_state.camera_y + ((input_ctx.mouse_pos().1.clamp(0, draw_ctx.window_height) - draw_ctx.window_height/2) as f32) / screen_unit;

    {
        let sday = (viz_state.bc_finalized_tip_height) / STAKING_PERIOD;
        let mut draw_staking_day_section = | day | {
            let y2 = y_for_height((day*STAKING_PERIOD) as f32 - 0.25) * screen_unit;
            let y1 = y_for_height((day*STAKING_PERIOD + STAKING_DAY_WINDOW) as f32 - 0.75) * screen_unit;

            let text_height = 2.0 * screen_unit;
            let line_thickness = 0.5 * screen_unit;
            let line_width = 60.0;

            let mut bft_keys = viz_state.on_screen_bfts.keys();
            let bft_x = viz_state.on_screen_bfts.get(bft_keys.nth(0).unwrap_or(&NO_BFT)).unwrap_or(&OnScreenBft::default()).x;

            let right_margin = draw_ctx.window_width as f32 - ui.right_pane_px;

            // window
            draw_ctx.rectangle_r(0.0, origin_y + y1, draw_ctx.window_width as f32, origin_y + y2, 1, 0x06ffffff);

            // start
            let start_color = 0xaa5fdc4c;
            let str = "* STAKING DAY START *";
            let start_w = draw_ctx.measure_text_line(FontKind::Mono, text_height, str);
            draw_ctx.text_line(FontKind::Mono, (right_margin - start_w).max(origin_x + bft_x + 10.0 * screen_unit), origin_y + y2 + (text_height - 4.0 /* @note(judah): do not ask about the number 4 */), text_height, str, start_color);
            draw_ctx.rectangle_r(0.0, origin_y + y2, draw_ctx.window_width as f32, origin_y + y2 + line_thickness, 1, start_color);

            // end
            let end_color = 0xaadc4c4f;
            let str = "* STAKING DAY END *";
            let end_w = draw_ctx.measure_text_line(FontKind::Mono, text_height, str);
            draw_ctx.text_line(FontKind::Mono, (right_margin - end_w).max(origin_x + bft_x + 10.0 * screen_unit), (origin_y + y1) - (text_height + 1.0), text_height, str, end_color);
            draw_ctx.rectangle_r(0.0, origin_y + y1, draw_ctx.window_width as f32, origin_y + y1 + line_thickness, 1, end_color);
        };

        draw_staking_day_section(sday);
        draw_staking_day_section(sday + 1);
    }

    let mut hovered_block = BlockId::None;
    let mut hovered_block_screen_x = 0.0;
    let mut hovered_block_screen_y = 0.0;
    if let Some(hash) = hovered_hash_in_world(
        viz_state.on_screen_bcs.values(),
        world_mouse_x,
        world_mouse_y,
        |on_screen_bc| (on_screen_bc.x, on_screen_bc.y, BlockId::Pow(on_screen_bc.block.this_hash)),
    ) {
        hovered_block = hash;
    }
    if let Some(hash) = hovered_hash_in_world(
        viz_state.on_screen_bfts.values(),
        world_mouse_x,
        world_mouse_y,
        |on_screen_bft| (on_screen_bft.x, on_screen_bft.y, BlockId::Bft(on_screen_bft.block.this_hash)),
    ) {
        hovered_block = hash;
    }

    if inside_any_minimap {
        hovered_block = BlockId::None;
    }

    let viz_blocks = apply_viz_op(viz_state, hovered_block, ui.viz_op);

    // While a block is hovered, everything except its relatives (ancestors,
    // descendants, cross-chain links) fades out.
    let mut hover_related = std::collections::HashSet::<BlockId>::new();
    // Hovering a TFC also squares off every PoW block its proving headers cover.
    let mut hover_pow_range: Vec<BlockHash> = Vec::new();
    match hovered_block {
        BlockId::None => {}
        BlockId::Pow(hovered) => {
            let pow = |hash: &BlockHash| viz_state.on_screen_bcs.get(hash).map(|bc| bc.block.parent_hash);
            let blocks = viz_state.on_screen_bcs.values().map(|bc| (bc.block.parent_hash, bc.block.this_hash));
            hover_related.extend(chain_relatives(hovered, blocks, pow).into_iter().map(BlockId::Pow));
            if let Some(bc) = viz_state.on_screen_bcs.get(&hovered) { hover_related.insert(BlockId::Bft(bc.block.points_at_tfc)); }
        }
        BlockId::Bft(hovered) => {
            let bft = |hash: &TFCHash| viz_state.on_screen_bfts.get(hash).map(|bft| bft.block.parent_hash);
            let blocks = viz_state.on_screen_bfts.values().map(|bft| (bft.block.parent_hash, bft.block.this_hash));
            hover_related.extend(chain_relatives(hovered, blocks, bft).into_iter().map(BlockId::Bft));
            if let Some(bft) = viz_state.on_screen_bfts.get(&hovered) {
                hover_related.insert(BlockId::Pow(bft.block.points_at_bc_block));
                hover_pow_range = bft.block.proving_blocks.iter().map(|ph| ph.hash).collect();
                for hash in &hover_pow_range { hover_related.insert(BlockId::Pow(*hash)); }
            }
        }
    }

    for on_screen_bc in magic(&mut viz_state.on_screen_bcs).values_mut() {
        if BlockId::Pow(on_screen_bc.block.this_hash) == hovered_block || viz_blocks.contains(&BlockId::Pow(on_screen_bc.block.this_hash)) {
            on_screen_bc.t_roundness = 0.3;
            on_screen_bc.t_darkness = 0.2;
            if input_ctx.key_pressed(KEY_SPACE) {
                on_screen_bc.x = 0.0;
                on_screen_bc.y = 0.0;
                on_screen_bc.alpha = 0.0;
            }
            if input_ctx.mouse_pressed(BTN_LEFT) && !minimap_scrub_this_frame {
                viz_state.follow_tip = false;
                viz_state.camera_x = on_screen_bc.t_x;
                viz_state.camera_y = on_screen_bc.t_y;
                viz_state.zoom = 2.0;
            }

            on_screen_bc.t_bft_arrow_alpha = 1.0;
        } else if hover_pow_range.contains(&on_screen_bc.block.this_hash) {
            on_screen_bc.t_roundness = 0.3;
            on_screen_bc.t_darkness = 0.2;

            on_screen_bc.t_bft_arrow_alpha = if on_screen_bc.block.is_best_chain { 1.0 } else { 0.1 };
        } else {
            on_screen_bc.t_roundness = 1.0;
            on_screen_bc.t_darkness = 0.0;

            on_screen_bc.t_bft_arrow_alpha = if on_screen_bc.block.is_best_chain { 1.0 } else { 0.1 };
        }
        if BlockId::Pow(on_screen_bc.block.this_hash) == viz_state.inspecting_block_hash { on_screen_bc.t_darkness += 0.2; }
        on_screen_bc.t_alpha = if hovered_block == BlockId::None || hover_related.contains(&BlockId::Pow(on_screen_bc.block.this_hash)) { 1.0 } else { 0.5 };
        on_screen_bc.t_finalized_alpha = if on_screen_bc.block.is_finalized { 1.0 } else { 0.0 };
        on_screen_bc.t_x = -5.0;
        on_screen_bc.t_y = y_for_height(on_screen_bc.block.this_height as f32);

        if on_screen_bc.block.this_height == viz_state.bc_tip_height {
            viz_state.bc_tip_y = on_screen_bc.t_y;
        }

        if !on_screen_bc.block.is_best_chain && !hover_related.contains(&BlockId::Pow(on_screen_bc.block.this_hash)) {
            on_screen_bc.alpha = match on_screen_bc.block.knowledge {
                BcKnowledge::FullBlock    => 0.25,
                BcKnowledge::HeaderSeen   => 0.20,
                BcKnowledge::PeerAttested => {
                    // claims fade unless peers keep re-attesting
                    // (or the block is seen at a better knowledge level, leaving this tier)
                    let stale_s = on_screen_bc.last_attested.elapsed().as_secs_f32();
                    let fade = 1.0 - ((stale_s - PEER_ATTEST_FRESH_SECS) / PEER_ATTEST_FADE_SECS).clamp(0.0, 1.0);
                    PEER_ATTEST_ALPHA_STALE + (PEER_ATTEST_ALPHA_FRESH - PEER_ATTEST_ALPHA_STALE) * fade
                }
            };
        }
    }
    for on_screen_bft in magic(&mut viz_state.on_screen_bfts).values_mut() {
        if BlockId::Bft(on_screen_bft.block.this_hash) == hovered_block || viz_blocks.contains(&BlockId::Bft(on_screen_bft.block.this_hash)) {
            on_screen_bft.t_roundness = 0.3;
            on_screen_bft.t_darkness = 0.2;
            if input_ctx.key_pressed(KEY_SPACE) {
                on_screen_bft.x = 0.0;
                on_screen_bft.y = 0.0;
                on_screen_bft.alpha = 0.0;
            }
            // same deal as PoW branch above, bft click to recenter should not piggyback on minimap press
            if input_ctx.mouse_pressed(BTN_LEFT) && !minimap_scrub_this_frame {
                viz_state.follow_tip = false;
                viz_state.camera_x = on_screen_bft.t_x;
                viz_state.camera_y = on_screen_bft.t_y;
                viz_state.zoom = 2.0;
            }
        } else {
            on_screen_bft.t_roundness = 1.0;
            on_screen_bft.t_darkness = 0.0;
        }
        if BlockId::Bft(on_screen_bft.block.this_hash) == viz_state.inspecting_block_hash { on_screen_bft.t_darkness += 0.2; }
        on_screen_bft.t_alpha = if hovered_block == BlockId::None || hover_related.contains(&BlockId::Bft(on_screen_bft.block.this_hash)) { 1.0 } else { 0.5 };
        on_screen_bft.t_x = 5.0;
        on_screen_bft.t_y = if let Some(on_screen_bc) = viz_state.on_screen_bcs.get(&on_screen_bft.block.points_at_bc_block) {
            on_screen_bc.y - BLOCK_SPACING / 2.0
        } else if on_screen_bft.block.points_at_bc_height > 0 {
            // candidate block not on screen (yet): position at its known height, so the
            // TFC sits where its PoW blocks belong and camera paging fetches them
            y_for_height(on_screen_bft.block.points_at_bc_height as f32) - BLOCK_SPACING / 2.0
        } else {
            if let Some(parent_bft) = viz_state.on_screen_bfts.get(&on_screen_bft.block.parent_hash) {
                parent_bft.y - BLOCK_SPACING
            } else {
                on_screen_bft.t_y
            }
        }
    }

    let null_hash_display_string = short_hash(&NO_POW);
    let null_hash_display_string_star = format!("{}*", &null_hash_display_string);
    let null_hash_is_rectangle = draw_ctx.measure_text_line_is_rectangle(FontKind::Mono, screen_unit, &null_hash_display_string_star);
    {
        let mut working_map = HashMap::<BlockHash, u16>::new();
        let mut width_map = HashMap::<u64, u16>::new();
        let mut off_chain: Vec<(u64, BlockHash)> = Vec::new();
        for bc in viz_state.on_screen_bcs.values() {
            if bc.block.is_best_chain == false {
                off_chain.push((bc.block.this_height, bc.block.this_hash));
            }
        }
        off_chain.sort_by_key(|x| u64::MAX - x.0);

        fn recurse_layout_children_then_self(this_index: usize, off_chain: &Vec<(u64, BlockHash)>, working_map: &mut HashMap<BlockHash, u16>, width_map: &mut HashMap<u64, u16>, on_screen_bcs: &HashMap<BlockHash, OnScreenBc, ahash::RandomState>, min_width: u16) {
            let (this_height, this_hash) = off_chain[this_index];
            let here_width = *width_map.get(&this_height).unwrap_or(&0).max(&min_width);

            let mut child_scanner = this_index;
            while child_scanner > 0 {
                child_scanner -= 1;
                let (other_height, other_hash) = off_chain[child_scanner];
                if other_height > this_height + 1 { break; }
                let block = on_screen_bcs.get(&other_hash).unwrap().block;

                if block.parent_hash == this_hash {
                    recurse_layout_children_then_self(child_scanner, off_chain, working_map, width_map, on_screen_bcs, here_width);
                }
            }

            working_map.insert(this_hash, here_width);
            width_map.insert(this_height, here_width + 1);
        }

        for (index, (height, hash)) in off_chain.iter().enumerate() {
            let parent_hash = viz_state.on_screen_bcs.get(&hash).unwrap().block.parent_hash;
            if let Some(parent) = viz_state.on_screen_bcs.get_mut(&parent_hash) {
                if parent.block.is_best_chain {
                    recurse_layout_children_then_self(index, &off_chain, &mut working_map, &mut width_map, &viz_state.on_screen_bcs, 1);
                    let (this_height, this_hash) = off_chain[index];
                    *working_map.get_mut(&this_hash).unwrap() -= 1;
                }
            }
        }

        let hash_text_line_w = draw_ctx.measure_text_line(FontKind::Mono, screen_unit, &null_hash_display_string_star) / screen_unit;
        for (hash, x_pos) in &working_map {
            viz_state.on_screen_bcs.get_mut(hash).unwrap().t_x = -5.0 - (hash_text_line_w+3.0) * (1.0 + *x_pos as f32);
        }
    }

    // animate to targets
    for on_screen_bc in viz_state.on_screen_bcs.values_mut() {
        animate_bc_towards_target(on_screen_bc, dt);
    }
    for on_screen_bft in viz_state.on_screen_bfts.values_mut() {
        animate_bft_towards_target(on_screen_bft, dt);
    }

    //draw_ctx.circle(origin_x as f32, origin_y as f32, (screen_unit/2.0) as f32, 0xff_0000bb);

    let arrow_and_line_width = screen_unit / 12.0;

    for on_screen_bc in viz_state.on_screen_bcs.values() {
        let x = on_screen_bc.x;
        let y = on_screen_bc.y;
        let finalized = on_screen_bc.block.is_finalized;
        let base_color = if viz_blocks.last() == Some(&BlockId::Pow(on_screen_bc.block.this_hash)) {
            COLOR_BRIGHT
        } else if on_screen_bc.block.is_best_chain {
            // if viz_state.ui_hovered_height.is_some() && on_screen_bc.block.this_height == viz_state.ui_hovered_height.unwrap().0 as u64 {
            COLOR_BC
        } else {
            COLOR_NBC
        };

        let color        = (((on_screen_bc.alpha*255.0)                              as u32) << 24) | blend_u32(0x000000, base_color,   ((1.0 - on_screen_bc.darkness) * 255.0) as u32);
        let color_accent = (((on_screen_bc.alpha*on_screen_bc.finalized_alpha*255.0) as u32) << 24) | blend_u32(0x000000, COLOR_ACCENT, ((1.0 - on_screen_bc.darkness) * 255.0) as u32);

        if hovered_block == BlockId::Pow(on_screen_bc.block.this_hash) {
            hovered_block_screen_x = origin_x + (x*screen_unit);
            hovered_block_screen_y = origin_y + (y*screen_unit);
        }
        if viz_state.inspecting_block_hash == BlockId::Pow(on_screen_bc.block.this_hash) {
            viz_state.inspecting_block_screen_x = origin_x + (x*screen_unit);
            viz_state.inspecting_block_screen_y = origin_y + (y*screen_unit);
        }

        // draw PoW node
        {
            let rad = 0.5*screen_unit * ((2.0 * on_screen_bc.block.txs_n as f32).log2() * 0.25).max(1.0);

            let (pt_x, pt_y) = (origin_x + (x*screen_unit), origin_y + (y*screen_unit));
            if very_zoom_out {
                draw_ctx.rectangle(pt_x - screen_unit*30.0, pt_y, pt_x + screen_unit*5.0, pt_y + screen_unit*2.0, (color&0xFFffFF) | ((color >> 26) << 24));
            } else {
                draw_ctx.circle_square(pt_x, pt_y, rad,  rad  * on_screen_bc.roundness, color);
                let rad2 = 0.5 * rad;
                draw_ctx.circle_square(pt_x, pt_y, rad2, rad2 * on_screen_bc.roundness, color_accent);
            }

            if !finalized {
                draw_ctx.circle_square(pt_x, pt_y, rad * 0.65, rad * on_screen_bc.roundness * 0.65, 0xFF080808);
            }

            // Slashfork activation marker: a small orange badge just below this block,
            // which sits at a user-led slashfork's PoW activation height. Several forked
            // blocks may share that height; each one is marked independently.
            if on_screen_bc.block.is_slashfork_activation {
                let orange = (((on_screen_bc.alpha*255.0) as u32) << 24) | 0xFF8C00;
                let marker_rad = 0.6 * screen_unit;
                draw_ctx.circle_square(pt_x, pt_y + 1.2*screen_unit, marker_rad, marker_rad * on_screen_bc.roundness, orange);
            }
        }

        if very_zoom_out == false {
            let here_text_y = (origin_y + (y - 0.5)*screen_unit);
            if here_text_y <= draw_ctx.window_height as f32 && here_text_y + screen_unit >= 0.0 {
                let w = if on_screen_bc.block.is_best_chain {
                    // hash
                    let text_line_buf;
                    let text_line = if null_hash_is_rectangle {
                        &null_hash_display_string
                    } else {
                        text_line_buf = short_hash(&on_screen_bc.block.this_hash);
                        &text_line_buf
                    };
                    let w = draw_ctx.measure_text_line(FontKind::Mono, screen_unit, &text_line) / screen_unit;
                    draw_ctx.text_line(FontKind::Mono, origin_x + (x - 1.5 - w)*screen_unit, here_text_y as f32, screen_unit, &short_hash(&on_screen_bc.block.this_hash), color);

                    let height_text_buf;
                    let height_text = if null_hash_is_rectangle {
                        "12345"
                    } else {
                        height_text_buf = format!("{}", on_screen_bc.block.this_height);
                        &height_text_buf
                    };
                    // height
                    draw_ctx.text_line(FontKind::Mono, origin_x + (x + 1.5)*screen_unit, here_text_y as f32, screen_unit, height_text, color);
                    w
                } else {
                    // hash
                    let text_line_buf;
                    let text_line = if null_hash_is_rectangle {
                        &null_hash_display_string_star
                    } else {
                        text_line_buf = format!("{}*", &short_hash(&on_screen_bc.block.this_hash));
                        &text_line_buf
                    };
                    let w = draw_ctx.measure_text_line(FontKind::Mono, screen_unit, &text_line) / screen_unit;
                    draw_ctx.text_line(FontKind::Mono, origin_x + (x - 1.5 - w)*screen_unit, here_text_y as f32, screen_unit, &text_line, color);
                    w
                };

                // info lines gated on knowledge: only draw what's real, not placeholders
                let s = screen_unit as f32 * 1.2; // .2 to include padding
                let info_x = origin_x + (x - 1.5 - w)*screen_unit;
                match on_screen_bc.block.knowledge {
                    BcKnowledge::PeerAttested => {
                        let extra_info = format!("claimed @ {} by peers", on_screen_bc.block.this_height);
                        draw_ctx.text_line(FontKind::Mono, info_x, here_text_y + 1.0*s, screen_unit, &extra_info, color);
                    }
                    knowledge => {
                        let extra_info = DateTime::<Utc>::from_timestamp_secs(on_screen_bc.block.utc).unwrap_or(DateTime::<Utc>::MAX_UTC).to_string();
                        let extra_info = &extra_info[..extra_info.len()-4]; // remove " UTC"
                        let extra_info2 = format!("work: 0x{:x}", on_screen_bc.block.work);
                        draw_ctx.text_line(FontKind::Mono, info_x, here_text_y + 1.0*s, screen_unit, extra_info, color);
                        draw_ctx.text_line(FontKind::Mono, info_x, here_text_y + 2.0*s, screen_unit, &extra_info2, color);
                        if knowledge == BcKnowledge::FullBlock {
                            let extra_info3 = format!("size: {} ({})", on_screen_bc.block.serialized_size, (on_screen_bc.block.serialized_size + 37 + 1399) / 1400);
                            draw_ctx.text_line(FontKind::Mono, info_x, here_text_y + 3.0*s, screen_unit, &extra_info3, color);
                        }
                    }
                }
            }

            if let Some(parent) = viz_state.on_screen_bcs.get(&on_screen_bc.block.parent_hash) {
                let px = parent.x;
                let py = parent.y;
                let dx = px-x;
                let dy = py-y;
                let (dx, dy, l) = split_vector(dx, dy);

                draw_ctx.line(
                    origin_x + (x + dx * 2.0) * screen_unit,
                    origin_y + (y + dy * 2.0) * screen_unit,
                    origin_x + (x + dx * (l - 2.0))*screen_unit,
                    origin_y + (y + dy * (l - 2.0) )*screen_unit,
                    arrow_and_line_width,
                    base_color | (((on_screen_bc.alpha*255.0) as u32) << 24),
                );
            }
            if let Some(pointing_at_bft) = viz_state.on_screen_bfts.get(&on_screen_bc.block.points_at_tfc) {
                let px = pointing_at_bft.x;
                let py = pointing_at_bft.y;
                let dx = px-x;
                let dy = py-y;
                let (dx, dy, l) = split_vector(dx, dy);
                let x1 = origin_x + (x + dx * 2.0) * screen_unit;
                let y1 = origin_y + (y + dy * 2.0) * screen_unit;
                let x2 = origin_x + (x + dx * (l - 2.0))*screen_unit;
                let y2 = origin_y + (y + dy * (l - 2.0) )*screen_unit;
                // Don't draw if neither end point is anywhere near on screen.
                if  y1.min(y2) > -2.0 * draw_ctx.window_height as f32 ||
                    y1.max(y2) < 2.0 * draw_ctx.window_height as f32
                {
                    draw_ctx.arrow(
                        x1, y1, x2, y2,
                        arrow_and_line_width, COLOR_BFT_LINK | (((on_screen_bc.alpha*on_screen_bc.bft_arrow_alpha*255.0) as u32) << 24),
                    );
                }
            }
        }
    }

    for on_screen_bft in viz_state.on_screen_bfts.values() {
        let x = on_screen_bft.x;
        let y = on_screen_bft.y;
        let base_color = if viz_blocks.last() == Some(&BlockId::Bft(on_screen_bft.block.this_hash)) {
            COLOR_BRIGHT
        } else {
            COLOR_BFT
        };
        let color = (((on_screen_bft.alpha*255.0) as u32) << 24) | blend_u32(0x000000, base_color, ((1.0 - on_screen_bft.darkness) * 255.0) as u32);

        if hovered_block == BlockId::Bft(on_screen_bft.block.this_hash) {
            hovered_block_screen_x = origin_x + (x*screen_unit);
            hovered_block_screen_y = origin_y + (y*screen_unit);
        }
        if viz_state.inspecting_block_hash == BlockId::Bft(on_screen_bft.block.this_hash) {
            viz_state.inspecting_block_screen_x = origin_x + (x*screen_unit);
            viz_state.inspecting_block_screen_y = origin_y + (y*screen_unit);
        }
        if very_zoom_out {
            draw_ctx.rectangle(origin_x + (x*screen_unit) - screen_unit*5.0, origin_y + (y*screen_unit), origin_x + (x*screen_unit) + screen_unit*30.0, origin_y + (y*screen_unit) + screen_unit*4.0, (color&0xFFffFF) | ((color >> 26) << 24));
        }
        else {
            draw_ctx.circle_square(origin_x + (x*screen_unit), origin_y + (y*screen_unit), screen_unit, screen_unit*on_screen_bft.roundness, color);
        }

        // Slashfork warning marker: a small orange badge a little above and to the
        // right of this block, signalling that the *next* TFC will activate
        // a user-led slashfork.
        if on_screen_bft.block.next_block_is_slashfork {
            let orange = (((on_screen_bft.alpha*255.0) as u32) << 24) | 0xFF8C00;
            let rad = 0.6 * screen_unit;
            draw_ctx.circle_square(origin_x + (x + 1.2)*screen_unit, origin_y + (y - 1.2)*screen_unit, rad, rad*on_screen_bft.roundness, orange);
        }

        if very_zoom_out == false {
            let here_text_y = (origin_y + (y - 0.5)*screen_unit);
            if here_text_y <= draw_ctx.window_height as f32 && here_text_y + screen_unit >= 0.0 {
                // hash
                draw_ctx.text_line(FontKind::Mono, (origin_x + (x + 1.5)*screen_unit) as f32, (origin_y + (y - 0.5)*screen_unit) as f32, screen_unit as f32, &short_hash(&on_screen_bft.block.this_hash), color);

                // height
                let text_line = format!("{}", on_screen_bft.block.this_height);
                let text_line_w = draw_ctx.measure_text_line(FontKind::Mono, screen_unit, &text_line);
                draw_ctx.text_line(FontKind::Mono, origin_x + (x - 1.5)*screen_unit - text_line_w, (origin_y + (y - 0.5)*screen_unit) as f32, screen_unit, &text_line, color);
            }

            if let Some(parent) = viz_state.on_screen_bfts.get(&on_screen_bft.block.parent_hash) {
                let px = parent.x;
                let py = parent.y;
                let dx = px-x;
                let dy = py-y;
                let (dx, dy, l) = split_vector(dx, dy);
                draw_ctx.line(
                    origin_x + (x + dx * 2.0) * screen_unit,
                    origin_y + (y + dy * 2.0) * screen_unit,
                    origin_x + (x + dx * (l - 2.0))*screen_unit,
                    origin_y + (y + dy * (l - 2.0) )*screen_unit,
                    arrow_and_line_width, COLOR_BFT_LINK | (((on_screen_bft.alpha*255.0) as u32) << 24),
                );
            }
            if let Some(pointing_at_bc) = viz_state.on_screen_bcs.get(&on_screen_bft.block.points_at_bc_block) {
                let px = pointing_at_bc.x;
                let py = pointing_at_bc.y;
                let dx = px-x;
                let dy = py-y;
                let (dx, dy, l) = split_vector(dx, dy);
                draw_ctx.arrow(
                    origin_x + (x + dx * 2.0) * screen_unit,
                    origin_y + (y + dy * 2.0) * screen_unit,
                    origin_x + (x + dx * (l - 2.0))*screen_unit,
                    origin_y + (y + dy * (l - 2.0) )*screen_unit,
                    arrow_and_line_width, COLOR_CROSS_LINK | (((on_screen_bft.alpha*255.0) as u32) << 24),
                );
            }
        }
    }

    viz_state.map_origin_y = origin_y;
    viz_state.map_screen_unit = screen_unit;

    if viz_state.last_frame_hovered_hash != hovered_block {
        viz_state.last_frame_hovered_hash = hovered_block;
        if hovered_block != BlockId::None
        { play_sound(SOUND_UI_HOVER, 0.5, 1.0); }
    }

    if !ui.capture && input_ctx.mouse_pressed(BTN_LEFT) && !minimap_scrub_this_frame {
        viz_state.inspecting_block_hash = hovered_block;
        viz_state.inspecting_block_screen_x = hovered_block_screen_x;
        viz_state.inspecting_block_screen_y = hovered_block_screen_y;
        viz_state.block_inspection = None;
    }

    let ww = draw_ctx.window_width as f32;
    let in_center_column =
        mx_scr >= ui.left_pane_px && mx_scr <= ww - ui.right_pane_px;
    let wheelish =
        input_ctx.scroll_delta != (0.0, 0.0) || input_ctx.zoom_delta != 0.0;
    ui.suppress_scroll_for_clay = ((inside_any_minimap && wheelish) || minimap_wheel_scrubbed)
        || ((ui.mouse_pressed_id == ui::Id::CHAIN_MINIMAP_POW || ui.mouse_pressed_id == ui::Id::CHAIN_MINIMAP_POS)
            && input_ctx.mouse_held(BTN_LEFT))
        || (in_center_column && wheelish && !ui.capture);
}

fn split_vector(x: f32, y: f32) -> (f32, f32, f32) {
    let len = f32::sqrt(x*x + y*y);
    if len < 0.0000001 { return (0.0, 0.0, 0.0); }
    (x/len, y/len, len)
}

/// A block on the map, by the hash its own chain names it by: a PoW block's [BlockHash], shown
/// byte-reversed as the RPCs show it, or a TFC's [TFCHash], shown in stored order as
/// the node's logs show it. The hover and the block inspector take either kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum BlockId {
    #[default]
    None,
    Pow(BlockHash),
    Bft(TFCHash),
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

/// A hash as it is shown, cut to its first and last 8 hex digits, for the block map's labels.
pub fn short_hash(hash: &impl std::fmt::Display) -> String {
    let full = hash.to_string();
    format!("{}..{}", &full[..8], &full[full.len() - 8..])
}

/// The mock data's hashes: a counter in the first 8 bytes, as stored.
pub fn mock_hash_bytes(seq: u64) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&seq.to_le_bytes());
    bytes
}
