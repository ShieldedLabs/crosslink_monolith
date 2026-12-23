//! One native BLAKE3 proof over all selected signatures. No CPU trace,
//! guest proof parsing, child proofs or separate commitment per signer.
pub mod full;
mod links;
mod packing;
pub use native_blake3::engine::Workspace;

/// How much memory every proof of this process may use, against time:
///
/// - 0: everything stored, the fastest;
/// - 1: no whole level-0 codeword is kept: the leaves are hashed on the CPU
///   as the encode finishes them, half the cosets at a time, and the
///   opening rebuilds the rows it needs from the stack, a few hundred
///   megabytes at a time; the gate pairs are allocated when the sumcheck
///   starts rather than faulted in during the commitment;
/// - 2: the gate pairs are recomputed for each round that reads them and
///   the dense rows are built at 512 calls each.
///
/// Every tier produces the same proof. ARM64.md has the measurements.
static LOW_MEMORY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_low_memory(tier: u8) {
    LOW_MEMORY.store(tier, std::sync::atomic::Ordering::Relaxed);
    pcs::set_low_memory_commit(tier);
}

pub fn low_memory() -> u8 {
    LOW_MEMORY.load(std::sync::atomic::Ordering::Relaxed)
}
#[doc(hidden)]
pub use packing::wire_values;
pub mod recursion;
pub mod v5;
mod wiring;

use anyhow::{Result, ensure};
use fiat_shamir_prover::ProverState;
use lean_vm_core::{
    cpu::{StackShape, from_scalar, to_scalar},
    pcs,
};
use native_blake3::{
    Call,
    engine::{self, Reduction},
};
use pq_statement::{Batch, Seat, Statement};
use primitives::{
    field::{F64, F192 as F},
    multilinear::eq_table_serial,
};
use rayon::prelude::*;
use std::time::Instant;
use verifier::{Digest, E, Transcript};
use wiring::{CALLS, Path};

const LABEL: &[u8] = b"Crosslink BLINCS128 flat WHIR BLAKE3 v3";
// The verifier selects the rate and binds it before the first commitment.
fn check_rate(rate: usize) -> Result<()> {
    ensure!(
        (verifier::MIN_LOG_INV_RATE..=verifier::MAX_LOG_INV_RATE).contains(&rate),
        "unsupported log inverse rate"
    );
    Ok(())
}

fn domain(rate: usize) -> Digest {
    Digest(proof_hash::label(&[LABEL, &[rate as u8]].concat()))
}
const MAX_BYTES: usize = 1 << 20;
const ROSTER: usize = 52;
const HINT: usize = 80;

fn samples(t: &mut Transcript<'_>, n: usize) -> Vec<F> {
    t.samples(n).into_iter().map(from_scalar).collect()
}
fn words<const N: usize>(bytes: &[u8]) -> [u64; N] {
    std::array::from_fn(|j| u64::from_le_bytes(bytes[8 * j..8 * j + 8].try_into().unwrap()))
}

fn stack_shape(active: usize) -> StackShape {
    let block_log = (engine::call_log(active) - 4).max(10);
    let strips = 3 * active.div_ceil(1 << block_log);
    let high = strips.next_power_of_two().ilog2() as usize;
    StackShape {
        mu: block_log + 6 + high,
        n_lanes: strips << (verifier::INITIAL_FOLDING_FACTOR - high),
    }
}

