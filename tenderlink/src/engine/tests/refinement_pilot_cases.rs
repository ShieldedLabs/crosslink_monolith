//! Common accepted weight domains. The large cases exercise mathematical
//! thresholds near the engine's machine-arithmetic configuration bound.
pub(super) fn weights() -> Vec<[u64; 4]> {
    let mut cases: Vec<_> = (0..81)
        .map(|mut n| {
            std::array::from_fn(|_| {
                let w = n % 3 + 1;
                n /= 3;
                w
            })
        })
        .collect();
    let limit = u64::MAX / 3;
    let third = limit / 3;
    cases.extend([
        [limit - 3, 1, 1, 1],
        [1, limit - 3, 1, 1],
        [1, 1, limit - 3, 1],
        [third, third, third - 1, 1],
        [third, third - 1, third, 1],
        [third - 1, third, third, 1],
    ]);
    cases
}
