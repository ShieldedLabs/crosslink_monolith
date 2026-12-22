//! The BLAKE3 trace and reduction only. The embedding VM supplies its
//! transcript, binding of memory claims, commitment and opening.
pub use super::circuit::{
    Bit, TRIPLES, Triple, compress_xof, for_each_wire_at, transpose_with_xof, wires,
};
pub use super::sumcheck::{BlockRows, LowMemory, Reduction};
use super::*;
pub fn transpose(weights: &[Triple]) -> (Vec<F>, F) {
    super::circuit::transpose(weights)
}
pub const FOLDED: usize = USED_BITS;
/// First supported opening boundary, independent of the prover's internal layout.
pub const MIN_FOLD_LOG: usize = 8;

/// Keep one full 1,024-call block even when many recursive paths coincide.
/// Unused calls in the commitment and their IV selectors are zero.
pub fn call_log(active: usize) -> usize {
    (active.next_power_of_two().ilog2() as usize).max(10)
}

impl BlockRows {
    /// Evaluate the 64 bit slices of each lane at the six word coordinates.
    /// Each saved row already folds the low call coordinates. Unused words
    /// in the third strip and wholly padded lanes contribute zero.
    pub fn strip_slices(&self, per_strip: usize, word_point: &[F; 6]) -> Vec<[F; 64]> {
        assert!(self.blocks.len() <= per_strip);
        let words = eq_table_serial(word_point);
        (0..3 * per_strip)
            .into_par_iter()
            .map(|i| {
                let mut slices = [F::ZERO; 64];
                if let Some(row) = self.blocks.get(i % per_strip) {
                    let start = (i / per_strip) * 4096;
                    for (word, &w) in row[start..].as_chunks::<64>().0.iter().zip(&words) {
                        for (slice, &bit) in slices.iter_mut().zip(word) {
                            *slice += w * bit;
                        }
                    }
                }
                slices
            })
            .collect()
    }
}

pub struct Trace {
    rows: Vec<[u64; WORDS]>,
    active: usize,
}
impl Trace {
    pub fn new(calls: &[Call], call_log: usize) -> Result<Self> {
        ensure!((10..=13).contains(&call_log), "invalid BLAKE3 trace size");
        Ok(Self {
            rows: build_rows(calls, call_log)?,
            active: calls.len(),
        })
    }
    pub fn words(&self) -> &[u64] {
        self.rows.as_flattened()
    }
    pub fn reduce(&self, challenge: impl FnMut(&[F]) -> F) -> Result<(Reduction, Vec<F>)> {
        let (r, _) = sumcheck::prove(challenge, &self.rows, self.active)?;
        let folded = fold_rows(&self.rows[..self.active], &r.point);
        r.finish(&folded)?;
        Ok((r, folded))
    }
}

/// The first 186 words hold all I/O and carry bits. Store three aligned
/// 64-word strips per block. This leaves six unused words instead of 70.
pub use super::circuit::{try_strips, try_witness};

pub fn reduce_blocks(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, Vec<Vec<F>>)> {
    let (r, rows) = reduce_blocks_and_fold(strips, active, block_log, challenge)?;
    Ok((r, rows.blocks))
}

/// Return the final row from the same sumcheck pass as the block evaluations.
pub fn reduce_blocks_and_fold(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, BlockRows)> {
    reduce_strips_at(strips, active, block_log, block_log, challenge)
}

/// Preserve the physical block stride while returning row evaluations
/// at a finer power-of-two boundary. Completely padded rows are omitted.
pub fn reduce_strips_at(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    row_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, BlockRows)> {
    Workspace::default().reduce_strips_at(strips, active, block_log, row_log, challenge)
}

/// Reduce a large trace in a caller's not-yet-used field allocation.
/// The borrowed prefix is cleared after reduction, even on a returned
/// reduction error. The tail is never used. Invalid geometry or capacity
/// rejects before sampling a challenge or touching the allocation.
pub fn reduce_strips_borrowed(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    row_log: usize,
    scratch: &mut [F],
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, BlockRows)> {
    Workspace::default().reduce_into(strips, active, block_log, row_log, Some(scratch), challenge)
}

