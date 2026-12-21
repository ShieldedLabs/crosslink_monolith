//! Experimental full verification of two flat v5 proofs. The circuit and
//! protocol under development here are separate from the partial WHIR merge.
use super::*;
use crate::gkr;
use native_blake3::engine::Triple;

mod arith;
mod proof;
use arith::{Builder, W};
use proof::Session;

#[cfg(test)]
mod tests {
    use super::*;
    use proof::Program;

    struct Example {
        private: Option<u64>,
        expected: u64,
    }
    impl Program for Example {
        fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
            let v: W<'_> = b.word(self.private.unwrap_or_default());
            assert_eq!(v.base(), self.private.unwrap_or_default());
            assert_eq!(v.value(), F::new(v.base(), 0, 0));
            assert!(std::ptr::eq(v.builder(), b));
            let f = b.element(F::new(1, 2, 3));
            let mut input = std::array::from_fn(|j| b.num(j as u64 * 37 + 3));
            input[3] = v;
            input[13] = b.num(64 | (27 << 32));
            let hash = b.compress(input);
            let x = ((f + v) * hash[7] + hash[0] + b.k(F::new(3, 4, 5))).pin();
            let bit = b.bit(true);
            s.flush(b)?;
            let mut next = input;
            next[..4].copy_from_slice(&hash[4..]);
            let y = b.compress(next);
            assert_eq!(b.size().calls, 2);
            let l = hash[3] + hash[7] + y[1] + y[6] + v;
            l.equal(b.num(self.expected));
            (x + x * bit).is_zero();
            y[0].nonzero();
            s.flush(b)
        }
    }

    #[test]
    fn stacked_arithmetic_and_xof() -> Result<()> {
        let private = 98765u64;
        let mut input: [u64; 14] = std::array::from_fn(|j| j as u64 * 37 + 3);
        input[3] = private;
        input[13] = 64 | (27 << 32);
        let eval = |i: [u64; 14]| -> [u64; 8] {
            let input = std::array::from_fn(|j| (i[j / 2] >> (32 * (j % 2))) as u32);
            let out = engine::compress_xof(&input);
            std::array::from_fn(|j| out[2 * j] as u64 | ((out[2 * j + 1] as u64) << 32))
        };
        let h = eval(input);
        input[..4].copy_from_slice(&h[4..]);
        let g = eval(input);
        let expected = h[3] ^ h[7] ^ g[1] ^ g[6] ^ private;
        let iv = Digest([12; 32]);
        let seed = Digest([17; 32]);
        let p = Example {
            private: Some(private),
            expected,
        };
        let v = Example {
            private: None,
            expected,
        };
        let bad = Example {
            private: None,
            expected: expected ^ 1,
        };
        let proof = proof::prove(&p, iv, seed)?;
        proof::verify(&v, iv, seed, &proof)?;
        assert!(proof::verify(&bad, iv, seed, &proof).is_err());
        assert!(proof::verify(&v, seed, iv, &proof).is_err());
        assert!(
            proof::prove(
                &Example {
                    private: Some(private ^ 1),
                    expected
                },
                iv,
                seed
            )
            .is_err()
        );
        for i in [0, proof.len() / 2, proof.len() - 1] {
            let mut altered = proof.clone();
            altered[i] ^= 1;
            assert!(proof::verify(&v, iv, seed, &altered).is_err());
        }
        assert!(proof::verify(&v, iv, seed, &proof[..proof.len() - 1]).is_err());
        let mut extended = proof;
        extended.push(0);
        assert!(proof::verify(&v, iv, seed, &extended).is_err());
        Ok(())
    }
}
