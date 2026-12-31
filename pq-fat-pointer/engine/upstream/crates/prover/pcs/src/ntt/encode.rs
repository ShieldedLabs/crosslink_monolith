//! The encodes: each composes the plan, the gathered passes and the deep pass into one transform.

use primitives::field::F64;
use primitives::log2_strict_usize;

use super::deep::DeepPass;
use super::gathered::GatheredPass;
use super::plan::Plan;
use super::source::{Lanes, Source};
use super::twiddles::AdditiveNttF64;
use super::window::Window;
use super::words::Words;

// The gathered pass writes disjoint stripes of the same huge pages from
// many workers. Touch one word per 2 MiB region in parallel first, so
// workers don't all fault on the same page. The encoder still writes
// every word, even if the kernel uses smaller pages.
fn touch_codeword(data: &mut [std::mem::MaybeUninit<F64>]) {
    const PAGE_WORDS: usize = (2 << 20) / size_of::<F64>();
    if cfg!(all(target_arch = "x86_64", target_os = "linux")) && data.len() >= 2 * PAGE_WORDS {
        parallel::chunks_mut(data, PAGE_WORDS, |_, page| {
            page[0].write(F64(0));
        });
    }
}

/// Receives a finished block of codeword rows, as `(first_row, rows)`.
///
/// - It is called from pool tasks.
/// - Each row is handed over exactly once.
/// - Blocks are aligned, and all of one power-of-two size.
/// - A block is handed over while its rows are still in cache.
pub(crate) type RowSink<'a> = dyn Fn(usize, &[F64]) + Sync + 'a;

/// What [`AdditiveNttF64::encode_lane_major`](super::AdditiveNttF64::encode_lane_major) is asked to keep of its codeword.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Keep {
    /// All of it: the deep pass is written back.
    Whole,
    /// The buffer as the gathered passes leave it.
    /// [`AdditiveNttF64::rows`] runs the deep pass again on a row read.
    BeforeDeep,
    /// None of it, if the plan allows: [`AdditiveNttF64::rows`] recomputes a row from the message.
    Nothing,
}

/// What an encode kept of its codeword, for [`AdditiveNttF64::rows`] to read rows from.
///
/// Each carries the encode's [`Plan`].
pub(crate) enum Codeword {
    /// All of it.
    Whole(Words, Plan),
    /// The buffer as the gathered passes left it: the deep layers run again on each row read.
    /// After a deep-only encode of a separate message, just the message: every sub-block is a replica of it.
    BeforeDeep(Words, Plan),
    /// No buffer: each row is recomputed from the message of this many lane-major lanes.
    Nothing(Plan, usize),
    // The low 48 message lanes share the ordinary gathered passes. The
    // last lane is the first nonzero field after seven implicit zeros.
    Prefix49(Words, Box<Codeword>, Plan),
}

impl Codeword {
    /// The plan of the encode.
    pub(crate) fn plan(&self) -> &Plan {
        match self {
            Self::Whole(_, plan) | Self::BeforeDeep(_, plan) | Self::Nothing(plan, _) | Self::Prefix49(_, _, plan) => plan,
        }
    }
}

/// The encodes: `transform` is the spine, a plan, gathered passes, a deep pass and a
/// hand-over, and the three encodes differ in their source and in what they keep of the codeword.
impl AdditiveNttF64 {
    /// RS-encode a message already stored in the codeword's first replica.
    ///
    /// # Overview
    ///
    /// - The message fills the first `1 / 2^r` of the buffer, `r` the log inverse rate.
    /// - It is row-major: word `row * n + lane` for `n` interleaved lanes.
    /// - The buffer ends as `2^r` copies of it, each transformed from layer `r` on.
    ///
    /// The replication is free: the first pass reads its rows from the message itself, see `transform`.
    pub fn encode_interleaved_in_place(&self, data: &mut [F64], num_ntts: usize, log_inv_rate: usize) {
        self.transform(
            &mut Window::new(data, num_ntts, 0),
            log_inv_rate,
            Source::InPlace,
            None,
            false,
        );
    }

