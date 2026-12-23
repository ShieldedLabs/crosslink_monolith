
use super::*;

use crosslink_visualizer_link::{
    TFCInspection, BftPowHeaderInspection, BlockId, BlockInspection, PowBlockInspection,
    TxInspection,
};
use zebra_chain::value_balance::ValueBalance;

fn node_sync_for_gui(signal: zebra_state::new_network::flyclient::SyncSignal) -> crosslink_visualizer_link::NodeSync {
    use crosslink_visualizer_link as link;
    use zebra_state::new_network::flyclient::{SyncTarget, Unproven};
    link::NodeSync {
        our_tip_height: u64::from(signal.our_tip_height),
        target: match signal.target {
            SyncTarget::AtTip => link::SyncTarget::AtTip,
            SyncTarget::Proven { height, proven_tip_height } => link::SyncTarget::Proven { height: u64::from(height), proven_tip_height: u64::from(proven_tip_height) },
            SyncTarget::Claimed { height, why } => link::SyncTarget::Claimed {
                height: u64::from(height),
                why: match why {
                    Unproven::Near => link::Unproven::Near,
                    Unproven::NoMoreThanOurs => link::Unproven::NoMoreThanOurs,
                    Unproven::Unprovable => link::Unproven::Unprovable,
                    Unproven::Asking => link::Unproven::Asking,
                },
            },
        },
        heavier_fork_below: signal.heavier_fork_height.map(u64::from),
    }
}
use std::cmp::max;

use zcash_primitives::bft::{BftHeight64, BlockHeight64};


/// Max best-chain blocks served per response. Bounds the startup burst (a fresh GUI
/// acks 0, which used to request the entire chain). Must exceed the non-finalized
/// window so the always-served [finalized tip..tip] span is never cut. History below
/// the window is served on demand as the camera reaches the bottom of loaded coverage
/// (bc_want_below).
const BC_PAGE_SIZE: u64 = 1024;
const _: () = assert!(BC_PAGE_SIZE > zebra_state::MAX_BLOCK_REORG_HEIGHT as u64);

/// Max TFCs served per response: a safety cap on the fat-pointer extent.
/// TFCs are served strictly in sync with the PoW blocks served (the extent
/// over their fat pointers, plus BFT_TIP_MARGIN), so this only binds if a single
/// PoW span references an absurd number of TFCs.
const BFT_PAGE_SIZE: usize = 2048;

/// TFCs served above the newest one a served PoW block points at, so just-decided ones (not yet
/// referenced by any PoW block) still appear.
const BFT_TIP_MARGIN: usize = 16;

/// The TFC indices one response serves, from the fat pointers of the PoW blocks it serves. Each
/// pointer is the index of the TFC it names, or None for one the chain (`chain_len` long) does
/// not hold yet; null pointers are left out.
///
/// The [min..max] index extent over a served PoW span covers exactly the TFCs decided over it.
/// Two extents, not one: the near-tip one (window and frontier pages) and the jump one (backfill
/// and PoS-jump pages, plus the wanted height, which may sit arbitrarily deep below the tip). A
/// single extent over both would cover the whole range in between, and its page cap, which cuts
/// the oldest indices, would cut exactly the era that was jumped to. Each is widened by
/// `BFT_TIP_MARGIN` above and cut to `BFT_PAGE_SIZE` from below, so under pressure the tip lane
/// keeps moving and a jumped-to era shows the era asked for.
///
/// Nothing else is served. The newest TFCs stand in for the near-tip extent only when no served
/// block points at a TFC at all, as on a fresh chain. Pointers to TFCs the chain does not hold
/// yet mean it is being restored at startup or caught up from peers: serving its newest TFCs each
/// cycle then would send every TFC in the chain to the GUI as it arrives.
fn served_tfc_indices(
    near_tip: &[Option<usize>],
    jump: &[Option<usize>],
    want: Option<usize>,
    chain_len: usize,
) -> std::collections::BTreeSet<usize> {
    fn extent(pointers: &[Option<usize>]) -> Option<(usize, usize)> {
        let lo = pointers.iter().flatten().min()?;
        let hi = pointers.iter().flatten().max()?;
        Some((*lo, *hi))
    }
    let mut near_tip_extent = extent(near_tip);
    if near_tip.is_empty() && chain_len > 0 {
        near_tip_extent = Some((chain_len.saturating_sub(BFT_TIP_MARGIN), chain_len - 1));
    }
    let mut jump_extent = extent(jump);
    if let Some(want) = want.filter(|&want| want < chain_len) {
        jump_extent = Some(jump_extent.map_or((want, want), |(lo, hi)| (lo.min(want), hi.max(want))));
    }
    let mut indices = std::collections::BTreeSet::new();
    if chain_len == 0 {
        return indices;
    }
    for (lo, hi) in [near_tip_extent, jump_extent].into_iter().flatten() {
        let hi = (hi + BFT_TIP_MARGIN).min(chain_len - 1);
        let lo = lo.max((hi + 1).saturating_sub(BFT_PAGE_SIZE));
        indices.extend(lo..=hi);
    }
    indices
}

fn pow_inspection(block: &Block) -> BlockInspection {
    use zebra_chain::{transaction::Transaction, transparent};
    BlockInspection::Pow(PowBlockInspection {
        hash: BlockHash(block.hash().0),
        height: block.coinbase_height().map(|h| h.0 as u64),
        parent_hash: BlockHash(block.header.previous_block_hash.0),
        time: block.header.time.timestamp(),
        fat_pointer: block.fat_pointer_to_tfc.to_string(),
        transactions: block.transactions.iter().map(|tx| TxInspection {
            hash: format!("{}", tx.hash()),
            is_coinbase: matches!(tx.inputs().first(), Some(transparent::Input::Coinbase { .. })),
            staking_action: match tx.as_ref() {
                Transaction::VCrosslink { staking_action: Some(sa), .. } => Some(format!("{sa}")),
                _ => None,
            },
        }).collect(),
        serialized_hex: {
            let mut bytes = Vec::new();
            let _ = block.zcash_serialize(&mut bytes);
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        },
    })
}

fn bft_inspection(b: &zcash_primitives::bft::TFC) -> BlockInspection {
    BlockInspection::Bft(TFCInspection {
        hash: b.blake3_hash(),
        version: b.version,
        height: b.height,
        previous_hash: b.previous_block_hash(),
        finalization_candidate_height: 0,
        do_not_include_until_bc_height: b.do_not_include_until_bc_height,
        slashforks: b.slashforks.iter().map(|hf| crosslink_visualizer_link::SlashForkInspection {
            pow_activation_height: hf.pow_activation_height,
            bft_certificate_height: hf.bft_certificate_height,
            terminated_finalizers: hf.terminated_finalizers.iter().map(|id| *id).collect(),
        }).collect(),
        pow_headers: b
            .headers
            .iter()
            .enumerate()
            .map(|(i, hdr)| BftPowHeaderInspection {
                height: i as u32,
                hash: BlockHash::from_header_data(hdr),
            })
            .collect(),
    })
}

