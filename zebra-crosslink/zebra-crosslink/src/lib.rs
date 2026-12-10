//! Internal Zebra service for managing the Crosslink consensus protocol

#![allow(clippy::print_stdout)]
#![allow(unexpected_cfgs, unused, missing_docs)]

use async_trait::async_trait;

use zebra_chain::serialization::ZcashSerialize;
use zcash_primitives::block::BlockHash;
use zcash_primitives::transaction::RosterMember;
use zebra_state::crosslink::*;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tracing::{error, info, warn};

use zcash_primitives::bft::*;
use zcash_protocol::consensus::{BlockHeight, TEST_NETWORK};

pub use wallet;
pub use crosslink_link;

use std::sync::Mutex;
use tokio::sync::Mutex as TokioMutex;

pub static TEST_INSTR_C: Mutex<usize> = Mutex::new(0);
pub static TEST_MODE: Mutex<bool> = Mutex::new(false);
pub static TEST_FAILED: Mutex<i32> = Mutex::new(0);
pub static TEST_FAILED_INSTR_IDXS: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
pub static TEST_CHECK_ASSERT: Mutex<u8> = Mutex::new(1);
pub static TEST_INSTR_PATH: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
pub static TEST_INSTR_BYTES: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// How the test's file is run, set with its bytes.
pub static TEST_READ_OPTIONS: Mutex<test_format::ReadOptions> = Mutex::new(test_format::ReadOptions::UNTRUSTED);
pub static TEST_INSTRS: Mutex<Vec<test_format::TFInstr>> = Mutex::new(Vec::new());
pub static TEST_SHUTDOWN_FN: Mutex<fn()> = Mutex::new(|| ());
pub static TEST_NAME: Mutex<&'static str> = Mutex::new("‰‰TEST_NAME_NOT_SET‰‰");
/// Whether this process has the visualizer window. Decided once, by `viz2::run_node`, before the
/// node starts, and never changed after: every binary carries the GUI, and whether it shows
/// depends on `--headless` and on there being a display to open a window on.
pub static GUI_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// See `GUI_ACTIVE`.
pub fn gui_active() -> bool {
    GUI_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
}
/// The last check the running instruction made: (condition, message). Read after each
/// instruction for its timing row and outcome.
pub static TEST_LAST_CHECK: Mutex<Option<(bool, String)>> = Mutex::new(None);
/// The previous instruction's last check, for instructions about it (EXPECT_REJECTION_REASON).
pub static TEST_PREV_OUTCOME: Mutex<Option<(bool, String)>> = Mutex::new(None);

/// Runtime-configurable failure handling, ported from reece_smith_merchant. A wrapped
/// `Result`/`Option` panics only when `on_fail` carries `PANIC`, otherwise it is logged
/// (`LOG`) or returned untouched. This lets one code path assert-fail for a human running a
/// test yet hand the error back to the fuzzer grinding through malformed inputs, without
/// duplicating the path.
#[allow(dead_code)]
pub mod uhh {
    pub const LOG: u32 = 1 << 0;
    pub const CALLSTACK: u32 = 1 << 1;
    pub const PANIC: u32 = 1 << 2;
}

pub fn uhh<T, E: std::fmt::Debug>(result: Result<T, E>, on_fail: u32) -> Result<T, E> {
    if let Err(e) = &result {
        if on_fail & (uhh::LOG | uhh::PANIC) != 0 {
            eprintln!("{:?}", e);
        }
        // CALLSTACK backtrace is not implemented (matches the source); never set it here.
        if on_fail & uhh::PANIC != 0 {
            panic!("error marked as unrecoverable");
        }
    }
    result
}

pub fn uhh_option<T>(option: Option<T>, on_fail: u32) -> Option<T> {
    if option.is_none() {
        if on_fail & (uhh::LOG | uhh::PANIC) != 0 {
            eprintln!("Option of '{}' was None.", std::any::type_name::<T>());
        }
        if on_fail & uhh::PANIC != 0 {
            panic!("error marked as unrecoverable");
        }
    }
    option
}

/// Failure mode for the test-format load path (see [`uhh`]). Normal tests keep `PANIC`, so
/// malformed data aborts; the fuzzer clears `PANIC` so the same path recovers and keeps
/// grinding.
pub static TEST_ON_FAIL: Mutex<u32> = Mutex::new(uhh::PANIC);

/// Locks a test global from the shutdown or panic path, where the thread doing the locking may
/// be the one that already holds it: a panic raised under a guard runs the panic hook before
/// unwinding drops the guard, and std mutexes are not reentrant, so a plain `lock()` there hangs
/// the test forever instead of failing it. A brief hold by another thread is waited out; one that
/// outlasts the wait is reported and the caller skips its work.
fn lock_for_dump<'a, T>(mutex: &'a Mutex<T>, name: &str) -> Option<std::sync::MutexGuard<'a, T>> {
    #![allow(clippy::print_stderr)]
    for _ in 0..50 {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    eprintln!(
        "\x1b[91mtest harness: {name} is still locked after 500 ms, almost certainly by the thread that \
         panicked while holding it; skipping rather than hanging\x1b[0m"
    );
    None
}

pub fn dump_test_instrs() {
    #![allow(clippy::print_stderr)]

    let Some(failed_instr_idxs) = lock_for_dump(&TEST_FAILED_INSTR_IDXS, "TEST_FAILED_INSTR_IDXS") else {
        return;
    };
    if failed_instr_idxs.is_empty() {
        eprintln!(
            "no failed instructions recorded. We should have at least 1 failed instruction here"
        );
    }

    let Some(done_instr_c) = lock_for_dump(&TEST_INSTR_C, "TEST_INSTR_C").map(|count| *count) else {
        return;
    };

    let mut failed_instr_idx_i = 0;
    let Some(instrs_lock) = lock_for_dump(&TEST_INSTRS, "TEST_INSTRS") else {
        return;
    };
    let instrs: &Vec<test_format::TFInstr> = instrs_lock.as_ref();
    let Some(bytes_lock) = lock_for_dump(&TEST_INSTR_BYTES, "TEST_INSTR_BYTES") else {
        return;
    };
    let bytes = bytes_lock.as_ref();
    for instr_i in 0..instrs.len() {
        let (col, msg) = if failed_instr_idx_i < failed_instr_idxs.len()
            && instr_i == failed_instr_idxs[failed_instr_idx_i].0
        {
            let msg = Some(failed_instr_idxs[failed_instr_idx_i].1.clone());
            failed_instr_idx_i += 1;
            ("\x1b[91m F  ", msg) // red
        } else if instr_i < done_instr_c {
            ("\x1b[92m P  ", None) // green
        } else {
            ("\x1b[37m    ", None) // grey
        };
        eprintln!(
            "  {}{}\x1b[0;0m",
            col,
            &test_format::TFInstr::string_from_instr(bytes, &instrs[instr_i])
        );
        if let Some(msg) = msg {
            eprintln!("      {}", msg);
        }
    }
}

pub mod chain_prefix;
pub mod service;
pub mod stp_service;
/// Configuration for the state service.
pub mod config {
    use serde::{Deserialize, Serialize};

