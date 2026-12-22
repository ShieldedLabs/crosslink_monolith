//! Isolated throughput of the 64-row BitFold used in BLAKE3 and WHIR.
use primitives::{bit_fold::BitFold, field::F192};
use std::{hint::black_box, time::Instant};

fn measure<const N: usize>() {
    let mut seed = 0x6728_79a1_ea3c_d4c9u64;
    let mut rand = || {
        seed ^= seed << 7;
        seed ^= seed >> 9;
        seed ^= seed << 8;
        seed
    };
    let weights = (0..8 * N)
        .map(|_| F192::new(rand(), rand(), rand()))
        .collect::<Vec<_>>();
    let fold = BitFold::new(&weights);
    let cols: [[u8; 64]; N] = std::array::from_fn(|_| std::array::from_fn(|_| rand() as u8));
    let mut out = [F192::ZERO; 64];
    fold.fold_columns(&cols, &mut out);
    for (row, &v) in out.iter().enumerate() {
        let expected = weights
            .iter()
            .enumerate()
            .filter(|(i, _)| cols[i / 8][row] & (1 << (i % 8)) != 0)
            .map(|(_, w)| *w)
            .sum::<F192>();
        assert_eq!(v, expected);
    }
    let n = 262144 / N;
    let start = Instant::now();
    for _ in 0..n {
        fold.fold_columns(black_box(&cols), black_box(&mut out));
    }
    println!("{N},{:.3}", start.elapsed().as_secs_f64() * 1e9 / n as f64);
}
fn main() {
    measure::<8>();
    measure::<16>();
    measure::<32>();
    measure::<64>();
    measure::<128>();
}