    /// Encode one lane without running every butterfly on a one-word SIMD tail.
    /// Until the last three layers, butterfly distances are multiples of eight
    /// words. Regard adjacent octets as rows of eight lanes. Only the buffer
    /// geometry shrinks: layer and block numbers still use the full NTT table.
    pub(super) fn encode_split_lead(&self, tail: &[F64], rate: usize) -> Words {
        let log_d = self.log_domain_size();
        assert!(log_d >= 3 && rate <= log_d - 3);
        assert_eq!(tail.len(), 1 << (log_d - rate));
        let plan = Plan::new(log_d - 3, 8, rate);
        let mut lead = Words::zeroed(1 << log_d);
        let mut win = Window::new(&mut lead, 8, 0);
        let mut src = Source::Rows(tail);
        for (layer, g) in plan.gathered() {
            GatheredPass::new(&plan, &win, layer, g, src.take()).run(self, &mut win);
        }

        // With no gathered pass each sub-block is a replica of the message.
        let from = (plan.deep_start == rate).then_some(tail);
        parallel::chunks_mut(&mut lead, plan.sub_len(), |sub, words| {
            let start = plan.deep_start;
            self.run_layers(words, from, plan.log_d, 8, start, start, sub, None);
            let first = sub << plan.log_sub();
            for (i, row) in words.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                let tw = self.radix8(plan.log_d, first + i);
                super::kernels::radix8_schedule(|top, bot, k| {
                    let v = row[bot];
                    let u = row[top] + v * tw[k];
                    row[top] = u;
                    row[bot] = u + v;
                });
            }
        });
        lead
    }

    pub(super) fn encode_split49(&self, msg: &[F64], rate: usize, on_rows: &RowSink<'_>) -> Codeword {
        let log_d = self.log_domain_size();
        let rows = 1usize << (log_d - rate);
        let (body, tail) = msg.split_at(48 * rows);
        let lead = self.encode_split_lead(tail, rate);
        let part = self.encode_lane_major(body, 48, 48, rate, Keep::BeforeDeep, &|row, words| {
            const TILE: usize = 128;
            let (chunks, rest) = words.as_chunks::<48>();
            assert!(rest.is_empty());
            let mut aligned = [[F64::ZERO; 56]; TILE];
            for (j, src) in chunks.chunks(TILE).enumerate() {
                let start = row + j * TILE;
                for (i, value) in src.iter().enumerate() {
                    aligned[i][7] = lead[start + i];
                    aligned[i][8..].copy_from_slice(value);
                }
                on_rows(start, aligned[..src.len()].as_flattened());
            }
        });
        Codeword::Prefix49(lead, Box::new(part), Plan::new(log_d, 56, rate))
    }

    /// Encode a lane-major message, handing `on_rows` every finished block, and keep what `keep` asks for.
    ///
    /// - The result equals `transpose_lane_major` into block 0 followed by the in-place encode.
    /// - With a gathered first pass, that pass reads the message itself and writes every block.
    /// - So no transposed copy of the message is written and read back.
    /// - With [`Keep::Nothing`], if a single such pass covers the layers before the deep pass,
    ///   the codeword is never whole.
    /// - The encode then runs once per half of the cosets, in one half-size buffer.
    ///   The deep pass goes to `on_rows` only.
    /// - Otherwise the codeword is kept whole, before its deep layers unless `keep` is [`Keep::Whole`].
    pub(crate) fn encode_lane_major(
        &self,
        msg: &[F64],
        n_lanes: usize,
        num_ntts: usize,
        log_inv_rate: usize,
        keep: Keep,
        on_rows: &RowSink<'_>,
    ) -> Codeword {
        assert!(0 < n_lanes && n_lanes <= num_ntts, "a row holds its lanes");
        assert!(log_inv_rate >= 1, "a codeword has at least two cosets");
        let msg_rows = msg.len() / n_lanes;
        assert_eq!(msg.len(), n_lanes * msg_rows, "the message is n_lanes lane blocks");
        let log_d = log2_strict_usize(msg_rows) + log_inv_rate;
        #[cfg(target_os = "macos")]
        // A compact row was selected while Metal was unavailable. Keep
        // its NTT on the CPU even if another thread warms Metal meanwhile.
        if keep == Keep::Whole
            && num_ntts != 49
            && let Some(codeword) = self.encode_whole_on_gpu(
                num_ntts,
                log_d,
                log_inv_rate,
                |block| {
                    // The GPU transposes a registered message (the shared witness stack); else the CPU.
                    // SAFETY: the words as plain integers for the GPU, which writes them all.
                    let raw = unsafe { std::slice::from_raw_parts_mut(block.as_mut_ptr().cast::<u64>(), block.len()) };
                    let msg_raw: &[u64] = primitives::cast_slice(msg);
                    if crosslink_metal::ntt::transpose_lane_major(msg_raw, raw, n_lanes, num_ntts, log_d - log_inv_rate).is_none() {
                        super::stage::transpose_lane_major(block, msg, n_lanes, num_ntts, log_d - log_inv_rate);
                    }
                },
                on_rows,
            )
        {
            return codeword;
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64", target_feature = "avx2"))
            && keep == Keep::BeforeDeep && n_lanes == 49 && num_ntts == 56
            && log_d == 21 && log_inv_rate == 1 && crate::whir::low_memory() == 0
        {
            return self.encode_split49(msg, log_inv_rate, on_rows);
        }
        let by_halves = keep == Keep::Nothing && Plan::new(log_d, num_ntts, log_inv_rate).rebuilds_from_lanes();
        let defer_deep = keep != Keep::Whole;
        // The cosets one pass holds: half of them when the opening rebuilds the rows, and
        // an eighth asked for less memory still; every part reads the message again.
        let split_log = match (by_halves, crate::whir::low_memory()) {
            (false, _) => 0,
            (true, 0 | 1) => 1,
            (true, _) => log_inv_rate.min(3),
        };
        let held = (1usize << log_inv_rate) >> split_log;
        let mut done = None;
        // SAFETY: the fill writes every element before it reads any.
        let data = unsafe {
            Words::filled((held * msg_rows) * num_ntts, |data| {
                touch_codeword(data);
                for first in (0..1usize << log_inv_rate).step_by(held).rev() {
                    let src = Source::Lanes(Lanes { words: msg, n_lanes });
                    let mut win = Window::uninit(data, num_ntts, first * msg_rows);
                    done = Some(self.transform(&mut win, log_inv_rate, src, Some(on_rows), defer_deep));
                }
            })
        };
        match done.expect("the encode runs") {
            (plan, true) if by_halves => Codeword::Nothing(plan, n_lanes),
            (plan, true) => Codeword::BeforeDeep(data, plan),
            (plan, false) => Codeword::Whole(data, plan),
        }
    }

    /// RS-encode a row-major message held apart, handing `on_rows` every finished block of rows.
    ///
    /// - The codeword equals the in-place encode's, and every word is written before it is read.
    /// - With `defer_deep`, the deep pass is not written back: each deep sub-block is finished in scratch
    ///   and handed to `on_rows` from there, and the codeword is kept [`Codeword::BeforeDeep`].
    /// - When every layer is deep, the state before them is the message's replicas: only the message is kept,
    ///   and no buffer is written.
    pub(crate) fn encode_interleaved_with(
        &self,
        msg: &[F64],
        num_ntts: usize,
        log_inv_rate: usize,
        defer_deep: bool,
        on_rows: &RowSink<'_>,
    ) -> Codeword {
        let log_d = log2_strict_usize(msg.len() / num_ntts) + log_inv_rate;
        #[cfg(target_os = "macos")]
        if !defer_deep
            && let Some(codeword) = self.encode_whole_on_gpu(
                num_ntts,
                log_d,
                log_inv_rate,
                |block| {
                    parallel::chunks_mut(block, 1 << 16, |i, part| {
                        for (slot, &word) in part.iter_mut().zip(&msg[i << 16..]) {
                            slot.write(word);
                        }
                    })
                },
                on_rows,
            )
        {
            return codeword;
        }
        let plan = Plan::new(log_d, num_ntts, log_inv_rate);
        // With at least sixteen replicas, each task can build complete
        // cosets directly in the output. Avoid gathering a single layer of
        // scattered pairs on the first extension, and avoid copying the
        // later extensions back out of thread-local scratch after hashing.
        #[cfg(any(test, all(target_arch = "aarch64", target_os = "macos")))]
        if !defer_deep
            && num_ntts == 48
            && log_inv_rate >= 4
            && log_d >= 12
            && (1..=16).contains(&(log_d - log_inv_rate))
            && !crosslink_metal::ready()
        {
            assert_eq!(log_d, self.log_domain_size());
            assert_eq!(msg.len(), num_ntts << (log_d - log_inv_rate));
            let plan = Plan {
                deep_start: log_inv_rate,
                ..plan
            };
            // Hash one complete coset while it is still warm. Batch tiny
            // cosets into at least one full Merkle scratch group.
            let log_task = plan.log_task().min((log_d - log_inv_rate).max(8));
            let outer = log_d - log_task;
            let task_len = num_ntts << log_task;
            let words = msg.len().checked_mul(1usize << log_inv_rate).expect("codeword length");
            assert!(words <= isize::MAX as usize / size_of::<F64>());
            assert!(task_len.is_multiple_of(msg.len()) && words.is_multiple_of(task_len));
            // SAFETY: tasks divide the entire allocation into disjoint,
            // whole replicas. Every replica is initialized before use.
            let data = unsafe {
                Words::filled(words, |out| {
                    parallel::chunks_mut(out, task_len, |task, dst| {
                        for replica in dst.chunks_mut(msg.len()) {
                            replica.write_copy_of_slice(msg);
                        }
                        // All copies completed and the task owns this range.
                        let words = dst.assume_init_mut();
                        if outer == log_inv_rate && log_task >= 14 {
                            // A large coset becomes eight independent blocks after
                            // the first three layers. Finish and hash each in turn.
                            return super::deep::finish_eighths(self, words, num_ntts, log_d, outer, task, on_rows);
                        }
                        self.run_layers(words, None, log_d, num_ntts, log_inv_rate, outer, task, None);
                        on_rows(task << log_task, words);
                    });
                })
            };
            return Codeword::Whole(data, plan);
        }
        if defer_deep && plan.deep_start == plan.start && plan.fuses_rows() {
            DeepPass::new(&plan, Some(on_rows), true).with_message(self, None, msg);
            return Codeword::BeforeDeep(Words::copy_of(msg), plan);
        }
        let mut done = None;
        // SAFETY: the fill writes every element before it reads any.
        let data = unsafe {
            Words::filled(msg.len() << log_inv_rate, |data| {
                touch_codeword(data);
                let mut win = Window::uninit(data, num_ntts, 0);
                done = Some(self.transform(&mut win, log_inv_rate, Source::Rows(msg), Some(on_rows), defer_deep));
            })
        };
        match done.expect("the encode runs") {
            (plan, true) => Codeword::BeforeDeep(data, plan),
            (plan, false) => Codeword::Whole(data, plan),
        }
    }

    /// The whole codeword on the GPU (`crosslink_metal::ntt`), when the pool is small enough
    /// for that to pay and the buffer is large enough to register: None, with nothing done,
    /// otherwise.
    ///
    /// - `fill` writes block 0, the message's first replica, of a row-major buffer.
    /// - The GPU replicates it and runs layers `start..log_d` in place; if it declines after
    ///   all (no device), the CPU transform finishes from block 0 in the same buffer.
    /// - Every row then goes to `on_rows`, as [`Self::hand_over`] does.
    #[cfg(target_os = "macos")]
    fn encode_whole_on_gpu(
        &self,
        num_ntts: usize,
        log_d: usize,
        start: usize,
        fill: impl Fn(&mut [std::mem::MaybeUninit<F64>]),
        on_rows: &RowSink<'_>,
    ) -> Option<Codeword> {
        let words = num_ntts << log_d;
        if words * size_of::<F64>() < crosslink_metal::MIN_REGISTER_BYTES
            || !crosslink_metal::ntt::wanted(parallel::num_threads())
            || !crosslink_metal::ready()
        {
            return None;
        }
        let plan = Plan::new(log_d, num_ntts, start);
        let evals: &[u64] = primitives::cast_slice(&self.evals);
        let mut handed = false;
        // SAFETY: `fill` writes block 0; the GPU, or the transform on its refusal, writes
        // every other word before the closure returns.
        let mut data = unsafe {
            Words::filled(words, |data| {
                fill(&mut data[..num_ntts << (log_d - start)]);
                // SAFETY: the same words as plain integers for the GPU; the registered
                // buffer covers them, and nothing reads the unwritten ones.
                let raw = unsafe { std::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u64>(), data.len()) };
                if crosslink_metal::ntt::encode_in_place(raw, num_ntts, log_d, start, evals).is_none() {
                    // Even block zero may have been modified before the failure.
                    // Rebuild from the immutable message before Source::InPlace.
                    fill(&mut data[..num_ntts << (log_d - start)]);
                    let mut win = Window::uninit(data, num_ntts, 0);
                    self.transform(&mut win, start, Source::InPlace, Some(on_rows), false);
                    handed = true;
                }
            })
        };
        if !handed {
            Self::hand_over(&mut Window::new(&mut data, num_ntts, 0), &plan, on_rows);
        }
        Some(Codeword::Whole(data, plan))
    }

    /// Run layers `start..log_d` of a `2^log_d`-row transform in as few sweeps of the buffer as possible.
    ///
    /// A large transform is bound by memory bandwidth, so its cost is its number of sweeps.
    ///
    /// # Plan
    ///
    /// ```text
    ///     layers:  start ............ deep_start ............ log_d
    ///              |---- gathered passes ----|---- deep pass ----|
    ///
    ///     gathered pass:  one task per row group of 2^g rows, 2^(log_d - layer - g) apart
    ///                     gathered into L2 scratch, all g layers run there, written back
    ///     deep pass:      one task per run of contiguous sub-blocks, at least an L2 budget of rows,
    ///                     its layers run in place (or in scratch, when a separate message has to be copied in)
    /// ```
    ///
    /// - When every layer fits one L3-sized sub-block, the deep pass is the whole transform: one sweep.
    /// - Otherwise gathered passes run until the rest fits one L2-sized sub-block.
    /// - With `n` words a row, a block of up to `(L2 words / n)^2` rows then costs two sweeps.
    ///
    /// # With a message
    ///
    /// - The layer-`start` blocks are not in the buffer yet: each is a copy of the message, see [`Source`].
    /// - The first pass reads its rows from the message instead.
    /// - A lane-major message is read by that pass directly.
    ///   A plan with no such pass transposes it into block 0 of the buffer and encodes in place.
    /// - Its `first_row` and the buffer's size give the layer-`start` blocks the buffer holds.
    /// - Twiddles and rows handed to `on_rows` stay global.
    ///
    /// # Why block 0 goes last
    ///
    /// - The message may be the buffer's own block 0.
    /// - So a gathered task visits blocks in descending order, and overwrites block 0 last.
    /// - Tasks own disjoint row residues, so no task reads rows another task writes.
    ///
    /// # Finished rows
    ///
    /// - Each deep sub-block is final, and hands its rows to `on_rows` while they are in L2.
    /// - Without a split deep pass, the rows go over in parallel blocks at the end.
    /// - With `defer_deep`, the deep pass's results go only to `on_rows`, not back into the buffer.
    pub(super) fn transform(
        &self,
        win: &mut Window,
        start: usize,
        mut src: Source<'_>,
        on_rows: Option<&RowSink<'_>>,
        defer_deep: bool,
    ) -> (Plan, bool) {
        // The buffer is 2^log_d rows of `num_ntts` words, or the layer-`start` blocks of a lane-major message.
        let (num_ntts, log_d) = (win.num_ntts(), src.log_d(win, start));
        // A table transforms exactly its own domain: a smaller one has other twiddles.
        assert_eq!(log_d, self.log_domain_size());
        assert!(start <= log_d);

        // The plan reads the original message, before a lane-major one is transposed.
        let plan = Plan::new(log_d, num_ntts, start);

        // Phase 1: gathered passes, each at most one L2 group of layers.
        //
        // Only the first one reads the message.
        // A lane-major message is read by the first gathered pass, a batch of residues at a time.
        // Without such a pass, or with too few residues to batch, it is transposed into block 0 first.
        if matches!(src, Source::Lanes(_)) && !plan.reads_lanes() && !GatheredPass::packs_rows(&plan, src) {
            assert_eq!(
                win.len() / num_ntts,
                1 << log_d,
                "a partial buffer needs the gathered pass"
            );
            src = src.transpose_into(win, log_d - start);
        }
        for (layer, g) in plan.gathered() {
            GatheredPass::new(&plan, win, layer, g, src.take()).run(self, win);
        }

        // Phase 2: replicas a deep-only plan cannot build inside its tasks.
        src = src.replicate(win, start, plan.has_deep());

        // A lone sub-block runs on this thread, so its rows go over in parallel afterwards.
        let deep_rows = on_rows.filter(|_| plan.fuses_rows());

        // The deep pass defers only over replicas in place, whose rows it can hand from scratch.
        let defer = defer_deep && deep_rows.is_some() && matches!(src, Source::Replicas);

        // Phase 3: the deep pass, one task per run of contiguous sub-blocks.
        if plan.has_deep() {
            DeepPass::new(&plan, deep_rows, defer).run(self, win, src);
        }

        if let Some(sink) = on_rows.filter(|_| !plan.fuses_rows()) {
            Self::hand_over(win, &plan, sink);
        }
        (plan, defer)
    }

    /// Hand every row of the buffer to the sink, in parallel blocks of four a worker.
    fn hand_over(win: &mut Window, plan: &Plan, sink: &RowSink<'_>) {
        let (log_rows, first) = (plan.log_handover_rows(), win.first_row());
        // SAFETY: the transform's passes have written every word by the hand-over.
        let words = unsafe { win.words_mut() };
        parallel::chunks_mut(words, plan.num_ntts << log_rows, |i, rows| {
            sink(first + (i << log_rows), rows)
        });
    }
}
