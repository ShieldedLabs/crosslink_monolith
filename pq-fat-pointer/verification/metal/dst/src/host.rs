//! The host orchestration, transcribed step by step. Each function names the real
//! function it follows; line numbers are at dev e4003a047 under `pq-fat-pointer/`.
//! `gpu-merkle.patch` adds `encode_whole_on_gpu` to leanVM's pcs/src/ntt/encode.rs and
//! `GpuBuilder` to pcs/src/merkle.rs; those are cited by name.
use crate::sim::*;

/// What a host function reports to its caller.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ret {
    Some,
    None,
    Error,
}

/// `gpu::context()`: engine/metal/src/lib.rs:101-105 and 142-144. One attempt per process.
fn context(s: &mut Sim) -> bool {
    if s.device.is_none() {
        s.device = Some(!s.ch.rarely(24));
    }
    s.device.unwrap()
}

/// `ctx.ntt()`: engine/metal/src/ntt.rs:173-185, pipelines built once.
fn ntt_kernels(s: &mut Sim) -> bool {
    if s.ntt_kernels.is_none() {
        s.ntt_kernels = Some(!s.ch.rarely(24));
    }
    s.ntt_kernels.unwrap()
}

/// `ctx.sumcheck()`: engine/metal/src/lib.rs, pipelines built once.
fn sum_kernels(s: &mut Sim) -> bool {
    if s.sum_kernels.is_none() {
        s.sum_kernels = Some(!s.ch.rarely(24));
    }
    s.sum_kernels.unwrap()
}

/// How a corrected host reports a failure it detected; unreachable as written.
fn detected(s: &Sim) -> Ret {
    match s.host {
        Host::AsWritten => unreachable!("the code as written detects nothing"),
        Host::StatusChecked | Host::Recover => Ret::None,
        Host::FailureIsError => Ret::Error,
    }
}

/// `Words::try_filled_with`: pcs/src/ntt/words.rs:93-113. Allocate, register when shared
/// (lib.rs:440-453: large enough, page aligned, `ready()`), then the caller fills.
fn words(s: &mut Sim, name: &'static str, cells: usize, shared: bool) -> usize {
    let r = s.alloc(name, cells);
    if shared && context(s) && !s.ch.rarely(8) {
        s.register(r);
    }
    r
}

/// `Drop for Words`: words.rs:127-137, release then dealloc.
fn drop_words(s: &mut Sim, r: usize) {
    s.release(r);
    s.free(r);
}

struct Tree {
    d: [usize; 2],
    last: Option<usize>,
    own: Vec<usize>,
    deferred: bool,
    failed: bool,
    blocks: usize,
}

/// `Tree::new`: lib.rs:277-292, two shared buffers, unchecked.
fn tree_new(s: &mut Sim, blocks: usize) -> Option<Tree> {
    let a = s.new_buffer("level digests", blocks, Cell::Uninit)?;
    let b = s.new_buffer("parent scratch", blocks, Cell::Uninit)?;
    Some(Tree { d: [a, b], last: None, own: Vec::new(), deferred: false, failed: false, blocks })
}

/// `GpuBuilder::absorb` (merkle.rs) over `Tree::leaves` (lib.rs:298-309) and
/// `dispatch_leaves` (lib.rs:325-337): an asynchronous dispatch, only the last kept.
fn absorb(s: &mut Sim, t: &mut Tree, c: usize, i: usize) {
    if t.deferred {
        return;
    }
    if s.locate(c) {
        if s.host == Host::Recover && s.ch.rarely(24) {
            // A parameter upload failed. Earlier commands still need draining.
            t.failed = true;
            return;
        }
        let id = s.commit(vec![enc("chain leaves", vec![(c, i, i + 1)], vec![(t.d[0], i, i + 1)])]);
        t.last = Some(id);
        t.own.push(id);
    } else {
        t.deferred = true;
    }
}

