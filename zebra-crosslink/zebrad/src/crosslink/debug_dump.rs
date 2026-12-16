use super::*;

/// Locks a test global from the shutdown or panic path, where the thread doing the locking may
/// be the one that already holds it: a panic raised under a guard runs the panic hook before
/// unwinding drops the guard, and std mutexes are not reentrant, so a plain `lock()` there hangs
/// the test forever instead of failing it. A brief hold by another thread is waited out; one that
/// outlasts the wait is reported and the caller skips its work.
pub(crate) fn lock_for_dump<'a, T>(mutex: &'a Mutex<T>, name: &str) -> Option<std::sync::MutexGuard<'a, T>> {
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

pub(crate) fn tfl_dump_blocks(blocks: &[(ZebBlockHeight, ZebBlockHash, Arc<Block>)]) {
    for (height, hash, block) in blocks {
        tracing::debug!(
            name: "crosslink.block_detail",
            height = height.0, %hash, time = %block.header.time,
            work = ?block.header.difficulty_threshold.to_work(),
            transactions = block.transactions.len(),
            shielded_transactions = block.transactions.iter().filter(|tx| tx.has_shielded_data()).count(),
        );
    }
}

pub(crate) async fn _tfl_dump_block_sequence(
    call: &NodeCalls,
    anchor: ZebBlockHash,
    hi_height: ZebBlockHeight,
    lo_height: ZebBlockHeight,
    max_len: u32,
) {
    let blocks = tfl_block_sequence(call, anchor, hi_height, lo_height, max_len).await;
    tfl_dump_blocks(&blocks[..]);
}
