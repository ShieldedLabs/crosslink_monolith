fn prior_active(point: &[F], n: usize) -> F {
    if n == 1 << point.len() {
        return F::ONE;
    }
    point.iter().enumerate().fold(F::ZERO, |v, (i, &x)| {
        if n >> i & 1 == 0 {
            (F::ONE + x) * v
        } else {
            F::ONE + x + x * v
        }
    })
}
fn main() {
    let mut count = 0;
    for log in 0..=11 {
        for point in [
            vec![F::ZERO; log],
            vec![F::ONE; log],
            (0..log as u64).map(|i| F::new(i % 2, 0, 0)).collect(),
            (0..log as u64)
                .map(|i| F::new(3 * i + 1, 9 * i, 7))
                .collect(),
        ] {
            let mut total = F::ZERO;
            for n in 0..=1 << log {
                assert_eq!(active_weight(&point, n), prior_active(&point, n));
                assert_eq!(active_weight(&point, n), total);
                count += 1;
                let mut w = F::ONE;
                for (i, &x) in point.iter().enumerate() {
                    w = w * if n >> i & 1 == 0 { F::ONE + x } else { x };
                }
                total += w;
            }
        }
    }
    println!("{} cases", count);
}
