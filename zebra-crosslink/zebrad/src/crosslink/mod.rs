//! Crosslink tooling outside consensus: the test driver, chain prefix export and import, the
//! issuance scan, and the STP endpoint with its visualizer feed.

#![allow(clippy::print_stdout)]
#![allow(unexpected_cfgs, unused, missing_docs)]


// One namespace, C unity-build style: every file here starts with `use super::*;` and each is
// glob re-exported below, so the files see each other as if they were one file. Shared
// imports go here.

pub mod chain_prefix;
pub use chain_prefix::*;
pub mod debug_dump;
pub use debug_dump::*;
#[cfg(feature = "issuance-scan")]
pub mod issuance_scan;
#[cfg(feature = "issuance-scan")]
pub use issuance_scan::*;
pub mod node;
pub use node::*;
pub mod stp_service;
pub use stp_service::*;
pub mod test_format;
pub use test_format::*;
pub mod test_timing;
pub use test_timing::*;
pub mod viz_responder;
pub use viz_responder::*;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use tower::ServiceExt;
use zebra_chain::parameters::SlashForkConfig;
type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;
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



// TODO: do we want to start differentiating BCHeight/PoWHeight, MalHeight/PoSHeigh etc?
use zebra_chain::block::{
    Block, CountedHeader, Hash as ZebBlockHash, Header as ZebBlockHeader, Height as ZebBlockHeight,
};
use zebra_node_services::mempool::{Request as MempoolRequest, Response as MempoolResponse};
use zebra_state::{crosslink::*, Request as StateRequest, Response as StateResponse, ReadRequest as StateReadRequest, ReadResponse as StateReadResponse};

pub use zebra_state::new_network::bft::bc_hdr_to_lrz;


// TODO: Result?
async fn block_height_from_hash(call: &NodeCalls, hash: ZebBlockHash) -> Option<ZebBlockHeight> {
    if let Ok(StateResponse::KnownBlock(Some(known_block))) =
        call.state(StateRequest::KnownBlock(hash.into())).await
    {
        Some(known_block.height)
    } else {
        None
    }
}

async fn block_from_hash(
    call: &NodeCalls,
    hash: ZebBlockHash,
) -> Option<Arc<Block>> {
    if let Ok(StateResponse::Block(Some(block))) = call.state(StateRequest::Block(zebra_state::HashOrHeight::Hash(hash.into()))).await {
        let check_hash = block.as_ref().hash();
        assert_eq!(hash, check_hash);
        Some(block)
    } else {
        None
    }
}

async fn _block_prev_hash_from_hash(call: &NodeCalls, hash: ZebBlockHash) -> Option<ZebBlockHash> {
    if let Ok(StateResponse::BlockHeader { header, .. }) =
        call.state(StateRequest::BlockHeader(hash.into())).await
    {
        Some(header.previous_block_hash)
    } else {
        None
    }
}

pub fn run_test(internal_handle: NodeHandle) {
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

            std::process::abort();
        }
    }));

    tokio::task::spawn(test_format::instr_reader(internal_handle));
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
    call: &NodeCalls,
    anchor: ZebBlockHash,
    hi_height: ZebBlockHeight,
    lo_height: ZebBlockHeight,
    max_len: u32,
) -> Vec<(ZebBlockHeight, ZebBlockHash, Arc<Block>)> {
    if let Ok(StateReadResponse::BlockSequence(seq)) = call.read_state(
        StateReadRequest::BlockSequence { anchor, hi_height, lo_height, max_len },
    )
    .await
    {
        seq
    } else {
        Vec::new()
    }
}


/// Without the `issuance-scan` feature, zebrad does not link the wallet scanner.
#[cfg(not(feature = "issuance-scan"))]
pub(crate) async fn total_issuance_from_key(
    _handle: NodeHandle,
    _ufvks: Vec<zcash_keys::keys::UnifiedFullViewingKey>,
    _first_height: ZebBlockHeight,
    _last_height: ZebBlockHeight,
) -> Result<Vec<ScanInfo>, String> {
    Err("this zebrad was built without the issuance-scan feature".to_owned())
}
