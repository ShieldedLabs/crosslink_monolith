//! Standard BLAKE3 Merkle levels on the Apple GPU.
//!
//! A WHIR commitment hashes every row of its codeword into a leaf, then the
//! tree above. For the full 1,024-signature proof that is 3.3 GB of standard
//! keyed BLAKE3 per proof, about 1.4 CPU seconds on NEON, which the GPU does
//! in a few milliseconds per gigabyte from the same unified memory. The
//! digests are the same bytes, so the proof is unchanged.
//!
//! A codeword is written by the encode one block of rows at a time. Each
//! finished block is dispatched to the GPU as soon as the CPU has written
//! it, so the leaf hashing overlaps the transform. Pages the GPU first sees
//! after the CPU wrote them map quickly; mapping them earlier, before the
//! CPU writes, leaves copy-on-write remapping for the hash to pay later.
//!
//! Off macOS, or without a Metal device, or with `CROSSLINK_NO_GPU` set,
//! [`available`] is false and callers keep their CPU path. Call [`warm`] early
//! so the one-time device and pipeline setup overlaps other work.

pub type Hash = [u8; 32];

/// The shape of one tree's leaves: equal inputs hashed as keyed single-chunk
/// BLAKE3 of whole blocks.
#[derive(Clone, Copy, Debug)]
pub struct Leaf {
    /// Bytes per input; a multiple of 64 up to 512.
    pub bytes: usize,
    /// Chaining value entering the first block: the key, or the state after
    /// public prefix blocks.
    pub cv: [u32; 8],
    /// Whether the first block is the first of the chunk.
    pub start: bool,
}

/// Fewest leaves worth a GPU round trip.
pub const MIN_LEAVES: usize = 1 << 16;

/// The GPU stops climbing once a level has this many nodes or fewer.
pub const TOP_NODES: usize = 1 << 10;

/// Apple silicon's page size.
pub const PAGE: usize = 16384;

/// Fewest bytes worth registering with the GPU.
pub const MIN_REGISTER_BYTES: usize = 64 << 20;

#[cfg(target_os = "macos")]
pub mod sumcheck;

#[cfg(target_os = "macos")]
pub mod ntt;

#[cfg(target_os = "macos")]
mod checked;