/// `GpuBuilder::finish` (merkle.rs) and `Tree::levels` (lib.rs:342-386).
fn finish(s: &mut Sim, mut t: Tree, c: usize) -> Outcome {
    let retry = |s: &mut Sim| {
        if s.host != Host::Recover { return Outcome::HostError; }
        s.fallback_read((c, 0, t.blocks), "CPU tree from kept codeword");
        Outcome::Fallback
    };
    if t.deferred {
        if s.locate(c) {
            let id = s.commit(vec![enc("chain leaves", vec![(c, 0, t.blocks)], vec![(t.d[0], 0, t.blocks)])]);
            t.last = Some(id);
            t.own.push(id);
        } else {
            // `leaves_copied`: lib.rs:312-323, a staging copy made at the call.
            s.cpu_read((c, 0, t.blocks), "leaves_copied");
            let Some(copy) = s.new_buffer("leaf copy", 1, Cell::Cpu) else {
                if let Some(last) = t.last { s.wait(last, &t.own); }
                return retry(s);
            };
            let id = s.commit(vec![enc("chain leaves", vec![(copy, 0, 1)], vec![(t.d[0], 0, t.blocks)])]);
            t.last = Some(id);
            t.own.push(id);
        }
    }
    // lib.rs:345-347: wait for the last leaf dispatch; no status is read.
    if let Some(last) = t.last {
        if s.wait(last, &t.own) {
            return retry(s);
        }
    }
    if t.failed { return retry(s); }
    let levels = s.ch.choose(3);
    for level in 0..=levels {
        // lib.rs:362-368: the kept level is read from the buffer's contents.
        s.cpu_read((t.d[0], 0, t.blocks), "Tree::levels");
        if level == levels {
            break;
        }
        // lib.rs:372-375: one parent level, waited on, no status read.
        if s.host == Host::Recover && s.ch.rarely(24) { return retry(s); }
        let id = s.commit(vec![enc("chain parents", vec![(t.d[0], 0, t.blocks)], vec![(t.d[1], 0, t.blocks)])]);
        if s.wait(id, &[id]) {
            return retry(s);
        }
        t.d.swap(0, 1);
    }
    Outcome::Gpu
}

/// `transpose_lane_major`: engine/metal/src/ntt.rs:135-171.
fn transpose(s: &mut Sim, msg: usize, c: usize) -> Ret {
    let msg_cells = s.regions[msg].cells.len();
    // ntt.rs:140-142: a row wider than the tile, or rows not a multiple of 32
    // (NttTranspose.tile_slot, out_cover need both).
    if s.ch.rarely(24) || !context(s) || !ntt_kernels(s) || !s.locate(msg) || !s.locate(c) {
        return Ret::None;
    }
    let Some(params) = s.new_buffer("transpose params", 1, Cell::Cpu) else { return detected(s) };
    let id = s.commit(vec![enc("ntt_transpose", vec![(msg, 0, msg_cells), (params, 0, 1)], vec![(c, 0, 1)])]);
    // ntt.rs:166-171: commit, wait, `Some(())`.
    if s.wait(id, &[id]) {
        return detected(s);
    }
    Ret::Some
}

/// `encode_in_place`: engine/metal/src/ntt.rs:53-120. One command buffer: the blit of
/// block 0 (67-75), then passes of up to three layers (76-109), commit and wait (111-112).
fn encode_in_place(s: &mut Sim, c: usize, start: usize, log_d: usize) -> Ret {
    let cells = s.regions[c].cells.len();
    if !context(s) || !ntt_kernels(s) || !s.locate(c) {
        return Ret::None;
    }
    let Some(evals) = s.new_buffer("eval table", 1, Cell::Cpu) else { return detected(s) };
    s.layers_run = vec![0; log_d];
    // NttCompose.blit_ranges: blocks 1.. are disjoint copies of block 0.
    let mut encoders = vec![enc("blit block 0", vec![(c, 0, 1)], vec![(c, 1, cells)])];
    let mut layer = start;
    while layer < log_d {
        let layers = (log_d - layer).min(3);
        let Some(params) = s.new_buffer("pass params", 1, Cell::Cpu) else { return detected(s) };
        // NttGrid.word_inj, word_surj: a pass reads and writes every word exactly once.
        encoders.push(Encoder {
            name: "ntt_pass",
            reads: vec![(c, 0, cells), (evals, 0, 1), (params, 0, 1)],
            writes: vec![(c, 0, cells)],
            layers: Some((layer, layer + layers)),
        });
        layer += layers;
    }
    let id = s.commit(encoders);
    let failed = s.commands[id].fails;
    if s.wait(id, &[id]) {
        return detected(s);
    }
    // NttCompose.plan_layers, run_eq: layers start..log_d, each once.
    if !failed && (start..log_d).any(|l| s.layers_run[l] != 1) {
        s.violate(Inv::I6, format!("layers {start}..{log_d} ran {:?} times", &s.layers_run[start..]));
    }
    Ret::Some
}

