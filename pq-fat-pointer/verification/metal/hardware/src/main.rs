//! Differential fuzzing of the nine Crosslink Metal kernels on the real device.
//!
//! Every case goes through the Metal crate's public API, exactly as the prover's callers
//! do, and its output words are compared with scalar references in `refs.rs`. A case
//! counts as executed only when the API reported that the GPU ran and the output, which
//! is poisoned beforehand, matches the reference word for word.
//!
//! `fuzz --kernel chain|ntt_transpose|ntt|first_rounds|dense_rows|all --cases N --seed S
//!       [--case I] [--large] [--mutate] [--out summary.tsv]`

#[cfg(target_os = "macos")]
mod refs;

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("unsupported: the Metal kernels run on macOS only; nothing was tested");
    std::process::exit(3);
}

#[cfg(target_os = "macos")]
fn main() {
    run::main()
}

#[cfg(target_os = "macos")]
mod run {
    use crate::refs;
    use crosslink_metal::sumcheck::SharedBuffer;
    use crosslink_metal::{Leaf, ntt, sumcheck};
    use std::collections::BTreeMap;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, Ordering};

    static QUIET_PANICS: AtomicBool = AtomicBool::new(false);
    const POISON: u64 = 0xDEAD_BEEF_F00D_FACE;

    // ------------------------------------------------------------ deterministic cases

    pub struct Rng(u64);
    impl Rng {
        pub fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
            xs[self.below(xs.len())]
        }
        pub fn chance(&mut self, one_in: usize) -> bool {
            self.below(one_in) == 0
        }
    }
    fn case_rng(seed: u64, family: &str, case: u64) -> Rng {
        let mut h = Rng(seed);
        for b in family.bytes() {
            h.0 ^= u64::from(b);
            h.next();
        }
        h.0 ^= case.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        Rng(h.next())
    }

    const CLASSES: [&str; 7] = ["zero", "one", "ones", "alternating", "sparse", "dense", "random"];
    fn fill(buf: &mut [u64], class: usize, rng: &mut Rng) {
        for (i, w) in buf.iter_mut().enumerate() {
            *w = match class {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => if i % 2 == 0 { 0xAAAA_AAAA_AAAA_AAAA } else { 0x5555_5555_5555_5555 },
                4 => if rng.chance(16) { 1u64 << rng.below(64) } else { 0 },
                5 => rng.next() | rng.next() | rng.next(),
                _ => rng.next(),
            };
        }
    }

    // ------------------------------------------------------------ outcomes

    #[derive(Default, Clone)]
    struct Tally {
        executed: u64,
        refused: u64,
        fallback: u64,
        failed: u64,
        skipped: u64,
    }
    enum Outcome {
        /// The GPU ran these kernels and every output word matched.
        Executed(&'static [&'static str]),
        /// The host rejected an unsupported or malformed request before any dispatch.
        Refused(&'static [&'static str]),
        /// The API returned None for a supported shape (memory the GPU cannot see).
        Fallback(&'static [&'static str]),
        /// Nothing to run (for instance an encode of zero layers).
        Skipped(&'static [&'static str]),
    }
    type CaseResult = Result<Outcome, String>;

    #[derive(Default)]
    struct Report {
        tallies: BTreeMap<&'static str, Tally>,
        notes: BTreeMap<String, u64>,
        failures: Vec<String>,
    }
    impl Report {
        fn note(&mut self, key: &str) {
            *self.notes.entry(key.to_string()).or_default() += 1;
        }
    }

    /// Whether the call panics (an assertion at the host boundary). Nothing is dispatched
    /// by a call that panics in its argument checks, which come first in every entry point.
    fn refuses<R>(f: impl FnOnce() -> R) -> bool {
        QUIET_PANICS.store(true, Ordering::SeqCst);
        let r = catch_unwind(AssertUnwindSafe(f)).is_err();
        QUIET_PANICS.store(false, Ordering::SeqCst);
        r
    }

    fn first_diff<T: PartialEq>(got: &[T], want: &[T]) -> Option<usize> {
        if got.len() != want.len() {
            return Some(got.len().min(want.len()));
        }
        (0..got.len()).find(|&i| got[i] != want[i])
    }

    struct Arena {
        a: SharedBuffer,
        b: SharedBuffer,
        evals: BTreeMap<usize, Vec<u64>>,
        mutate: bool,
    }
    const ARENA_WORDS: usize = 8 << 20;

    fn bytes_of(words: &[u64]) -> &[u8] {
        // SAFETY: words are plain bytes.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), words.len() * 8) }
    }

    // ------------------------------------------------------------ chain

    fn case_chain(rng: &mut Rng, arena: &mut Arena, rep: &mut Report, desc: &mut String) -> CaseResult {
        const K: &[&str] = &["chain"];
        if rng.chance(40) {
            let which = rng.below(5);
            *desc = format!("refusal {which}");
            let cv = [0u32; 8];
            let refused = match which {
                0 => refuses(|| crosslink_metal::tree(Leaf { bytes: 0, cv, start: true }, 4)),
                1 => refuses(|| crosslink_metal::tree(Leaf { bytes: 576, cv, start: true }, 4)),
                2 => refuses(|| crosslink_metal::tree(Leaf { bytes: 100, cv, start: true }, 4)),
                3 => refuses(|| crosslink_metal::tree(Leaf { bytes: 64, cv, start: true }, 3)),
                _ => {
                    let mut t = crosslink_metal::tree(Leaf { bytes: 64, cv, start: true }, 4).ok_or("no GPU")?;
                    let data = vec![0u8; 64 * 3];
                    // Ragged data, then leaves beyond the tree.
                    refuses(|| t.leaves_copied(0, &data[..100])) && refuses(|| t.leaves_copied(2, &data))
                }
            };
            return if refused { Ok(Outcome::Refused(K)) } else { Err("an invalid tree shape was accepted".into()) };
        }
        let blocks = 1 + rng.below(8);
        let bytes = 64 * blocks;
        let count_log = if rng.chance(6) { 11 + rng.below(2) } else { rng.below(9) };
        let count = 1usize << count_log;
        let class = rng.below(7);
        let cv_mode = rng.below(5);
        let key: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
        let prefix_blocks = 1 + rng.below(8.min(16 - blocks));
        let prefix: Vec<u8> = (0..64 * prefix_blocks).map(|_| rng.next() as u8).collect();
        let (cv, start) = match cv_mode {
            0 => ([0u32; 8], rng.chance(2)),
            1 => ([u32::MAX; 8], rng.chance(2)),
            2 => (key, rng.chance(2)),
            3 => (key, true),
            _ => (refs::prefix_cv(&key, &prefix), false),
        };
        let node_cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
        let words = count * bytes / 8;
        let off = rng.below(64);
        fill(&mut arena.a.as_mut_slice()[off..off + words], class, rng);
        let registered = bytes_of(&arena.a.as_slice()[off..off + words]);
        // The same rows at an odd address, for the copied path.
        let shift = rng.below(8);
        let mut heap = vec![0u8; shift + registered.len()];
        heap[shift..].copy_from_slice(registered);
        let copied = &heap[shift..];
        let mut levels = 0;
        while count >> levels > crosslink_metal::TOP_NODES {
            levels += 1;
        }
        // Usually every level, sometimes only the upper ones, rarely none at all.
        let keep_from = if rng.chance(50) { levels + 1 } else if rng.chance(3) { rng.below(levels + 1) } else { 0 };
        *desc = format!(
            "blocks={blocks} count=2^{count_log} class={} cv_mode={cv_mode} start={start} offset_words={off} shift={shift} keep_from={keep_from}",
            CLASSES[class]
        );
        let mut tree = crosslink_metal::tree(Leaf { bytes, cv, start }, count).ok_or("no GPU")?;
        // Batches with random boundaries, out of order, each from registered or copied memory.
        let mut cuts = vec![0, count];
        for _ in 0..rng.below(5) {
            cuts.push(rng.below(count + 1));
        }
        cuts.sort();
        cuts.dedup();
        let mut batches: Vec<(usize, usize)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
        for i in (1..batches.len()).rev() {
            batches.swap(i, rng.below(i + 1));
        }
        for (lo, hi) in batches {
            if rng.chance(2) {
                if !tree.leaves(lo, &registered[lo * bytes..hi * bytes]) {
                    return Err("registered rows were not located".into());
                }
                rep.note("chain: registered leaf batches");
            } else {
                // Unregistered memory must be declined by `leaves` and taken by the copy.
                if tree.leaves(lo, &copied[lo * bytes..hi * bytes]) {
                    return Err("heap rows were treated as registered".into());
                }
                tree.leaves_copied(lo, &copied[lo * bytes..hi * bytes]);
                rep.note("chain: copied leaf batches");
            }
        }
        let mut got = tree.levels(node_cv, keep_from).expect("GPU levels");
        let mut level: Vec<[u8; 32]> = copied.chunks_exact(bytes).map(|row| refs::chain(&cv, row, start)).collect();
        // The published BLAKE3 as a second reference wherever the inputs are a keyed hash.
        for i in [0, count / 2, count - 1] {
            let row = &copied[i * bytes..(i + 1) * bytes];
            let official = if cv_mode == 4 {
                Some(blake3::keyed_hash(&refs::words_to_bytes(&key), &[&prefix[..], row].concat()))
            } else if start {
                Some(blake3::keyed_hash(&refs::words_to_bytes(&cv), row))
            } else {
                None
            };
            if let Some(h) = official {
                if h.as_bytes() != &level[i] {
                    return Err(format!("the scalar reference disagrees with blake3 1.8.9 at leaf {i}"));
                }
                rep.note("chain: leaves also checked against the blake3 crate");
            }
        }
        let mut want = Vec::new();
        let mut l = 0;
        loop {
            if l >= keep_from {
                want.extend_from_slice(&level);
            }
            if level.len() <= crosslink_metal::TOP_NODES {
                break;
            }
            let pair = [level[0], level[1]];
            level = level.chunks_exact(2).map(|p| refs::chain(&node_cv, p.as_flattened(), true)).collect();
            if blake3::keyed_hash(&refs::words_to_bytes(&node_cv), pair.as_flattened()).as_bytes() != &level[0] {
                return Err("the scalar reference disagrees with blake3 1.8.9 at a parent".into());
            }
            l += 1;
            rep.note("chain: parent levels");
        }
        if arena.mutate && !got.is_empty() {
            let i = rng.below(got.len());
            got[i][rng.below(32)] ^= 1 << rng.below(8);
        }
        match first_diff(&got, &want) {
            // With nothing kept there is nothing to compare: the dispatches ran unobserved.
            None if want.is_empty() => Ok(Outcome::Skipped(K)),
            None => Ok(Outcome::Executed(K)),
            Some(i) => Err(format!(
                "digest {i} of {} differs: gpu {:02x?} reference {:02x?}",
                want.len(),
                got.get(i),
                want.get(i)
            )),
        }
    }

    // ------------------------------------------------------------ ntt_transpose

    fn case_ntt_transpose(rng: &mut Rng, arena: &mut Arena, _rep: &mut Report, desc: &mut String) -> CaseResult {
        const K: &[&str] = &["ntt_transpose"];
        let mut log_rows = 5 + if rng.chance(8) { 5 + rng.below(2) } else { rng.below(5) };
        let mut row_words = rng.pick(&[1usize, 3, 5, 8, 16, 31, 32, 33, 48, 56, 63, 64, 65, 127, 128]);
        let mode = rng.below(30);
        if mode == 0 {
            row_words = rng.pick(&[129usize, 130, 200, 256]);
        }
        if mode == 1 {
            log_rows = rng.below(5);
        }
        let n_lanes = match rng.below(4) {
            0 => 1,
            1 => row_words,
            2 => (row_words - 1).max(1),
            _ => 1 + rng.below(row_words),
        };
        let rows = 1usize << log_rows;
        let class = rng.below(7);
        let (mo, oo) = (rng.below(64), rng.below(64));
        *desc = format!("log_rows={log_rows} n_lanes={n_lanes} row_words={row_words} class={} offsets={mo},{oo} mode={mode}", CLASSES[class]);
        fill(&mut arena.a.as_mut_slice()[mo..mo + n_lanes * rows], class, rng);
        arena.b.as_mut_slice()[oo..oo + row_words * rows].fill(POISON);
        let msg = arena.a.as_slice()[mo..mo + n_lanes * rows].to_vec();
        if mode == 2 {
            // A wrong output length must be refused by assertion.
            let out = &mut arena.b.as_mut_slice()[oo..oo + row_words * rows + 1];
            let r = refuses(|| ntt::transpose_lane_major(&msg, out, n_lanes, row_words, log_rows));
            return if r { Ok(Outcome::Refused(K)) } else { Err("a ragged output was accepted".into()) };
        }
        if mode == 3 {
            // A message the GPU cannot see: None, and the output untouched.
            let out = &mut arena.b.as_mut_slice()[oo..oo + row_words * rows];
            let r = ntt::transpose_lane_major(&msg, out, n_lanes, row_words, log_rows);
            return if r.is_none() && out.iter().all(|&w| w == POISON) {
                Ok(Outcome::Fallback(K))
            } else {
                Err("unregistered memory was not declined cleanly".into())
            };
        }
        let r = ntt::transpose_lane_major(
            &arena.a.as_slice()[mo..mo + n_lanes * rows],
            &mut arena.b.as_mut_slice()[oo..oo + row_words * rows],
            n_lanes,
            row_words,
            log_rows,
        );
        let out = &mut arena.b.as_mut_slice()[oo..oo + row_words * rows];
        if row_words > 128 || rows % 32 != 0 {
            return if r.is_none() && out.iter().all(|&w| w == POISON) {
                Ok(Outcome::Refused(K))
            } else {
                Err("an unsupported shape ran or wrote".into())
            };
        }
        r.ok_or("the GPU declined a supported registered transpose")?;
        if arena.mutate {
            out[rng.below(row_words * rows)] ^= 1 << rng.below(64);
        }
        let pad = row_words - n_lanes;
        for row in 0..rows {
            for lane in 0..row_words {
                let want = if lane < pad { 0 } else { msg[(row_words - 1 - lane) * rows + row] };
                let got = out[row * row_words + lane];
                if got != want {
                    return Err(format!("row {row} lane {lane}: gpu {got:#018x} reference {want:#018x}"));
                }
            }
        }
        Ok(Outcome::Executed(K))
    }

    // ------------------------------------------------------------ ntt passes

    fn case_ntt(rng: &mut Rng, arena: &mut Arena, rep: &mut Report, desc: &mut String) -> CaseResult {
        let lanes = rng.pick(&[1usize, 2, 3, 5, 7, 8, 16, 31, 32, 33, 48, 56, 63, 64, 65, 128, 200]);
        let mut log_d = 1 + rng.below(10);
        while (lanes << log_d) > 1 << 17 {
            log_d -= 1;
        }
        let layers = rng.below(log_d.min(9) + 1);
        let start = log_d - layers;
        let kernels: &'static [&'static str] = match (layers / 3 > 0, layers % 3) {
            (false, 0) => &[],
            (false, 1) => &["ntt_pass1"],
            (false, _) => &["ntt_pass2"],
            (true, 0) => &["ntt_pass3"],
            (true, 1) => &["ntt_pass3", "ntt_pass1"],
            (true, _) => &["ntt_pass3", "ntt_pass2"],
        };
        let class = rng.below(7);
        let off = rng.below(64);
        let mode = rng.below(40);
        let words = lanes << log_d;
        let msg_len = lanes << (log_d - start);
        *desc = format!("log_d={log_d} start={start} lanes={lanes} class={} offset_words={off} mode={mode}", CLASSES[class]);
        if !arena.evals.contains_key(&log_d) {
            arena.evals.insert(log_d, refs::evals(log_d));
        }
        let evals = arena.evals[&log_d].clone();
        let data = &mut arena.a.as_mut_slice()[off..off + words + 1];
        data.fill(POISON);
        fill(&mut data[..msg_len], class, rng);
        let msg = data[..msg_len].to_vec();
        match mode {
            0 => {
                let r = refuses(|| ntt::encode_in_place(&mut data[..words + 1], lanes, log_d, start, &evals));
                return if r { Ok(Outcome::Refused(kernels)) } else { Err("a ragged buffer was accepted".into()) };
            }
            1 => {
                let r = refuses(|| ntt::encode_in_place(&mut data[..words], lanes, log_d, start, &evals[1..]))
                    && refuses(|| ntt::encode_in_place(&mut data[..words], lanes, log_d, log_d + 1, &evals));
                return if r { Ok(Outcome::Refused(kernels)) } else { Err("a short table or a start beyond the last layer was accepted".into()) };
            }
            2 => {
                let mut heap = data[..words].to_vec();
                let before = heap.clone();
                let r = ntt::encode_in_place(&mut heap, lanes, log_d, start, &evals);
                return if r.is_none() && heap == before {
                    Ok(Outcome::Fallback(kernels))
                } else {
                    Err("unregistered memory was not declined cleanly".into())
                };
            }
            _ => {}
        }
        ntt::encode_in_place(&mut data[..words], lanes, log_d, start, &evals).ok_or("the GPU declined a registered encode")?;
        if data[words] != POISON {
            return Err("the word after the buffer was written".into());
        }
        if arena.mutate {
            data[rng.below(words)] ^= 1 << rng.below(64);
        }
        let mut want = vec![0u64; words];
        want[..msg_len].copy_from_slice(&msg);
        refs::transform_layers(&mut want, lanes, log_d, start, &evals);
        if let Some(i) = first_diff(&data[..words], &want) {
            return Err(format!(
                "word {i} (row {}, lane {}): gpu {:#018x} layered reference {:#018x}",
                i / lanes,
                i % lanes,
                data[i],
                want[i]
            ));
        }
        if log_d <= 6 && lanes <= 8 {
            // The definition itself: evaluate the polynomial at every point.
            let direct = refs::transform_direct(&msg, lanes, log_d);
            if let Some(i) = first_diff(&data[..words], &direct) {
                return Err(format!("word {i}: gpu {:#018x} polynomial evaluation {:#018x}", data[i], direct[i]));
            }
            rep.note("ntt: cases also checked by direct polynomial evaluation");
        }
        if kernels.is_empty() { Ok(Outcome::Skipped(&["ntt_pass1", "ntt_pass2", "ntt_pass3"])) } else { Ok(Outcome::Executed(kernels)) }
    }

    // ------------------------------------------------------------ the committed trace

    /// Fill `strips` (three strips of `stride` rows of 64 words) and return a description.
    fn fill_trace(strips: &mut [u64], stride: usize, active: usize, rng: &mut Rng) -> String {
        let mode = rng.below(10);
        if mode < 4 {
            // Valid rows for the active calls; the rest zero, or garbage in mode 3.
            strips.fill(0);
            if mode == 3 {
                fill(strips, 6, rng);
            }
            for call in 0..active {
                let cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
                let m: [u32; 16] = core::array::from_fn(|_| rng.next() as u32);
                let row = refs::witness_row(&cv, &m, rng.next(), 64, rng.next() as u32 & 0x7f);
                for (j, &w) in row.iter().enumerate() {
                    strips[((j / 64) * stride + call) * 64 + j % 64] = w;
                }
            }
            format!("trace=valid{}", if mode == 3 { "+garbage outside" } else { "" })
        } else {
            let class = rng.below(7);
            fill(strips, class, rng);
            format!("trace={}", CLASSES[class])
        }
    }

    fn par_planes<T: Send>(planes: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(planes.max(1));
        if planes < 8 {
            return (0..planes).map(f).collect();
        }
        let mut out: Vec<Option<T>> = (0..planes).map(|_| None).collect();
        let chunk = planes.div_ceil(threads);
        std::thread::scope(|s| {
            for (t, part) in out.chunks_mut(chunk).enumerate() {
                let f = &f;
                s.spawn(move || {
                    for (i, slot) in part.iter_mut().enumerate() {
                        *slot = Some(f(t * chunk + i));
                    }
                });
            }
        });
        out.into_iter().map(Option::unwrap).collect()
    }

    // ------------------------------------------------------------ first rounds

    const FIRST: &[&str] = &["transpose", "histograms", "reduce_sums"];

    fn check_first_rounds(
        strips: &[u64],
        stride: usize,
        active: usize,
        weights: &[[u64; 3]],
        pairs: &[[u64; 2]],
        sums: &[[[u64; 3]; sumcheck::SUMS]],
    ) -> Result<(), String> {
        let planes = active.div_ceil(64);
        if sums.len() != planes {
            return Err(format!("{} planes of sums for {planes} planes", sums.len()));
        }
        let bad = par_planes(planes, |p| {
            let want_pairs = refs::plane_pairs(strips, stride, p, active);
            let got_pairs = &pairs[p * refs::CARRY_BITS..(p + 1) * refs::CARRY_BITS];
            if let Some(g) = first_diff(got_pairs, &want_pairs) {
                return Some(format!(
                    "plane {p} gate {g} (adder {}, bit {}): gpu pair {:x?} reference {:x?}",
                    g / 32,
                    g % 32,
                    got_pairs[g],
                    want_pairs[g]
                ));
            }
            let want = refs::plane_sums(&want_pairs, weights);
            first_diff(&sums[p][..], &want).map(|b| format!("plane {p} sum {b}: gpu {:x?} reference {:x?}", sums[p][b], want[b]))
        });
        match bad.into_iter().flatten().next() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn case_first_rounds(rng: &mut Rng, arena: &mut Arena, _rep: &mut Report, desc: &mut String) -> CaseResult {
        let planes = match rng.below(100) {
            0..70 => 1 + rng.below(3),
            70..90 => rng.pick(&[31usize, 32, 33]),
            90..98 => rng.pick(&[63usize, 64, 65]),
            _ => rng.pick(&[255usize, 256, 257]),
        };
        let active = (planes - 1) * 64 + match rng.below(4) { 0 => 64, 1 => 1, 2 => 63, _ => 1 + rng.below(64) };
        let stride = planes * 64 + rng.pick(&[0usize, 0, 1, 64, 100]);
        let (so, po) = (rng.below(64), 2 * rng.below(32));
        let wclass = rng.below(7);
        let mode = rng.below(50);
        let strips_len = 3 * stride * 64;
        let pairs_len = planes * refs::CARRY_BITS;
        let tdesc = fill_trace(&mut arena.a.as_mut_slice()[so..so + strips_len], stride, active, rng);
        *desc = format!("planes={planes} active={active} stride={stride} {tdesc} weights={} offsets={so},{po} mode={mode}", CLASSES[wclass]);
        let mut wflat = vec![0u64; 3 * refs::CARRY_BITS];
        fill(&mut wflat, wclass, rng);
        let weights: Vec<[u64; 3]> = wflat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        arena.b.as_mut_slice()[po..po + 2 * pairs_len].fill(POISON);
        let strips = &arena.a.as_slice()[so..so + strips_len];
        let pairs = arena.b.as_mut_slice()[po..po + 2 * pairs_len].as_chunks_mut::<2>().0;
        match mode {
            0 => {
                let r = refuses(|| sumcheck::first_rounds(strips, stride, active, &weights[1..], pairs))
                    && refuses(|| sumcheck::first_rounds(strips, planes * 64 - 1, active, &weights, pairs))
                    && refuses(|| sumcheck::first_rounds(strips, stride, active, &weights, &mut pairs[1..]))
                    && refuses(|| sumcheck::first_rounds(&strips[1..], stride, active, &weights, pairs));
                return if r { Ok(Outcome::Refused(FIRST)) } else { Err("a malformed request was accepted".into()) };
            }
            1 => {
                let heap = strips.to_vec();
                let r = sumcheck::first_rounds(&heap, stride, active, &weights, pairs);
                return if r.is_none() && pairs.iter().all(|p| *p == [POISON; 2]) {
                    Ok(Outcome::Fallback(FIRST))
                } else {
                    Err("an unregistered trace was not declined cleanly".into())
                };
            }
            _ => {}
        }
        let mut sums = sumcheck::first_rounds(strips, stride, active, &weights, pairs).ok_or("the GPU declined a registered trace")?;
        if arena.mutate {
            if rng.chance(2) {
                sums[rng.below(planes)][rng.below(260)][rng.below(3)] ^= 1 << rng.below(64);
            } else {
                pairs[rng.below(pairs_len)][rng.below(2)] ^= 1 << rng.below(64);
            }
        }
        check_first_rounds(strips, stride, active, &weights, pairs, &sums)?;
        Ok(Outcome::Executed(FIRST))
    }

    // ------------------------------------------------------------ dense rows

    const DENSE: &[&str] = &["transpose", "dense_rows"];
    const ROW_F: usize = refs::USED_BITS + 1;

    /// (tables, ones, name): identity tables make each output word the bit column itself.
    fn dense_tables(mode: usize, rng: &mut Rng) -> (Vec<[u64; 3]>, Vec<[u64; 3]>, &'static str) {
        let mut ones: Vec<[u64; 3]> = (0..129).map(|_| [rng.next(), rng.next(), rng.next()]).collect();
        match mode {
            0 => {
                let t = (0..16usize).flat_map(|k| (0..256u64).map(move |b| {
                    let mut e = [0u64; 3];
                    e[k / 8] = b << (8 * (k % 8));
                    e
                })).collect();
                (t, ones, "identity")
            }
            1 => {
                let eq: Vec<[u64; 3]> = (0..128).map(|_| [rng.next(), rng.next(), rng.next()]).collect();
                let x = |a: [u64; 3], b: [u64; 3]| [a[0] ^ b[0], a[1] ^ b[1], a[2] ^ b[2]];
                let t = (0..16usize).flat_map(|k| {
                    let eq = &eq;
                    (0..256usize).map(move |b| (0..8).filter(|i| (b >> i) & 1 == 1).fold([0u64; 3], |a, i| x(a, eq[8 * k + i])))
                }).collect();
                for n in 0..=128 {
                    ones[n] = eq[..n].iter().fold([0u64; 3], |a, &e| x(a, e));
                }
                (t, ones, "eq")
            }
            _ => ((0..4096).map(|_| [rng.next(), rng.next(), rng.next()]).collect(), ones, "random"),
        }
    }

    fn check_dense(strips: &[u64], stride: usize, active: usize, tables: &[[u64; 3]], ones: &[[u64; 3]], out: &[u64]) -> Result<(), String> {
        let rows = active.div_ceil(128);
        let bad = par_planes(rows, |r| {
            let cols = refs::row_columns(strips, stride, r);
            let got = &out[r * ROW_F * 3..(r + 1) * ROW_F * 3];
            for (c, col) in cols.iter().enumerate() {
                let mut want = [0u64; 3];
                for k in 0..16 {
                    let byte = (col[k / 8] >> (8 * (k % 8))) & 255;
                    let t = tables[k * 256 + byte as usize];
                    want = [want[0] ^ t[0], want[1] ^ t[1], want[2] ^ t[2]];
                }
                if got[3 * c..3 * c + 3] != want {
                    return Some(format!("row {r} coordinate {c}: gpu {:x?} reference {want:x?}", &got[3 * c..3 * c + 3]));
                }
            }
            let n = (active - (128 * r).min(active)).min(128);
            (got[3 * refs::USED_BITS..] != ones[n]).then(|| format!("row {r} selector word: gpu {:x?} reference ones[{n}] {:x?}", &got[3 * refs::USED_BITS..], ones[n]))
        });
        match bad.into_iter().flatten().next() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn case_dense_rows(rng: &mut Rng, arena: &mut Arena, rep: &mut Report, desc: &mut String) -> CaseResult {
        let rows = match rng.below(100) {
            0..75 => 1 + rng.below(3),
            75..90 => rng.pick(&[15usize, 16, 17]),
            90..97 => rng.pick(&[31usize, 32, 33]),
            97..99 => rng.pick(&[63usize, 64, 65]),
            _ => rng.pick(&[127usize, 128, 129]),
        };
        let active = (rows - 1) * 128 + match rng.below(4) { 0 => 128, 1 => 1, 2 => 65, _ => 1 + rng.below(128) };
        let stride = rows * 128 + rng.pick(&[0usize, 0, 1, 64, 100]);
        let (so, oo) = (rng.below(64), rng.below(64));
        let mode = rng.below(50);
        let strips_len = 3 * stride * 64;
        let out_len = rows * ROW_F * 3;
        let tdesc = fill_trace(&mut arena.a.as_mut_slice()[so..so + strips_len], stride, active, rng);
        let (tables, ones, tname) = dense_tables(rng.below(3), rng);
        *desc = format!("rows={rows} active={active} stride={stride} {tdesc} tables={tname} offsets={so},{oo} mode={mode}");
        arena.b.as_mut_slice()[oo..oo + out_len + 1].fill(POISON);
        let strips = &arena.a.as_slice()[so..so + strips_len];
        let out = &mut arena.b.as_mut_slice()[oo..oo + out_len + 1];
        match mode {
            0 => {
                let r = refuses(|| sumcheck::dense_rows(strips, stride, active, &tables[1..], &ones, &mut out[..out_len]))
                    && refuses(|| sumcheck::dense_rows(strips, stride, active, &tables, &ones[1..], &mut out[..out_len]))
                    && refuses(|| sumcheck::dense_rows(strips, stride, active, &tables, &ones, &mut out[..out_len + 1]))
                    && refuses(|| sumcheck::dense_rows(strips, rows * 128 - 1, active, &tables, &ones, &mut out[..out_len]))
                    && refuses(|| sumcheck::dense_rows(&strips[1..], stride, active, &tables, &ones, &mut out[..out_len]));
                return if r { Ok(Outcome::Refused(DENSE)) } else { Err("a malformed request was accepted".into()) };
            }
            1 => {
                let heap = strips.to_vec();
                let r = sumcheck::dense_rows(&heap, stride, active, &tables, &ones, &mut out[..out_len]);
                return if r.is_none() && out.iter().all(|&w| w == POISON) {
                    Ok(Outcome::Fallback(DENSE))
                } else {
                    Err("an unregistered trace was not declined cleanly".into())
                };
            }
            _ => {}
        }
        sumcheck::dense_rows(strips, stride, active, &tables, &ones, &mut out[..out_len]).ok_or("the GPU declined a registered trace")?;
        if out[out_len] != POISON {
            return Err("the word after the rows was written".into());
        }
        if arena.mutate {
            out[rng.below(out_len)] ^= 1 << rng.below(64);
        }
        check_dense(strips, stride, active, &tables, &ones, &out[..out_len])?;
        if tname == "identity" {
            rep.note("transpose: bit planes observed exactly through identity tables");
        }
        Ok(Outcome::Executed(DENSE))
    }

    // ------------------------------------------------------------ production shapes

    fn large(rep: &mut Report, seed: u64) {
        let mut rng = case_rng(seed, "large", 0);
        let done = |rep: &mut Report, name: &str, kernels: &'static [&'static str], r: Result<(), String>| match r {
            Ok(()) => {
                println!("large {name}: ok");
                for k in kernels {
                    rep.tallies.entry(k).or_default().executed += 1;
                }
                rep.note(&format!("large: {name}"));
            }
            Err(e) => {
                println!("FAIL large {name}: {e}");
                for k in kernels {
                    rep.tallies.entry(k).or_default().failed += 1;
                }
                rep.failures.push(format!("large {name}: {e}"));
            }
        };
        // The base encode of 1,024 signatures: 2^22 rows of 56 words from layer 1,
        // with the 54-lane message transposed on the GPU first.
        let r = (|| {
            let (log_d, lanes, n_lanes, start) = (22usize, 56usize, 54usize, 1usize);
            let rows = 1usize << (log_d - start);
            let mut msg = SharedBuffer::zeroed(n_lanes * rows).ok_or("no GPU")?;
            fill(msg.as_mut_slice(), 6, &mut rng);
            let mut data = SharedBuffer::zeroed(lanes << log_d).ok_or("no GPU")?;
            ntt::transpose_lane_major(msg.as_slice(), &mut data.as_mut_slice()[..lanes * rows], n_lanes, lanes, log_d - start).ok_or("transpose declined")?;
            let pad = lanes - n_lanes;
            let m = msg.as_slice();
            let d = data.as_slice();
            for row in 0..rows {
                for lane in 0..lanes {
                    let want = if lane < pad { 0 } else { m[(lanes - 1 - lane) * rows + row] };
                    if d[row * lanes + lane] != want {
                        return Err(format!("transpose row {row} lane {lane}"));
                    }
                }
            }
            let evals = refs::evals(log_d);
            let mut want = vec![0u64; lanes << log_d];
            want[..lanes * rows].copy_from_slice(&d[..lanes * rows]);
            ntt::encode_in_place(data.as_mut_slice(), lanes, log_d, start, &evals).ok_or("encode declined")?;
            // The reference's layers are independent across the 2^start blocks' rows; run it whole.
            refs::transform_layers(&mut want, lanes, log_d, start, &evals);
            match first_diff(data.as_slice(), &want) {
                None => Ok(()),
                Some(i) => Err(format!("word {i}: gpu {:#x} reference {:#x}", data.as_slice()[i], want[i])),
            }
        })();
        done(rep, "ntt 2^22 x 56 from layer 1 with a 54-lane transpose", &["ntt_transpose", "ntt_pass3"], r);
        // The first rounds and the dense rows of 1,024 signatures: 574,464 calls.
        let (planes, stride) = (8976usize, 8976 * 64);
        let active = planes * 64 - 37;
        let mut trace = SharedBuffer::zeroed(3 * stride * 64).expect("a GPU");
        {
            let strips = trace.as_mut_slice();
            for call in 0..active {
                let cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
                let m: [u32; 16] = core::array::from_fn(|_| rng.next() as u32);
                let row = refs::witness_row(&cv, &m, rng.next(), 64, 0x1b);
                for (j, &w) in row.iter().enumerate() {
                    strips[((j / 64) * stride + call) * 64 + j % 64] = w;
                }
            }
        }
        let r = (|| {
            let mut store = SharedBuffer::zeroed(2 * planes * refs::CARRY_BITS).ok_or("no GPU")?;
            let weights: Vec<[u64; 3]> = (0..refs::CARRY_BITS).map(|_| [rng.next(), rng.next(), rng.next()]).collect();
            let pairs = store.as_mut_slice().as_chunks_mut::<2>().0;
            let sums = sumcheck::first_rounds(trace.as_slice(), stride, active, &weights, pairs).ok_or("declined")?;
            check_first_rounds(trace.as_slice(), stride, active, &weights, pairs, &sums)
        })();
        done(rep, "first rounds of 8,976 planes", FIRST, r);
        let r = (|| {
            let rows = active.div_ceil(128);
            let mut out = SharedBuffer::zeroed(rows * ROW_F * 3).ok_or("no GPU")?;
            let (tables, ones, _) = dense_tables(1, &mut rng);
            sumcheck::dense_rows(trace.as_slice(), stride, active, &tables, &ones, out.as_mut_slice()).ok_or("declined")?;
            check_dense(trace.as_slice(), stride, active, &tables, &ones, out.as_slice())
        })();
        done(rep, "4,488 dense rows", DENSE, r);
        drop(trace);
        // The base commitment's leaves: 2^22 rows of 448 bytes, registered, with twelve parent levels.
        let r = (|| {
            let (count, bytes) = (1usize << 22, 448usize);
            let mut data = SharedBuffer::zeroed(count * bytes / 8).ok_or("no GPU")?;
            fill(data.as_mut_slice(), 6, &mut rng);
            let cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
            let node_cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
            let rows = bytes_of(data.as_slice());
            let mut tree = crosslink_metal::tree(Leaf { bytes, cv, start: true }, count).ok_or("no GPU")?;
            let block = count / 16;
            for b in [5usize, 0, 15, 3, 9, 1, 2, 14, 4, 6, 13, 7, 8, 12, 10, 11] {
                if !tree.leaves(b * block, &rows[b * block * bytes..(b + 1) * block * bytes]) {
                    return Err("registered rows were not located".into());
                }
            }
            let got = tree.levels(node_cv, 0).expect("GPU levels");
            let mut level = par_planes(count, |i| refs::chain(&cv, &rows[i * bytes..(i + 1) * bytes], true));
            let mut want = level.clone();
            while level.len() > crosslink_metal::TOP_NODES {
                level = level.chunks_exact(2).map(|p| refs::chain(&node_cv, p.as_flattened(), true)).collect();
                want.extend_from_slice(&level);
            }
            match first_diff(&got, &want) {
                None => Ok(()),
                Some(i) => Err(format!("digest {i}")),
            }
        })();
        done(rep, "chain over 2^22 leaves of 448 bytes and twelve parent levels", &["chain"], r);
    }

    // ------------------------------------------------------------ driver

    type Case = fn(&mut Rng, &mut Arena, &mut Report, &mut String) -> CaseResult;
    const FAMILIES: [(&str, Case); 5] = [
        ("chain", case_chain),
        ("ntt_transpose", case_ntt_transpose),
        ("ntt", case_ntt),
        ("first_rounds", case_first_rounds),
        ("dense_rows", case_dense_rows),
    ];

    fn self_test() {
        let mut rng = Rng(0x5eed);
        assert!(std::arch::is_aarch64_feature_detected!("aes"), "the fast multiply needs PMULL");
        for _ in 0..10_000 {
            let (a, b) = (rng.next(), rng.next());
            assert_eq!(refs::mul(a, b), refs::mul_slow(a, b), "PMULL and bitwise products agree");
        }
        assert_eq!(refs::mul(1 << 63, 2), 0x1b);
        assert_eq!(refs::mul(0x1234_5678_9abc_def1, refs::inv(0x1234_5678_9abc_def1)), 1);
        // The schedule generated from the permutation is the table in blake3.metal.
        assert_eq!(refs::schedule(1), [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]);
        assert_eq!(refs::schedule(6), [11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13]);
        // The scalar compression is BLAKE3's: a keyed hash of one to sixteen blocks.
        for blocks in 1..=16usize {
            let key: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
            let data: Vec<u8> = (0..64 * blocks).map(|_| rng.next() as u8).collect();
            assert_eq!(
                &refs::chain(&key, &data, true),
                blake3::keyed_hash(&refs::words_to_bytes(&key), &data).as_bytes(),
                "{blocks} blocks"
            );
        }
        // A valid row's carries reproduce its own additions.
        let cv: [u32; 8] = core::array::from_fn(|_| rng.next() as u32);
        let m: [u32; 16] = core::array::from_fn(|_| rng.next() as u32);
        let (out, _) = refs::compress_carries(&cv, &m, 7, 64, 0x1b);
        let row = refs::witness_row(&cv, &m, 7, 64, 0x1b);
        let mut w = [0u32; refs::IO_WORDS + refs::ADDS];
        for j in 0..refs::ROW_WORDS {
            w[2 * j] = row[j] as u32;
            w[2 * j + 1] = (row[j] >> 32) as u32;
        }
        assert_eq!(&w[28..36], &out);
        // Second oracle for the twiddle table and the transform: the Metal crate's own
        // scalar statement, which shares authorship with the kernel.
        for l in 1..=12 {
            assert_eq!(refs::evals(l), ntt::reference::evals(l), "eval table of {l} layers");
        }
        for (log_d, lanes, start) in [(5usize, 3usize, 1usize), (6, 2, 0), (4, 5, 2), (6, 1, 3)] {
            let msg: Vec<u64> = (0..lanes << (log_d - start)).map(|_| rng.next()).collect();
            let direct = refs::transform_direct(&msg, lanes, log_d);
            let mut layered = vec![0u64; lanes << log_d];
            layered[..msg.len()].copy_from_slice(&msg);
            let mut theirs = layered.clone();
            refs::transform_layers(&mut layered, lanes, log_d, start, &refs::evals(log_d));
            ntt::reference::transform(&mut theirs, lanes, log_d, start, &ntt::reference::evals(log_d));
            assert_eq!(direct, layered, "polynomial evaluation and the layered reference agree");
            assert_eq!(layered, theirs, "and so does the Metal crate's scalar statement");
        }
        println!("self-test: references agree with blake3 1.8.9, the polynomial definition and each other");
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let get = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
        let has = |name: &str| args.iter().any(|a| a == name);
        let kernel = get("--kernel").unwrap_or_else(|| "all".into());
        let cases: u64 = get("--cases").map_or(1000, |v| v.parse().expect("--cases N"));
        let seed: u64 = get("--seed").map_or(1, |v| v.parse().expect("--seed S"));
        let only: Option<u64> = get("--case").map(|v| v.parse().expect("--case I"));
        let mutate = has("--mutate");
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET_PANICS.load(Ordering::SeqCst) {
                default_hook(info);
            }
        }));
        // The device this process will use, straight from Metal.
        let device = metal::Device::system_default().expect("no Metal device: nothing can be tested on hardware");
        println!(
            "device: {} (registry id {:#x}, low power {}, headless {}, unified memory {}); process arch {}",
            device.name(),
            device.registry_id(),
            device.is_low_power(),
            device.is_headless(),
            device.has_unified_memory(),
            std::env::consts::ARCH
        );
        assert_eq!(std::env::consts::ARCH, "aarch64", "a native arm64 process is required");
        assert!(std::env::var_os("CROSSLINK_NO_GPU").is_none(), "CROSSLINK_NO_GPU is set: no kernel would run");
        assert!(crosslink_metal::available(), "the Metal crate found no usable device");
        println!(
            "validation: MTL_DEBUG_LAYER={:?} MTL_SHADER_VALIDATION={:?}",
            std::env::var("MTL_DEBUG_LAYER").ok(),
            std::env::var("MTL_SHADER_VALIDATION").ok()
        );
        println!("seed: {seed}  cases per family: {cases}  kernel: {kernel}  mutate: {mutate}");
        self_test();
        let mut arena = Arena {
            a: SharedBuffer::zeroed(ARENA_WORDS).expect("a GPU"),
            b: SharedBuffer::zeroed(ARENA_WORDS).expect("a GPU"),
            evals: BTreeMap::new(),
            mutate,
        };
        let mut rep = Report::default();
        let scratch = std::env::var("CROSSLINK_HW_SCRATCH").unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
        let mut caught = 0u64;
        for (name, case) in FAMILIES {
            if kernel != "all" && kernel != name {
                continue;
            }
            let t0 = std::time::Instant::now();
            let range = match only {
                Some(i) => i..i + 1,
                None => 0..cases,
            };
            for i in range {
                let mut rng = case_rng(seed, name, i);
                let mut desc = String::new();
                let result = match catch_unwind(AssertUnwindSafe(|| case(&mut rng, &mut arena, &mut rep, &mut desc))) {
                    Ok(r) => r,
                    Err(_) => Err("the case panicked".into()),
                };
                if only.is_some() {
                    println!("case {name} {i}: {desc}");
                }
                let mut bump = |ks: &[&'static str], f: fn(&mut Tally)| {
                    for k in ks {
                        f(rep.tallies.entry(k).or_default());
                    }
                };
                match result {
                    Ok(Outcome::Executed(ks)) => bump(ks, |t| t.executed += 1),
                    Ok(Outcome::Refused(ks)) => bump(ks, |t| t.refused += 1),
                    Ok(Outcome::Fallback(ks)) => bump(ks, |t| t.fallback += 1),
                    Ok(Outcome::Skipped(ks)) => bump(ks, |t| t.skipped += 1),
                    Err(e) => {
                        if mutate {
                            caught += 1;
                            continue;
                        }
                        let replay = format!("fuzz --kernel {name} --seed {seed} --case {i}");
                        println!("FAIL {name} case {i} seed {seed}: {desc}\n  {e}\n  replay: {replay}");
                        let path = format!("{scratch}/fail-{name}-{seed}-{i}.tsv");
                        let _ = std::fs::write(&path, format!("kernel\t{name}\nseed\t{seed}\ncase\t{i}\nshape\t{desc}\nfirst divergence\t{e}\nreplay\t{replay}\n"));
                        rep.failures.push(format!("{name} case {i}: {e}"));
                        // The family's kernels: attribute the failure to all of them.
                        let ks: &[&'static str] = match name {
                            "chain" => &["chain"],
                            "ntt_transpose" => &["ntt_transpose"],
                            "ntt" => &["ntt_pass1", "ntt_pass2", "ntt_pass3"],
                            "first_rounds" => FIRST,
                            _ => DENSE,
                        };
                        bump(ks, |t| t.failed += 1);
                    }
                }
            }
            println!("{name}: {:.1} s", t0.elapsed().as_secs_f64());
        }
        if has("--large") {
            large(&mut rep, seed);
        }
        let mut table = String::from("kernel\texecuted\trefused\tfallback\tfailed\tskipped\n");
        for (k, t) in &rep.tallies {
            table += &format!("{k}\t{}\t{}\t{}\t{}\t{}\n", t.executed, t.refused, t.fallback, t.failed, t.skipped);
        }
        print!("{table}");
        for (k, n) in &rep.notes {
            println!("note\t{k}\t{n}");
        }
        if let Some(path) = get("--out") {
            let notes: String = rep.notes.iter().map(|(k, n)| format!("note\t{k}\t{n}\n")).collect();
            std::fs::write(&path, format!("# device {} seed {seed} cases {cases} kernel {kernel}\n{table}{notes}", device.name())).expect("write --out");
        }
        if mutate {
            let ran: u64 = rep.tallies.values().map(|t| t.executed).sum();
            println!("mutation check: {caught} corrupted outputs were caught; {ran} kernel executions slipped through");
            std::process::exit(if ran == 0 && caught > 0 { 0 } else { 1 });
        }
        if !rep.failures.is_empty() {
            println!("{} FAILURES", rep.failures.len());
            std::process::exit(1);
        }
        println!("all compared outputs match");
    }
}
