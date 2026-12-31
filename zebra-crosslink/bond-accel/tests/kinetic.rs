//! The kinetic tournament agrees with brute force: after random inserts, updates and removals
//! and a rising price, the lines at or above a threshold are exactly those a scan finds.

use std::collections::BTreeMap;

use bond_accel::kinetic::Kinetic;
use num_bigint::BigUint;
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;

#[test]
fn kinetic_matches_brute_force() {
    let mut rng = ChaCha20Rng::seed_from_u64(3);
    let mut work = 0;
    for round in 0..80 {
        let mut k = Kinetic::new();
        let mut lines: BTreeMap<u32, (u128, u128)> = BTreeMap::new();
        // Price t / sh, rising: sh fixed, t grows. Slopes are shares, intercepts zats.
        let sh: u128 = 1 << 40;
        let mut t: u128 = 1 << 40;
        k.advance(t, sh);
        let small = round % 2 == 0;
        // Every fourth round, slopes and intercepts are comparable at the prices reached, so lines
        // cross while the run is going and certificates fail mid-run.
        let crossing = round % 4 >= 2;
        let (s_max, b_max, step_max): (u128, u128, u128) = if crossing { (1 << 12, 1 << 20, 1 << 44) } else { (1 << 44, 1 << 20, 1 << 36) };
        for step in 0..600 {
            match rng.random_range(0..10) {
                0..=4 => {
                    let f = rng.random_range(0..if small { 8 } else { 200 });
                    let line = (rng.random_range(0..s_max), rng.random_range(0..b_max));
                    lines.insert(f, line);
                    k.upsert(f, line.0, line.1);
                }
                5 => {
                    if let Some(&f) = lines.keys().nth(rng.random_range(0..lines.len().max(1))) {
                        lines.remove(&f);
                        k.remove(f);
                    }
                }
                _ => {
                    t += rng.random_range(0..step_max);
                    k.advance(t, sh);
                }
            }
            let threshold: u128 = rng.random_range(0..if crossing { 1u128 << 24 } else { 1u128 << 22 });
            let mut expect: Vec<(BigUint, u32)> = lines
                .iter()
                .map(|(&f, &(s, b))| (BigUint::from(s) * BigUint::from(t) + BigUint::from(b) * BigUint::from(sh), f))
                .filter(|(v, _)| *v >= BigUint::from(threshold) * BigUint::from(sh))
                .collect();
            expect.sort_by(|a, b| b.cmp(a));
            let expect: Vec<u32> = expect.into_iter().map(|(_, f)| f).collect();
            assert_eq!(k.at_least(threshold, &[]), expect, "round {round} step {step}: lines at or above {threshold}");
        }
        work += k.work;
    }
    println!("node recomputations over all rounds: {work}");
}
