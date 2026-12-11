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

pub(crate) fn dump_hash_highlight_lo(hash: &ZebBlockHash, highlight_chars_n: usize) {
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

pub(crate) trait HasBlockHash {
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
pub(crate) fn block_hash_unique_chars_n<T>(hashes: &[T]) -> usize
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

pub(crate) fn tfl_dump_blocks(blocks: &[(ZebBlockHeight, ZebBlockHash, Arc<Block>)]) {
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