struct Instance {
    key: [u64; 4],
    paths: Vec<Path>,
    seed: Digest,
}
// The same packed compression circuit serves signature and recursive
// authentication witnesses. Only their public wiring equations differ.
trait Circuit: HashLayout {
    fn prove_links(&self, ps: &mut ProverState, rows: &[[u64; 64]], scratch: &mut [u64]) -> Vec<F>;
    fn verify_links(&self, t: &mut Transcript<'_>) -> Result<(Vec<F>, F)>;
}

trait HashLayout: Sync {
    fn active(&self) -> usize;
    fn log(&self) -> usize {
        engine::call_log(self.active())
    }
    fn block_log(&self) -> usize {
        (self.log() - 4).max(10)
    }
    fn groups(&self) -> usize {
        self.active().div_ceil(1 << self.block_log())
    }
    fn high_log(&self) -> usize {
        (3 * self.groups()).next_power_of_two().ilog2() as usize
    }
    fn shape(&self) -> StackShape {
        stack_shape(self.active())
    }
    // Skip lane caching if the reduction has no field rows yet or
    // retaining more than two rows per block would cost the saving.
    fn lane_log(&self) -> Option<usize> {
        let log = self.shape().mu - verifier::INITIAL_FOLDING_FACTOR - 6;
        (log >= engine::MIN_FOLD_LOG && log + 1 >= self.block_log()).then_some(log)
    }
}

impl HashLayout for Instance {
    fn active(&self) -> usize {
        self.paths.len() * CALLS
    }
}

impl Circuit for Instance {
    fn prove_links(&self, ps: &mut ProverState, rows: &[[u64; 64]], scratch: &mut [u64]) -> Vec<F> {
        links::prove(ps, self, rows, scratch)
    }
    fn verify_links(&self, t: &mut Transcript<'_>) -> Result<(Vec<F>, F)> {
        links::verify(t, self)
    }
}

impl Instance {
    fn parse<'a>(s: &Statement, proof: &'a [u8]) -> Result<(Self, &'a [u8])> {
        ensure!(proof.len() <= MAX_BYTES, "oversized flat certificate");
        s.context.check().map_err(anyhow::Error::msg)?;
        let n = usize::from(s.context.seats);
        let count = s
            .context
            .bitmap
            .iter()
            .map(|w| w.count_ones() as usize)
            .sum::<usize>();
        let size = n * ROSTER + count * HINT;
        ensure!(
            count != 0 && proof.len() >= size,
            "invalid roster or short proof"
        );
        let (prefix, tail) = proof.split_at(size);
        let (roster, mut hints) = prefix.split_at(n * ROSTER);
        let mut rows = Vec::with_capacity(n);
        let mut paths = Vec::with_capacity(count);
        let (mut signed, mut total) = (0u64, 0u64);
        for (i, r) in roster.as_chunks::<ROSTER>().0.iter().enumerate() {
            let stake = u32::from_le_bytes(r[48..].try_into().unwrap());
            total += u64::from(stake);
            rows.push(Seat {
                key: r[..48].to_vec(),
                stake,
                signature: None,
            });
            if s.context.selected(i as u16) {
                signed += u64::from(stake);
                paths.push(Path {
                    pk: words(r),
                    finalizer: None,
                    digest: words(hints),
                    messages: std::array::from_fn(|j| words(&hints[32 + j * 16..])),
                });
                hints = &hints[HINT..];
            }
        }
        let b = Batch {
            context: s.context.clone(),
            rows,
        };
        ensure!(
            b.statement().map_err(anyhow::Error::msg)? == *s,
            "unexpected roster"
        );
        ensure!(pq_statement::quorum(signed, total), "insufficient stake");
        let mut bytes = bincode::serialize(s)?;
        bytes.extend_from_slice(prefix);
        let seed = Digest(proof_hash::hash(&proof_hash::STATEMENT, &bytes));
        Ok((
            Self {
                key: words(&s.context.vote.identity()),
                paths,
                seed,
            },
            tail,
        ))
    }
}

// Keep each signer's calls in the allocation filled by its worker.
type SignatureCalls = Vec<Vec<Call>>;

fn prepare(batch: &Batch) -> Result<(Statement, Vec<u8>, SignatureCalls)> {
    let s = batch.statement().map_err(anyhow::Error::msg)?;
    let identity = s.context.vote.identity();
    let mut prefix = Vec::new();
    for (i, row) in batch.rows.iter().enumerate() {
        ensure!(
            row.signature.is_some() == s.context.selected(i as u16),
            "wrong signer bitmap"
        );
        prefix.extend_from_slice(&row.key);
        prefix.extend(row.stake.to_le_bytes());
    }
    let signatures: Vec<_> = batch
        .rows
        .par_iter()
        .filter_map(|row| {
            row.signature
                .as_ref()
                .map(|sig| crosslink_lean::signature_calls(&row.key, identity, sig))
        })
        .collect::<Result<_>>()?;
    // The digest fixes FORS and hypertree indices. The FORS root and
    // the roots of the first two layers fix all three WOTS schedules.
    // The link equations pin each one to its actual compression output.
    for sig in &signatures {
        for (index, n) in [(3, 8), (200, 4), (318, 4), (436, 4)] {
            for &word in &sig[index][28..28 + n] {
                prefix.extend(word.to_le_bytes());
            }
        }
    }
    Ok((s, prefix, signatures))
}

// MLE of the indicator of the first n calls. The remaining rows
// of the witness are zero, including their BLAKE3 IV selector.
fn active_weight(point: &[F], n: usize) -> F {
    if n == 1 << point.len() {
        return F::ONE;
    }
    let mut v = F::ZERO;
    let mut i = 0;
    while i < point.len() {
        let x = point[i];
        v = if n >> i & 1 == 0 {
            (F::ONE + x) * v
        } else {
            F::ONE + x + x * v
        };
        i += 1;
    }
    v
}

#[cfg(test)]
fn prove(batch: &Batch) -> Result<Vec<u8>> {
    prove_at(batch, 1)
}

pub fn prove_at(batch: &Batch, rate: usize) -> Result<Vec<u8>> {
    prove_with(batch, rate, None)
}

