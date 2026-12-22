//! `reference::transform` on the shapes and inputs of NttCases.lean, one line a shape.
#[cfg(target_os = "macos")]
fn main() {
    use crosslink_metal::ntt::reference;
    for (log_d, n, start) in [(3usize, 2usize, 1usize), (4, 1, 1), (5, 3, 1), (6, 2, 1), (6, 3, 2), (7, 5, 1), (9, 2, 1), (10, 1, 3)] {
        let mut data = vec![0u64; n << log_d];
        for (i, w) in data[..n << (log_d - start)].iter_mut().enumerate() {
            let v = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            *w = v ^ (v >> 29);
        }
        reference::transform(&mut data, n, log_d, start, &reference::evals(log_d));
        let words: Vec<String> = data.iter().map(|w| format!("{w:016x}")).collect();
        println!("{log_d} {n} {start} {}", words.join(" "));
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the reference lives in the macOS-only ntt module of crosslink-metal");
    std::process::exit(2);
}
