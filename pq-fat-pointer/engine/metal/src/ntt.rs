//! The additive NTT's layers on the GPU: see `ntt.metal`.
//!
//! [`encode_in_place`] replicates block 0 of a row-major buffer into the other `2^start`
//! blocks and runs layers `start..log_d` in passes of up to three layers, in place, in
//! memory registered with the GPU. The result is the codeword `encode_interleaved_in_place`
//! in `pcs/src/ntt` leaves, word for word; [`reference`] is a scalar statement of it.

use crate::gpu::{Context, NttPipelines, context};
use metal::*;

#[repr(C)]
struct NttParams {
    log_d: u32,
    layer: u32,
    layers: u32,
    num_ntts: u32,
    l: u32,
    tgs_per_block: u32,
    tg_threads: u32,
}

const TG_THREADS: usize = 256;

/// Pool sizes up to which the GPU encode is on by default.
const DEFAULT_THREADS: usize = 4;

/// Whether an encode goes to the GPU: `CROSSLINK_GPU_NTT=1` or `=0` decides; otherwise
/// pools of up to [`DEFAULT_THREADS`] threads do. Measured on an M4 Max at 1,024
/// signatures (ARM64.md, "Fewer threads"): the GPU's 160 ms for the base encode is a
/// tenth of one thread's, a tenth off the proof at four threads, a tie at eight and a
/// tenth more at sixteen, where the CPU's encode streams into the hasher as it goes.
pub fn wanted(threads: usize) -> bool {
    match std::env::var("CROSSLINK_GPU_NTT").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => threads <= DEFAULT_THREADS,
    }
}

fn bytes(words: &[u64]) -> &[u8] {
    // SAFETY: u64 words are plain bytes, and the slice stays borrowed.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
}

/// The number of eval words a table of `log_d` layers holds: rows of `log_d`, `log_d - 1`, ..., 1 values.
pub fn evals_len(log_d: usize) -> usize {
    log_d * (log_d + 1) / 2
}

/// Encode `data`, `2^log_d` rows of `num_ntts` words whose first `2^(log_d - start)` rows hold
/// the message, in place. On None the GPU may have overwritten even block zero.
/// Restore the message before a CPU retry. `evals` is the twiddle table's rows end to end ([`reference::evals`]).
pub fn encode_in_place(data: &mut [u64], num_ntts: usize, log_d: usize, start: usize, evals: &[u64]) -> Option<()> {
    assert_eq!(data.len(), num_ntts << log_d, "whole rows");
    assert!(start <= log_d && log_d <= 32, "layers {start}..{log_d}");
    assert_eq!(evals.len(), evals_len(log_d), "one eval table row per layer");
    let ctx = context()?;
    let kernels = ctx.ntt()?;
    let (buffer, offset) = ctx.locate(bytes(data))?;
    let trace = std::env::var_os("CROSSLINK_GPU_TRACE").is_some();
    let t0 = std::time::Instant::now();
    let evals_buffer = unsafe { crate::checked::copy(&ctx.device,
        evals.as_ptr().cast(),
        (evals.len() * 8) as u64,
        MTLResourceOptions::StorageModeShared,
    ) }?;
    let command = ctx.queue.new_command_buffer();
    if start > 0 {
        let block_bytes = ((num_ntts << (log_d - start)) * 8) as u64;
        let blit = command.new_blit_command_encoder();
        for b in 1..1usize << start {
            blit.copy_from_buffer(&buffer, offset as u64, &buffer, offset as u64 + b as u64 * block_bytes, block_bytes);
        }
        blit.end_encoding();
    }
    let mut params = Vec::new();
    let mut layer = start;
    while layer < log_d {
        let layers = (log_d - layer).min(3);
        let s = 1usize << (log_d - layer - layers);
        let items = s * num_ntts;
        let tg_threads = items.min(TG_THREADS);
        let tgs_per_block = items.div_ceil(tg_threads);
        let p = NttParams {
            log_d: log_d as u32,
            layer: layer as u32,
            layers: layers as u32,
            num_ntts: num_ntts as u32,
            l: log_d as u32,
            tgs_per_block: tgs_per_block as u32,
            tg_threads: tg_threads as u32,
        };
        let param = unsafe { crate::checked::copy(&ctx.device,
            (&p as *const NttParams).cast(),
            size_of::<NttParams>() as u64,
            MTLResourceOptions::StorageModeShared,
        ) }?;
        let encoder = command.new_compute_command_encoder();
        encoder.set_compute_pipeline_state(&kernels.pass[layers - 1]);
        encoder.set_buffer(0, Some(&buffer), offset as u64);
        encoder.set_buffer(1, Some(&evals_buffer), 0);
        encoder.set_buffer(2, Some(&param), 0);
        encoder.dispatch_thread_groups(
            MTLSize::new((tgs_per_block << layer) as u64, 1, 1),
            MTLSize::new(tg_threads as u64, 1, 1),
        );
        encoder.end_encoding();
        params.push(param);
        layer += layers;
    }
    command.commit();
    crate::checked::completed(command)?;
    drop(params);
    if trace {
        eprintln!(
            "gpu ntt: 2^{log_d} rows of {num_ntts} words, layers {start}..{log_d} in {:.2} ms",
            t0.elapsed().as_secs_f64() * 1e3
        );
    }
    Some(())
}