/// Prove and verify one independent batch. Supply the same workspace to
/// reuse BLAKE3 storage across sequential jobs, or None for one-shot use.
pub fn prove_with(
    batch: &Batch,
    rate: usize,
    workspace: Option<&mut Workspace>,
) -> Result<Vec<u8>> {
    check_rate(rate)?;
    let start = Instant::now();
    let (s, proof, calls) = prepare(batch)?;
    prove_calls(s, proof, calls, start, rate, workspace)
}

const PREFAULT: bool = cfg!(all(target_arch = "x86_64", target_os = "linux"));
const ZEROED_BYTES: usize = if PREFAULT { 4 << 20 } else { 32 << 20 };

// The grouped wiring sums start at zero.
// For medium buffers, touch a word per 2 MiB region before workers fill
// multiple strips at once. On larger buffers the extra pass stops paying
// for itself. Correctness is independent of the OS page size.
fn zeroed_words(words: usize) -> Vec<F64> {
    if words < ZEROED_BYTES / size_of::<F64>() {
        return vec![F64::ZERO; words];
    }
    // Rust can collect the transparent wrappers in the same allocation.
    let mut data: Vec<_> = vec![0u64; words].into_iter().map(F64).collect();
    if PREFAULT && words <= (256 << 20) / size_of::<F64>() {
        data.par_chunks_mut((2 << 20) / size_of::<F64>())
            .for_each(|region| region[0] = F64::ZERO);
    }
    data
}

// Each element is a complete group of eight rows of a single strip.
// The stride is a multiple of 1024, including for the smallest instance.
fn witness_stack(calls: &SignatureCalls, active: usize, stride: usize) -> Result<pcs::Words> {
    witness_with(active, stride, |k| &calls[k / CALLS][k % CALLS])
}

type Tile = [[F64; 64]; 8];
const TILE_WORDS: usize = 8 * 64;

// Each invocation needs three tiles and the compression trace. Keep
// those out of the recursive iterator frames even in release-lto.
#[inline(never)]
fn fill_tile<'a>(
    i: usize,
    active: usize,
    call: &impl Fn(usize) -> &'a Call,
    [a, b, c]: [&mut [std::mem::MaybeUninit<F64>; TILE_WORDS]; 3],
) -> Result<()> {
    let first = 8 * i;
    let n = active.saturating_sub(first).min(8);
    let mut strips = if n == 0 {
        [[[0; 64]; 8]; 3]
    } else {
        // Repeat the final input only inside the SIMD operation.
        // Its unused lanes are cleared before committing.
        let inputs = core::array::from_fn(|j| {
            let k = first + j.min(n - 1);
            call(k)
        });
        engine::try_strips(inputs).ok_or_else(|| anyhow::anyhow!("invalid compression"))?
    };
    if n != 8 {
        for strip in &mut strips {
            strip[n..].fill([0; 64]);
        }
    }
    let words = primitives::cast_slice::<_, [F64; TILE_WORDS]>(&strips);
    a.write_copy_of_slice(&words[0]);
    b.write_copy_of_slice(&words[1]);
    c.write_copy_of_slice(&words[2]);
    Ok(())
}

// The stack lives in a page-aligned buffer the GPU can read without a copy.
fn witness_with<'a>(
    active: usize,
    stride: usize,
    call: impl Fn(usize) -> &'a Call + Sync,
) -> Result<pcs::Words> {
    assert!(stride.is_multiple_of(8) && active <= stride);
    let tiles = stride / 8;
    // Only the GPU's share of the first sumcheck rounds reads the stack from the GPU.
    #[cfg(target_os = "macos")]
    let shared = crosslink_metal::sumcheck::plane_share(rayon::current_num_threads()) > 0.0;
    #[cfg(not(target_os = "macos"))]
    let shared = false;
    // SAFETY: the three equal disjoint slices of tiles cover the words. Every
    // successful iteration writes one complete tile to each slice, including
    // zero padding. An error leaves the storage unread and freed.
    unsafe {
        pcs::Words::try_filled_with(3 * tiles * TILE_WORDS, shared, |words| {
            let (storage, rest) = words.as_chunks_mut::<TILE_WORDS>();
            debug_assert!(rest.is_empty());
            let bytes = storage.len() * size_of::<Tile>();
            if PREFAULT && (ZEROED_BYTES..=(256 << 20)).contains(&bytes) {
                storage
                    .par_chunks_mut((2 << 20) / size_of::<Tile>())
                    .for_each(|region| {
                        region[0][0].write(F64::ZERO);
                    });
            }
            let (a, bc) = storage.split_at_mut(tiles);
            let (b, c) = bc.split_at_mut(tiles);
            a.par_iter_mut()
                .zip_eq(b)
                .zip_eq(c)
                .enumerate()
                .try_for_each(|(i, ((a, b), c))| fill_tile(i, active, &call, [a, b, c]))
        })
    }
}