    // The canonical slashfork types live in `zebra-chain` so that zebra-state and
    // zebra-consensus — which cannot depend on zebra-crosslink — can share them.
    // Re-exported here for ergonomic access via `zebra_crosslink::config::*`.
    pub use zebra_chain::parameters::slashfork::{
        shipped_slashforks, SlashForkConfig, SlashForkSchedule,
    };

    /// Configuration for the state service.
    #[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
    #[serde(deny_unknown_fields, default)]
    pub struct Config {
        /// Public address for this node, e.g. "/ip4/127.0.0.1/udp/24834/quic-v1" if testing
        /// internally, or the public IP address if using externally.
        pub public_address: Option<String>,
        /// Development only: derive the finalizer key from this 32-byte secret, written as 64 hex
        /// characters, instead of from `secret.seed`.
        pub explicit_bft_key_secret: Option<zebra_state::RedactedString>,
        /// Absolute path to this node's 32-byte wallet/default-finalizer seed.
        pub seed_file: Option<std::path::PathBuf>,
        /// Ignored (a warning is logged if set). BFT runs over the node's own connections, on its
        /// key and port, seeded from `state.network_initial_peers`. Kept so older configs load.
        pub bft_peers: Vec<String>,
        /// Disable the headless wallet.
        pub disable_the_headless_wallet: bool,
        /// Serve lightwallet_server to other hosts: every caller may use every method, the faucet
        /// included. Unless `lightwallet_server_listen_addr` is set, it listens on every interface
        /// (`[::]` on the default port) instead of loopback only. Off by default, and a
        /// `lightwallet_server_listen_addr` other hosts can reach is refused without it.
        pub public_lightwallet_server: bool,
        /// The address and port lightwallet_server's gRPC server listens on. Loopback on the
        /// same port is always served too, for the node's own wallet. Unset: loopback only (or
        /// every interface with `public_lightwallet_server`), on the P2P port + 10001.
        pub lightwallet_server_listen_addr: Option<std::net::SocketAddr>,
        /// The loopback port of lightwallet_server's readiness endpoint. Unset: the P2P port +
        /// 10000.
        pub lightwallet_server_ready_port: Option<u16>,
        /// The address and UDP port of the node's STP endpoint for wallets: discovery of the
        /// gRPC server, the visualizer feed and control calls. Unset: loopback (or every
        /// interface with `public_lightwallet_server`) on the P2P port + 10002.
        pub stp_listen_addr: Option<std::net::SocketAddr>,
        /// Seed text of the node's STP identity (any text; hashed with blake3 `derive_key`,
        /// context "crosslink zebrad STP identity seed v1"). Unset: a random seed is generated
        /// once and kept in the state directory as `crosslink_stp_seed.txt`.
        pub stp_seed: Option<zebra_state::RedactedString>,
        /// Wallets allowed to make control calls over STP (pause BFT, mining, load a test,
        /// export the chain, finalizer signatures): each an STP address, or its base64 public
        /// key, or that key as hex. Any STP peer may discover and view.
        pub stp_control_keys: Vec<String>,
        /// User-led slashfork rules, as supplied in the config file. These are
        /// merged with [`shipped_slashforks`] and validated by building a
        /// [`SlashForkSchedule`]; after loading, this holds the canonical, merged
        /// list (see `ZebradConfig::load`). `terminated_finalizers` accepts legacy
        /// 64-character hex keys or verified 134-character `zfinv1` addresses.
        /// Signatures are checked at config load; consensus retains only the keys.
        #[serde(alias = "hardforks")]
        pub slashforks: Vec<SlashForkConfig>,
        /// Ignore the slashfork rules shipped in the executable
        /// ([`shipped_slashforks`]) and use only `slashforks`. Lets a testnet
        /// operator specify the entire slashfork schedule manually instead of
        /// inheriting the built-in (mainnet) assumed past. Defaults to `false`.
        #[serde(alias = "disable_shipped_hardforks")]
        pub disable_shipped_slashforks: bool,
    }
    impl Default for Config {
        fn default() -> Self {
            Self {
                public_address: None,
                bft_peers: Vec::new(),
                explicit_bft_key_secret: None,
                seed_file: None,
                disable_the_headless_wallet: false,
                public_lightwallet_server: false,
                lightwallet_server_listen_addr: None,
                lightwallet_server_ready_port: None,
                stp_listen_addr: None,
                stp_seed: None,
                stp_control_keys: Vec::new(),
                slashforks: Vec::new(),
                disable_shipped_slashforks: false,
            }
        }
    }
    impl Config {
        /// `explicit_bft_key_secret` as bytes.
        ///
        /// # Panics
        ///
        /// If `explicit_bft_key_secret` is set but is not 64 hex characters.
        pub fn bft_key_secret(&self) -> Option<[u8; 32]> {
            self.explicit_bft_key_secret.as_ref().map(|hex_secret| {
                let mut secret = [0u8; 32];
                hex::decode_to_slice(hex_secret.as_str(), &mut secret)
                    .expect("crosslink.explicit_bft_key_secret must be 64 hex characters");
                secret
            })
        }
    }
}

pub mod test_format;
pub mod test_timing;

pub mod viz2;

use crate::service::{TFLServiceCalls, TFLServiceHandle};

// TODO: do we want to start differentiating BCHeight/PoWHeight, MalHeight/PoSHeigh etc?
use zebra_chain::block::{
    Block, CountedHeader, Hash as ZebBlockHash, Header as ZebBlockHeader, Height as ZebBlockHeight,
};
use zebra_node_services::mempool::{Request as MempoolRequest, Response as MempoolResponse};
use zebra_state::{crosslink::*, Request as StateRequest, Response as StateResponse, ReadRequest as StateReadRequest, ReadResponse as StateReadResponse};

pub use zebra_state::new_network::bft::bc_hdr_to_lrz;

#[allow(dead_code)]
#[derive(Debug)]
pub(crate) struct TFLServiceInternal {
    bft_msg_flags: u64, // ALT: Vec of messages/combine flags
    bft_err_flags: u64,
    our_set_bft_string: Option<String>,
    active_bft_string: Option<String>,
}

