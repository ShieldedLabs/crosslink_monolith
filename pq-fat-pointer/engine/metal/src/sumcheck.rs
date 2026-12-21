//! The first four rounds of the BLAKE3 call sumcheck on the GPU.
//!
//! See `sumcheck.metal`. The CPU hands over the committed trace (already a
//! registered buffer), the gate weights and a shared buffer for the gate
//! pairs, and receives per plane the 260 sums `native-blake3` folds into its
//! first four round messages: for each of the four key words, the sum of
//! the weights of the gates with bit b of that word set, and the four
//! sums of the 16-bucket tail.

use crate::gpu::{Context, SumcheckPipelines, context};
use metal::*;

/// Witness coordinates of one call, and gates with products, as in `native-blake3`.
pub const USED_BITS: usize = 36 * 32 + 336 * 32;
pub const CARRY_BITS: usize = 336 * 32;
/// Sums per plane: 4 key words of 64 bits and the 4 tail bits.
pub const SUMS: usize = 4 * 64 + 4;
/// Key bits per plane, padded to whole lanes: four words and the tail.
const KEY_BITS: usize = 4 * 64 + 8;

/// The share of planes the GPU takes in the first rounds, given the threads the
/// CPU has for the rest. `CROSSLINK_GPU_PLANES`, a fraction, overrides it.
///
/// At the machine's full thread count the GPU kernel is slower than the CPU's
/// matrix unit (GPU.md), but it is a second engine, and with few threads its
/// planes are nearly free. Measured on an M4 Max at 1,024 signatures (ARM64.md,
/// "Fewer threads"), every proof checked against the reference: 0.7 is best up
/// to two threads, 0.5 at four, and from eight threads no share gains.
pub fn plane_share(threads: usize) -> f64 {
    if let Some(share) = std::env::var("CROSSLINK_GPU_PLANES")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
    {
        return share.clamp(0.0, 1.0);
    }
    match threads {
        0..=2 => 0.7,
        3..=4 => 0.5,
        _ => 0.0,
    }
}

/// GPU-shared memory the CPU reads and writes as words.
pub struct SharedBuffer {
    buffer: Buffer,
    words: usize,
}

// SAFETY: a shared Metal buffer is plain memory; see the context's impls.
unsafe impl Send for SharedBuffer {}
unsafe impl Sync for SharedBuffer {}

impl Drop for SharedBuffer {
    fn drop(&mut self) {
        crate::release(self.buffer.contents().cast());
    }
}

impl SharedBuffer {
    /// `words` zeroed 64-bit words, or None without a GPU. The buffer is registered, so
    /// slices of it can be handed to the kernels.
    pub fn zeroed(words: usize) -> Option<Self> {
        let ctx = context()?;
        let buffer = ctx
            .device
            .new_buffer((words * 8).max(8) as u64, MTLResourceOptions::StorageModeShared);
        // Callers overwrite every word they read; no fill.
        let out = Self { buffer, words };
        ctx.register_buffer(out.buffer.clone(), out.buffer.contents().cast(), words * 8);
        Some(out)
    }

    pub fn len(&self) -> usize {
        self.words
    }

    pub fn is_empty(&self) -> bool {
        self.words == 0
    }

