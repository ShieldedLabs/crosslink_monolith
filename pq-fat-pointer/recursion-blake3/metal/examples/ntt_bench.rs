//! Time the GPU encode at a given size: `ntt_bench LOG_D LANES [START]`.
#[cfg(target_os = "macos")]
fn main() {
    use crosslink_metal::ntt::{encode_in_place, reference};
    use crosslink_metal::sumcheck::SharedBuffer;
    let args: Vec<String> = std::env::args().collect();
    let log_d: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(22);
    let lanes: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(56);
    let start: usize = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(1);
    let evals = reference::evals(log_d);
    let mut shared = SharedBuffer::zeroed(lanes << log_d).expect("a GPU");
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    for w in &mut shared.as_mut_slice()[..lanes << (log_d - start)] {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        *w = seed;
    }
    // Pipelines compile on the first call.
    let mut small = SharedBuffer::zeroed(16 << 10).expect("a GPU");
    encode_in_place(small.as_mut_slice(), 16, 10, 1, &reference::evals(10)).expect("warm");
    for _ in 0..3 {
        let t = std::time::Instant::now();
        encode_in_place(shared.as_mut_slice(), lanes, log_d, start, &evals).expect("encode");
        println!("2^{log_d} rows x {lanes} lanes from layer {start}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {}