/// Recomputes, for a block already on the chain, the PoS-issuance decision that bc-block
/// admission made when that block was committed.
///
/// The live rule lives in `zebra_state::new_network::bft::admit_fat_pointer`, which is where
/// both facts are known; replay paths (here, the wallet issuance projection) have to
/// reconstruct it from committed data. Both halves are objective: the
/// certificate identity comes from the two block headers, and what that certificate finalizes
/// comes from the decided TFC, which is immutable once decided.
///
/// Returns an error rather than `false` when the certificate cannot be resolved: silently
/// skipping a payout would understate issuance without saying so.
#[allow(dead_code)] // variable reward disabled: every block pays; see `total_issuance_from_key`
async fn block_pays_pos_issuance(
    internal_handle: &TFLServiceHandle,
    block_height: ZebBlockHeight,
    fat_pointer: &FatPointerToTFC,
    parent_fat_pointer: &FatPointerToTFC,
) -> Result<bool, String> {
    // No advance, no payout. Also covers every pre-activation block, where both pointers are null.
    if fat_pointer.points_at_block_hash() == parent_fat_pointer.points_at_block_hash() {
        return Ok(false);
    }

    let snapshot_hash = {
        let chain = zebra_state::new_network::bft::bft_chain().read().unwrap();
        let cited = chain
            .hash_to_height
            .get(&fat_pointer.points_at_block_hash())
            .and_then(|&h| zebra_state::new_network::bft::decided_block(&chain, h.index()));
        match cited {
            Some(cited) if !cited.headers.is_empty() => ZebBlockHash(cited.snapshot_block_hash().0),
            _ => {
                return Err(format!(
                    "block at height {} carries a certificate this node cannot resolve ({:?});                      its issuance cannot be replayed",
                    block_height.0,
                    fat_pointer.points_at_block_hash(),
                ))
            }
        }
    };

    let Some(snapshot_height) = block_height_from_hash(&internal_handle.call, snapshot_hash).await
    else {
        return Err(format!(
            "the block finalized by the certificate in block {} is not in this database",
            block_height.0,
        ));
    };

    let sigma = internal_handle.params.bc_confirmation_depth_sigma;
    let gap = (block_height.0 as u64).saturating_sub(snapshot_height.0 as u64);
    Ok(gap <= sigma + zcash_primitives::bft::FINALITY_LIVENESS_ALLOWANCE)
}

// TODO: Result?
async fn block_height_from_hash(call: &TFLServiceCalls, hash: ZebBlockHash) -> Option<ZebBlockHeight> {
    if let Ok(StateResponse::KnownBlock(Some(known_block))) =
        (call.state)(StateRequest::KnownBlock(hash.into())).await
    {
        Some(known_block.height)
    } else {
        None
    }
}

async fn block_from_hash(
    call: &TFLServiceCalls,
    hash: ZebBlockHash,
) -> Option<Arc<Block>> {
    if let Ok(StateResponse::Block(Some(block))) = (call.state)(StateRequest::Block(zebra_state::HashOrHeight::Hash(hash.into()))).await {
        let check_hash = block.as_ref().hash();
        assert_eq!(hash, check_hash);
        Some(block)
    } else {
        None
    }
}

async fn _block_prev_hash_from_hash(call: &TFLServiceCalls, hash: ZebBlockHash) -> Option<ZebBlockHash> {
    if let Ok(StateResponse::BlockHeader { header, .. }) =
        (call.state)(StateRequest::BlockHeader(hash.into())).await
    {
        Some(header.previous_block_hash)
    } else {
        None
    }
}

const MAIN_LOOP_SLEEP_INTERVAL: Duration = Duration::from_millis(125);
pub fn run_tfl_test(internal_handle: TFLServiceHandle) {
    // EXPECT_BFT_STEP and the BFT instructions read the engine through what it publishes.
    tenderlink::PUBLISH_ENGINE_VIEW.store(true, std::sync::atomic::Ordering::Relaxed);
    // The test supplies BFT's clock from the start. Taken over only at the first ADVANCE_TIME,
    // the engine's first round would set its propose timeout on the real clock, at whatever
    // real moment BFT happened to start, and a loaded machine could see that timeout expire
    // before the test's proposal arrived.
    zebra_debug_time::advance_instant(Duration::ZERO);
    // ensure that tests fail on panic/assert(false); otherwise tokio swallows them
    std::panic::set_hook(Box::new(|panic_info| {
        #[allow(clippy::print_stderr)]
        {
            if let Some(mut failed) = lock_for_dump(&TEST_FAILED, "TEST_FAILED") {
                *failed = -1;
            }

            use std::backtrace::{self, *};
            let bt = Backtrace::force_capture();

            eprintln!("\n\n{panic_info}\n");

            // hacky formatting - BacktraceFmt not working for some reason...
            let str = format!("{bt}");
            let splits: Vec<_> = str.split("\n").collect();

            // skip over the internal backtrace unwind steps
            let mut start_i = 0;
            let mut i = 0;
            while i < splits.len() {
                if splits[i].ends_with("rust_begin_unwind") {
                    i += 1;
                    if i < splits.len() && splits[i].trim().starts_with("at ") {
                        i += 1;
                    }
                    start_i = i;
                }
                if splits[i].ends_with("core::panicking::panic_fmt") {
                    i += 1;
                    if i < splits.len() && splits[i].trim().starts_with("at ") {
                        i += 1;
                    }
                    start_i = i;
                    break;
                }
                i += 1;
            }

            // print backtrace
            let mut i = start_i;
            let n = 80;
            while i < n {
                let proc = if let Some(val) = splits.get(i) {
                    val.trim()
                } else {
                    break;
                };
                i += 1;

                let file_loc = if let Some(val) = splits.get(i) {
                    let val = val.trim();
                    if val.starts_with("at ") {
                        i += 1;
                        val
                    } else {
                        ""
                    }
                } else {
                    break;
                };

                eprintln!(
                    "  {}{}    {}",
                    if i < 20 { " " } else { "" },
                    proc,
                    file_loc
                );
            }
            if i == n {
                eprintln!("...");
            }

            eprintln!("\n\nInstruction sequence:");
            dump_test_instrs();

            // With a window, a failed test stays on screen to be looked at.
            if !gui_active() {
                std::process::abort();
            }
        }
    }));

    tokio::task::spawn(test_format::instr_reader(internal_handle));
}

async fn tfl_service_main_loop(internal_handle: TFLServiceHandle) -> Result<(), String> {
    let call = internal_handle.call.clone();
    let config = internal_handle.config.clone();
    let params = internal_handle.params;

    if gui_active() {
        let rt = tokio::runtime::Handle::current();
        let viz_tfl_handle = internal_handle.clone();
        let task = tokio::task::spawn_blocking(move || {
            rt.block_on(viz2::service_viz_requests(viz_tfl_handle, params))
        });
        *viz2::VIZ_SERVICE_TASK.lock().unwrap() = Some(task);

        *wallet::RECENCY_REQUEST.lock().unwrap() = Some(wallet::RecencyRequestClosure(Arc::new(move || {
            serde_json::to_string_pretty(&zebra_state::new_network::bft::bft_recency_status()).ok()
        })));
    }

    if *TEST_MODE.lock().unwrap() {
        run_tfl_test(internal_handle.clone());
    }

    if let Some(import) = chain_prefix::CHAIN_IMPORT.lock().unwrap().take() {
        tokio::task::spawn(chain_prefix::run_import(internal_handle.clone(), import));
    }

    // The BFT chain, the engine and every reader of them live in `zebra_state::new_network::bft`.
    // What is left here are the request handlers, which run on their own tasks; this loop only
    // keeps the service task alive, since zebrad treats its exit as a shutdown.
    loop {
        tokio::time::sleep(MAIN_LOOP_SLEEP_INTERVAL).await;
    }
}