    pub fn as_slice(&self) -> &[u64] {
        // SAFETY: the buffer holds `words` initialized words for its lifetime.
        unsafe { std::slice::from_raw_parts(self.buffer.contents().cast::<u64>(), self.words) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u64] {
        // SAFETY: as above, and `&mut self` is the only access.
        unsafe { std::slice::from_raw_parts_mut(self.buffer.contents().cast::<u64>(), self.words) }
    }
}

#[repr(C)]
struct PlaneParams {
    planes: u32,
    active: u32,
    stride: u32,
    pass: u32,
    write_pairs: u32,
}

/// Whether a GPU can run the first rounds on this trace: it and the pairs are registered.
pub fn first_rounds_available(strips: &[u64], pairs: &[[u64; 2]]) -> bool {
    // The experiment is opt-in, so here Metal may start.
    let Some(ctx) = context() else { return false };
    let trace = ctx.locate(bytes(strips)).is_some();
    let shared = ctx.locate(bytes(pairs.as_flattened())).is_some();
    if std::env::var_os("CROSSLINK_GPU_TRACE").is_some() {
        eprintln!("gpu first rounds: trace registered={trace}, pairs registered={shared}");
    }
    trace && shared
}

fn bytes(words: &[u64]) -> &[u8] {
    // SAFETY: a word slice is plain bytes of eight times the length.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 8) }
}

/// The first four rounds' sums for every plane of the trace.
///
/// `strips` is the committed trace as rows of 64 words, three strips of `stride` rows, in
/// memory registered with the GPU; `active` calls are live. `weights` holds the 192-bit
/// gate weight of each of the [`CARRY_BITS`] gates as three little-endian words. The gate
/// pairs of every plane are written to `pairs`, [`CARRY_BITS`] pairs per plane, which must
/// also lie in registered memory, such as a [`SharedBuffer`]. Returns None without a GPU
/// or when either slice is not registered.
pub fn first_rounds(
    strips: &[u64],
    stride: usize,
    active: usize,
    weights: &[[u64; 3]],
    pairs: &mut [[u64; 2]],
) -> Option<Vec<[[u64; 3]; SUMS]>> {
    let ctx = context()?;
    let kernels = ctx.sumcheck()?;
    assert_eq!(weights.len(), CARRY_BITS, "one weight per gate");
    assert!(strips.len() >= 3 * stride * 64, "three strips of rows");
    let planes = active.div_ceil(64);
    assert!(planes * 64 <= stride, "the planes fit the strips");
    assert!(pairs.len() >= planes * CARRY_BITS, "pairs for every plane");
    let (trace, trace_offset) = ctx.locate(bytes(strips))?;
    let (pair_buffer, pair_offset) = ctx.locate(bytes(pairs.as_flattened()))?;
    let trace_param = TraceParams {
        ctx,
        kernels,
        trace,
        trace_offset,
        pair_buffer,
        pair_offset,
        planes,
        active,
        stride,
    };
    Some(trace_param.run(weights))
}

struct TraceParams {
    ctx: &'static Context,
    kernels: &'static SumcheckPipelines,
    trace: Buffer,
    trace_offset: usize,
    pair_buffer: Buffer,
    pair_offset: usize,
    planes: usize,
    active: usize,
    stride: usize,
}

impl TraceParams {
    fn run(&self, weights: &[[u64; 3]]) -> Vec<[[u64; 3]; SUMS]> {
        let ctx = self.ctx;
        let trace = std::env::var_os("CROSSLINK_GPU_TRACE").is_some();
        let t0 = std::time::Instant::now();
        let bits = ctx.device.new_buffer(
            (self.planes * USED_BITS * 8) as u64,
            MTLResourceOptions::StorageModePrivate,
        );
        let weight_buffer = ctx.device.new_buffer_with_data(
            weights.as_ptr().cast(),
            (weights.len() * 24) as u64,
            MTLResourceOptions::StorageModeShared,
        );
        let partial = ctx.device.new_buffer(
            (self.planes * 4 * KEY_BITS * 24) as u64,
            MTLResourceOptions::StorageModePrivate,
        );
        let out = ctx.device.new_buffer(
            (self.planes * SUMS * 24) as u64,
            MTLResourceOptions::StorageModeShared,
        );
        let p = PlaneParams {
            planes: self.planes as u32,
            active: self.active as u32,
            stride: self.stride as u32,
            pass: 0,
            write_pairs: 1,
        };
        let params = ctx.device.new_buffer_with_data(
            (&p as *const PlaneParams).cast(),
            size_of::<PlaneParams>() as u64,
            MTLResourceOptions::StorageModeShared,
        );
        // In trace mode each dispatch is timed on its own.
        let step = |name: &str, encode: &dyn Fn(&ComputeCommandEncoderRef)| {
            let t = std::time::Instant::now();
            let command = ctx.queue.new_command_buffer();
            let encoder = command.new_compute_command_encoder();
            encode(encoder);
            encoder.end_encoding();
            command.commit();
            if trace {
                command.wait_until_completed();
                eprintln!("gpu   {name}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
            }
            command.to_owned()
        };
        step("transpose", &|encoder| {
            encoder.set_compute_pipeline_state(&self.kernels.transpose);
            encoder.set_buffer(0, Some(&self.trace), self.trace_offset as u64);
            encoder.set_buffer(1, Some(&bits), 0);
            encoder.set_buffer(2, Some(&params), 0);
            encoder.dispatch_thread_groups(
                MTLSize::new(self.planes as u64, 1, 1),
                MTLSize::new(64, 1, 1),
            );
        });
        step("sums", &|encoder| {
            encoder.set_compute_pipeline_state(&self.kernels.histograms);
            encoder.set_buffer(0, Some(&bits), 0);
            encoder.set_buffer(1, Some(&weight_buffer), 0);
            encoder.set_buffer(2, Some(&self.pair_buffer), self.pair_offset as u64);
            encoder.set_buffer(3, Some(&partial), 0);
            encoder.set_buffer(4, Some(&params), 0);
            encoder.dispatch_thread_groups(
                MTLSize::new(self.planes as u64, 1, 1),
                MTLSize::new(128, 1, 1),
            );
        });
        let last = step("reduce", &|encoder| {
            encoder.set_compute_pipeline_state(&self.kernels.reduce);
            encoder.set_buffer(0, Some(&partial), 0);
            encoder.set_buffer(1, Some(&out), 0);
            encoder.set_buffer(2, Some(&params), 0);
            let total = (self.planes * SUMS * 6) as u64;
            encoder.dispatch_threads(MTLSize::new(total, 1, 1), MTLSize::new(256, 1, 1));
        });
        last.wait_until_completed();
        if trace {
            eprintln!(
                "gpu first rounds: {} planes in {:.2} ms",
                self.planes,
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
        // SAFETY: the dispatches wrote every sum of every plane.
        let sums = unsafe {
            std::slice::from_raw_parts(out.contents().cast::<[[u64; 3]; SUMS]>(), self.planes)
        };
        sums.to_vec()
    }
}
