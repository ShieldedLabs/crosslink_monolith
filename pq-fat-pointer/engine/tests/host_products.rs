//! Compare runtime field products with the portable verifier's carry-less
//! product, reducing one high bit at a time. The extension reference uses
//! schoolbook multiplication, independently of the six-product runtime path.
use verifier::{E, K, clmul};

fn base(a: u64, b: u64) -> u64 {
    let mut p = clmul(a, b);
    for i in (64..128).rev() {
        if p >> i != 0 {
            p ^= ((1u128 << 64) | 0x1b) << (i - 64);
        }
    }
    p as u64
}

fn check(a: E, b: E) {
    let mut p = [0; 5];
    for (i, x) in [a.c0, a.c1, a.c2].into_iter().enumerate() {
        for (j, y) in [b.c0, b.c1, b.c2].into_iter().enumerate() {
            p[i + j] ^= base(x, y);
        }
    }
    // y³ = y + 1 and y⁴ = y² + y.
    assert_eq!(a * b, E::new(p[0] ^ p[3], p[1] ^ p[3] ^ p[4], p[2] ^ p[4]));
    assert_eq!(K(a.c0) * K(b.c0), K(p[0]));
    assert_eq!(
        a * K(b.c0),
        E::new(p[0], base(a.c1, b.c0), base(a.c2, b.c0))
    );
}

#[test]
fn all_monomials_and_extreme_values() {
    for x in 0..64 {
        for y in 0..64 {
            let (a, b) = (1u64 << x, 1u64 << y);
            assert_eq!(clmul(a, b), 1u128 << (x + y));
            assert_eq!(K(a) * K(b), K(base(a, b)));
        }
    }
    let edge = [0, 1, 1 << 63, u64::MAX, 0x5555_5555_5555_5555];
    for a in edge {
        for b in edge {
            check(E::new(a, !a, b), E::new(b, a, !b));
        }
    }
}

#[test]
fn extension_and_mixed_products() {
    let mut seed = 0xe7d1_14a9_d05f_a987u64;
    let mut word = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..4096 {
        check(
            E::new(word(), word(), word()),
            E::new(word(), word(), word()),
        );
    }
}