async fn total_issuance_from_key(
    internal_handle: TFLServiceHandle,
    ufvks: Vec<zcash_keys::keys::UnifiedFullViewingKey>,
    first_height: ZebBlockHeight,
    last_height: ZebBlockHeight,
) -> Result<Vec<ScanInfo>, String> {
    use std::sync::atomic::Ordering::Relaxed;
    use futures::StreamExt;
    use wallet::scanner::{PROF, timed};

    let call = internal_handle.call.clone();
    let t_wall = std::time::Instant::now();
    PROF.reset();

    let slashfork_schedule = zebra_chain::parameters::SlashForkSchedule::from_canonical(internal_handle.config.slashforks.clone());
    let slash_analysis_window = internal_handle.params.staking.slash_analysis_window();
    let mut staking = zebra_state::StakingReplay::new(&slashfork_schedule, slash_analysis_window);
    // The certificate carried by the previously scanned block, to tell whether the next one
    // advances it. `None` until the first block of the range, whose parent is outside it.
    // let mut prev_fat_pointer: Option<FatPointerToTFC> = None; // variable reward disabled
    let mut utxos_per_ufvk = vec![HashSet::<(zcash_primitives::transaction::TxId, u32)>::new(); ufvks.len()]; // NOTE: hashsets here are grow-only
    let mut t_spend_per_ufvk = vec![false; ufvks.len()];

    let mut scan_infos = Vec::<ScanInfo>::with_capacity(ufvks.len());
    let mut scan_ctxs = Vec::<wallet::scanner::ScanCtx>::with_capacity(ufvks.len());
    for ufvk in &ufvks {
        scan_infos.push(ScanInfo { ufvk: ufvk.encode(&TEST_NETWORK), ..ScanInfo::default() });

        let external_keys = wallet::PreparedKeys::from_ufvk_all(&ufvk);
        let internal_keys = wallet::PreparedKeys::from_ufvk_all_internal(&ufvk);
        let (Some(orchard_external_ovk), Some(orchard_internal_ovk)) = (external_keys.orchard_ovk, internal_keys.orchard_ovk) else {
            return Err("could not create orchard ovks".to_owned());
        };

        let Some((t_addr, t_addr_p2sh, _ua)) = wallet::addrs_from_ufvk(ufvk, 0) else{
            return Err("Could not get an address".to_owned());
        };

        scan_ctxs.push(wallet::scanner::ScanCtx::new(ufvk.clone(), t_addr, t_addr_p2sh, orchard_external_ovk, orchard_internal_ovk));
    }

    // Blocks are requested PREFETCH ahead through the concurrent ReadStateService, so the rocksdb
    // reads and zebra deserialization of the next blocks overlap with scanning this one. The
    // fetch bucket then measures the stall waiting for a block, not the read itself.
    const PREFETCH: usize = 16;
    let read_state = call.read_state.clone();
    let mut blocks = std::pin::pin!(futures::stream::iter(first_height.0..=last_height.0)
        .map(move |height| {
            let read_state = read_state.clone();
            async move { (height, (read_state)(StateReadRequest::Block(ZebBlockHeight(height).into())).await) }
        })
        .buffered(PREFETCH));

    loop {
        let t_fetch = std::time::Instant::now();
        let Some((height, res)) = blocks.next().await else { break };
        PROF.fetch_ns.fetch_add(t_fetch.elapsed().as_nanos() as u64, Relaxed);
        PROF.blocks.fetch_add(1, Relaxed);
        if height % 1000 == 0 {
            tracing::debug!(height, "scanning issuance");
        }
        let block = match res {
            Ok(StateReadResponse::Block(Some(block))) => block,
            Ok(StateReadResponse::Block(None)) => return Err(format!("failed to get block at height {height}")),
            _ => return Err(format!("unexpectedly failed to get block at height {height}: {res:?}")),
        };

        if block.transactions.len() == 0 {
            return Err(format!("block at height {height} had 0 transactions"));
        }

        // The live path burns before the activation block's staking actions.
        if height != 0 && staking.slash_activates_at(ZebBlockHeight(height)) {
            let mut window_blocks = Vec::new();
            for window_height in zebra_state::slash_window(ZebBlockHeight(height), slash_analysis_window) {
                match (call.read_state)(StateReadRequest::Block(window_height.into())).await {
                    Ok(StateReadResponse::Block(Some(window_block))) => window_blocks.push(window_block),
                    _ => return Err(format!("failed to get block at height {} in the slash window", window_height.0)),
                }
            }
            if let Some(slash) = timed(&PROF.replay_ns, || staking.apply_slash_burns(ZebBlockHeight(height), window_blocks)) {
                tracing::debug!(height, burned_bonds = slash.burned.len(), terminated_finalizers = slash.finalizers.len(), "replayed slashfork burns during issuance scan");
            }
        }

        for (tx_i, tx) in block.transactions.iter().enumerate() {
            PROF.txs.fetch_add(1, Relaxed);
            let is_coinbase = tx.is_coinbase();
            if tx_i == 0 && ! is_coinbase {
                return Err(format!("no coinbase found at height {height}"));
            }

            // The transparent pass reads zebra's already-decoded inputs and outputs. The txid is
            // hashed only when an output is ours, at most once per tx across the ufvks.
            let mut txid_memo: Option<[u8; 32]> = None;
            let mut txid = || *txid_memo.get_or_insert_with(|| timed(&PROF.txid_ns, || tx.hash().0));
            for (ufvk_i, scan_ctx) in scan_ctxs.iter().enumerate() {
                let inputs = tx.inputs().iter().filter_map(|input| match input {
                    zebra_chain::transparent::Input::PrevOut { outpoint, .. } => Some((outpoint.hash.0, outpoint.index)),
                    _ => None,
                });
                let outputs = tx.outputs().iter().map(|output| output.lock_script.as_raw_bytes());
                let scan_info = &mut scan_infos[ufvk_i];
                let utxos = &mut utxos_per_ufvk[ufvk_i];
                match timed(&PROF.transparent_ns, || wallet::scanner::scan_tx_transparent(scan_info, utxos, scan_ctx, height, is_coinbase, inputs, outputs, &mut txid)) {
                    Ok((_, contains_my_t_spend)) => {
                        t_spend_per_ufvk[ufvk_i] = contains_my_t_spend;
                    }
                    Err(err) => return Err(format!("failed to scan tx {tx_i} at height {height}: {err}")),
                }
            }

            // Only staking txs need the librustzcash view (bond terms, Orchard trial decryption).
            let staking_action = tx.staking_action();
            let parsed = if staking_action.is_some() {
                PROF.staking.fetch_add(1, Relaxed);
                let tx_bytes = match timed(&PROF.serialize_ns, || tx.zcash_serialize_to_vec()) {
                    Ok(bytes) => bytes,
                    Err(err) => return Err(format!("failed to serialize tx {tx_i} at height {height}: {err:?}")),
                };
                match timed(&PROF.parse_ns, || wallet::scanner::parse_tx(&tx_bytes, height)) {
                    Ok(parsed) => Some(parsed),
                    Err(err) => return Err(format!("failed to parse tx {tx_i} at height {height}: {err}")),
                }
            } else {
                None
            };

            if let (Some(staking_action), Some((_, txid_lrz))) = (staking_action, &parsed) {
                debug_assert_eq!(*txid_lrz, tx.hash().0, "txids from zebra/librustzcash disagree");
                // Note(Sam): It seems weird that the bonds never get deleted. I don't know what I was
                // thinking when I did that. But it makes this code easy.
                let location = zebra_state::TransactionLocation {
                    height: ZebBlockHeight(height),
                    index: zebra_state::TransactionIndex::from_index(tx_i.try_into().unwrap()),
                };
                let replayed = timed(&PROF.replay_ns, || staking.apply_staking_action(staking_action, &zebra_chain::transaction::Hash(*txid_lrz), location));
                if let Err(err) = replayed {
                    return Err(format!("failed to replay the staking action of tx {tx_i} at height {height}: {err}"));
                }
            }

            if let Some((tx_lrz, txid_lrz)) = &parsed {
                for (ufvk_i, scan_ctx) in scan_ctxs.iter().enumerate() {
                    let scan_info = &mut scan_infos[ufvk_i];
                    wallet::scanner::scan_tx_staking(scan_info, tx_lrz, *txid_lrz, t_spend_per_ufvk[ufvk_i], height, scan_ctx);
                }
            }
        }

        // PoS issuance is applied once per block, after that block's staking actions, exactly as
        // the live commit path does. VARIABLE REWARD DISABLED: every non-genesis block pays.
        if height != 0 {
            timed(&PROF.replay_ns, || staking.apply_block_reward(&internal_handle.network, ZebBlockHeight(height)));
        }

        // Disabled variable-payout replay (re-enable together with `admit_fat_pointer`):
        // // PoS issuance is applied once per block, after that block's staking actions, exactly as
        // // the live commit path does -- and only for blocks that pay under the variable payout
        // // rule. `block_pays_pos_issuance` replays that decision.
        // let fat_pointer = block.header.fat_pointer_to_tfc.clone();
        // let parent_fat_pointer = match &prev_fat_pointer {
        //     Some(fat_pointer) => fat_pointer.clone(),
        //     None if height == 0 => FatPointerToTFC::null(),
        //     None => {
        //         // First block of the range: its parent was not scanned, so read its header.
        //         match (call.read_state)(StateReadRequest::Block(ZebBlockHeight(height - 1).into())).await {
        //             Ok(StateReadResponse::Block(Some(parent))) => parent.header.fat_pointer_to_tfc.clone(),
        //             _ => return Err(format!("failed to get block at height {} to read its certificate", height - 1)),
        //         }
        //     }
        // };
        // if height != 0
        //     && block_pays_pos_issuance(&internal_handle, ZebBlockHeight(height), &fat_pointer, &parent_fat_pointer).await?
        // {
        //     timed(&PROF.replay_ns, || staking.apply_block_reward(&internal_handle.network, ZebBlockHeight(height)));
        // }
        //
        // prev_fat_pointer = Some(fat_pointer);
    }

    for scan_info in &mut scan_infos {
        let mut bonds_value = 0;
        let mut kept_bonds = Vec::with_capacity(scan_info.bonds.len());
        for bond in std::mem::take(&mut scan_info.bonds) {
            let Some((bond_state, status)) = staking.delegation_bonds.get(&bond.pk) else {
                return Err(format!("couldn't find bond {:?}", bond));
            };
            let initial_val: u64 = bond.initial_val;
            let final_val = u64::from(bond_state.amount);
            let issuance_gained = final_val - initial_val;
            let burned = *status == zebra_state::BondStatusInChain::Burned;
            if burned {
                scan_info.burned_bonds_initial_value += initial_val;
                scan_info.burned_bonds_value += issuance_gained;
                scan_info.burned_bonds.push(bond);
            } else {
                bonds_value += issuance_gained;
                kept_bonds.push(bond);
            }
        }

        scan_info.bonds = kept_bonds;
        scan_info.bonds_value = bonds_value;
        scan_info.total_value = scan_info.coinbases_value + scan_info.bonds_value;
    }

    tracing::debug!(elapsed = ?t_wall.elapsed(), "finished issuance scan");
    PROF.report(t_wall.elapsed());
    Ok(scan_infos)
}