fn prove_calls(
    s: Statement,
    mut proof: Vec<u8>,
    calls: SignatureCalls,
    start: Instant,
    rate: usize,
    mut workspace: Option<&mut Workspace>,
) -> Result<Vec<u8>> {
    let (ctx, _) = Instance::parse(&s, &proof)?;
    ensure!(
        calls.len() == ctx.paths.len() && calls.iter().all(|sig| sig.len() == CALLS),
        "incorrect signature count"
    );
    if let Some(buffer) = &mut workspace {
        buffer.release_unless_fits(ctx.active());
    }
    let shape = ctx.shape();
    let stride = ctx.groups() << ctx.block_log();
    let before = (cpu_split(), start.elapsed());
    let stack = witness_stack(&calls, ctx.active(), stride)?;
    assert_eq!(stack.len(), shape.committed_len());
    drop(calls);
    let prepared = start.elapsed();
    if std::env::var_os("CROSSLINK_STAGE_RUSAGE").is_some() {
        let (c, w) = (cpu_split(), prepared);
        eprintln!(
            "stage=witness wall_s={:.4} user_s={:.4} sys_s={:.4} setup_wall_s={:.4}",
            (w - before.1).as_secs_f64(),
            c.0 - before.0.0,
            c.1 - before.0.1,
            before.1.as_secs_f64()
        );
    }
    let (committed, hashed, wired, time) = prove_stack(
        &ctx,
        domain(rate),
        ctx.seed,
        rate,
        stack,
        &mut proof,
        workspace,
        start,
    )?;
    let now = Instant::now();
    verify_at(&s, &proof, rate)?;
    eprintln!(
        "signatures={} calls={} words={} bytes={} blake3_lanes={} prep_s={:.4} commit_s={:.4} hash_s={:.4} links_s={:.4} open_s={:.4} prove_s={:.4} verify_ms={:.3}",
        ctx.paths.len(),
        ctx.active(),
        shape.committed_len(),
        proof.len(),
        proof_hash::lanes(),
        prepared.as_secs_f64(),
        (committed - prepared).as_secs_f64(),
        (hashed - committed).as_secs_f64(),
        (wired - hashed).as_secs_f64(),
        (time - wired).as_secs_f64(),
        time.as_secs_f64(),
        now.elapsed().as_secs_f64() * 1e3
    );
    Ok(proof)
}

// Diagnostic: the process's resident memory now, in bytes (macOS only; 0 elsewhere).
#[cfg(target_os = "macos")]
pub(crate) fn resident_bytes() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [u32; 2],
        system_time: [u32; 2],
        policy: i32,
        suspend_count: i32,
    }
    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(task: u32, flavor: u32, info: *mut MachTaskBasicInfo, count: *mut u32) -> i32;
    }
    const MACH_TASK_BASIC_INFO: u32 = 20;
    let mut info = MachTaskBasicInfo::default();
    let mut count = (size_of::<MachTaskBasicInfo>() / 4) as u32;
    // SAFETY: task_info fills at most `count` natural words of the struct we point it at.
    let rc = unsafe { task_info(mach_task_self(), MACH_TASK_BASIC_INFO, &mut info, &mut count) };
    if rc == 0 { info.resident_size } else { 0 }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn resident_bytes() -> u64 {
    0
}