fn work_from_difficulty(difficulty: zebra_chain::work::difficulty::CompactDifficulty) -> u64 {
    difficulty.to_work()
        .map(|w| u64::try_from(w.as_u128()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// A chain picture read straight out of a `.zeccltf` file, with no node involved.
///
/// The visualizer's usual source is this node's own state, so it can only draw what this
/// node accepted. Several of the states worth drawing are ones it refuses: a best chain
/// that forks below the finalized block is refused by sticky fork choice, and
/// `sidechain_forks` reads only non-finalized state, so nothing of that branch would
/// survive to be served even if it had been admitted. Building the same GUI records from
/// the file's own blocks makes those pictures visible without asking the node to believe
/// them.
///
/// Every LOAD_POW and LOAD_POS in the file is drawn, including ones flagged SHOULD_FAIL:
/// that flag says what the node does with a block, not whether the block can be drawn.
#[allow(dead_code)] // Viewing a .zeccltf file without the node; only its tests use it now.
struct VizScene {
    bc_blocks: Vec<crosslink_visualizer_link::BcBlock>,
    tfcs: Vec<crosslink_visualizer_link::TFC>,
    bc_tip_height: u64,
    bc_finalized_tip_height: u64,
    bft_tip_height: u64,
    instr_strings: Vec<String>,
    pow_by_hash: std::collections::HashMap<zcash_primitives::block::BlockHash, Arc<Block>>,
    bft_by_hash: std::collections::HashMap<zcash_primitives::bft::TFCHash, zcash_primitives::bft::TFC>,
}

#[allow(dead_code)]
impl VizScene {
    fn from_tf(bytes: &[u8], instrs: &[test_format::TFInstr]) -> VizScene {
        use std::collections::{HashMap, HashSet};

        let mut pow: Vec<Arc<Block>> = Vec::new();
        let mut bft: Vec<zcash_primitives::bft::TFC> = Vec::new();
        let mut instr_strings: Vec<String> = Vec::new();

        for instr in instrs {
            instr_strings.push(test_format::TFInstr::string_from_instr(bytes, instr));
            match test_format::tf_read_instr(bytes, instr) {
                Some(test_format::TestInstr::LoadPoW(block)) => pow.push(Arc::new(block)),
                Some(test_format::TestInstr::LoadPoS { block, .. }) => bft.push(block),
                _ => {}
            }
        }

        // Indexes over just this file. Nothing outside it exists, so a block whose parent
        // is absent is a root and its chain simply starts there.
        let mut pow_by_hash: HashMap<zcash_primitives::block::BlockHash, Arc<Block>> = HashMap::new();
        let mut height_of: HashMap<zcash_primitives::block::BlockHash, u64> = HashMap::new();
        for b in &pow {
            let hash = BlockHash(b.hash().0);
            if let Some(height) = b.coinbase_height() {
                height_of.insert(hash, height.0 as u64);
            }
            pow_by_hash.insert(hash, b.clone());
        }

        // Accumulated work along each block's own ancestry within the file, so the
        // heaviest chain can be picked the way fork choice picks it. Iterated to a fixed
        // point rather than recursed: the file's blocks come in whatever order the scene
        // was written in, and a parent may be indexed after its child.
        let mut total_work: HashMap<zcash_primitives::block::BlockHash, u64> = HashMap::new();
        loop {
            let mut settled_one = false;
            for (hash, b) in pow_by_hash.iter() {
                if total_work.contains_key(hash) {
                    continue;
                }
                let parent = BlockHash(b.header.previous_block_hash.0);
                let base = if pow_by_hash.contains_key(&parent) {
                    match total_work.get(&parent) {
                        Some(w) => *w,
                        None => continue, // parent not settled yet; next pass
                    }
                } else {
                    0
                };
                total_work.insert(
                    *hash,
                    base + work_from_difficulty(b.header.difficulty_threshold),
                );
                settled_one = true;
            }
            if !settled_one {
                break;
            }
        }

        // Heaviest chain, with height then hash breaking exact ties so one file always
        // draws the same way.
        let mut best_tip: Option<zcash_primitives::block::BlockHash> = None;
        let mut best_key: (u64, u64, [u8; 32]) = (0, 0, [0; 32]);
        for (hash, work) in total_work.iter() {
            let key = (*work, height_of.get(hash).copied().unwrap_or(0), hash.0);
            if best_tip.is_none() || key > best_key {
                best_tip = Some(*hash);
                best_key = key;
            }
        }

        let ancestry = |from: Option<zcash_primitives::block::BlockHash>| -> HashSet<zcash_primitives::block::BlockHash> {
            let mut set = HashSet::new();
            let mut walk = from;
            while let Some(hash) = walk {
                if !set.insert(hash) {
                    break;
                }
                walk = pow_by_hash
                    .get(&hash)
                    .map(|b| BlockHash(b.header.previous_block_hash.0));
            }
            set
        };
        let best_chain = ancestry(best_tip);

        // The finalized marker this node would publish for these blocks: the newest BFT
        // block's `snapshot`, i.e. the parent of its `headers[0]`. That is
        // `candidate`'s own derivation before the sigma clamp, so the viz shows the point `fin`
        // is heading for rather than a guess of its own.
        let bft_tip_block = bft.iter().max_by_key(|b| b.height);
        let finalized_hash = bft_tip_block
            .filter(|b| !b.headers.is_empty())
            .map(|b| b.snapshot_block_hash());
        let finalized_chain = ancestry(finalized_hash);
        let bc_finalized_tip_height = finalized_hash
            .and_then(|h| height_of.get(&h).copied())
            .unwrap_or(0);

        // Which TFC names each PoW block as its finalization candidate; the newest
        // wins, matching the live path.
        let mut pointed_at_by: HashMap<zcash_primitives::block::BlockHash, u64> = HashMap::new();
        for b in &bft {
            if let Some(hdr) = b.headers.first() {
                pointed_at_by.insert(
                    BlockHash::from_header_data(hdr),
                    BftHeight64::from(b.height).0,
                );
            }
        }

        let slashfork_activation_heights: HashSet<u64> = bft
            .iter()
            .flat_map(|b| b.slashforks.iter().map(|hf| hf.pow_activation_height.0))
            .collect();

        let mut bc_blocks: Vec<crosslink_visualizer_link::BcBlock> = Vec::new();
        for b in &pow {
            let this_hash = BlockHash(b.hash().0);
            let this_height = height_of.get(&this_hash).copied().unwrap_or(0);
            bc_blocks.push(crosslink_visualizer_link::BcBlock {
                this_hash,
                parent_hash: BlockHash(b.header.previous_block_hash.0),
                this_height,
                txs_n: b.transactions.len(),
                is_best_chain: best_chain.contains(&this_hash),
                is_finalized: finalized_chain.contains(&this_hash),
                knowledge: crosslink_visualizer_link::BcKnowledge::FullBlock,
                points_at_tfc: b.fat_pointer_to_tfc.points_at_block_hash(),
                pointed_at_by_bft_height: pointed_at_by
                    .get(&this_hash)
                    .copied()
                    .unwrap_or(u64::MAX),
                work: work_from_difficulty(b.header.difficulty_threshold),
                utc: b.header.time.timestamp(),
                serialized_size: b.zcash_serialized_size(),
                is_slashfork_activation: slashfork_activation_heights.contains(&this_height),
            });
        }

        let slashfork_bft_heights: HashSet<u64> = bft
            .iter()
            .filter(|b| !b.slashforks.is_empty())
            .map(|b| BftHeight64::from(b.height).0)
            .collect();
        let mut tfcs: Vec<crosslink_visualizer_link::TFC> = Vec::new();
        let mut bft_by_hash: HashMap<zcash_primitives::bft::TFCHash, zcash_primitives::bft::TFC> = HashMap::new();
        for b in &bft {
            if b.headers.is_empty() {
                continue;
            }
            let candidate_hash = b.snapshot_block_hash();
            let this_hash = b.blake3_hash();
            bft_by_hash.insert(this_hash, b.clone());
            tfcs.push(crosslink_visualizer_link::TFC {
                this_hash,
                parent_hash: b.previous_block_hash(),
                this_height: BftHeight64::from(b.height).0,
                points_at_bc_block: candidate_hash,
                points_at_bc_height: height_of.get(&candidate_hash).copied().unwrap_or(0),
                // Every carried header is a confirmation now: the snapshot is the parent of
                // headers[0] and is not itself carried, so none of them is skipped.
                proving_blocks: b
                    .headers
                    .iter()
                    .map(|x| crosslink_visualizer_link::ProvingHeader {
                        hash: BlockHash::from_header_data(x),
                        parent_hash: x.prev_block,
                        utc: x.time as i64,
                        work: work_from_difficulty(
                            zebra_chain::work::difficulty::CompactDifficulty(x.bits),
                        ),
                    })
                    .collect(),
                next_block_is_slashfork: slashfork_bft_heights.contains(&BftHeight64::from(b.height).next().0),
            });
        }

        VizScene {
            bc_tip_height: best_tip.and_then(|h| height_of.get(&h).copied()).unwrap_or(0),
            bc_finalized_tip_height,
            bft_tip_height: bft.iter().map(|b| BftHeight64::from(b.height).0).max().unwrap_or(0),
            bc_blocks,
            tfcs,
            instr_strings,
            pow_by_hash,
            bft_by_hash,
        }
    }

    fn response(
        &self,
        request: &crosslink_visualizer_link::RequestToZebra,
        reset_blocks: bool,
    ) -> crosslink_visualizer_link::ResponseFromZebra {
        let mut response = crosslink_visualizer_link::ResponseFromZebra::_0();
        response.view_mode = true;
        response.reset_blocks = reset_blocks;
        // The whole scene every cycle: these files are tens of blocks, so none of the
        // paging the live path needs applies.
        response.bc_blocks = self.bc_blocks.clone();
        response.tfcs = self.tfcs.clone();
        response.bc_tip_height = self.bc_tip_height;
        response.bc_finalized_tip_height = self.bc_finalized_tip_height;
        response.bft_tip_height = self.bft_tip_height;
        response.start_bc_height = self
            .bc_blocks
            .iter()
            .map(|b| b.this_height)
            .min()
            .unwrap_or(0);
        response.instr_strings = self.instr_strings.clone();
        response.instr_done_n = self.instr_strings.len();

        match request.want_to_inspect_block {
            BlockId::None => {}
            BlockId::Pow(hash) => if let Some(b) = self.pow_by_hash.get(&hash) {
                response.what_block_it_is = request.want_to_inspect_block;
                response.block_inspection = pow_inspection(b.as_ref());
            },
            BlockId::Bft(hash) => if let Some(b) = self.bft_by_hash.get(&hash) {
                response.what_block_it_is = request.want_to_inspect_block;
                response.block_inspection = bft_inspection(b);
            },
        }

        response
    }
}

/// The instruction strings of the test-format file loaded last, shown by every visualizer.
pub static LOADED_INSTR_STRINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Parse and format the test outside the peer lock. Only publish and start it if
/// the caller still has a live connection when it invokes the returned closure.
pub(super) fn prepare_test_format(tfl_handle: NodeHandle, bytes: Vec<u8>) -> Result<impl FnOnce(), String> {
    let tf = test_format::TF::read_from_bytes(&bytes)?;
    let instructions = tf.instrs.iter()
        .map(|instr| test_format::TFInstr::string_from_instr(&bytes, instr))
        .collect();
    Ok(move || {
        *LOADED_INSTR_STRINGS.lock().unwrap() = instructions;
        *TEST_INSTR_C.lock().unwrap() = 0;
        TEST_FAILED_INSTR_IDXS.lock().unwrap().clear();
        tokio::task::spawn(async move {
            test_format::read_instrs(tfl_handle, &bytes, &tf.instrs, test_format::ReadOptions::UNTRUSTED).await;
        });
    })
}

/// Answers visualizer requests from the node's state. One per client: it remembers what that
/// client has acknowledged and which TFCs it has already resolved.
pub struct VizResponder {
    tfl_handle: NodeHandle,
    params: ZcashCrosslinkParameters,
    /// What the subscribed client is known to hold ([crosslink_visualizer_link::DeltaEncoder]):
    /// the window starts there instead of a page below the tip.
    client_holds: Option<crosslink_visualizer_link::ClientHolds>,
    skipped_windows_n: u64,
    // Finalization-candidate info per TFC, checked exactly once per block:
    // bft_candidate_hashes[i] caches the candidate hash of tfcs[i] for all
    // i < bft_checked_n. The fully-checked range only advances past real blocks;
    // an empty-headers placeholder block (see handle_new_decided_tfc) stalls
    // it until filled in, which is safe because only placeholders are ever
    // overwritten. Candidate heights resolve from the state into
    // bft_candidate_heights; hashes whose lookup failed (candidate not yet synced)
    // wait in bft_unresolved_heights and retry a few per cycle.
    bft_checked_n: usize,
    bft_candidate_hashes: Vec<zcash_primitives::block::BlockHash>,
    // Inverse of bft_candidate_hashes: candidate PoW hash -> the BFT height pointing
    // at it (latest wins when several share a candidate). Served on each PoW block as
    // pointed_at_by_bft_height, so the GUI can tell that a block it already holds
    // should have a TFC beside it, and fetch eras its page response missed.
    bft_pointing_heights: std::collections::HashMap<zcash_primitives::block::BlockHash, u64>,
    bft_candidate_heights: std::collections::HashMap<zcash_primitives::block::BlockHash, u64>,
    bft_unresolved_heights: std::collections::HashSet<zcash_primitives::block::BlockHash>,
    bft_resolved_at_tip: u64, // PoW tip at the last resolution round
    // TFCs a response would have served but held back, because the GUI could not place them
    // without their candidate's height. Those heights are looked up first in the next cycle,
    // each at most once per PoW tip.
    bft_held_back: Vec<zcash_primitives::block::BlockHash>,
    bft_held_back_tried: std::collections::HashSet<zcash_primitives::block::BlockHash>,
    bft_held_back_tried_at_tip: u64,
    // Makes the client's screen start empty. Set when the picture's source changes; nothing
    // sets it now that viewing a file happens client-side.
    live_reset: bool,
    // Stake and fat-pointer signers at the PoW tip. Refreshed when that tip's hash changes;
    // an unchanged tip cannot have grown a new validator set.
    bc_tip_roster: Vec<crosslink_visualizer_link::WalletRosterMember>,
    bc_tip_signers: Vec<zcash_primitives::bft::PubKeyID>,
    bc_tip_roster_hash: Option<ZebBlockHash>,
}

impl VizResponder {
    pub fn new(
        tfl_handle: NodeHandle,
        params: ZcashCrosslinkParameters,
    ) -> Self {
        Self {
            tfl_handle,
            params,
            client_holds: None,
            skipped_windows_n: 0,
            bft_checked_n: 0,
            bft_candidate_hashes: Vec::new(),
            bft_pointing_heights: std::collections::HashMap::new(),
            bft_candidate_heights: std::collections::HashMap::new(),
            bft_unresolved_heights: std::collections::HashSet::new(),
            bft_resolved_at_tip: u64::MAX,
            bft_held_back: Vec::new(),
            bft_held_back_tried: std::collections::HashSet::new(),
            bft_held_back_tried_at_tip: u64::MAX,
            live_reset: false,
            bc_tip_roster: Vec::new(),
            bc_tip_signers: Vec::new(),
            bc_tip_roster_hash: None,
        }
    }

    /// Tells the responder what the client holds, `None` for nothing known. Set before each
    /// [respond](Self::respond); the client is sent only changes, so a window from what it
    /// holds is enough.
    pub fn set_client_holds(&mut self, holds: Option<crosslink_visualizer_link::ClientHolds>) {
        self.client_holds = holds;
    }

    /// The answer to one request, or `None` when there is none this time (the node's state is
    /// not readable yet); the client asks again.
    ///
    /// The request's file paths (load, view, serialize) and `bft_pause` belonged to the
    /// in-process window and are ignored: a remote client loads, exports and pauses through
    /// authorized control calls (see `stp_service`).
    pub async fn respond(&mut self, request: &crosslink_visualizer_link::RequestToZebra) -> Option<crosslink_visualizer_link::ResponseFromZebra> {
        let call = self.tfl_handle.call.clone();
        let params = self.params;

        let Ok(StateReadResponse::TipPoolValues { value_balance, .. }) = call.read_state(StateReadRequest::TipPoolValues).await
        else {
            return None;
        };
        let ironwood_pool_balance = value_balance.ironwood_amount().zatoshis();
        let staking_delegated_pool_balance = value_balance.staking_delegated_amount().zatoshis();
        let staking_undelegated_pool_balance = value_balance.staking_undelegated_amount().zatoshis();
        let finalizer_banks: Vec<(PubKeyID, u64)> =
            if let Ok(StateReadResponse::FinalizerRewardBalances(banks)) = call.read_state(StateReadRequest::FinalizerRewardBalances).await {
                banks
            } else {
                Vec::new()
            };

        let Ok(StateResponse::Tip(Some(tip_height_hash))) = call.state(StateRequest::Tip).await
        else {
            return None;
        };
        let bc_tip_height: u64 = tip_height_hash.0.0 as u64;

        let mempool_tx_strings: Vec<String> = if let Ok(MempoolResponse::FullTransactions { transactions, .. }) =
            call.mempool(MempoolRequest::FullTransactions).await
        {
            transactions.iter().map(|tx| {
                use zebra_chain::transaction::Transaction;
                let txid = tx.transaction.transaction.hash().to_string();
                let mut s = format!("{}..{}", &txid[..8], &txid[txid.len() - 8..]);
                if let Transaction::VCrosslink { staking_action: Some(sa), .. } = tx.transaction.transaction.as_ref() {
                    s.push_str(&format!(" {sa}"));
                }
                s
            }).collect()
        } else {
            Vec::new()
        };

        // Keep the window covering the whole non-finalized span [finalized tip..tip]:
        // sidechain forks root above the finalized tip and BFT finalization candidates
        // lag the PoW tip, so anchoring both on screen needs these best-chain blocks
        // resent every cycle. Never cut that span out of the window, even when finality lags
        // the PoW tip by more than a page (that lag is exactly what this visualizer
        // should show): the page cap only bounds ack-lag. While finality is still
        // unknown (fresh restart) the ack alone bounds the window; corrects itself
        // on the first decided-block ingest.
        let page_lo = (bc_tip_height + 1).saturating_sub(BC_PAGE_SIZE);
        let finalized_lo = zebra_state::new_network::fin::fin()
            .map(|(h, _)| h.0 as u64)
            .unwrap_or(u64::MAX);
        // lo = ack clamped to [page_lo, finalized_lo]; when finality lags below the
        // page floor, the trailing min wins and the window extends down to it,
        // bounded at a few pages: a restart mid-finality-catch-up can leave
        // `fin` a whole chain below the tip, and an unbounded window
        // would then serve everything down to ~0 every cycle.
        let sanity_lo = (bc_tip_height + 1).saturating_sub(4 * BC_PAGE_SIZE);
        //
        // A client known to hold a best chain that is still the best chain up to its tip has
        // every block below that tip: only what changed must be in the window. That is the
        // new blocks above its tip and the blocks finalized since its finalized height, so the
        // window starts at the lower of the two. A tip that left the best chain falls back to
        // the window down to `fin`, which holds the fork point, as forks root above finality.
        let mut ack = 0;
        let mut delta_lo = None;
        if let Some(holds) = self.client_holds {
            ack = holds.bc_tip_height;
            // a client more than a page behind gets the page below the tip, as a new one
            if let Some(hash) = holds.bc_tip_hash.filter(|_| holds.bc_tip_height >= page_lo) {
                if let Ok(StateResponse::Depth(Some(_))) = call.state(StateRequest::Depth(ZebBlockHash(hash))).await {
                    let changed_from = if holds.bc_finalized_tip_height > 0 {
                        holds.bc_finalized_tip_height.min(holds.bc_tip_height)
                    } else {
                        holds.bc_tip_height
                    };
                    // finality that lags by more than a page still gets its flags updated,
                    // within the same bound as below
                    delta_lo = Some(changed_from.max(sanity_lo).min(bc_tip_height));
                }
            }
        }
        let req_lo_height = ZebBlockHeight(match delta_lo {
            Some(lo) => lo,
            None => ack.max(page_lo).min(finalized_lo).max(sanity_lo).min(bc_tip_height),
        } as u32);

        // Anchored on the same tip hash this response reports, so every block in it
        // belongs to the one chain the GUI is being told about. A tip that flipped in
        // the last few milliseconds leaves this one cycle stale, and self-corrects.
        let window_len = (bc_tip_height - req_lo_height.0 as u64 + 1) as u32;
        let seq_blocks = tfl_block_sequence(&call, tip_height_hash.1, tip_height_hash.0, req_lo_height, window_len).await;
        if seq_blocks.is_empty() {
            // The anchor left the state between the tip read and this one. Ordinary
            // during a reorganization; kept visible, and quiet, in case it is not.
            self.skipped_windows_n += 1;
            if self.skipped_windows_n == 1 || self.skipped_windows_n % 1000 == 0 {
                info!("no block sequence for [{}..{}], {} skipped", req_lo_height.0, bc_tip_height, self.skipped_windows_n);
            }
            return None;
        }
        self.skipped_windows_n = 0;
        let lo_height = seq_blocks[0].0;


        // Blocks peers claim to have (from the new_network STATUS exchange) that we
        // don't: shown by the GUI as PeerAttested at their claimed heights. The sync
        // loop filters against our near-tip chains when publishing (see
        // PEER_ATTESTED_BLOCKS for the deep no-overlap caveat), and the GUI drops
        // claims for blocks already on screen; same data serves every response below.
        let bc_attested: Vec<(zcash_primitives::block::BlockHash, zcash_primitives::block::BlockHash, u64)> = zebra_state::new_network::PEER_ATTESTED_BLOCKS
            .lock()
            .unwrap()
            .iter()
            .map(|sb| (BlockHash(sb.this_hash.0), BlockHash(sb.parent_hash.0), sb.this_height as u64))
            .collect();

        // Advance the fully-checked range of TFCs: each block's finalization-
        // candidate hash is computed exactly once, then never re-checked. The
        // internal lock is held only for the scan; state lookups await outside it.
        // Steady-state this touches nothing but newly decided blocks.
        {
            {
                let internal = zebra_state::new_network::bft::bft_chain().read().unwrap();
                // bounded per cycle so a bulk load (PoS store replay) doesn't hash the
                // whole chain under one lock hold
                // (blocks older than the ones held in memory are read from the database)
                let scan_end = (self.bft_checked_n + 512).min(internal.blocks.len());
                for b in zebra_state::new_network::bft::decided_blocks(&internal, self.bft_checked_n, scan_end - self.bft_checked_n) {
                    if b.headers.is_empty() { break; } // placeholder: recheck once filled
                    let hash = b.snapshot_block_hash();
                    self.bft_candidate_hashes.push(hash);
                    self.bft_pointing_heights.insert(hash, self.bft_checked_n as u64);
                    if !self.bft_candidate_heights.contains_key(&hash) {
                        self.bft_unresolved_heights.insert(hash);
                    }
                    self.bft_checked_n += 1;
                }
            }
            if bc_tip_height != self.bft_held_back_tried_at_tip {
                self.bft_held_back_tried_at_tip = bc_tip_height;
                self.bft_held_back_tried.clear();
            }
            for hash in std::mem::take(&mut self.bft_held_back).into_iter().take(BFT_PAGE_SIZE) {
                if self.bft_candidate_heights.contains_key(&hash) || !self.bft_held_back_tried.insert(hash) {
                    continue;
                }
                if let Ok(StateResponse::BlockHeader { height, .. }) =
                    call.state(StateRequest::BlockHeader(zebra_state::HashOrHeight::Hash(ZebBlockHash(hash.0).into()))).await
                {
                    self.bft_candidate_heights.insert(hash, height.0 as u64);
                    self.bft_unresolved_heights.remove(&hash);
                }
            }
            // retry a bounded batch; the set drains as candidates sync into the
            // state. Only when the chain has grown since the last round: an
            // unresolved candidate can only become resolvable when new blocks
            // arrive, so retrying against an unchanged chain is pure cost
            // (PoW catch-up used to pay hundreds of doomed lookups per cycle).
            if !self.bft_unresolved_heights.is_empty() && bc_tip_height != self.bft_resolved_at_tip {
                self.bft_resolved_at_tip = bc_tip_height;
                let pending: Vec<zcash_primitives::block::BlockHash> = self.bft_unresolved_heights.iter().copied().take(256).collect();
                for hash in pending {
                    if let Ok(StateResponse::BlockHeader { height, .. }) =
                        call.state(StateRequest::BlockHeader(zebra_state::HashOrHeight::Hash(ZebBlockHash(hash.0).into()))).await
                    {
                        self.bft_candidate_heights.insert(hash, height.0 as u64);
                        self.bft_unresolved_heights.remove(&hash);
                    }
                }
            }
        }

        // Finality-frontier page: when finality lags more than the window's sanity
        // bound below the tip (BFT catch-up), the finalization-candidate region falls
        // out of the served window and the GUI can only show it as header ghosts and
        // peer claims. Serve one page of real best-chain blocks up from the finalized
        // tip so the region the BFT chain points at stays real; it chases the frontier
        // upward as finality catches up, and disappears once the window covers it.
        // Anchored on the same tip hash as the window, like the backfill page below.
        let mut frontier_blocks: Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> = Vec::new();
        if finalized_lo < sanity_lo {
            let lo_h = ZebBlockHeight(finalized_lo as u32);
            let hi_h = ZebBlockHeight((finalized_lo + BC_PAGE_SIZE - 1).min(sanity_lo - 1) as u32);
            frontier_blocks = tfl_block_sequence(&call, tip_height_hash.1, hi_h, lo_h, BC_PAGE_SIZE as u32).await;
        }

        // Backfill: the GUI can see the bottom of its loaded chain; serve the next
        // page of older blocks so coverage extends downward contiguously.
        // Fetched before taking the internal lock since state calls await.
        //
        // Anchored on the same tip hash as the window above, so the two pages are
        // from one chain and join. If that tip is gone by now this comes back empty
        // and the GUI asks again, which beats splicing in a page from elsewhere.
        let mut backfill_blocks: Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> = Vec::new();
        if request.bc_want_below > 0 && request.bc_want_below <= bc_tip_height {
            let hi_h = ZebBlockHeight((request.bc_want_below - 1) as u32);
            let lo_h = ZebBlockHeight(hi_h.0.saturating_sub(BC_PAGE_SIZE as u32 - 1));
            backfill_blocks = tfl_block_sequence(&call, tip_height_hash.1, hi_h, lo_h, BC_PAGE_SIZE as u32).await;
        }

        // PoS jump: the GUI wants a BFT height whose era may be nowhere near the
        // PoW blocks otherwise served. Serve the PoW page around its finalization
        // candidate; the jump extent below then pulls the era's TFCs in via
        // this page's fat pointers. A candidate whose height hasn't resolved yet
        // serves nothing and the GUI re-asks. Anchored on the tip hash like the
        // pages above.
        let mut pos_jump_blocks: Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> = Vec::new();
        if request.bft_want_height != u64::MAX {
            let candidate_height = self.bft_candidate_hashes.get(request.bft_want_height as usize)
                .and_then(|hash| self.bft_candidate_heights.get(hash))
                .copied();
            if let Some(ch) = candidate_height {
                // a little above the candidate, so the blocks whose fat pointers
                // name the target and its successors ride along
                let hi_h = ZebBlockHeight((ch + 64).min(bc_tip_height) as u32);
                let lo_h = ZebBlockHeight(hi_h.0.saturating_sub(BC_PAGE_SIZE as u32 - 1));
                pos_jump_blocks = tfl_block_sequence(&call, tip_height_hash.1, hi_h, lo_h, BC_PAGE_SIZE as u32).await;
            }
        }

        // Forks alongside the best chain, each read as its own sequence anchored on
        // its tip: a real branch with real heights whose lowest block is the child
        // of a best-chain block in the same response. A fork rooted below the page
        // cap (finality stalled by more than a page) is served from its tip down and
        // renders unattached, like anything else below the window. Overlaps — forks
        // of forks, or a reorganization between the window read and this one — send
        // a block twice; the GUI keys blocks by hash and merges, so no dedup here.
        let mut fork_blocks: Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> = Vec::new();
        if let Ok(StateReadResponse::SidechainForks(forks)) =
            call.read_state(StateReadRequest::SidechainForks).await
        {
            for fork in forks {
                fork_blocks.extend(tfl_block_sequence(
                    &call, fork.tip_hash, fork.tip_height, fork.fork_height, BC_PAGE_SIZE as u32,
                ).await);
            }
        }

        if self.bc_tip_roster_hash != Some(tip_height_hash.1) {
            if let Ok(StateReadResponse::CrosslinkBcTipRoster { roster, signers }) =
                call.read_state(StateReadRequest::CrosslinkBcTipRoster).await
            {
                self.bc_tip_roster = roster
                    .into_iter()
                    .map(|member| crosslink_visualizer_link::WalletRosterMember {
                        pub_key: member.pub_key,
                        voting_power: member.voting_power,
                        txids: Vec::new(),
                        finalizer_address: member.finalizer_address,
                    })
                    .collect();
                self.bc_tip_signers = signers.into_iter().collect();
                self.bc_tip_roster_hash = Some(tip_height_hash.1);
            }
        }

        let mut response = {
        let internal = zebra_state::new_network::bft::bft_chain().read().unwrap();
        let mut response = crosslink_visualizer_link::ResponseFromZebra::_0();
        response.reset_blocks = self.live_reset;
        self.live_reset = false;
        response.bc_attested = bc_attested.clone();
        response.bft_recency = zebra_state::new_network::bft::bft_recency_status(); // TODO: do we want a better way of communicating singleton data
        {
            // Terminated finalizers, derived the same way tenderlink filters its roster:
            // a pure function of the slashfork schedule at the current working height (the
            // next block to decide) and the roster watermark. Identical source
            // means the viz display and the actual consensus roster always agree.
            let working_bft_height = BftHeight64::from_index(internal.blocks.len());
            let finalized_bc_height = internal.tip.as_ref().and_then(|tip| tip.roster_watermark)
                .map_or(BlockHeight64(0), BlockHeight64::from);
            response.blacklisted_finalizers = zebra_state::new_network::bft::terminated_finalizers_at(
                &self.tfl_handle.slashforks, working_bft_height, finalized_bc_height,
            )
            .iter()
            .copied()
            .collect();
        }
        response.bc_tip_height = bc_tip_height;
        response.bc_finalized_tip_height = if let Some(fin) = zebra_state::new_network::fin::fin() {
            fin.0.0 as u64
        } else {
            0
        };
        response.bft_tip_height = (internal.blocks.len() as u64).saturating_sub(1);
        response.peer_strings = zebra_state::new_network::bft::bft_peer_strings();
        response.pow_peer_count = zebra_state::new_network::POW_PEERS.borrow().len();
        response.node_sync = node_sync_for_gui(*zebra_state::new_network::SYNC_SIGNAL.lock().unwrap());
        response.mempool_tx_strings = mempool_tx_strings.clone();
        response.pos_tip_signers = internal.signer_identities(&internal.fat_pointer_to_tip());
        response.bc_tip_roster = self.bc_tip_roster.clone();
        response.bc_tip_signers = self.bc_tip_signers.clone();
        response.instr_strings = LOADED_INSTR_STRINGS.lock().unwrap().clone();
        response.instr_done_n = *TEST_INSTR_C.lock().unwrap();
        response.instr_failed = TEST_FAILED_INSTR_IDXS.lock().unwrap().clone();

        response.ironwood_pool_balance = ironwood_pool_balance;
        response.staking_delegated_pool_balance = staking_delegated_pool_balance;
        response.staking_undelegated_pool_balance = staking_undelegated_pool_balance;
        response.finalizer_banks = finalizer_banks.clone();

        response.start_bc_height = lo_height.0 as u64; // actual window start, may be below ack

        let push_bc_block = |response: &mut crosslink_visualizer_link::ResponseFromZebra,
                             height: &ZebBlockHeight,
                             hash: &ZebBlockHash,
                             bc: &Block,
                             is_best_chain: bool| {
            let this_hash = BlockHash(hash.0);
            if request.want_to_inspect_block == BlockId::Pow(this_hash) {
                response.what_block_it_is = BlockId::Pow(this_hash);
                response.block_inspection = pow_inspection(bc);
            }
            // Whether the picture calls a block finalized is settled here rather
            // than by the drawing code, which cannot express the case that matters:
            // a finalized block that is not on the best chain. This node never holds
            // that state, but a viewed file can.
            let is_finalized =
                is_best_chain && height.0 as u64 <= response.bc_finalized_tip_height;
            response.bc_blocks.push(crosslink_visualizer_link::BcBlock {
                this_hash,
                parent_hash: BlockHash(bc.header.previous_block_hash.0),
                this_height: height.0 as u64,
                txs_n: bc.transactions.len(),
                is_best_chain,
                is_finalized,
                knowledge: crosslink_visualizer_link::BcKnowledge::FullBlock,
                points_at_tfc: bc.fat_pointer_to_tfc.points_at_block_hash(),
                pointed_at_by_bft_height: self.bft_pointing_heights.get(&this_hash).copied().unwrap_or(u64::MAX),
                work: bc.header.difficulty_threshold.to_work()
                    .map(|w| u64::try_from(w.as_u128()).unwrap_or(u64::MAX))
                    .unwrap_or(0xdeadbeef),
                utc: bc.header.time.timestamp(),
                serialized_size: bc.zcash_serialized_size(),
                // Flag this block when it sits at a slashfork's PoW activation height.
                // Many forks may share that height; each is flagged independently.
                is_slashfork_activation: self.tfl_handle.slashforks.iter()
                    .any(|hf| hf.pow_activation_height == BlockHeight64::from(*height)),
            });
        };

        for (height, hash, bc) in seq_blocks.iter() {
            push_bc_block(&mut response, height, hash, bc, true);
        }
        // backfill page (older best-chain blocks the GUI's camera wants),
        // finality-frontier page (real blocks where the BFT candidates point),
        // and PoS-jump page (blocks around a wanted BFT era's candidate)
        for (height, hash, bc) in backfill_blocks.iter().chain(frontier_blocks.iter()).chain(pos_jump_blocks.iter()) {
            push_bc_block(&mut response, height, hash, bc, true);
        }
        for (height, hash, bc) in fork_blocks.iter() {
            push_bc_block(&mut response, height, hash, bc, false);
        }

        // Each non-null fat pointer of a served PoW block, as the index of the TFC it
        // names, or None for one this chain does not hold yet.
        let bft_hash_to_height = &internal.hash_to_height;
        let pointers = |lists: &[&Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)>]| -> Vec<Option<usize>> {
            lists.iter().flat_map(|list| list.iter()).filter_map(|(_, _, bc)| {
                let ptr = bc.fat_pointer_to_tfc.points_at_block_hash();
                (ptr.0 != [0u8; 32]).then(|| bft_hash_to_height.get(&ptr).map(|h| h.index()))
            }).collect()
        };
        let bft_indices = served_tfc_indices(
            &pointers(&[&seq_blocks, &frontier_blocks]),
            &pointers(&[&backfill_blocks, &pos_jump_blocks]),
            (request.bft_want_height != u64::MAX).then_some(request.bft_want_height as usize),
            internal.blocks.len(),
        );

        for i in bft_indices {
            // a block older than the ones held in memory is read from the database
            let Some(b) = zebra_state::new_network::bft::decided_block(&internal, i) else { continue; };
            let b = &*b;
            // Out-of-order BFT ingest pads the chain with empty-headers placeholder
            // blocks; nothing to show until the real block arrives.
            if b.headers.is_empty() { continue; }
            // cached for the fully-checked range; blocks past a stalled
            // placeholder (catch-up) compute on the fly until checked
            let candidate_hash = self.bft_candidate_hashes.get(i).copied().unwrap_or_else(||
                b.snapshot_block_hash());
            // past a stalled placeholder the fully-checked scan hasn't seen this
            // hash, so enqueue it here: resolution must still learn its height
            // or the block positions at 0 forever
            if !self.bft_candidate_heights.contains_key(&candidate_hash) {
                self.bft_unresolved_heights.insert(candidate_hash);
            }
            // The GUI places a TFC at its candidate's height, and one sent without it
            // would fly in from the top of the screen and sit there.
            let Some(candidate_height) = self.bft_candidate_heights.get(&candidate_hash).copied() else {
                self.bft_held_back.push(candidate_hash);
                continue;
            };
            let this_hash = b.blake3_hash();
            if request.want_to_inspect_block == BlockId::Bft(this_hash) {
                response.what_block_it_is = BlockId::Bft(this_hash);
                response.block_inspection = bft_inspection(b);
            }
            response.tfcs.push(crosslink_visualizer_link::TFC {
                this_hash: this_hash,
                parent_hash: b.previous_block_hash(),
                this_height: i as u64,
                points_at_bc_block: candidate_hash,
                points_at_bc_height: candidate_height,
                // full header data, so the GUI can show proven blocks it never received
                proving_blocks: b.headers.iter().skip(1).map(|x| crosslink_visualizer_link::ProvingHeader {
                    hash: BlockHash::from_header_data(x),
                    parent_hash: x.prev_block,
                    utc: x.time as i64,
                    work: work_from_difficulty(zebra_chain::work::difficulty::CompactDifficulty(x.bits)),
                }).collect(),
                // Foreknowledge from the slashfork schedule (known at startup, not from
                // the next block): flag this block when a slashfork activates at the next
                // BFT height, so the GUI can warn before the slashfork block exists.
                next_block_is_slashfork: self.tfl_handle.slashforks.iter()
                    .any(|hf| hf.bft_certificate_height == BftHeight64::from_index(i).next()),
            });

            // TODO: compute the finalized tip height!
        };
        response
        }; // The BFT chain lock ends here, before any await, so the future stays Send.

        // NOTE(Giovanni): fallback to find the block in the BC and BFT chains.
        // The request names the block's kind, so it is looked up in that chain alone.
        if response.what_block_it_is == BlockId::None {
            let want = request.want_to_inspect_block;
            match want {
                BlockId::None => {}
                BlockId::Pow(hash) => if let Some(bc) = block_from_hash(&call, ZebBlockHash(hash.0)).await {
                    response.what_block_it_is = want;
                    response.block_inspection = pow_inspection(bc.as_ref());
                },
                BlockId::Bft(hash) => {
                    let internal = zebra_state::new_network::bft::bft_chain().read().unwrap();
                    if let Some(b) = zebra_state::new_network::bft::decided_block_by_hash(&internal, hash) {
                        response.what_block_it_is = want;
                        response.block_inspection = bft_inspection(&b);
                    }
                }
            }
        }

        Some(response)
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;

    /// The scenes are written by `crosslink_write_finality_diagram_scenes` in zebrad's
    /// `tests/crosslink.rs` and committed beside the other test-format data.
    fn scene(name: &str) -> VizScene {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../crosslink-test-data")
            .join(name);
        let (bytes, tf) = test_format::TF::read_from_file(&path)
            .unwrap_or_else(|err| panic!("reading {}: {}", path.display(), err));
        VizScene::from_tf(&bytes, &tf.instrs)
    }

    fn at_height(scene: &VizScene, height: u64) -> Vec<&crosslink_visualizer_link::BcBlock> {
        scene.bc_blocks.iter().filter(|b| b.this_height == height).collect()
    }

    fn best_heights(scene: &VizScene) -> Vec<u64> {
        let mut heights: Vec<u64> = scene
            .bc_blocks
            .iter()
            .filter(|b| b.is_best_chain)
            .map(|b| b.this_height)
            .collect();
        heights.sort_unstable();
        heights
    }

    fn finalized_heights(scene: &VizScene) -> Vec<u64> {
        let mut heights: Vec<u64> = scene
            .bc_blocks
            .iter()
            .filter(|b| b.is_finalized)
            .map(|b| b.this_height)
            .collect();
        heights.sort_unstable();
        heights
    }

    #[test]
    fn diagram_scene_1_puts_the_marker_on_p5() {
        let scene = scene("finality_diagram_1_candidate.zeccltf");

        assert_eq!(scene.bc_blocks.len(), 10);
        assert_eq!(scene.bc_tip_height, 10);
        assert_eq!(best_heights(&scene), (1..=10).collect::<Vec<_>>());

        assert_eq!(scene.tfcs.len(), 3);
        assert_eq!(scene.bft_tip_height, 2);

        // The diagram's fin.
        assert_eq!(scene.bc_finalized_tip_height, 5);
        assert_eq!(finalized_heights(&scene), (1..=5).collect::<Vec<_>>());

        // Each TFC's snapshot is the parent of the deepest header of its window:
        // P3, P4, P5 for bft0, bft1, bft2.
        let mut by_height = scene.tfcs.clone();
        by_height.sort_by_key(|b| b.this_height);
        assert_eq!(
            by_height.iter().map(|b| b.points_at_bc_height).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );

        // P7 cites bft0, P8 cites bft1, P9..P10 cite bft2: a context_bft that never
        // regresses, which is the Extension rule this node enforces.
        for (height, bft_index) in [(7u64, 0usize), (8, 1), (9, 2), (10, 2)] {
            let block = at_height(&scene, height);
            assert_eq!(block.len(), 1, "one block at height {height}");
            assert_eq!(
                block[0].points_at_tfc, by_height[bft_index].this_hash,
                "height {height} should cite bft{bft_index}"
            );
        }
    }

    #[test]
    fn diagram_scene_2_reorganizes_above_the_marker() {
        let scene = scene("finality_diagram_2_benign_reorg.zeccltf");

        // Ten blocks on the original branch plus three on the competing one.
        assert_eq!(scene.bc_blocks.len(), 13);
        assert_eq!(scene.bc_tip_height, 11);

        // The competing branch is longer, so it is the best chain from height 9 up, and
        // the two blocks it displaced are still drawn beside it.
        assert_eq!(best_heights(&scene), (1..=11).collect::<Vec<_>>());
        for height in 9..=10 {
            assert_eq!(at_height(&scene, height).len(), 2, "two blocks at height {height}");
        }

        // The whole new best chain still contains fin, and fin has not moved: no BFT
        // block decided, so this is the diagram's benign case rather than a conflict.
        assert_eq!(scene.bc_finalized_tip_height, 5);
        assert_eq!(finalized_heights(&scene), (1..=5).collect::<Vec<_>>());
        assert!(at_height(&scene, 5)[0].is_best_chain);
    }

    #[test]
    fn diagram_scene_3_forks_below_the_marker() {
        let scene = scene("finality_diagram_3_conflicting_fork.zeccltf");

        // Nine blocks on the branch the BFT chain finalized, seven on the heavier one.
        assert_eq!(scene.bc_blocks.len(), 16);
        assert_eq!(scene.bc_tip_height, 10);
        assert_eq!(best_heights(&scene), (1..=10).collect::<Vec<_>>());

        assert_eq!(scene.bc_finalized_tip_height, 5);
        assert_eq!(finalized_heights(&scene), (1..=5).collect::<Vec<_>>());

        // The whole point of the scene: the finalized block is not on the best chain, and
        // neither is anything above the fork at height 3.
        let finalized_block = scene
            .bc_blocks
            .iter()
            .find(|b| b.this_height == 5 && b.is_finalized)
            .expect("a finalized block at height 5");
        assert!(!finalized_block.is_best_chain);
        for height in 4..=9 {
            assert!(
                at_height(&scene, height).iter().any(|b| !b.is_best_chain),
                "the abandoned branch is still drawn at height {height}"
            );
        }
        assert!(at_height(&scene, 3)[0].is_best_chain, "the branches meet at P3");
    }

    /// Draws fat pointers the way a node sees them: clustered near some era, with any share of
    /// them naming TFCs the chain does not hold yet (startup restore, catch-up from peers), and
    /// checks what `served_tfc_indices` sends against what the PoW blocks justify.
    #[test]
    fn fuzz_served_tfc_indices() {
        use rand::{Rng, RngCore, SeedableRng};
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);

        fn draw_pointers(rng: &mut rand_chacha::ChaCha20Rng, chain_len: usize, full_len: usize) -> Vec<Option<usize>> {
            let n = match rng.gen_range(0..4) { 0 => 0, 1 => rng.gen_range(1..8), _ => rng.gen_range(1..3000) };
            let unknown_share = match rng.gen_range(0..4) { 0 => 0.0, 1 => 1.0, _ => rng.gen::<f64>() };
            let center = rng.gen_range(0..full_len.max(1));
            let spread = match rng.gen_range(0..3) { 0 => 1, 1 => rng.gen_range(1..64), _ => rng.gen_range(1..6000) };
            (0..n).map(|_| {
                let i = (center + rng.gen_range(0..spread)).saturating_sub(spread / 2).min(full_len.saturating_sub(1));
                // A TFC past the held chain is never known; below it, it may still be unknown
                // when the pointer names a TFC on a fork this node never decided.
                (i < chain_len && !rng.gen_bool(unknown_share)).then_some(i)
            }).collect()
        }

        let (mut restoring, mut fresh, mut cut, mut wanted) = (0, 0, 0, 0);
        for case_i in 0..3000 {
            let full_len = match rng.gen_range(0..3) { 0 => rng.gen_range(0..40), 1 => rng.gen_range(0..3000), _ => rng.gen_range(0..40_000) };
            // Mid-restore, the held chain is a prefix of the one the PoW blocks point into.
            let chain_len = if rng.gen_bool(0.4) { rng.gen_range(0..=full_len) } else { full_len };
            let near_tip = draw_pointers(&mut rng, chain_len, full_len);
            let jump = if rng.gen_bool(0.5) { Vec::new() } else { draw_pointers(&mut rng, chain_len, full_len) };
            let want = match rng.gen_range(0..4) { 0 => Some(rng.gen_range(0..full_len + 10)), _ => None };
            let served = served_tfc_indices(&near_tip, &jump, want, chain_len);
            let ctx = format!("case {case_i}: chain_len {chain_len}, near_tip {} pointers, jump {}, want {want:?}", near_tip.len(), jump.len());

            assert!(served.iter().all(|&i| i < chain_len), "{ctx}: an index past the chain");
            assert!(served.len() <= 2 * BFT_PAGE_SIZE, "{ctx}: {} served", served.len());

            let want = want.filter(|&w| w < chain_len);
            let known = |p: &[Option<usize>]| p.iter().flatten().copied().collect::<Vec<_>>();
            let (near_known, jump_known) = (known(&near_tip), known(&jump));

            // Each extent's own span, widened by the margin and clipped to the chain.
            let mut spans: Vec<(usize, usize)> = Vec::new();
            if near_tip.is_empty() && chain_len > 0 {
                fresh += 1;
                let tail: Vec<usize> = (chain_len.saturating_sub(BFT_TIP_MARGIN)..chain_len).collect();
                assert!(tail.iter().all(|i| served.contains(i)), "{ctx}: a fresh chain's newest TFCs not served");
                spans.push((tail[0], chain_len - 1));
            }
            if !near_tip.is_empty() && near_known.is_empty() && jump_known.is_empty() && want.is_none() {
                restoring += 1;
                assert!(served.is_empty(), "{ctx}: served {} TFCs no served block points at", served.len());
            }
            let mut jump_all = jump_known.clone();
            jump_all.extend(want);
            for group in [&near_known, &jump_all] {
                let (Some(&lo), Some(&hi)) = (group.iter().min(), group.iter().max()) else { continue };
                let top = (hi + BFT_TIP_MARGIN).min(chain_len - 1);
                if top + 1 - lo > BFT_PAGE_SIZE { cut += 1; }
                for i in hi..=top {
                    assert!(served.contains(&i), "{ctx}: {i} between the newest pointer {hi} and the margin not served");
                }
                for &p in group.iter() {
                    if p + BFT_PAGE_SIZE > top {
                        assert!(served.contains(&p), "{ctx}: pointed-at {p} within a page of {top} not served");
                    }
                }
                spans.push((lo, top));
            }
            if let Some(w) = want {
                wanted += 1;
                assert!(served.contains(&w), "{ctx}: wanted {w} not served");
            }
            for &i in &served {
                assert!(spans.iter().any(|&(lo, hi)| lo <= i && i <= hi), "{ctx}: {i} served outside every extent");
            }
        }
        eprintln!("restoring {restoring}, fresh {fresh}, page-cut {cut}, wanted {wanted}");
        assert!(restoring > 50 && fresh > 50 && cut > 50 && wanted > 50, "the campaign missed a case");
    }
}