/// `encode_whole_on_gpu` (encode.rs, added by gpu-merkle.patch) with its two callers:
/// `lane_major` transposes a registered message, the other copies a row-major one.
/// Returns the codeword and what happened; the tree is absorbed and finished here as
/// `commit_keeping` in pcs/src/whir.rs does, before the codeword is dropped by the caller.
fn encode(s: &mut Sim, msg: usize, lane_major: bool) -> (usize, Outcome) {
    let start = 1 + s.ch.choose(2) as usize;
    let log_d = start + s.ch.choose(8) as usize;
    let cells = 1usize << start;
    let msg_cells = s.regions[msg].cells.len();
    // The gate: size, `ntt::wanted`, `ready()`. Otherwise the CPU encode (not modeled
    // beyond its writes) streams finished blocks to the sink.
    let gpu = context(s) && s.ch.choose(4) != 1;
    let c = words(s, "codeword", cells, true);
    let Some(mut tree) = (if context(s) { tree_new(s, cells) } else { None }) else {
        s.cpu_read((msg, 0, msg_cells), "the CPU encode");
        s.cpu_write((c, 0, cells), "the CPU encode");
        return (c, if !matches!(s.host, Host::AsWritten | Host::Recover) && s.device == Some(true) { Outcome::HostError } else { Outcome::Fallback });
    };
    let mut outcome = Outcome::Gpu;
    if !gpu {
        s.cpu_read((msg, 0, msg_cells), "the CPU encode");
        for i in (0..cells).rev() {
            s.cpu_write((c, i, i + 1), "the CPU encode");
            absorb(s, &mut tree, c, i);
            s.sched();
        }
        outcome = Outcome::Fallback;
    } else {
        // The fill closure: block 0.
        let filled = if lane_major { transpose(s, msg, c) } else { Ret::None };
        match filled {
            Ret::Some => {}
            Ret::None => {
                s.fallback_read((msg, 0, msg_cells), "the CPU transpose");
                s.cpu_write((c, 0, 1), "the CPU transpose");
            }
            Ret::Error => return (c, Outcome::HostError),
        }
        match encode_in_place(s, c, start, log_d) {
            Ret::Some => {}
            Ret::None => {
                if s.host == Host::Recover && (!lane_major || transpose(s, msg, c) != Ret::Some) {
                    s.fallback_read((msg, 0, msg_cells), "restore from the immutable message");
                    s.cpu_write((c, 0, 1), "refill block zero");
                }
                // `self.transform(.., Source::InPlace, ..)`: finishes from block 0.
                s.fallback_read((c, 0, 1), "the in-place CPU transform");
                s.cpu_write((c, 0, cells), "the in-place CPU transform");
                outcome = Outcome::Fallback;
            }
            Ret::Error => return (c, Outcome::HostError),
        }
        // `hand_over`: every block to the sink.
        for i in 0..cells {
            absorb(s, &mut tree, c, i);
            s.sched();
        }
    }
    match finish(s, tree, c) {
        Outcome::HostError => return (c, Outcome::HostError),
        Outcome::Fallback => outcome = Outcome::Fallback,
        _ => {}
    }
    // The opening later reads the queried rows of the kept codeword.
    s.cpu_read((c, 0, cells), "the opening");
    (c, outcome)
}

/// The gate storage: `Planes::allocate`, native-blake3/src/engine.rs:135-141, over
/// `SharedBuffer::zeroed`, engine/metal/src/sumcheck.rs:62-71.
fn planes(s: &mut Sim, share: bool) -> (usize, bool) {
    if share && context(s) {
        if let Some(r) = s.new_buffer("gate storage", 4, Cell::Uninit) {
            s.register(r);
            return (r, true);
        }
    }
    (s.alloc("gate storage", 4), false)
}

/// Rounds 0 to 3: `gpu_plane_count` (native-blake3/src/sumcheck.rs:1181-1197), the scope
/// at 1365-1378 and `first_rounds` (engine/metal/src/sumcheck.rs:198-331).
fn first_rounds(s: &mut Sim, t: usize, st: usize, share: bool) -> Outcome {
    let gpu_count = if share && context(s) && s.locate(t) && s.locate(st) { 1 + s.ch.choose(3) as usize } else { 0 };
    // The CPU's planes: disjoint from the GPU's by `split_at_mut` (1359).
    let mut ops = Vec::new();
    for i in gpu_count..4 {
        ops.push(Op::Read((t, i, i + 1)));
        ops.push(Op::Write((st, i, i + 1)));
    }
    s.spawn(ops);
    let mut outcome = Outcome::Fallback;
    if gpu_count > 0 {
        outcome = gpu_first_rounds(s, t, st, gpu_count);
    }
    s.join();
    if s.host == Host::Recover && outcome == Outcome::Abort {
        s.fallback_read((t, 0, gpu_count), "rebuild GPU prefix from trace");
        s.cpu_write((st, 0, gpu_count), "overwrite all GPU pairs");
        outcome = Outcome::Fallback;
    }
    if outcome == Outcome::Abort || outcome == Outcome::HostError {
        return outcome;
    }
    // `early_curvature` reads every plane's pairs in the next rounds.
    s.cpu_read((st, 0, 4), "early_curvature");
    outcome
}