// Diagnostic: CPU seconds (user + system) consumed by the whole process so far.
#[cfg(unix)]
pub(crate) fn cpu_split() -> (f64, f64) {
    #[repr(C)]
    struct Timeval {
        sec: i64,
        usec: i32,
    }
    #[repr(C)]
    struct Rusage {
        utime: Timeval,
        stime: Timeval,
        rest: [i64; 14],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut r = Rusage {
        utime: Timeval { sec: 0, usec: 0 },
        stime: Timeval { sec: 0, usec: 0 },
        rest: [0; 14],
    };
    // SAFETY: getrusage(RUSAGE_SELF) fills the struct we point it at.
    unsafe { getrusage(0, &mut r) };
    (
        r.utime.sec as f64 + r.utime.usec as f64 * 1e-6,
        r.stime.sec as f64 + r.stime.usec as f64 * 1e-6,
    )
}

type Timings = (
    std::time::Duration,
    std::time::Duration,
    std::time::Duration,
    std::time::Duration,
);

#[allow(clippy::too_many_arguments)]
fn prove_stack(
    ctx: &impl Circuit,
    iv: Digest,
    seed: Digest,
    rate: usize,
    stack: pcs::Words,
    proof: &mut Vec<u8>,
    workspace: Option<&mut Workspace>,
    start: Instant,
) -> Result<Timings> {
    let shape = ctx.shape();
    let stride = ctx.groups() << ctx.block_log();
    let mut ps = ProverState::new(iv.words(), seed.words());
    let trace = std::env::var_os("CROSSLINK_STAGE_RUSAGE").is_some();
    let mark = |name: &str, cpu: &mut (f64, f64), wall: &mut std::time::Duration| {
        if trace {
            let (c, w) = (cpu_split(), start.elapsed());
            eprintln!(
                "stage={name} wall_s={:.4} user_s={:.4} sys_s={:.4} threads_avg={:.2} rss_gib={:.2}",
                (w - *wall).as_secs_f64(),
                c.0 - cpu.0,
                c.1 - cpu.1,
                (c.0 - cpu.0 + c.1 - cpu.1) / (w - *wall).as_secs_f64().max(1e-9),
                resident_bytes() as f64 / (1u64 << 30) as f64
            );
            *cpu = c;
            *wall = w;
        }
    };
    let (mut cpu, mut wall) = (cpu_split(), start.elapsed());
    mark("prep", &mut cpu, &mut wall);
    // The sumcheck's gate storage is faulted in while the commitment runs.
    let mut local = Workspace::default();
    let workspace = workspace.unwrap_or(&mut local);
    workspace.set_low_memory(low_memory());
    workspace.prepare(ctx.active());
    let (commitment, ood) = if ctx.lane_log().is_some() {
        pcs::commit_with_lanes(&mut ps, &stack, shape, rate)
    } else {
        (pcs::commit(&mut ps, &stack, shape, rate), Vec::new())
    };
    let committed = start.elapsed();
    mark("commit", &mut cpu, &mut wall);
    if low_memory() >= 1 {
        allocator::release();
    }
    let strips = primitives::cast_slice::<_, [u64; 64]>(&stack[..]);
    let row_log = ctx.lane_log().unwrap_or_else(|| ctx.block_log());
    let (r, reductions) =
        workspace.reduce_strips_at(strips, ctx.active(), ctx.block_log(), row_log, |msg| {
            ps.add_scalars(msg);
            ps.sample()
        })?;
    let opening = super::gkr::prove_scaled(
        &mut ps,
        &r,
        &reductions.folded,
        active_weight(&r.point, ctx.active()),
    );
    let (ring, lanes) = packing::prove(&mut ps, ctx, &opening, &reductions);
    drop(reductions);
    let hashed = start.elapsed();
    mark("hash", &mut cpu, &mut wall);
    if low_memory() >= 1 {
        allocator::release();
    }
    let rows = &strips[..stride];
    let point = ctx.prove_links(&mut ps, rows, workspace.scratch_words());
    if low_memory() >= 1 {
        workspace.release_unless_fits(0);
    }
    drop(local);
    let (claims, wires) = packing::points(&mut ps, ctx, strips, &point);
    let evaluations = lanes.map(|ring| {
        let mut points = vec![wires; claims.len()];
        points.push(ood);
        pcs::LaneEvaluations { points, ring }
    });
    let wired = start.elapsed();
    mark("links", &mut cpu, &mut wall);
    pcs::open_with_lanes(&mut ps, commitment, stack, &claims, &ring, evaluations);
    proof.extend(ps.into_proof());
    let time = start.elapsed();
    mark("open", &mut cpu, &mut wall);
    // A process proving several times keeps what it freed, for speed; asked for
    // less memory, it gives the freed pages back now (and the gate storage above).
    if low_memory() >= 1 {
        allocator::release();
    }
    Ok((committed, hashed, wired, time))
}

// The same reduction drives standalone verification and the public part
// of each recursive child. Never accept this intermediate claim by itself.
struct Opening<'a, W> {
    transcript: Transcript<'a>,
    shape: StackShape,
    root: Digest,
    target: verifier::E,
    basis: W,
}

// The ring-switch target has exponent zero. Give the block claims
// consecutive powers starting at one, followed by the OOD claim.
fn batch_claims(
    a: verifier::E,
    ring: verifier::E,
    values: impl DoubleEndedIterator<Item = verifier::E>,
) -> verifier::E {
    ring + values.rev().fold(verifier::E::ZERO, |s, x| a * (s + x))
}

fn reduce<'a>(
    s: &Statement,
    proof: &'a [u8],
    rate: usize,
) -> Result<Opening<'a, impl Fn(&[verifier::E]) -> verifier::E + use<>>> {
    let (ctx, tail) = Instance::parse(s, proof)?;
    reduce_stack(&ctx, tail, domain(rate), ctx.seed)
}