#[cfg(target_os = "macos")]
mod gpu {
    use super::{Hash, Leaf, TOP_NODES};
    use metal::*;
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};

    pub(crate) struct Context {
        pub(crate) device: Device,
        pub(crate) queue: CommandQueue,
        pub(crate) library: Library,
        chain: ComputePipelineState,
        /// The sumcheck kernels, built on first use: the GPU compiles their
        /// unrolled code for close to a second, and they run only with few CPU
        /// threads or when asked for.
        sumcheck: OnceLock<Option<SumcheckPipelines>>,
        /// The NTT kernels, built on first use.
        pub(crate) ntt: OnceLock<Option<NttPipelines>>,
        /// Shared buffers over caller memory, by base address.
        registered: Mutex<BTreeMap<usize, Registered>>,
    }

    pub(crate) struct NttPipelines {
        /// Passes of one, two and three layers.
        pub(crate) pass: [ComputePipelineState; 3],
        /// The lane-major message into block 0.
        pub(crate) transpose: ComputePipelineState,
    }

    pub(crate) struct SumcheckPipelines {
        pub(crate) transpose: ComputePipelineState,
        pub(crate) histograms: ComputePipelineState,
        pub(crate) reduce: ComputePipelineState,
        pub(crate) dense: ComputePipelineState,
    }

    struct Registered {
        buffer: Buffer,
        len: usize,
    }

    // SAFETY: Metal devices, queues, pipeline states and buffers may be used
    // from any thread; metal-rs exposes them as reference-counted
    // Objective-C objects.
    unsafe impl Send for Context {}
    unsafe impl Sync for Context {}

    static CONTEXT: OnceLock<Option<Context>> = OnceLock::new();

    fn init() -> Option<Context> {
        if std::env::var_os("CROSSLINK_NO_GPU").is_some() {
            return None;
        }
        let device = Device::system_default()?;
        // Built by build.rs where the Metal toolchain exists; empty otherwise.
        const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/crosslink.metallib"));
        let library = if !LIBRARY.is_empty()
            && let Ok(library) = device.new_library_with_data(LIBRARY)
        {
            library
        } else {
            let source = [include_str!("blake3.metal"), include_str!("sumcheck.metal"), include_str!("ntt.metal")].concat();
            match device.new_library_with_source(&source, &CompileOptions::new()) {
                Ok(library) => library,
                Err(e) => {
                    if std::env::var_os("CROSSLINK_GPU_TRACE").is_some() {
                        eprintln!("gpu: shader compile failed: {e}");
                    }
                    return None;
                }
            }
        };
        let chain = pipeline(&device, &library, "chain")?;
        let queue = device.new_command_queue();
        Some(Context {
            device,
            queue,
            library,
            chain,
            sumcheck: OnceLock::new(),
            ntt: OnceLock::new(),
            registered: Mutex::new(BTreeMap::new()),
        })
    }

    pub(crate) fn pipeline(device: &Device, library: &Library, name: &str) -> Option<ComputePipelineState> {
        let function = library.get_function(name, None).ok()?;
        device.new_compute_pipeline_state_with_function(&function).ok()
    }

    pub(crate) fn context() -> Option<&'static Context> {
        CONTEXT.get_or_init(init).as_ref()
    }

    /// The context only if some call already initialized it: a release must
    /// not start Metal.
    pub(super) fn context_if_initialized() -> Option<&'static Context> {
        CONTEXT.get().and_then(Option::as_ref)
    }

    #[repr(C)]
    struct Params {
        blocks: u32,
        start: u32,
        count: u32,
    }

    fn trace() -> bool {
        std::env::var_os("CROSSLINK_GPU_TRACE").is_some()
    }

    impl Context {
        /// The sumcheck kernels, compiled on first use.
        pub(crate) fn sumcheck(&self) -> Option<&SumcheckPipelines> {
            self.sumcheck
                .get_or_init(|| {
                    Some(SumcheckPipelines {
                        transpose: pipeline(&self.device, &self.library, "transpose")?,
                        histograms: pipeline(&self.device, &self.library, "histograms")?,
                        reduce: pipeline(&self.device, &self.library, "reduce_sums")?,
                        dense: pipeline(&self.device, &self.library, "dense_rows")?,
                    })
                })
                .as_ref()
        }

        /// A shared buffer over page-aligned caller memory, without a copy.
        pub(crate) fn register(&self, ptr: *const u8, bytes: usize) {
            // The pointer and length are page aligned, and the caller keeps
            // the memory alive and unmoved until it releases the buffer.
            let Some(buffer) = (unsafe { crate::checked::register(&self.device, ptr.cast(), bytes as u64) }) else {
                return; // locate will decline the GPU path
            };
            self.registered
                .lock()
                .unwrap()
                .insert(ptr as usize, Registered { buffer, len: bytes });
        }

        pub(super) fn release(&self, ptr: *const u8) {
            self.registered.lock().unwrap().remove(&(ptr as usize));
        }

        /// Remember a Metal buffer of `len` bytes at `ptr`, its contents.
        pub(crate) fn register_buffer(&self, buffer: Buffer, ptr: *const u8, len: usize) {
            self.registered
                .lock()
                .unwrap()
                .insert(ptr as usize, Registered { buffer, len });
        }

        /// The registered buffer holding `data`, and `data`'s offset in it.
        pub(crate) fn locate(&self, data: &[u8]) -> Option<(Buffer, usize)> {
            let start = data.as_ptr() as usize;
            let registered = self.registered.lock().unwrap();
            let (&base, r) = registered.range(..=start).next_back()?;
            (start + data.len() <= base + r.len).then(|| (r.buffer.clone(), start - base))
        }

        #[allow(clippy::too_many_arguments)]
        fn dispatch(
            &self,
            input: &Buffer,
            input_offset: usize,
            output: &Buffer,
            output_offset: usize,
            cv: [u32; 8],
            blocks: usize,
            start: bool,
            count: usize,
        ) -> Option<CommandBuffer> {
            let params = Params {
                blocks: blocks as u32,
                start: u32::from(start),
                count: count as u32,
            };
            let cv_buffer = unsafe { crate::checked::copy(&self.device,
                cv.as_ptr().cast(),
                32,
                MTLResourceOptions::StorageModeShared,
            ) }?;
            let params_buffer = unsafe { crate::checked::copy(&self.device,
                (&params as *const Params).cast(),
                size_of::<Params>() as u64,
                MTLResourceOptions::StorageModeShared,
            ) }?;
            let command = self.queue.new_command_buffer();
            let encoder = command.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(&self.chain);
            encoder.set_buffer(0, Some(input), input_offset as u64);
            encoder.set_buffer(1, Some(output), output_offset as u64);
            encoder.set_buffer(2, Some(&cv_buffer), 0);
            encoder.set_buffer(3, Some(&params_buffer), 0);
            let width = self.chain.thread_execution_width().max(1);
            encoder.dispatch_threads(
                MTLSize::new(count as u64, 1, 1),
                MTLSize::new(width.min(256), 1, 1),
            );
            encoder.end_encoding();
            command.commit();
            Some(command.to_owned())
        }
    }

    /// One tree's leaf digests accumulating on the GPU.
    pub struct Tree {
        ctx: &'static Context,
        leaf: Leaf,
        count: usize,
        /// Level 0 digests, then scratch for the parents.
        buffers: [Buffer; 2],
        /// A later success cannot certify an earlier command.
        pending: Vec<CommandBuffer>,
        failed: bool,
        /// Blocks dispatched from unregistered memory, through a copy.
        copied: usize,
    }

    // SAFETY: see `Context`; the command buffer is only waited on.
    unsafe impl Send for Tree {}
    unsafe impl Sync for Tree {}

    impl Drop for Tree {
        fn drop(&mut self) {
            self.drain();
        }
    }

    impl Tree {
        fn drain(&mut self) {
            // Always wait for every reader of registered CPU memory.
            for command in self.pending.drain(..) {
                self.failed |= crate::checked::completed(&command).is_none();
            }
        }

        pub(super) fn new(ctx: &'static Context, leaf: Leaf, count: usize) -> Option<Self> {
            let buffers = [
                crate::checked::allocate(&ctx.device, (count * 32) as u64, MTLResourceOptions::StorageModeShared)?,
                crate::checked::allocate(&ctx.device, (count * 16).max(32) as u64, MTLResourceOptions::StorageModeShared)?,
            ];
            Some(Self {
                ctx,
                leaf,
                count,
                buffers,
                pending: Vec::new(),
                failed: false,
                copied: 0,
            })
        }

        /// Hash the leaves `first..` of the rows in `data`, asynchronously, if
        /// `data` lies in registered memory. Otherwise nothing happens and
        /// false is returned: the caller hashes those leaves from the kept
        /// codeword with [`Tree::leaves_copied`] or [`Tree::leaves`] later.
        pub fn leaves(&mut self, first: usize, data: &[u8]) -> bool {
            let n = data.len() / self.leaf.bytes;
            assert_eq!(data.len(), n * self.leaf.bytes, "whole leaves");
            assert!(first + n <= self.count, "inside the tree");
            match self.ctx.locate(data) {
                Some((input, offset)) => {
                    self.dispatch_leaves(&input, offset, first, n);
                    true
                }
                None => false,
            }
        }

        /// Hash the leaves `first..` of the rows in `data` through a staging copy.
        pub fn leaves_copied(&mut self, first: usize, data: &[u8]) {
            let n = data.len() / self.leaf.bytes;
            assert_eq!(data.len(), n * self.leaf.bytes, "whole leaves");
            assert!(first + n <= self.count, "inside the tree");
            self.copied += 1;
            let Some(copy) = (unsafe { crate::checked::copy(&self.ctx.device,
                data.as_ptr().cast(),
                data.len() as u64,
                MTLResourceOptions::StorageModeShared,
            ) }) else {
                self.failed = true;
                return;
            };
            self.dispatch_leaves(&copy, 0, first, n);
        }

        fn dispatch_leaves(&mut self, input: &Buffer, offset: usize, first: usize, n: usize) {
            let command = self.ctx.dispatch(
                input,
                offset,
                &self.buffers[0],
                first * 32,
                self.leaf.cv,
                self.leaf.bytes / 64,
                self.leaf.start,
                n,
            );
            match command {
                Some(c) => self.pending.push(c),
                None => self.failed = true,
            }
        }

        /// Wait for every leaf, then climb with `node_cv` while a level has
        /// more than [`TOP_NODES`] nodes. Returns levels `keep_from` and up,
        /// concatenated, leaves first.
        pub fn levels(mut self, node_cv: [u32; 8], keep_from: usize) -> Option<Vec<Hash>> {
            let trace = trace();
            let t0 = std::time::Instant::now();
            self.drain();
            if self.failed {
                return None;
            }
            if trace {
                eprintln!(
                    "gpu leaves: {} leaves of {} bytes, waited {:.2} ms, {} copied blocks",
                    self.count,
                    self.leaf.bytes,
                    t0.elapsed().as_secs_f64() * 1e3,
                    self.copied
                );
            }
            let t1 = std::time::Instant::now();
            let mut out = Vec::new();
            let mut level = 0;
            let mut nodes = self.count;
            loop {
                if level >= keep_from {
                    // The dispatch that wrote this level has completed.
                    let digests = unsafe {
                        std::slice::from_raw_parts(self.buffers[0].contents().cast::<Hash>(), nodes)
                    };
                    out.extend_from_slice(digests);
                }
                if nodes <= TOP_NODES {
                    break;
                }
                let command = self.ctx
                    .dispatch(&self.buffers[0], 0, &self.buffers[1], 0, node_cv, 1, true, nodes / 2)?;
                crate::checked::completed(&command)?;
                self.buffers.swap(0, 1);
                nodes /= 2;
                level += 1;
            }
            if trace {
                eprintln!(
                    "gpu parents: {level} levels in {:.2} ms",
                    t1.elapsed().as_secs_f64() * 1e3
                );
            }
            Some(out)
        }
    }
}