/// The packed gate storage: on the heap, or in memory shared with a GPU
/// that writes the gates while it runs the first rounds.
enum Planes {
    Heap(Vec<[u64; 2]>),
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    Shared(crosslink_metal::sumcheck::SharedBuffer),
}

impl Default for Planes {
    fn default() -> Self {
        Self::Heap(Vec::new())
    }
}

impl Planes {
    fn allocate(pairs: usize) -> Self {
        #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
        if crosslink_metal::sumcheck::plane_share(rayon::current_num_threads()) > 0.0
            && let Some(shared) = crosslink_metal::sumcheck::SharedBuffer::zeroed(2 * pairs)
        {
            return Self::Shared(shared);
        }
        Self::Heap(vec![[0; 2]; pairs])
    }

    fn len(&self) -> usize {
        match self {
            Self::Heap(v) => v.len(),
            #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
            Self::Shared(s) => s.len() / 2,
        }
    }

    fn words(&mut self) -> &mut [u64] {
        match self {
            Self::Heap(v) => v.as_flattened_mut(),
            #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
            Self::Shared(s) => s.as_mut_slice(),
        }
    }

    fn pairs(&mut self) -> &mut [[u64; 2]] {
        self.words().as_chunks_mut::<2>().0
    }
}

/// Scratch space for sequential reductions. No challenges or evaluation
/// points are cached. Drop the workspace to release its witness storage.
#[derive(Default)]
pub struct Workspace {
    planes: Planes,
    /// Packed gate storage whose pages the rayon pool is touching; see [`Self::prepare`].
    pending: Option<std::sync::mpsc::Receiver<Vec<[u64; 2]>>>,
    /// How much the reduction keeps in memory; see [`Self::set_low_memory`].
    tier: u8,
}