fn batch_slice<T>(a: E, ring: E, values: &[T], read: impl Fn(&T) -> E) -> E {
    let mut remaining = values.len();
    let mut sum = E::ZERO;
    while remaining != 0 {
        remaining -= 1;
        sum = a * (sum + read(&values[remaining]));
    }
    ring + sum
}

fn claim_eq(left: &[E], right: &[E]) -> E {
    assert_eq!(left.len(), right.len());
    let mut result = E::ONE;
    let mut i = 0;
    while i < left.len() {
        result *= E::ONE + left[i] + right[i];
        i += 1;
    }
    result
}

fn read_sumcheck(t: &mut Transcript<'_>, log: usize) -> Result<Reduction> {
    let rho = from_scalar(t.sample());
    let mut selector = Vec::with_capacity(log);
    while selector.len() < log {
        selector.push(from_scalar(t.sample()));
    }
    let mut reduction = Reduction::new(rho, selector);
    let mut remaining = log;
    while remaining != 0 {
        let coefficients = [
            from_scalar(t.next_scalar()?),
            from_scalar(t.next_scalar()?),
            from_scalar(t.next_scalar()?),
        ];
        reduction.round(coefficients, from_scalar(t.sample()))?;
        remaining -= 1;
    }
    Ok(reduction)
}

fn reduce_stack<'a, C: Circuit>(
    ctx: &C,
    tail: &'a [u8],
    iv: Digest,
    seed: Digest,
) -> Result<Opening<'a, impl Fn(&[verifier::E]) -> verifier::E + use<C>>> {
    let shape = ctx.shape();
    let mut t = Transcript::new(tail, iv, seed, true);
    let root = t.next_digest()?;
    let z = t.samples(shape.mu);
    let ood = t.next_scalar()?;
    let r = read_sumcheck(&mut t, ctx.log())?;
    let opening = super::gkr::verify_scaled(&mut t, &r, active_weight(&r.point, ctx.active()))?;
    let (point, slices) = packing::verify(&mut t, ctx, &opening)?;
    let (link_point, value) = ctx.verify_links(&mut t)?;
    let mut claims = packing::verify_points(&mut t, ctx, &link_point, value)?;
    claims.push((z, ood));
    let (target, weight) = verifier::ring_switch(point, &slices, &mut t);
    let a = t.sample();
    let target = batch_slice(a, target, &claims, |c| c.1);
    let basis = move |x: &[verifier::E]| {
        batch_slice(a, weight(x), &claims, |(p, _)| claim_eq(p, x))
    };
    Ok(Opening {
        transcript: t,
        shape,
        root,
        target,
        basis,
    })
}

#[cfg(test)]
fn verify(s: &Statement, proof: &[u8]) -> Result<()> {
    verify_at(s, proof, 1)
}

pub fn verify_at(s: &Statement, proof: &[u8], rate: usize) -> Result<()> {
    check_rate(rate)?;
    verify_opening(reduce(s, proof, rate)?, rate)
}