fn gpu_first_rounds(s: &mut Sim, t: usize, st: usize, g: usize) -> Outcome {
    // sumcheck.rs:205-213. A missing pipeline is `None`, which the caller turns into
    // `panic!("the GPU accepted the trace but returned no sums")` (1384).
    if !sum_kernels(s) || !s.locate(t) || !s.locate(st) {
        return Outcome::Abort;
    }
    let lost = |s: &Sim| if s.host == Host::FailureIsError { Outcome::HostError } else { Outcome::Abort };
    let Some(bits) = s.new_buffer("bit planes", g, Cell::Uninit) else { return lost(s) };
    let Some(weights) = s.new_buffer("weights", 1, Cell::Cpu) else { return lost(s) };
    let Some(partial) = s.new_buffer("partial sums", g, Cell::Uninit) else { return lost(s) };
    let Some(out) = s.new_buffer("sums", g, Cell::Uninit) else { return lost(s) };
    let Some(params) = s.new_buffer("plane params", 1, Cell::Cpu) else { return lost(s) };
    // sumcheck.rs:275-287: with CROSSLINK_GPU_TRACE each step is waited on.
    let traced = s.ch.choose(2) == 1;
    let a = s.commit(vec![enc("transpose", vec![(t, 0, g), (params, 0, 1)], vec![(bits, 0, g)])]);
    if s.host == Host::Recover {
        if s.wait(a, &[a]) { return lost(s); }
    } else if traced {
        s.wait(a, &[]);
    }
    let b = s.commit(vec![enc("histograms", vec![(bits, 0, g), (weights, 0, 1)], vec![(st, 0, g), (partial, 0, g)])]);
    if s.host == Host::Recover {
        if s.wait(b, &[b]) { return lost(s); }
    } else if traced {
        s.wait(b, &[]);
    }
    let c = s.commit(vec![enc("reduce_sums", vec![(partial, 0, g)], vec![(out, 0, g)])]);
    // sumcheck.rs:318: only the last is waited on; no status is read.
    if s.wait(c, &[a, b, c]) {
        return lost(s);
    }
    // sumcheck.rs:326-330: the sums are copied out of the buffer's contents.
    s.cpu_read((out, 0, g), "first_rounds");
    Outcome::Gpu
}

/// Round 7: `gpu_dense_rows` (native-blake3/src/sumcheck.rs:1268-1277, used at 1437-1447)
/// over `dense_rows` (engine/metal/src/sumcheck.rs:127-170).
fn dense(s: &mut Sim, t: usize, st: usize) -> Outcome {
    let wanted = s.ch.choose(4) != 1;
    let r = if wanted { dense_rows(s, t, st) } else { Ret::None };
    let outcome = match r {
        Ret::Some => Outcome::Gpu,
        Ret::None => {
            // `dense_row_builder`: every row rebuilt from the trace.
            s.fallback_read((t, 0, 4), "the CPU row builder");
            s.cpu_write((st, 0, 4), "the CPU row builder");
            Outcome::Fallback
        }
        Ret::Error => return Outcome::HostError,
    };
    // `dense_step` folds the rows.
    s.cpu_read((st, 0, 4), "dense_step");
    outcome
}

fn dense_rows(s: &mut Sim, t: usize, st: usize) -> Ret {
    if !context(s) || !sum_kernels(s) || !s.locate(t) || !s.locate(st) {
        return Ret::None;
    }
    let Some(bits) = s.new_buffer("bit planes", 4, Cell::Uninit) else { return detected(s) };
    let Some(tables) = s.new_buffer("eq tables", 1, Cell::Cpu) else { return detected(s) };
    let Some(params) = s.new_buffer("dense params", 1, Cell::Cpu) else { return detected(s) };
    // sumcheck.rs:148-166: one command, two encoders, commit, wait, `Some(())`.
    // SumcheckIndex.dense_inj, dense_surj: the rows' words are written exactly once.
    let id = s.commit(vec![
        enc("transpose", vec![(t, 0, 4), (params, 0, 1)], vec![(bits, 0, 4)]),
        enc("dense_rows", vec![(bits, 0, 4), (tables, 0, 1)], vec![(st, 0, 4)]),
    ]);
    if s.wait(id, &[id]) {
        return detected(s);
    }
    Ret::Some
}