impl Workspace {
    // On the full Intel flat proof retain just the 64-way transposed
    // witness. All other plans retain the original gate pairs.
    fn storage_pairs(&self, active: usize) -> usize {
        let columns = cfg!(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "gfni"))
            && self.tier == 0 && active == 1024 * 561;
        active.div_ceil(64) * if columns { USED_BITS / 2 } else { CARRY_BITS }
    }

    /// Trade time for memory in the reductions this workspace runs:
    ///
    /// - 0 prefaults reusable storage during the commitment. At full
    ///   size on Intel GFNI it keeps the bit-sliced witness. Otherwise
    ///   it keeps the packed gate pairs until dense rows replace them;
    /// - 1 keeps the pairs but allocates them only when the reduction starts,
    ///   so they can take pages the commitment freed;
    /// - 2 recomputes the gate pairs for each round that reads them, and
    ///   builds the dense rows at 512 calls each (0.3 GiB), running two more
    ///   rounds on the packed representation.
    ///
    /// The transcript is the same at every tier.
    pub fn set_low_memory(&mut self, tier: u8) {
        self.tier = tier;
        if tier >= 2 {
            self.planes = Planes::default();
        }
        if tier >= 1 {
            self.pending = None;
        }
    }

    fn low_memory(&self) -> LowMemory {
        LowMemory {
            recompute_pairs: self.tier >= 2,
            dense_log: if self.tier >= 2 {
                sumcheck::LEAN_DENSE_LOG
            } else {
                LowMemory::default().dense_log
            },
        }
    }

    /// Allocate the packed gate storage for `active` calls now and touch its
    /// pages on the rayon pool, so the page faults of a fresh process overlap
    /// the commitment, which runs on the other pool, instead of the first
    /// sumcheck round. The next reduction waits for the touching to finish.
    pub fn prepare(&mut self, active: usize) {
        self.release_unless_fits(active);
        let chunks = active.div_ceil(64);
        if self.tier >= 1 || chunks < 128 || self.planes.len() != 0 || self.pending.is_some() {
            return;
        }
        #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
        if crosslink_metal::sumcheck::plane_share(rayon::current_num_threads()) > 0.0 {
            return;
        }
        let mut pairs = vec![[0u64; 2]; self.storage_pairs(active)];
        let (tx, rx) = std::sync::mpsc::channel();
        rayon::spawn(move || {
            // One write per 16 KiB page, from a value the compiler cannot
            // know is the zero the allocation already holds. Four pieces:
            // enough to finish within the commitment without crowding it.
            const PAGE_PAIRS: usize = 16384 / size_of::<[u64; 2]>();
            let touch = std::hint::black_box(0u64);
            let piece = pairs.len().div_ceil(4);
            pairs.par_chunks_mut(piece).for_each(|part| {
                for page in part.chunks_mut(PAGE_PAIRS) {
                    page[0] = [touch, 0];
                }
            });
            let _ = tx.send(pairs);
        });
        self.pending = Some(rx);
    }

    fn take_pending(&mut self) {
        if let Some(rx) = self.pending.take()
            && let Ok(pairs) = rx.recv()
        {
            self.planes = Planes::Heap(pairs);
        }
    }

    /// Lend the packed allocation to the caller between reductions. The
    /// contents are unspecified and may contain witness data. The next
    /// reduction overwrites the packed gates before it reads any of them.
    /// Small traces that use worker-local buffers return an empty slice.
    pub fn scratch_words(&mut self) -> &mut [u64] {
        self.planes.words()
    }

    /// Call before building a new commitment to avoid holding an obsolete
    /// allocation alongside a differently sized witness.
    pub fn release_unless_fits(&mut self, active: usize) {
        if self.planes.len() != self.storage_pairs(active) {
            self.planes = Planes::default();
        }
    }

    /// The same reduction as [`reduce_strips_at`], reusing the space for
    /// packed gates and dense field rows when the plane count is unchanged.
    pub fn reduce_strips_at(
        &mut self,
        strips: &[[u64; 64]],
        active: usize,
        block_log: usize,
        row_log: usize,
        challenge: impl FnMut(&[F]) -> F,
    ) -> Result<(Reduction, BlockRows)> {
        self.reduce_into(strips, active, block_log, row_log, None, challenge)
    }

    fn reduce_into(
        &mut self,
        strips: &[[u64; 64]],
        active: usize,
        block_log: usize,
        row_log: usize,
        scratch: Option<&mut [F]>,
        challenge: impl FnMut(&[F]) -> F,
    ) -> Result<(Reduction, BlockRows)> {
        ensure!((1..=1 << 20).contains(&active), "bad call count");
        let log = call_log(active);
        ensure!((10..=log).contains(&block_log), "invalid block log");
        ensure!(
            (MIN_FOLD_LOG..=block_log).contains(&row_log),
            "invalid row log"
        );
        let stride = active.next_multiple_of(1 << block_log);
        ensure!(strips.len() == 3 * stride, "invalid strip length");
        self.take_pending();
        self.release_unless_fits(active);
        // At 128 planes the scratch allocation is 21 MiB. Smaller traces
        // benefit from distributing short allocations across workers.
        // Both passes overwrite all their live words, even in the partial
        // plane. Padding comes from a separate all-zero plane.
        let chunks = active.div_ceil(64);
        let low = self.low_memory();
        let borrowed = scratch.is_some();
        let storage = match scratch {
            Some(buf) => {
                // Each 64-call plane is exactly CARRY_BITS pairs. Their
                // byte extent is a whole number of field elements.
                const _: () = assert!(CARRY_BITS.is_multiple_of(3));
                let fields = chunks * (CARRY_BITS / 3 * 2);
                ensure!(
                    chunks >= 128 && buf.len() >= fields,
                    "invalid borrowed scratch"
                );
                let storage = primitives::cast_slice_mut::<F, [u64; 2]>(&mut buf[..fields]);
                assert_eq!(storage.len(), chunks * CARRY_BITS);
                storage
            }
            None => {
                if self.tier < 2 && chunks >= 128 && self.planes.len() == 0 {
                    self.planes = Planes::allocate(self.storage_pairs(active));
                }
                self.planes.pairs()
            }
        };
        let result = sumcheck::prove_inner(
            challenge,
            |i, j| strips[i + (j / 64) * stride][j % 64],
            Some((strips, stride)),
            active,
            log,
            Some(row_log),
            storage,
            low,
        );
        if borrowed {
            storage
                .par_chunks_mut(32 * 1024)
                .for_each(|p| p.fill([0; 2]));
        }
        let ((r, _), blocks) = result?;
        Ok((r, blocks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transposed_storage_requires_a_full_tier_zero_batch() {
        const FULL: usize = 1024 * 561;
        let mut workspace = Workspace::default();
        for level in 0..=2 {
            workspace.set_low_memory(level);
            for count in [FULL - 1, FULL, FULL + 1] {
                let use_columns = cfg!(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "gfni"))
                    && count == FULL && level == 0;
                let bytes = if use_columns { USED_BITS * 8 } else { CARRY_BITS * 16 };
                assert_eq!(workspace.storage_pairs(count) * 16, count.div_ceil(64) * bytes);
            }
        }
    }

    #[test]
    fn reused_planes_overwrite_stale_bits_and_partial_rows() -> Result<()> {
        const STRIDE: usize = 1 << 14;
        let mut data = vec![[0; 64]; 3 * STRIDE];
        let mut call = [0u32; 36];
        call[24..28].copy_from_slice(&[7, 0, 64, 27]);
        let hash = compress(call[..28].try_into().unwrap());
        call[28..].copy_from_slice(&hash);
        let row = try_witness(&call).unwrap();
        for (strip, words) in data
            .as_chunks_mut::<STRIDE>()
            .0
            .iter_mut()
            .zip(row.as_chunks::<64>().0)
        {
            strip.fill(*words);
        }
        let run = |buffer: &mut Workspace, data: &[[u64; 64]], active| -> Result<_> {
            let mut ps = fiat_shamir_prover::ProverState::from_label(b"recycled planes");
            let (_, rows) = buffer.reduce_strips_at(data, active, 14, 12, |coeff| {
                ps.add_scalars(coeff);
                ps.sample()
            })?;
            Ok((ps.into_proof(), rows.blocks, rows.folded))
        };
        let mut buffer = Workspace::default();
        run(&mut buffer, &data, STRIDE)?;
        assert_eq!(buffer.planes.len(), 256 * CARRY_BITS);
        let ptr = buffer.planes.pairs().as_ptr();
        buffer.planes.pairs().fill([u64::MAX; 2]);
        let partial = STRIDE - 37;
        // Real traces have a zero-padded tail, including the final plane.
        for strip in data.as_chunks_mut::<STRIDE>().0 {
            strip[partial..].fill([0; 64]);
        }
        assert_eq!(
            run(&mut buffer, &data, partial)?,
            run(&mut Workspace::default(), &data, partial)?
        );
        assert_eq!(ptr, buffer.planes.pairs().as_ptr());
        buffer.release_unless_fits(STRIDE - 64);
        assert_eq!(buffer.planes.len(), 0);
        Ok(())
    }

    // The tiers trade memory for time, never transcript: the same proof,
    // block rows and folded row from a trace large enough to recompute.
    #[test]
    fn low_memory_tiers_match_the_stored_reduction() -> Result<()> {
        const STRIDE: usize = 1 << 14;
        const ACTIVE: usize = 129 * 64 - 5;
        let mut data = vec![[0; 64]; 3 * STRIDE];
        for i in 0..ACTIVE {
            let mut call: Call =
                std::array::from_fn(|j| ((i * 36 + j) as u32).wrapping_mul(0x9e37_79b9));
            call[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
            let hash = compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&hash);
            let row = try_witness(&call).unwrap();
            for s in 0..3 {
                data[s * STRIDE + i].copy_from_slice(&row[s * 64..][..64]);
            }
        }
        let run = |tier: u8| -> Result<_> {
            let mut buffer = Workspace::default();
            buffer.set_low_memory(tier);
            let mut ps = fiat_shamir_prover::ProverState::from_label(b"memory tiers");
            let (_, rows) = buffer.reduce_strips_at(&data, ACTIVE, 14, 12, |coeff| {
                ps.add_scalars(coeff);
                ps.sample()
            })?;
            assert_eq!(buffer.planes.len() == 0, tier >= 2);
            Ok((ps.into_proof(), rows.blocks, rows.folded))
        };
        let stored = run(0)?;
        assert_eq!(run(1)?, stored);
        assert_eq!(run(2)?, stored);

        // Exercise a partially filled last plane and stale caller data.
        let fields = ACTIVE.div_ceil(64) * CARRY_BITS / 3 * 2;
        let poison = F::new(u64::MAX, 9, 17);
        let mut buf = vec![poison; fields + 1];
        assert!(
            reduce_strips_borrowed(&data, ACTIVE, 14, 12, &mut buf[..fields - 1], |_| panic!(
                "sampled"
            ))
            .is_err()
        );
        assert!(buf.iter().all(|&x| x == poison));
        let mut ps = fiat_shamir_prover::ProverState::from_label(b"memory tiers");
        let (_, rows) = reduce_strips_borrowed(&data, ACTIVE, 14, 12, &mut buf, |coeff| {
            ps.add_scalars(coeff);
            ps.sample()
        })?;
        assert_eq!((ps.into_proof(), rows.blocks, rows.folded), stored);
        assert!(buf[..fields].iter().all(|&x| x == F::ZERO));
        assert_eq!(buf[fields], poison);
        Ok(())
    }

    #[test]
    fn reject_unavailable_row_boundaries_before_sampling() {
        for log in [MIN_FOLD_LOG - 1, 11] {
            let Err(e) = reduce_strips_at(&[], 1025, 10, log, |_| panic!("sampled")) else {
                panic!("accepted an unavailable row boundary")
            };
            assert_eq!(e.to_string(), "invalid row log");
        }
    }

    #[test]
    fn strip_slices_match_direct_bit_evaluations_with_padding() -> Result<()> {
        const ACTIVE: usize = 1025;
        const STRIDE: usize = 2048;
        let mut data = vec![[0; 64]; 3 * STRIDE];
        for i in 0..ACTIVE {
            let mut call: Call =
                std::array::from_fn(|j| ((i * 36 + j) as u32).wrapping_mul(0xc7ce_0159));
            call[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
            let hash = compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&hash);
            let row = try_witness(&call).unwrap();
            for s in 0..3 {
                data[s * STRIDE + i].copy_from_slice(&row[s * 64..][..64]);
            }
        }
        let mut reference = None;
        for log in MIN_FOLD_LOG..=10 {
            let mut ps = fiat_shamir_prover::ProverState::from_label(b"strip padding");
            let (r, rows) = reduce_strips_at(&data, ACTIVE, 10, log, |m| {
                ps.add_scalars(m);
                ps.sample()
            })?;
            assert_eq!(rows.blocks.len(), ACTIVE.div_ceil(1 << log));
            let words = std::array::from_fn(|_| ps.sample());
            let slices = rows.strip_slices(STRIDE >> log, &words);
            let weights = eq_table_serial(&[&words[..], &r.point[..log]].concat());
            assert_eq!(slices.len(), data.len() >> log);
            for (lane, got) in data.chunks_exact(1 << log).zip(&slices) {
                let mut expected = [F::ZERO; 64];
                for (&word, &w) in lane.as_flattened().iter().zip(&weights) {
                    let mut mask = word;
                    while mask != 0 {
                        expected[mask.trailing_zeros() as usize] += w;
                        mask &= mask - 1;
                    }
                }
                assert_eq!(*got, expected);
            }
            let output = (ps.into_proof(), rows.folded);
            assert_eq!(&output, reference.get_or_insert_with(|| output.clone()));
        }
        Ok(())
    }
}