fn verify_opening(
    opening: Opening<'_, impl Fn(&[verifier::E]) -> verifier::E>,
    rate: usize,
) -> Result<()> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = opening;
    verifier::verify_whir(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        rate,
        target,
        root,
        &basis,
    )?;
    transcript.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> Batch {
        crate::select_test_guest();
        bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch")).unwrap()
    }

    #[test]
    fn wiring_buffers_start_zeroed() {
        for n in [1, 32, 48] {
            let active = n * CALLS;
            let words = stack_shape(active).committed_len();
            let mut stack = zeroed_words(words);
            assert_eq!(stack.len(), words);
            let strips = primitives::cast_slice_mut::<_, [u64; 64]>(&mut stack);
            let stride = strips.len() / 3;
            for strip in strips.chunks_exact_mut(stride) {
                assert!(strip.iter().all(|row| *row == [0; 64]));
                strip[active - 1].fill(u64::MAX);
                assert_eq!(strip[active], [0; 64]);
            }
        }
    }

    #[test]
    fn witness_stack_matches_scalar_rows_for_every_padding_length() -> Result<()> {
        let (_, _, calls) = prepare(&pair())?;
        let calls: Vec<_> = calls.into_iter().cycle().take(8).collect();
        // Each signer adds 561 rows, so the eight sizes cover every tail
        // length, including groups that cross from one signer to another.
        for count in 1..=8 {
            let active = count * CALLS;
            let stride = stack_shape(active).committed_len() / 192;
            let stack = witness_stack(&calls, active, stride)?;
            let strips = primitives::cast_slice::<_, [u64; 64]>(&stack[..]);
            assert_eq!(strips.len(), 3 * stride);
            for (i, call) in calls.iter().flatten().take(active).enumerate() {
                let row = engine::try_witness(call).unwrap();
                for strip in 0..3 {
                    assert_eq!(strips[strip * stride + i], row[64 * strip..][..64]);
                }
            }
            for strip in strips.chunks_exact(stride) {
                assert!(strip[active..].iter().all(|r| *r == [0; 64]));
            }
        }
        Ok(())
    }

    #[test]
    fn invalid_compression_aborts_stack_construction() -> Result<()> {
        let (_, _, mut calls) = prepare(&pair())?;
        let active = calls.len() * CALLS;
        let stride = stack_shape(active).committed_len() / 192;
        for i in [0, 7, CALLS - 1, active - 1] {
            calls[i / CALLS][i % CALLS][35] ^= 1;
            assert!(witness_stack(&calls, active, stride).is_err());
            calls[i / CALLS][i % CALLS][35] ^= 1;
        }
        witness_stack(&calls, active, stride)?;
        Ok(())
    }

    #[test]
    fn binds_statement_paths_and_opening() -> Result<()> {
        let mut b = pair();
        let s = b.statement().unwrap();
        let proof = prove(&b)?;
        verify(&s, &proof)?;
        let changes: &[fn(&mut Statement)] = &[
            |s| s.context.vote.height += 1,
            |s| s.context.vote.round ^= 1,
            |s| s.roster[0] ^= 1,
            |s| s.context.seats = 3,
            |s| s.context.bitmap[0] ^= 1,
        ];
        for change in changes {
            let mut altered = s.clone();
            change(&mut altered);
            assert!(verify(&altered, &proof).is_err());
        }
        let hints = 2 * ROSTER;
        let body = hints + 2 * HINT;
        for i in [
            0,
            48,
            hints,
            hints + 32,
            hints + 48,
            hints + 64,
            body,
            body + 56,
            body + 2000,
            proof.len() / 2,
            proof.len() - 1,
        ] {
            let mut altered = proof.clone();
            altered[i] ^= 1;
            assert!(verify(&s, &altered).is_err());
        }
        let mut altered = proof.clone();
        altered.push(0);
        assert!(verify(&s, &altered).is_err());
        for n in [0, hints, body, proof.len() - 1] {
            assert!(verify(&s, &proof[..n]).is_err());
        }
        b.rows[1].signature.as_mut().unwrap()[47] ^= 1;
        assert!(prove(&b).is_err());
        Ok(())
    }

    #[test]
    fn selected_votes_and_strict_quorum() -> Result<()> {
        let mut b = pair();
        b.rows[0].stake = 5;
        b.rows[1].stake = 1;
        b.rows[1].signature = None;
        let mut extra = b.rows[1].clone();
        extra.key[0] ^= 1;
        b.rows.push(extra);
        b.context.seats = 3;
        b.context.bitmap[0] = 1;
        let s = b.statement().unwrap();
        let proof = prove(&b)?;
        verify(&s, &proof)?;
        let mut other = s.clone();
        other.context.bitmap[0] = 2;
        assert!(verify(&other, &proof).is_err());
        b.rows[0].stake = 4;
        let (st, header, _) = prepare(&b)?;
        assert!(
            Instance::parse(&st, &header)
                .err()
                .unwrap()
                .to_string()
                .contains("insufficient stake")
        );
        assert!(prove(&b).is_err());
        b.rows[0].stake = 6;
        b.rows[2].key = b.rows[1].key.clone();
        assert!(prove(&b).is_err());
        Ok(())
    }

    #[test]
    fn valid_hashes_must_match_signature_wiring() -> Result<()> {
        let b = pair();
        let (s, prefix, calls) = prepare(&b)?;
        // Change only the committed trace after valid witness generation.
        // Each compression is still correct, but the ordered calls are not.
        for (i, j) in [(0, CALLS), (6, 7), (201, 202), (CALLS - 1, 2 * CALLS - 1)] {
            let mut altered = calls.clone();
            let tmp = altered[i / CALLS][i % CALLS];
            altered[i / CALLS][i % CALLS] = altered[j / CALLS][j % CALLS];
            altered[j / CALLS][j % CALLS] = tmp;
            let err = prove_calls(s.clone(), prefix.clone(), altered, Instant::now(), 1, None)
                .unwrap_err();
            assert!(err.to_string().contains("packed wiring failed"), "{err}");
        }
        Ok(())
    }

    #[test]
    fn full_certificate_uses_original_statement() -> Result<()> {
        let mut s: Statement = bincode::deserialize(include_bytes!(
            "../../../lean/tests/vectors/packed-1024.public"
        ))?;
        let proof = include_bytes!("../../tests/vectors/flat-1024.proof");
        assert_eq!(s.context.bitmap, [u32::MAX; 32]);
        verify(&s, proof)?;
        s.context.bitmap[31] ^= 1 << 31;
        assert!(verify(&s, proof).is_err());
        Ok(())
    }

    #[test]
    fn active_selector_matches_dense_evaluation() {
        // Include the empty point, every prefix up through 2,048 calls,
        // and points on the Boolean cube where a coordinate is zero or one.
        for log in 0..=11 {
            for point in [
                vec![F::ZERO; log],
                vec![F::ONE; log],
                (0..log as u64).map(|i| F::new(i % 2, 0, 0)).collect(),
                (0..log as u64)
                    .map(|i| F::new(3 * i + 1, 9 * i, 7))
                    .collect(),
            ] {
                let mut sum = F::ZERO;
                for (n, v) in eq_table_serial(&point).into_iter().enumerate() {
                    assert_eq!(active_weight(&point, n), sum, "log={log}, n={n}");
                    sum += v;
                }
                assert_eq!(active_weight(&point, 1 << log), sum);
            }
        }
    }
}

