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

fn slices_serial(words: &[arith::Source], weights: &[F]) -> [F; 64] {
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

fn slices(words: &[arith::Source], weights: &[F]) -> [F; 64] {
    const CHUNK: usize = 2048;
    if words.len() <= CHUNK {
        return slices_serial(words, weights);
    }
    // Each output is a field sum (bitwise XOR), including a partial tail.
    words
        .par_chunks(CHUNK)
        .zip_eq(weights[..words.len()].par_chunks(CHUNK))
        .map(|(w, e)| slices_serial(w, e))
        .reduce(
            || [F::ZERO; 64],
            |mut a, b| {
                for (v, w) in a.iter_mut().zip(b) {
                    *v += w;
                }
                a
            },
        )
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

// Phi is an arbitrary binary-linear map. Multiplying each basis
// element by mix once gives the same coefficients as mix * Phi(e).
// Follow PCS RingFold's 128 + 64 split, without padding a 24-byte row.
fn mixed_weights(eq: &[F], basis: &[F], mix: F, mut emit: impl FnMut(usize, F)) {
    use primitives::bit_fold::{BLOCK, BitFold};
    assert_eq!(basis.len(), 192);
    if eq.len() < 1024 {
        for (i, &e) in eq.iter().enumerate() {
            emit(i, mix * apply(e, basis));
        }
        return;
    }

    let weights: [F; 192] = std::array::from_fn(|i| mix * basis[i]);
    let head = BitFold::new(&weights[..128]);
    let tail = BitFold::new(&weights[128..]);
    let mut hi = [[0u8; 8]; BLOCK];
    let mut lo = [[0u8; 16]; BLOCK];
    let mut image = [F::ZERO; BLOCK];
    for (block, chunk) in eq.chunks(BLOCK).enumerate() {
        let n = chunk.len();
        for (i, &e) in chunk.iter().enumerate() {
            let [x, y, z] = e.to_limbs();
            lo[i] = (u128::from(x) | (u128::from(y) << 64)).to_le_bytes();
            hi[i] = z.to_le_bytes();
        }
        head.fold_block_pair(&tail, &lo[..n], &hi[..n], &mut image);
        for (i, &v) in image[..n].iter().enumerate() {
            emit(block * BLOCK + i, v);
        }
    }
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
    mixed_weights(&eq[..words.len()], &basis, mix, |i, w| {
        words[i].forward(out, w);
        low[i].forward(out, low_mix * eq[i]);
    });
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
    fn mixed_alignment_weights_match_direct_map() {
        let mut seed = 0x4428_0024_51d7_6a93u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut next = || F::new(rnd(), rnd(), rnd());
        let basis = std::array::from_fn::<_, 192, _>(|_| next());
        let mut rows = (0..4097).map(|_| next()).collect::<Vec<_>>();
        for (i, e) in rows[..192].iter_mut().enumerate() {
            let mut v = [0u64; 3];
            v[i / 64] = 1 << (i % 64);
            *e = F::new(v[0], v[1], v[2]);
        }
        rows[192] = F::ZERO;
        rows[193] = F::new(u64::MAX, u64::MAX, u64::MAX);
        let b = Builder::new(arith::Mode::Witness);
        let words = rows
            .iter()
            .map(|v| b.word(v.c0).source())
            .collect::<Vec<_>>();
        for n in [1, 63, 64, 65, 1023, 1024, 1025, 2049, 4097] {
            assert_eq!(
                slices(&words[..n], &rows),
                slices_serial(&words[..n], &rows)
            );
            for mix in [F::ZERO, F::ONE, next()] {
                let mut count = 0;
                mixed_weights(&rows[..n], &basis, mix, |i, actual| {
                    assert_eq!(i, count);
                    assert_eq!(actual, mix * apply(rows[i], &basis));
                    count += 1;
                });
                assert_eq!(count, n);
            }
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