#[repr(C)]
struct TransposeParams {
    rows: u32,
    row_words: u32,
    pad: u32,
}

/// Write the lane-major message (`n_lanes` blocks of `2^log_rows` words) as `2^log_rows`
/// rows of `row_words` words into `out`, lane `t` of a row being block `row_words - 1 - t`
/// and the first `row_words - n_lanes` lanes zero, as `transpose_lane_major` in
/// `pcs/src/ntt/stage.rs` does. None without a GPU, when either slice is not registered,
/// on oversized rows or on failure. On None discard all of `out`.
pub fn transpose_lane_major(msg: &[u64], out: &mut [u64], n_lanes: usize, row_words: usize, log_rows: usize) -> Option<()> {
    let rows = 1usize << log_rows;
    assert!(0 < n_lanes && n_lanes <= row_words, "a row holds its lanes");
    assert_eq!(msg.len(), n_lanes * rows, "the message is n_lanes lane blocks");
    assert_eq!(out.len(), row_words * rows, "whole rows");
    if row_words > 128 || rows % 32 != 0 {
        return None;
    }
    let ctx = context()?;
    let kernels = ctx.ntt()?;
    let (src, src_offset) = ctx.locate(bytes(msg))?;
    let (dst, dst_offset) = ctx.locate(bytes(out))?;
    let t0 = std::time::Instant::now();
    let p = TransposeParams {
        rows: rows as u32,
        row_words: row_words as u32,
        pad: (row_words - n_lanes) as u32,
    };
    let params = unsafe { crate::checked::copy(&ctx.device,
        (&p as *const TransposeParams).cast(),
        size_of::<TransposeParams>() as u64,
        MTLResourceOptions::StorageModeShared,
    ) }?;
    let command = ctx.queue.new_command_buffer();
    let encoder = command.new_compute_command_encoder();
    encoder.set_compute_pipeline_state(&kernels.transpose);
    encoder.set_buffer(0, Some(&src), src_offset as u64);
    encoder.set_buffer(1, Some(&dst), dst_offset as u64);
    encoder.set_buffer(2, Some(&params), 0);
    encoder.dispatch_thread_groups(MTLSize::new((rows / 32) as u64, 1, 1), MTLSize::new(256, 1, 1));
    encoder.end_encoding();
    command.commit();
    crate::checked::completed(command)?;
    if std::env::var_os("CROSSLINK_GPU_TRACE").is_some() {
        eprintln!("gpu transpose: {n_lanes} lanes of 2^{log_rows} words in {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);
    }
    Some(())
}

impl Context {
    /// The NTT kernels, built on first use.
    pub(crate) fn ntt(&self) -> Option<&NttPipelines> {
        self.ntt
            .get_or_init(|| {
                let pass = |name| crate::gpu::pipeline(&self.device, &self.library, name);
                Some(NttPipelines {
                    pass: [pass("ntt_pass1")?, pass("ntt_pass2")?, pass("ntt_pass3")?],
                    transpose: pass("ntt_transpose")?,
                })
            })
            .as_ref()
    }
}

/// A scalar statement of the transform: GF(2^64) arithmetic, the eval table of
/// `generate_evals_from_subspace` for the standard basis, and the layer sweeps.
pub mod reference {
    const POLY: u64 = 0x1B;

    /// The product in GF(2^64) modulo x^64 + x^4 + x^3 + x + 1.
    pub fn mul(mut a: u64, b: u64) -> u64 {
        let mut r = 0;
        for i in 0..64 {
            if (b >> i) & 1 == 1 {
                r ^= a;
            }
            a = (a << 1) ^ if a >> 63 == 1 { POLY } else { 0 };
        }
        r
    }

    /// a^(2^64 - 2), the inverse of a nonzero element.
    pub fn inv(a: u64) -> u64 {
        let mut result = 1u64;
        let mut base = a;
        let mut e: u64 = u64::MAX - 1;
        while e > 0 {
            if e & 1 == 1 {
                result = mul(result, base);
            }
            base = mul(base, base);
            e >>= 1;
        }
        result
    }

    /// The rows of normalized subspace polynomial values at the standard basis
    /// `1, x, ..., x^(l-1)`, end to end, as `AdditiveNttF64::standard(l)` holds them.
    pub fn evals(l: usize) -> Vec<u64> {
        let basis: Vec<u64> = (0..l).map(|i| 1u64 << i).collect();
        let mut evals = Vec::with_capacity(l * (l + 1) / 2);
        evals.extend_from_slice(&basis);
        let mut prev = 0;
        for i in 1..l {
            for k in 1..=l - i {
                let (v, first) = (evals[prev + k], evals[prev]);
                evals.push(mul(v, v ^ first));
            }
            prev += l - i + 1;
        }
        let mut rest = &mut evals[..];
        for i in 0..l {
            let (row, tail) = rest.split_at_mut(l - i);
            let inverse = inv(row[0]);
            row.iter_mut().for_each(|v| *v = mul(*v, inverse));
            rest = tail;
        }
        evals
    }

    /// The twiddle of `block` at `layer`.
    pub fn twiddle(evals: &[u64], l: usize, layer: usize, block: usize) -> u64 {
        let i = l - layer - 1;
        let start = i * l - i * i.saturating_sub(1) / 2;
        let row = &evals[start + 1..start + l - i];
        row.iter().enumerate().filter(|(j, _)| (block >> j) & 1 == 1).fold(0, |a, (_, &v)| a ^ v)
    }

    /// Replicate block 0 into the `2^start` blocks and run layers `start..log_d`.
    pub fn transform(data: &mut [u64], num_ntts: usize, log_d: usize, start: usize, evals: &[u64]) {
        assert_eq!(data.len(), num_ntts << log_d);
        let block = num_ntts << (log_d - start);
        for b in 1..1usize << start {
            data.copy_within(..block, b * block);
        }
        for layer in start..log_d {
            let half = num_ntts << (log_d - layer - 1);
            for (b, chunk) in data.chunks_exact_mut(2 * half).enumerate() {
                let t = twiddle(evals, log_d, layer, b);
                let (top, bot) = chunk.split_at_mut(half);
                for (u, v) in top.iter_mut().zip(bot) {
                    *u ^= mul(*v, t);
                    *v ^= *u;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sumcheck::SharedBuffer;

    fn fill(words: &mut [u64], seed: &mut u64) {
        for w in words {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *w = *seed;
        }
    }

    #[test]
    fn field_inverse_inverts() {
        for a in [1u64, 2, 0x1B, 0x8000_0000_0000_0001, 0xdead_beef_cafe_f00d] {
            assert_eq!(reference::mul(a, reference::inv(a)), 1, "{a:#x}");
        }
        assert_eq!(reference::mul(1 << 63, 2), 0x1B, "x^64 reduces to the polynomial's tail");
    }

    // The GPU's transpose is the CPU's: zero lanes first, then the message blocks in reverse.
    #[test]
    fn gpu_transpose_matches_the_lane_major_layout() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        for (log_rows, n_lanes, row_words) in [(10usize, 54usize, 56usize), (8, 16, 16), (9, 3, 8), (12, 48, 48)] {
            let rows = 1 << log_rows;
            let Some(mut msg) = SharedBuffer::zeroed(n_lanes * rows) else {
                eprintln!("no GPU: skipped");
                return;
            };
            fill(msg.as_mut_slice(), &mut seed);
            let mut out = SharedBuffer::zeroed(row_words * rows).unwrap();
            transpose_lane_major(msg.as_slice(), out.as_mut_slice(), n_lanes, row_words, log_rows).expect("the GPU transposes shared memory");
            let pad = row_words - n_lanes;
            for row in 0..rows {
                for lane in 0..row_words {
                    let expected = if lane < pad { 0 } else { msg.as_slice()[(row_words - 1 - lane) * rows + row] };
                    assert_eq!(out.as_slice()[row * row_words + lane], expected, "rows 2^{log_rows} lanes {n_lanes}/{row_words}: row {row} lane {lane}");
                }
            }
        }
    }

    // The GPU's codeword is the scalar transform's, for odd lane counts, partial
    // threadgroups, every pass width and a rate of a quarter.
    #[test]
    fn gpu_encode_matches_the_scalar_transform() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for (log_d, num_ntts, start) in [(12usize, 56usize, 1usize), (12, 16, 1), (11, 16, 2), (10, 3, 1), (13, 1, 1), (7, 5, 1)] {
            let evals = reference::evals(log_d);
            let Some(mut shared) = SharedBuffer::zeroed(num_ntts << log_d) else {
                eprintln!("no GPU: skipped");
                return;
            };
            fill(&mut shared.as_mut_slice()[..num_ntts << (log_d - start)], &mut seed);
            let mut expected = shared.as_slice().to_vec();
            reference::transform(&mut expected, num_ntts, log_d, start, &evals);
            encode_in_place(shared.as_mut_slice(), num_ntts, log_d, start, &evals).expect("the GPU encodes shared memory");
            let got = shared.as_slice();
            if let Some(i) = (0..got.len()).find(|&i| got[i] != expected[i]) {
                panic!(
                    "log_d {log_d} lanes {num_ntts} start {start}: word {i} (row {}, lane {}) gpu {:#x} scalar {:#x}; {} of {} differ",
                    i / num_ntts,
                    i % num_ntts,
                    got[i],
                    expected[i],
                    (0..got.len()).filter(|&i| got[i] != expected[i]).count(),
                    got.len()
                );
            }
        }
    }
}