#[cfg(test)]
mod roster_agreement {
    use super::*;
    use pq_statement::{Context, PRECOMMIT, Vote};

    /// The Lean predicate starts from decoded inputs. Exercise the production
    /// byte parser with those inputs, including malformed headers and rows.
    /// The hints are synthetic, so this checks admission, not signatures.
    #[test]
    fn flat_roster_agrees_with_lean() -> Result<()> {
        let mut covered = [false; 2];
        for line in include_str!("../../../formal/flat.tsv").lines() {
            let fields: Vec<_> = line.split('\t').collect();
            let [
                name,
                n,
                height,
                precommit,
                duplicate,
                base,
                special,
                weight,
                words,
                count,
                signed,
                total,
                expected,
            ] = fields.as_slice()
            else {
                panic!("bad Lean vector {line}");
            };
            let words = words
                .split(',')
                .map(str::parse)
                .collect::<Result<Vec<u32>, _>>()?;
            let context = Context {
                seats: n.parse()?,
                vote: Vote {
                    namespace: [9; 32],
                    tfc_hash: [42; 32],
                    height: height.parse()?,
                    round: if precommit.parse()? { PRECOMMIT | 2 } else { 2 },
                },
                bitmap: words.try_into().expect("32 words"),
            };
            let duplicate = duplicate.parse::<u16>()?;
            let special = special.parse::<u16>()?;
            let expected = expected.parse::<bool>()?;
            let count = count.parse::<usize>()?;
            let mut rows = Vec::new();
            let mut prefix = Vec::new();
            let mut selected = Vec::new();
            let mut sums = (0u64, 0u64);
            for i in 0..context.seats {
                let mut key = vec![0; 48];
                let id = if i == duplicate { 0 } else { i };
                key[..2].copy_from_slice(&id.to_le_bytes());
                let stake: u32 = if i == special { weight } else { base }.parse()?;
                prefix.extend_from_slice(&key);
                prefix.extend(stake.to_le_bytes());
                sums.1 += u64::from(stake);
                if context.selected(i) {
                    sums.0 += u64::from(stake);
                    selected.push(u64::from(id));
                }
                rows.push(Seat {
                    key,
                    stake,
                    signature: None,
                });
            }
            assert_eq!(sums, (signed.parse()?, total.parse()?), "{line}");
            let ones: u32 = context.bitmap.iter().map(|w| w.count_ones()).sum();
            assert_eq!(count, ones as usize, "{line}");
            for i in 0..count {
                prefix.extend((i as u64).to_le_bytes());
                prefix.resize(prefix.len() + HINT - 8, 0);
            }

            let batch = Batch { context, rows };
            // Invalid rosters have no legitimate root. Demand rejection on
            // their specific admission error, never a dummy root mismatch.
            let admission = batch.statement();
            let statement = admission.clone().unwrap_or_else(|_| Statement {
                context: batch.context.clone(),
                roster: [0; 32],
            });
            let parsed = Instance::parse(&statement, &prefix);
            assert_eq!(parsed.is_ok(), expected, "{line}");
            covered[usize::from(expected)] = true;
            if let Err(reason) = admission {
                assert_eq!(parsed.err().unwrap().to_string(), reason, "{name}");
            } else if let Ok((instance, tail)) = parsed {
                assert!(tail.is_empty());
                assert_eq!(instance.paths.len(), count, "{line}");
                assert_eq!(selected.len(), count, "{line}");
                for (j, (path, key)) in instance.paths.iter().zip(selected).enumerate() {
                    assert_eq!(path.pk[0], key, "{line}");
                    assert_eq!(path.digest[0], j as u64, "{line}");
                }
                assert!(Instance::parse(&statement, &prefix[..prefix.len() - 1]).is_err());
                let mut changed = statement;
                changed.roster[0] ^= 1;
                assert!(Instance::parse(&changed, &prefix).is_err());
            }
        }
        assert_eq!(covered, [true, true]);
        Ok(())
    }
}
