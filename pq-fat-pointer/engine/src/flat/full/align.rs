//! Check the low 16 bits of each 64-bit roster and hint word for the
//! unaligned input to the child transcript. The high part follows by
//! subtracting those bits and dividing by X^16 in the binary base field.
//!
//! At a fresh row point let e_i be the equality weights. The prover sends
//! the 64 bit slices S_j = sum_i e_i bit_j(word_i). After those slices
//! are fixed, draw a random binary-linear map Phi on the extension field.
//! The two equations below reduce to linear claims on the committed words.
//!
//!   sum_i Phi(e_i) word_i = sum_{j<64} X^j Phi(S_j)
//!   sum_i e_i low_i       = sum_{j<16} X^j S_j
//!
//! Each candidate slice error contributes its binary coordinates at distinct
//! base powers of X to the coefficients of Phi. The second equation uses
//! that same set of slices. This probabilistic reduction needs its own
//! security accounting, separate from correctness on honest assignments.
use super::*;

fn slices(words: &[arith::Source], weights: &[F]) -> [F; 64] {
    let mut out = [F::ZERO; 64];
    for (&w, &e) in words.iter().zip(weights) {
        let mut bits = w.v.c0;
        while bits != 0 {
            out[bits.trailing_zeros() as usize] += e;
            bits &= bits - 1;
        }
    }
    out
}

fn apply(v: F, basis: &[F]) -> F {
    let mut value = F::ZERO;
    for (mut bits, part) in v.to_limbs().into_iter().zip(basis.chunks_exact(64)) {
        while bits != 0 {
            value += part[bits.trailing_zeros() as usize];
            bits &= bits - 1;
        }
    }
    value
}

pub(super) fn check(session: &mut Session<'_, '_>, words: &[W<'_>], low: &[W<'_>]) -> Result<()> {
    assert_eq!(low.len(), words.len());
    let b = words[0].builder();
    if b.values() {
        ensure!(
            words
                .iter()
                .zip(low)
                .all(|(&w, &v)| w.base() & 0xffff == v.base()),
            "incorrect BLAKE3 word split"
        );
    }
    if b.mode() == arith::Mode::Count {
        return Ok(());
    }
    let to_ports = |ws: &[W<'_>]| ws.iter().copied().map(W::source).collect::<Vec<_>>();
    let (words, low) = (to_ports(words), to_ports(low));
    if b.mode() == arith::Mode::Witness {
        b.record(proof::Step::Align(words, low));
        return Ok(());
    }
    reduce(session, &words, &low)
}

pub(super) fn reduce(
    session: &mut Session<'_, '_>,
    words: &[arith::Source],
    low: &[arith::Source],
) -> Result<()> {
    let n = words.len().next_power_of_two().ilog2() as usize;
    let (eq, s, basis, z, mix, out) = match session {
        Session::Prepare => unreachable!(),
        Session::Write(ps, out, _) => {
            let eq = eq_table_serial(&ps.sample_vec(n));
            let s = slices(words, &eq);
            ps.add_scalars(&s);
            (eq, s, ps.sample_vec(192), ps.sample(), ps.sample(), out)
        }
        Session::Read(t, out, _) => {
            let eq = eq_table_serial(&samples(t, n));
            let mut s = [F::ZERO; 64];
            for v in &mut s {
                *v = from_scalar(t.next_scalar()?);
            }
            (
                eq,
                s,
                samples(t, 192),
                from_scalar(t.sample()),
                from_scalar(t.sample()),
                out,
            )
        }
    };
    let mut packed = F::ZERO;
    let mut lo = F::ZERO;
    for (j, &v) in s.iter().enumerate() {
        let power = F64(1 << j);
        packed += apply(v, &basis).mul_base(power);
        if j < 16 {
            lo += v.mul_base(power);
        }
    }
    out.target += mix * (packed + z * lo);
    let low_mix = mix * z;
    for ((&w, &v), e) in words.iter().zip(low).zip(eq) {
        w.forward(out, mix * apply(e, &basis));
        v.forward(out, low_mix * e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proof::Program;

    struct Split {
        invalid: Option<usize>,
    }
    impl Program for Split {
        fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
            let mut words = Vec::new();
            let mut low = Vec::new();
            for i in 0..67 {
                let value = if i < 64 {
                    1u64 << i
                } else if i == 64 {
                    u64::MAX
                } else {
                    0
                };
                let a = b.word(value);
                a.equal(b.num(value));
                let error = if self.invalid == Some(i) {
                    1u64 << (i % 64)
                } else {
                    0
                };
                let v = b.word((value & 0xffff) ^ error);
                words.push(a);
                low.push(v);
            }
            // The checker has no access to the supplied values. Also
            // exercise a wrong port at verification under the same IV.
            if let (Some(i), Session::Read(..)) = (self.invalid, &*s) {
                low[i] = b.num(0x1234);
            }
            check(s, &words, &low)?;
            let mut input = [b.zero(); 14];
            input[0] = words[0];
            input[1] = low[5];
            b.compress(input);
            b.compress(input);
            s.flush(b)
        }
    }

    #[test]
    fn low_window_covers_basis_and_tail() -> Result<()> {
        let p = Split { invalid: None };
        let iv = Digest([14; 32]);
        let seed = Digest([57; 32]);
        let packet = proof::prove(&p, iv, seed)?;
        proof::verify(&p, iv, seed, &packet)?;
        for i in [0, 15, 16, 63, 64, 66] {
            let bad = Split { invalid: Some(i) };
            assert!(proof::prepare(&bad, arith::Mode::Witness).is_err());
            assert!(proof::verify(&bad, iv, seed, &packet).is_err());
        }
        Ok(())
    }
}