/// Whether this node runs a wallet loop to take the requests the wallet RPCs stage: the GUI
/// wallet, or the headless one unless `crosslink.disable_the_headless_wallet` is set. This is the
/// choice `zebrad start` makes when it starts the wallet.
fn runs_a_wallet_loop(config: &config::Config) -> bool {
    viz2::gui_wallet_state().is_some() || !config.disable_the_headless_wallet
}

const NO_WALLET_LOOP: &str =
    "this node runs no wallet (crosslink.disable_the_headless_wallet is set), so it cannot build the transaction";

async fn tfl_service_incoming_request(
    internal_handle: TFLServiceHandle,
    request: TFLServiceRequest,
) -> Result<TFLServiceResponse, TFLServiceError> {
    let call = internal_handle.call.clone();

    // from this point onwards we must race to completion in order to avoid stalling the main thread

    #[allow(unreachable_patterns)]
    match request {
        // wallet
        TFLServiceRequest::Faucet(request) => {
            Ok(TFLServiceResponse::Faucet({
                let closure = wallet::FAUCET_REQUEST.lock().unwrap();
                if let Some(closure) = closure.as_ref() {
                    (closure.0)(request)
                } else {
                    Err("No faucet available".to_owned())
                }
            }))
        }

        TFLServiceRequest::WalletStakingAction(_) if !runs_a_wallet_loop(&internal_handle.config) => {
            Ok(TFLServiceResponse::WalletStakingAction(Err(NO_WALLET_LOOP.to_string())))
        }
        TFLServiceRequest::WalletStakingAction(request) => Ok(TFLServiceResponse::WalletStakingAction({
            let rx = {
                let mut lock = wallet::STAKING_STAGE.lock().unwrap();
                match &*lock {
                    Some((_, tx)) if !tx.is_closed() => return Err(zebra_state::crosslink::TFLServiceError::Misc("Another stake in progress, please try again soon".to_string())),

                    // Free, or held by a request whose caller has gone (an RPC client that timed
                    // out) before the wallet took it. That request is dropped unsent.
                    _ => {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        *lock = Some((request, tx));
                        rx
                    }
                }
            };

            match rx.await {
                Ok(result) => result,
                Err(err) => return Err(zebra_state::crosslink::TFLServiceError::Misc(format!("{err}"))),
            }
        })),

        // As with staking, only the wallet can fund and build the transaction, so the request is
        // staged for the wallet loop and we wait on the channel it answers with.
        TFLServiceRequest::WalletBasicSend(..) if !runs_a_wallet_loop(&internal_handle.config) => {
            Ok(TFLServiceResponse::WalletBasicSend(Err(NO_WALLET_LOOP.to_string())))
        }
        TFLServiceRequest::WalletBasicSend(value_zats, address) => Ok(TFLServiceResponse::WalletBasicSend({
            let rx = {
                let mut lock = wallet::BASIC_SEND_STAGE.lock().unwrap();
                match &*lock {
                    Some((_, _, tx)) if !tx.is_closed() => {
                        return Err(TFLServiceError::Misc(
                            "Another send in progress, please try again soon".to_string(),
                        ))
                    }
                    // As with staking, a request whose caller has gone doesn't hold the stage.
                    _ => {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        *lock = Some((value_zats, address, tx));
                        rx
                    }
                }
            };

            match rx.await {
                Ok(result) => result,
                Err(err) => return Err(TFLServiceError::Misc(format!("{err}"))),
            }
        })),

        TFLServiceRequest::WalletStakingPositions => Ok(TFLServiceResponse::WalletStakingPositions(wallet::STAKING_POSITIONS.lock().unwrap().clone())),

        TFLServiceRequest::WalletSpendableFunds => Ok(TFLServiceResponse::WalletSpendableFunds(wallet::SPENDABLE_FUNDS.lock().unwrap().clone())),

        TFLServiceRequest::WalletMergeNotes if !runs_a_wallet_loop(&internal_handle.config) => {
            Ok(TFLServiceResponse::WalletMergeNotes(Err(NO_WALLET_LOOP.to_string())))
        }
        TFLServiceRequest::WalletMergeNotes => Ok(TFLServiceResponse::WalletMergeNotes({
            let rx = {
                let mut lock = wallet::MERGE_NOTES_STAGE.lock().unwrap();
                match &*lock {
                    Some(tx) if !tx.is_closed() => {
                        return Err(TFLServiceError::Misc("Another merge in progress, please try again soon".to_string()))
                    }
                    _ => {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        *lock = Some(tx);
                        rx
                    }
                }
            };
            match rx.await {
                Ok(result) => result,
                Err(err) => return Err(TFLServiceError::Misc(format!("{err}"))),
            }
        })),

        // workshop - mining & staking via PoW
        TFLServiceRequest::TotalIssuanceFromKey(ufvk_str, first_height, last_height) => {
            Ok(TFLServiceResponse::TotalIssuanceFromKey({
                total_issuance_from_key(internal_handle.clone(), ufvk_str, first_height, last_height).await
            }))
        }

        TFLServiceRequest::WalletUfvk => Ok(TFLServiceResponse::WalletUfvk(wallet::USER_UFVK_STRING.lock().unwrap().clone())),

        TFLServiceRequest::ExportChainPrefix { max_height, bft } => Ok(TFLServiceResponse::ExportChainPrefix(
            chain_prefix::export_from_node(&internal_handle, max_height, bft).await,
        )),
    }
}