fn worst(a: Outcome, b: Outcome) -> Outcome {
    let rank = |o| match o {
        Outcome::Fallback => 0,
        Outcome::Gpu => 1,
        Outcome::HostError => 2,
        Outcome::Abort => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Path {
    Tree,
    Ntt,
    Transpose,
    FirstRounds,
    Dense,
    Flat,
}

pub const PATHS: [(Path, &str); 6] = [
    (Path::Tree, "tree"),
    (Path::Ntt, "ntt"),
    (Path::Transpose, "transpose"),
    (Path::FirstRounds, "first_rounds"),
    (Path::Dense, "dense"),
    (Path::Flat, "flat"),
];

fn witness(s: &mut Sim, shared: bool) -> usize {
    // engine/src/flat/mod.rs:351-358: registered before the fill writes it.
    let t = words(s, "witness stack", 4, shared);
    s.cpu_write((t, 0, 4), "the witness fill");
    t
}

/// One run of a path. Returns the outcome; violations are in the simulator.
pub fn run(s: &mut Sim, path: Path) -> Outcome {
    match path {
        Path::Tree => {
            // A CPU encode streaming blocks into the GPU hasher.
            let c = words(s, "codeword", 4, true);
            if !context(s) {
                s.cpu_write((c, 0, 4), "the CPU encode");
                drop_words(s, c);
                return Outcome::Fallback;
            }
            let Some(mut tree) = tree_new(s, 4) else {
                if s.host != Host::Recover { return Outcome::HostError; }
                s.cpu_write((c, 0, 4), "CPU encode");
                s.cpu_read((c, 0, 4), "CPU tree");
                drop_words(s, c);
                return Outcome::Fallback;
            };
            for i in (0..4).rev() {
                s.cpu_write((c, i, i + 1), "the CPU encode");
                absorb(s, &mut tree, c, i);
                s.sched();
            }
            let o = finish(s, tree, c);
            drop_words(s, c);
            o
        }
        Path::Ntt => {
            let msg = witness(s, false);
            let (c, o) = encode(s, msg, false);
            drop_words(s, c);
            drop_words(s, msg);
            o
        }
        Path::Transpose => {
            let msg = witness(s, true);
            let c = words(s, "codeword", 2, true);
            let o = match transpose(s, msg, c) {
                Ret::Some => Outcome::Gpu,
                Ret::None => {
                    s.fallback_read((msg, 0, 4), "the CPU transpose");
                    s.cpu_write((c, 0, 1), "the CPU transpose");
                    Outcome::Fallback
                }
                Ret::Error => Outcome::HostError,
            };
            if o != Outcome::HostError {
                s.cpu_read((c, 0, 1), "the encode");
            }
            drop_words(s, c);
            drop_words(s, msg);
            o
        }
        Path::FirstRounds | Path::Dense => {
            let share = s.ch.choose(4) != 1;
            let t = witness(s, share);
            let (st, shared) = planes(s, share);
            let mut o = first_rounds(s, t, st, share);
            if path == Path::Dense && o != Outcome::Abort && o != Outcome::HostError {
                o = dense(s, t, st);
            }
            if shared {
                s.release(st);
            }
            s.free(st);
            drop_words(s, t);
            o
        }
        Path::Flat => {
            // engine/src/flat/mod.rs prove_stack: witness, commit, sumcheck, opening;
            // then `verify_at` at 424 checks the proof before it is returned.
            let share = s.ch.choose(4) != 1;
            let t = witness(s, share);
            let (c, mut o) = encode(s, t, true);
            if o == Outcome::HostError {
                return o;
            }
            let (st, shared) = planes(s, share);
            o = worst(o, first_rounds(s, t, st, share));
            if o == Outcome::Abort || o == Outcome::HostError {
                return o;
            }
            o = worst(o, dense(s, t, st));
            if o == Outcome::HostError {
                return o;
            }
            // The extension commitment: a row-major message, copied into block 0.
            let fold = s.alloc("folded lanes", 1);
            s.cpu_read((c, 0, 1), "the lane fold");
            s.cpu_write((fold, 0, 1), "the lane fold");
            let (e, o2) = encode(s, fold, false);
            o = worst(o, o2);
            if shared {
                s.release(st);
            }
            s.free(st);
            drop_words(s, e);
            s.free(fold);
            drop_words(s, c);
            drop_words(s, t);
            o
        }
    }
}