/// Whether a process wants the GPU: set by [`warm`].
#[cfg(target_os = "macos")]
static WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a GPU hasher is ready. After [`warm`] this waits for the setup it
/// started, which a flat proof's witness has usually already covered. Without
/// a warm-up it never starts Metal: a process that did not ask for the GPU,
/// such as one fresh merge, keeps the CPU path rather than paying the setup.
pub fn ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        if WANTED.load(std::sync::atomic::Ordering::Relaxed) {
            gpu::context().is_some()
        } else {
            gpu::context_if_initialized().is_some()
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Whether a GPU hasher is available. The first call initializes Metal.
pub fn available() -> bool {
    #[cfg(target_os = "macos")]
    {
        gpu::context().is_some()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Start the one-time Metal setup on a background thread.
pub fn warm() {
    #[cfg(target_os = "macos")]
    if std::env::var_os("CROSSLINK_NO_GPU").is_none() {
        WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::spawn(|| {
            let _ = available();
        });
    }
}

/// Share `bytes` of page-aligned memory at `ptr` with the GPU without a copy,
/// so leaves hashed from it need no staging. The memory must stay allocated
/// and unmoved until [`release`]. Without a GPU, or in a process that never
/// asked for one with [`warm`], nothing happens.
pub fn register(ptr: *const u8, bytes: usize) {
    #[cfg(target_os = "macos")]
    if bytes >= MIN_REGISTER_BYTES
        && (ptr as usize).is_multiple_of(PAGE)
        && bytes.is_multiple_of(PAGE)
        && ready()
        && let Some(ctx) = gpu::context_if_initialized()
    {
        ctx.register(ptr, bytes);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (ptr, bytes);
}

/// Forget a buffer made by [`register`], before the memory is freed.
pub fn release(ptr: *const u8) {
    #[cfg(target_os = "macos")]
    if let Some(ctx) = gpu::context_if_initialized() {
        ctx.release(ptr);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = ptr;
}

/// A tree of `count` leaves of the given shape, filled by [`Tree::leaves`]
/// and finished by [`Tree::levels`]; None without a GPU.
#[cfg(target_os = "macos")]
pub use gpu::Tree;

#[cfg(target_os = "macos")]
pub fn tree(leaf: Leaf, count: usize) -> Option<Tree> {
    assert!(
        leaf.bytes.is_multiple_of(64) && (64..=512).contains(&leaf.bytes),
        "whole blocks, at most eight"
    );
    assert!(count.is_power_of_two(), "a tree has a power of two leaves");
    Tree::new(gpu::context()?, leaf, count)
}

/// Without Metal there is no tree; callers test [`available`] first.
#[cfg(not(target_os = "macos"))]
pub struct Tree;

#[cfg(not(target_os = "macos"))]
impl Tree {
    pub fn leaves(&mut self, _first: usize, _data: &[u8]) -> bool {
        unreachable!("no GPU tree without Metal")
    }
    pub fn leaves_copied(&mut self, _first: usize, _data: &[u8]) {
        unreachable!("no GPU tree without Metal")
    }
    pub fn levels(self, _node_cv: [u32; 8], _keep_from: usize) -> Option<Vec<Hash>> {
        unreachable!("no GPU tree without Metal")
    }
}

#[cfg(not(target_os = "macos"))]
pub fn tree(_leaf: Leaf, _count: usize) -> Option<Tree> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use blake3::IncrementCounter;
    use blake3::platform::Platform;

    const KEYED: u8 = 16;

    fn cpu_leaf<const N: usize>(row: &[u8], cv: &[u32; 8], start: bool) -> Hash {
        let mut out = [0u8; 32];
        Platform::detect().hash_many::<N>(
            &[row.try_into().unwrap()],
            cv,
            0,
            IncrementCounter::No,
            KEYED,
            if start { 1 } else { 0 },
            2 | 8,
            &mut out,
        );
        out
    }

    #[test]
    fn gpu_levels_match_the_cpu_tree() {
        if !available() {
            eprintln!("no GPU: skipped");
            return;
        }
        let node_cv: [u32; 8] = std::array::from_fn(|i| 0xA0 + i as u32);
        // The last shape is large enough to register: 2^18 rows of 384 bytes is 96 MiB.
        for (bytes, log_leaves, start, registered) in [
            (64usize, 12u32, true, false),
            (448, 11, false, false),
            (384, 18, true, true),
        ] {
            let count = 1usize << log_leaves;
            let total = count * bytes;
            // Page-aligned storage, registered or not.
            let layout = std::alloc::Layout::from_size_align(total.next_multiple_of(PAGE), PAGE).unwrap();
            let ptr = unsafe { std::alloc::alloc(layout) };
            let data = unsafe { std::slice::from_raw_parts_mut(ptr, total) };
            for (i, b) in data.iter_mut().enumerate() {
                *b = (i.wrapping_mul(2654435761) >> 9) as u8;
            }
            if registered {
                register(ptr, layout.size());
            }
            let cv: [u32; 8] = std::array::from_fn(|i| 7 * i as u32 + bytes as u32);
            let leaf = Leaf { bytes, cv, start };
            // Blocks of varying size, out of order, as the encode hands them over.
            let mut tree = tree(leaf, count).unwrap();
            let block = count / 8;
            for b in [3usize, 0, 7, 1, 2, 6, 5, 4] {
                let rows = &data[b * block * bytes..(b + 1) * block * bytes];
                let direct = tree.leaves(b * block, rows);
                assert_eq!(direct, registered, "registered memory is hashed in place");
                if !direct {
                    tree.leaves_copied(b * block, rows);
                }
            }
            let got = tree.levels(node_cv, 0).expect("GPU tree completed");
            let mut level: Vec<Hash> = data
                .chunks_exact(bytes)
                .map(|row| match bytes {
                    64 => cpu_leaf::<64>(row, &cv, start),
                    384 => cpu_leaf::<384>(row, &cv, start),
                    _ => cpu_leaf::<448>(row, &cv, start),
                })
                .collect();
            let mut expected = level.clone();
            while level.len() > TOP_NODES {
                level = level
                    .chunks_exact(2)
                    .map(|pair| cpu_leaf::<64>(pair.as_flattened(), &node_cv, true))
                    .collect();
                expected.extend_from_slice(&level);
            }
            assert_eq!(got.len(), expected.len(), "bytes={bytes}");
            assert!(got == expected, "bytes={bytes} log_leaves={log_leaves}");
            // Keeping from a higher level drops exactly the lower levels.
            let mut whole = super::tree(leaf, count).unwrap();
            if !whole.leaves(0, &data[..]) {
                whole.leaves_copied(0, &data[..]);
            }
            let partial = whole.levels(node_cv, 2).expect("GPU tree completed");
            assert_eq!(&partial[..], &expected[count + count / 2..]);
            release(ptr);
            unsafe { std::alloc::dealloc(ptr, layout) };
        }
    }
}