trait SatSubAffine<D> {
    fn sat_sub(&self, d: D) -> Self;
}

/// Saturating subtract: goes to 0 if self < d
impl SatSubAffine<i32> for ZebBlockHeight {
    fn sat_sub(&self, d: i32) -> ZebBlockHeight {
        use std::ops::Sub;
        use zebra_chain::block::HeightDiff as BlockHeightDiff;
        self.sub(BlockHeightDiff::from(d)).unwrap_or(ZebBlockHeight(0))
    }
}

/// Blocks in `[lo_height ..= hi_height]` on `anchor`'s chain as one chain, ascending by
/// height, at most `max_len` of them counting down. `hi_height` is clamped to `anchor`'s own
/// height. Empty if the state holds no such run right now.
///
/// The state resolves the heights within `anchor`'s chain and walks parent links inside one
/// snapshot, so the result is a single chain even when `anchor` is not on the best chain, and
/// a reorganization can only shorten it. Callers that pass a tip hash they read earlier get a
/// run from that tip's chain or nothing, never a mixture; they redraw from whatever comes back
/// and retry, and there is nothing here to assert.
async fn tfl_block_sequence(
    call: &TFLServiceCalls,
    anchor: ZebBlockHash,
    hi_height: ZebBlockHeight,
    lo_height: ZebBlockHeight,
    max_len: u32,
) -> Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> {
    if let Ok(StateReadResponse::BlockSequence(seq)) = (call.read_state)(
        StateReadRequest::BlockSequence { anchor, hi_height, lo_height, max_len },
    )
    .await
    {
        seq
    } else {
        Vec::new()
    }
}

fn dump_hash_highlight_lo(hash: &ZebBlockHash, highlight_chars_n: usize) {
    let hash_string = hash.to_string();
    let hash_str = hash_string.as_bytes();
    let bgn_col_str = "\x1b[90m".as_bytes(); // "bright black" == grey
    let end_col_str = "\x1b[0m".as_bytes(); // "reset"
    let grey_len = hash_str.len() - highlight_chars_n;

    let mut buf: [u8; 64 + 9] = [0; 73];
    let mut at = 0;
    buf[at..at + bgn_col_str.len()].copy_from_slice(bgn_col_str);
    at += bgn_col_str.len();

    buf[at..at + grey_len].copy_from_slice(&hash_str[..grey_len]);
    at += grey_len;

    buf[at..at + end_col_str.len()].copy_from_slice(end_col_str);
    at += end_col_str.len();

    buf[at..at + highlight_chars_n].copy_from_slice(&hash_str[grey_len..]);
    at += highlight_chars_n;

    let s = std::str::from_utf8(&buf[..at]).expect("invalid utf-8 sequence");
    print!("{}", s);
}

trait HasBlockHash {
    fn get_hash(&self) -> Option<ZebBlockHash>;
}
impl HasBlockHash for ZebBlockHash {
    fn get_hash(&self) -> Option<ZebBlockHash> {
        Some(*self)
    }
}
impl HasBlockHash for (ZebBlockHeight, ZebBlockHash) {
    fn get_hash(&self) -> Option<ZebBlockHash> {
        Some(self.1)
    }
}
impl HasBlockHash for (ZebBlockHeight, ZebBlockHash, Arc<Block>) {
    fn get_hash(&self) -> Option<ZebBlockHash> {
        Some(self.1)
    }
}

/// "How many little-endian chars are needed to uniquely identify any of the blocks in the given
/// slice"
fn block_hash_unique_chars_n<T>(hashes: &[T]) -> usize
where
    T: HasBlockHash,
{
    let is_unique = |prefix_len: usize, hashes: &[T]| -> bool {
        let mut prefixes = HashSet::<ZebBlockHash>::with_capacity(hashes.len());

        // NOTE: characters correspond to nibbles
        let bytes_n = prefix_len / 2;
        let is_nib = (prefix_len % 2) != 0;

        for hash in hashes {
            if let Some(hash) = hash.get_hash() {
                let mut subhash = ZebBlockHash([0; 32]);
                subhash.0[..bytes_n].clone_from_slice(&hash.0[..bytes_n]);

                if is_nib {
                    subhash.0[bytes_n] = hash.0[bytes_n] & 0xf;
                }

                if !prefixes.insert(subhash) {
                    return false;
                }
            }
        }

        true
    };

    let mut unique_chars_n: usize = 1;
    while !is_unique(unique_chars_n, hashes) {
        unique_chars_n += 1;
        assert!(unique_chars_n <= 64);
    }

    unique_chars_n
}

fn tfl_dump_blocks(blocks: &[(ZebBlockHeight, ZebBlockHash, Arc<Block>)]) {
    let highlight_chars_n = block_hash_unique_chars_n(blocks);

    let print_color = true;

    for (_, hash, block) in blocks.iter() {
        print!("  ");
        if print_color {
            dump_hash_highlight_lo(hash, highlight_chars_n);
        } else {
            print!("{}", hash);
        }

        {
            let shielded_c = block
                .transactions
                .iter()
                .filter(|tx| tx.has_shielded_data())
                .count();
            print!(
                " - {}, height: {}, work: {:?}, {:3} transactions ({} shielded)",
                block.header.time,
                block.coinbase_height().unwrap_or(ZebBlockHeight(0)).0,
                block.header.difficulty_threshold.to_work().unwrap(),
                block.transactions.len(),
                shielded_c
            );
        }

        println!();
    }
}

async fn _tfl_dump_block_sequence(
    call: &TFLServiceCalls,
    anchor: ZebBlockHash,
    hi_height: ZebBlockHeight,
    lo_height: ZebBlockHeight,
    max_len: u32,
) {
    let blocks = tfl_block_sequence(call, anchor, hi_height, lo_height, max_len).await;
    tfl_dump_blocks(&blocks[..]);
}

#[cfg(test)]
mod wallet_rpc_tests {
    use super::*;
    use crate::service::{
        BlockFromTemplateProcedure, InboundWireProcedure, MempoolServiceProcedure,
        ReadStateServiceProcedure, StateServiceProcedure,
    };
    use rand::{Rng, RngCore, SeedableRng};
    use zcash_primitives::transaction::StakingActionRequest;

    type Answer = Result<TFLServiceResponse, TFLServiceError>;

    fn handle(disable_the_headless_wallet: bool) -> TFLServiceHandle {
        let state: StateServiceProcedure = Arc::new(|_| Box::pin(async { Err("unused".into()) }));
        let read_state: ReadStateServiceProcedure = Arc::new(|_| Box::pin(async { Err("unused".into()) }));
        let mempool: MempoolServiceProcedure = Arc::new(|_| Box::pin(async { Err("unused".into()) }));
        let inbound_wire: InboundWireProcedure = Arc::new(|_, _| Box::pin(async { Err("unused".into()) }));
        let network = zebra_chain::parameters::Network::new_regtest(Default::default());
        TFLServiceHandle {
            internal: Arc::new(TokioMutex::new(TFLServiceInternal {
                bft_msg_flags: 0,
                bft_err_flags: 0,
                our_set_bft_string: None,
                active_bft_string: None,
            })),
            call: TFLServiceCalls {
                state,
                read_state,
                mempool,
                inbound_wire,
                block_from_template: Arc::new(std::sync::OnceLock::<BlockFromTemplateProcedure>::new()),
                rpc_call: Arc::new(std::sync::OnceLock::new()),
            },
            config: config::Config { disable_the_headless_wallet, ..Default::default() },
            params: network.crosslink_parameters(),
            network,
        }
    }

    // Kind 0 is wallet_staking_action and kind 1 is wallet_basic_send. The request's id rides in the
    // bond key or the amount, so what the wallet takes can be traced back to its caller.
    fn request(kind: usize, id: u64) -> TFLServiceRequest {
        if kind == 0 {
            let mut bond_key = [0u8; 32];
            bond_key[..8].copy_from_slice(&id.to_le_bytes());
            TFLServiceRequest::WalletStakingAction(StakingActionRequest::BeginDelegationUnbonding { bond_key: zcash_primitives::bft::BondKey(bond_key) })
        } else {
            TFLServiceRequest::WalletBasicSend(id, "utest1notparsedhere".to_string())
        }
    }

    // The txid the wallet answers request `id` with, so each answer can be traced to its request.
    fn txid_for(id: u64) -> zcash_primitives::transaction::TxId {
        let mut txid = [0u8; 32];
        txid[..8].copy_from_slice(&id.to_le_bytes());
        zcash_primitives::transaction::TxId::from_bytes(txid)
    }

    // The request's id and what answers its caller, as the wallet loop answers it: a stake with
    // the action's reply, a send with the txid's.
    type WalletAnswerer = Box<dyn FnOnce(u64) + Send>;
    fn wallet_take(kind: usize) -> Option<(u64, WalletAnswerer)> {
        if kind == 0 {
            wallet::take_staged_staking_action().map(|(request, sender)| match request {
                StakingActionRequest::BeginDelegationUnbonding { bond_key } => {
                    let answer: WalletAnswerer = Box::new(move |id| {
                        let _ = sender.send(Ok(zebra_state::crosslink::WalletStakingActionReply {
                            txid: txid_for(id),
                            kind: Some(zcash_primitives::transaction::StakingActionKind::BeginDelegationUnbonding),
                            bond_key: Some(bond_key),
                        }));
                    });
                    (u64::from_le_bytes(bond_key.0[..8].try_into().unwrap()), answer)
                }
                other => panic!("the wallet took a request no caller made: {other:?}"),
            })
        } else {
            wallet::take_staged_basic_send().map(|(value_zats, _, sender)| {
                let answer: WalletAnswerer = Box::new(move |id| {
                    let _ = sender.send(Ok(zebra_state::crosslink::WalletSendReply { txid: txid_for(id) }));
                });
                (value_zats, answer)
            })
        }
    }

    // What the RPC answered, if it has: Ok(the txid the wallet answered with, or its error) or
    // Err(the refusal).
    fn wallet_answer(kind: usize, answer: Answer) -> Result<Result<zcash_primitives::transaction::TxId, String>, String> {
        match (kind, answer) {
            (0, Ok(TFLServiceResponse::WalletStakingAction(result))) => Ok(result.map(|reply| reply.txid)),
            (1, Ok(TFLServiceResponse::WalletBasicSend(result))) => Ok(result.map(|reply| reply.txid)),
            (_, Err(TFLServiceError::Misc(msg))) => Err(msg),
            (kind, other) => panic!("kind {kind} got {other:?}"),
        }
    }

    async fn settle() {
        for _ in 0..8 { tokio::task::yield_now().await; }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Caller { Waiting, TakenByWallet, GaveUp, Done }

    // The wallet RPCs hand their request to the wallet loop through a one-slot stage per kind, and
    // wait for its answer. Each case draws whether the node runs a wallet loop, then a random run of
    // RPC calls of both kinds, callers that give up (an RPC client timing out drops the call), and a
    // wallet loop that takes staged requests and answers the ones it took, in any order. The handler
    // under test is the real one, and the wallet takes with the functions its loop uses.
    //
    // Without a wallet loop every call is answered at once with an error naming the setting. With
    // one, a call is refused exactly while another caller of its kind still waits on the stage, a
    // request whose caller gave up never holds the stage and is never taken by the wallet, the wallet
    // takes each live request once, and every caller still waiting gets the answer to its own request.
    //
    // Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one).
    #[tokio::test]
    async fn wallet_rpcs_stage_one_live_request_per_kind_and_drop_the_ones_whose_caller_gave_up() {
        // Consolidation uses the same one-live-caller rule as send and stake. Test the real
        // handler without a wallet, with a competing caller, and after a caller disconnects.
        wallet::MERGE_NOTES_STAGE.lock().unwrap().take();
        let disabled = tfl_service_incoming_request(handle(true), TFLServiceRequest::WalletMergeNotes).await;
        match disabled {
            Ok(TFLServiceResponse::WalletMergeNotes(Err(reason))) => assert!(reason.contains("disable_the_headless_wallet")),
            other => panic!("merge without a wallet: {other:?}"),
        }
        let h = handle(false);
        let first = tokio::spawn(tfl_service_incoming_request(h.clone(), TFLServiceRequest::WalletMergeNotes));
        settle().await;
        assert!(matches!(tfl_service_incoming_request(h.clone(), TFLServiceRequest::WalletMergeNotes).await,
            Err(TFLServiceError::Misc(reason)) if reason.contains("in progress")));
        first.abort();
        let _ = first.await;
        assert!(wallet::take_staged_merge_notes().is_none());
        let live = tokio::spawn(tfl_service_incoming_request(h, TFLServiceRequest::WalletMergeNotes));
        settle().await;
        wallet::take_staged_merge_notes().unwrap().send(Ok("merge txid".to_string())).unwrap();
        match live.await.unwrap() {
            Ok(TFLServiceResponse::WalletMergeNotes(Ok(txid))) => assert_eq!(txid, "merge txid"),
            other => panic!("merge response: {other:?}"),
        }

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let (mut refused, mut replaced, mut skipped, mut answered, mut answered_late, mut no_wallet) = (0, 0, 0, 0, 0, 0);
        let mut next_id = 1u64;

        for case_i in 0..300 {
            let runs_wallet = rng.gen_bool(0.8);
            let handle = handle(!runs_wallet);
            wallet::STAKING_STAGE.lock().unwrap().take();
            wallet::BASIC_SEND_STAGE.lock().unwrap().take();
            let mut callers: Vec<(usize, u64, Caller, tokio::task::JoinHandle<Answer>)> = Vec::new();
            let mut staged: [Option<u64>; 2] = [None, None];
            let mut stage_holds_a_gone_caller = [false; 2];
            let mut taken: Vec<(usize, u64, WalletAnswerer)> = Vec::new();
            let mut log = Vec::new();

            for _ in 0..rng.gen_range(1..60) {
                let kind = rng.gen_range(0..2);
                match rng.gen_range(0..10) {
                    0..=3 => {
                        let id = next_id;
                        next_id += 1;
                        log.push(format!("call {kind} #{id}"));
                        let mut task = tokio::spawn(tfl_service_incoming_request(handle.clone(), request(kind, id)));
                        settle().await;
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        if !runs_wallet {
                            assert!(task.is_finished(), "{case}: no answer from a node without a wallet loop");
                            let msg = wallet_answer(kind, (&mut task).await.unwrap()).expect(&case).expect_err(&case);
                            assert!(msg.contains("disable_the_headless_wallet"), "{case}: {msg}");
                            no_wallet += 1;
                            callers.push((kind, id, Caller::Done, task));
                        } else if staged[kind].is_some() {
                            assert!(task.is_finished(), "{case}: a call waits while another caller of its kind waits on the stage");
                            let msg = wallet_answer(kind, (&mut task).await.unwrap()).expect_err(&case);
                            assert!(msg.contains("in progress"), "{case}: {msg}");
                            refused += 1;
                            callers.push((kind, id, Caller::Done, task));
                        } else {
                            assert!(!task.is_finished(), "{case}: a call to a free stage was answered before the wallet took it");
                            if stage_holds_a_gone_caller[kind] { replaced += 1; }
                            stage_holds_a_gone_caller[kind] = false;
                            staged[kind] = Some(id);
                            callers.push((kind, id, Caller::Waiting, task));
                        }
                    }
                    4 | 5 => {
                        let live: Vec<usize> = (0..callers.len()).filter(|&i| matches!(callers[i].2, Caller::Waiting | Caller::TakenByWallet)).collect();
                        if live.is_empty() { continue; }
                        let i = live[rng.gen_range(0..live.len())];
                        log.push(format!("caller #{} gives up", callers[i].1));
                        callers[i].3.abort();
                        settle().await;
                        if callers[i].2 == Caller::Waiting {
                            staged[callers[i].0] = None;
                            stage_holds_a_gone_caller[callers[i].0] = true;
                        }
                        callers[i].2 = Caller::GaveUp;
                    }
                    6..=7 if runs_wallet => {
                        log.push(format!("wallet takes {kind}"));
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        let took = wallet_take(kind);
                        assert_eq!(took.as_ref().map(|t| t.0), staged[kind], "{case}: the wallet took the wrong request");
                        if stage_holds_a_gone_caller[kind] { skipped += 1; }
                        stage_holds_a_gone_caller[kind] = false;
                        if let Some((id, sender)) = took {
                            staged[kind] = None;
                            callers.iter_mut().find(|c| c.1 == id).unwrap().2 = Caller::TakenByWallet;
                            taken.push((kind, id, sender));
                        }
                    }
                    8..=9 if !taken.is_empty() => {
                        let (kind, id, answer) = taken.swap_remove(rng.gen_range(0..taken.len()));
                        log.push(format!("wallet answers #{id}"));
                        answer(id);
                        settle().await;
                        let case = format!("seed {seed} case {case_i}: {log:?}");
                        let caller = callers.iter_mut().find(|c| c.1 == id).unwrap();
                        if caller.2 == Caller::TakenByWallet {
                            assert!(caller.3.is_finished(), "{case}: the caller did not get the wallet's answer");
                            let answer = wallet_answer(kind, (&mut caller.3).await.unwrap()).expect(&case);
                            assert_eq!(answer, Ok(txid_for(id)), "{case}");
                            if staged[kind].is_some() { answered_late += 1; }
                            caller.2 = Caller::Done;
                            answered += 1;
                        }
                    }
                    _ => {}
                }
                let case = format!("seed {seed} case {case_i}: {log:?}");
                for c in &callers {
                    if matches!(c.2, Caller::Waiting | Caller::TakenByWallet) {
                        assert!(!c.3.is_finished(), "{case}: caller #{} got an answer before the wallet gave one", c.1);
                    }
                }
            }
            for c in &callers { c.3.abort(); }
        }
        wallet::STAKING_STAGE.lock().unwrap().take();
        wallet::BASIC_SEND_STAGE.lock().unwrap().take();
        eprintln!("refused {refused}, replaced a gone caller {replaced}, wallet skipped a gone caller {skipped}, answered {answered} ({answered_late} while the next waited), no wallet {no_wallet}");
        assert!(refused > 100 && replaced > 50 && skipped > 50 && answered > 100 && answered_late > 20 && no_wallet > 100, "seed {seed}: too few cases reached every path");
    }
}
