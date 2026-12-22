//! Reduce many independent assignments of a single signer circuit. The
//! verifier transposes its linear wiring once, then routes the external
//! port coefficients to their respective positions in the top block.
use super::*;
use arith::{Accum, Group, Source, Tape};
use primitives::field::{F192Unreduced as Acc, mul2};

fn fold(v: F, w: F, x: F) -> F {
    v + x * (v + w)
}

// U_i is the rho-weighted sum of the residuals in row i. Initially each
// U_i is zero. For the next high bit, U(X) = U_0 + X(U_0 + U_1)
// + X(1+X) sum_k rho_k (A_0+A_1)_k (B_0+B_1)_k. The selector asks for
// the interpolation of U_0 and U_1, so only two scalars need transmitting.
fn prove_rows(
    ps: &mut ProverState,
    mut rows: Vec<Vec<Triple>>,
    u: &[F],
    rho: &[F],
) -> (Vec<F>, Vec<Triple>) {
    let n = 1 << u.len();
    rows.resize_with(n, Vec::new);
    let mut residuals = vec![F::ZERO; n];
    let mut point = vec![F::ZERO; u.len()];
    for d in (0..u.len()).rev() {
        let half = 1 << d;
        let (lo, hi) = rows.split_at_mut(half);
        let (left, right) = residuals.split_at_mut(half);
        let weights = eq_table_serial(&u[..d]);
        let coeff = lo
            .par_iter()
            .zip_eq(hi.par_iter())
            .enumerate()
            .map(|(i, (a, b))| {
                let mut s = Acc::ZERO;
                // A missing right row is the all-zero padding. At most the
                // first fold can have such rows.
                if b.is_empty() {
                    for (l, &w) in a.iter().zip(rho) {
                        s ^= (l.x * l.y).mul_unreduced(w);
                    }
                } else {
                    for ((l, r), &w) in a.iter().zip(b).zip(rho) {
                        s ^= ((l.x + r.x) * (l.y + r.y)).mul_unreduced(w);
                    }
                }
                (left[i] + right[i], s.reduce())
            })
            .collect::<Vec<_>>();
        let mut linear = F::ZERO;
        let mut square = F::ZERO;
        for (&(a, c), w) in coeff.iter().zip(weights) {
            linear += a * w;
            square += c * w;
        }
        ps.add_scalars(&[linear, square]);
        let x = ps.sample();
        point[d] = x;
        let t = x * (F::ONE + x);
        for (v, (a, c)) in left.iter_mut().zip(coeff) {
            *v += x * a + t * c;
        }
        lo.par_iter_mut().zip_eq(hi.par_iter()).for_each(|(a, b)| {
            if b.is_empty() {
                for l in a {
                    l.x += x * l.x;
                    l.y += x * l.y;
                    l.z += x * l.z;
                }
            } else {
                for (l, r) in a.iter_mut().zip(b) {
                    let [dx, dy] = mul2([x; 2], [l.x + r.x, l.y + r.y]);
                    l.x += dx;
                    l.y += dy;
                    l.z = fold(l.z, r.z, x);
                }
            }
        });
        rows.truncate(half);
        residuals.truncate(half);
    }
    (point, rows.pop().unwrap())
}

fn read_rows(t: &mut Transcript<'_>, u: &[F]) -> Result<(Vec<F>, F)> {
    let mut point = vec![F::ZERO; u.len()];
    let mut claim = F::ZERO;
    for d in (0..u.len()).rev() {
        let linear = from_scalar(t.next_scalar()?);
        let square = from_scalar(t.next_scalar()?);
        let x = from_scalar(t.sample());
        claim += (u[d] + x) * linear + x * (F::ONE + x) * square;
        point[d] = x;
    }
    Ok((point, claim))
}

fn columns(q: &[F64], g: Group, eq: &[F]) -> Vec<F> {
    let mut out = vec![F::ZERO; g.width()];
    out.par_chunks_mut(256).enumerate().for_each(|(i, slice)| {
        let mut acc = [Acc::ZERO; 256];
        for (r, &weight) in q.chunks_exact(g.width()).zip(eq) {
            for (dst, &v) in acc.iter_mut().zip(&r[256 * i..]) {
                *dst ^= weight.mul_base_unreduced(v);
            }
        }
        for (v, s) in slice.iter_mut().zip(acc) {
            *v = s.reduce();
        }
    });
    out
}

// The row point is fixed before the gate reduction. The gate point fixes
// the linear combination of committed columns. Only then can the prover
// send its inner product and reduce it to one aligned point opening.
pub(super) fn reduce(
    s: &mut Session<'_, '_>,
    index: usize,
    g: Group,
    tape: Tape,
    rows: Vec<Vec<Triple>>,
    inputs: Vec<Vec<Source>>,
) -> Result<()> {
    let log = g.rows.next_power_of_two().ilog2() as usize;
    let depth = g.gates.next_power_of_two().ilog2() as usize;
    let (r, rho, p, terminal, beta) = match s {
        Session::Prepare => return Ok(()),
        Session::Write(ps, _, _) => {
            let u = ps.sample_vec(log);
            let rho = eq_table_serial(&ps.sample_vec(depth));
            let (r, mut gates) = prove_rows(ps, rows, &u, &rho);
            for (v, &w) in gates.iter_mut().zip(&rho) {
                v.x *= w;
                v.z *= w;
            }
            gates.resize(rho.len(), Triple::default());
            let p = gkr::prove_layer::<1>(ps, &mut gates);
            let Triple { x, y, z } = gates[0];
            ps.add_scalars(&[x, y, z]);
            (r, rho, p, [x, y, z], ps.sample())
        }
        Session::Read(t, _, _) => {
            let u = samples(t, log);
            let rho = eq_table_serial(&samples(t, depth));
            let (r, claim) = read_rows(t, &u)?;
            let (p, claim) = gkr::read_layer(t, depth, claim)?;
            let [x, y, z] = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
            ensure!(claim == x * y + z, "invalid signer reduction");
            (r, rho, p, [x, y, z], from_scalar(t.sample()))
        }
    };
    let mut a = Accum {
        start: g.ports,
        weights: vec![F::ZERO; g.ports + g.width()],
        target: F::ZERO,
    };
    tape.transpose(&mut a, &rho, &eq_table_serial(&p), beta, F::ONE);
    let (ports, internal) = a.weights.split_at(g.ports);
    let eq = eq_table_serial(&r);
    let (linear, mut low_point, value, mix, out, claims) = match s {
        Session::Prepare => unreachable!(),
        Session::Write(ps, out, claims) => {
            let q = &claims.q[claims.bases[index]..][..g.span()];
            let cols = columns(q, g, &eq);
            let linear = cols
                .iter()
                .zip(internal)
                .fold(Acc::ZERO, |v, (&x, &w)| v ^ x.mul_unreduced(w))
                .reduce();
            ps.add_scalar(linear);
            let mut products = cols
                .into_iter()
                .zip(internal)
                .map(|(y, &x)| Triple { x, y, z: F::ZERO })
                .collect();
            let p = gkr::prove_layer::<1>(ps, &mut products);
            let value = products[0].y;
            ps.add_scalar(value);
            (linear, p, value, ps.sample(), out, claims)
        }
        Session::Read(t, out, claims) => {
            let linear = from_scalar(t.next_scalar()?);
            let (p, claim) = gkr::read_layer(t, g.width().ilog2() as usize, linear)?;
            let value = from_scalar(t.next_scalar()?);
            let w = internal
                .iter()
                .zip(eq_table_serial(&p))
                .fold(Acc::ZERO, |v, (&x, y)| v ^ x.mul_unreduced(y))
                .reduce();
            ensure!(w * value == claim, "invalid signer columns");
            (linear, p, value, from_scalar(t.sample()), out, claims)
        }
    };
    let [x, y, z] = terminal;
    out.target += mix * (x + beta * (y + beta * z) + linear + a.target * active_weight(&r, g.rows));
    for (src, e) in inputs.into_iter().zip(eq) {
        let w = mix * e;
        assert_eq!(src.len(), g.ports);
        for (v, &k) in src.into_iter().zip(ports) {
            v.forward(out, w * k);
        }
    }
    low_point.extend(r);
    claims.points.push(pcs::StackClaim::Point {
        offset: claims.bases[index],
        low_point,
        value,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signer_reduction_matches_independent_dense_evaluation() -> Result<()> {
        let iv = Digest([32; 32]);
        let seed = Digest([71; 32]);
        for count in [1usize, 2, 3, 4, 5, 7, 8, 9, 23, 32, 63, 65, 1023, 1024] {
            let rows: Vec<Vec<Triple>> = (0..count)
                .map(|i| {
                    (0..11)
                        .map(|j| {
                            let n = (100 * i + j) as u64;
                            let x = F::new(0x3fa + n, n * n + 9, 123);
                            let y = F::new(n ^ 0x2345, 0x16, 21 + n);
                            Triple { x, y, z: x * y }
                        })
                        .collect()
                })
                .collect();
            let log = count.next_power_of_two().ilog2() as usize;
            let mut ps = ProverState::new(iv.words(), seed.words());
            let u = ps.sample_vec(log);
            let rho = eq_table_serial(&ps.sample_vec(4));
            let (point, gates) = prove_rows(&mut ps, rows.clone(), &u, &rho);
            let body = ps.into_proof();
            let mut t = Transcript::new(&body, iv, seed, true);
            assert_eq!(u, samples(&mut t, log));
            assert_eq!(rho, eq_table_serial(&samples(&mut t, 4)));
            let (r, value) = read_rows(&mut t, &u)?;
            assert_eq!(point, r);
            let mut sum = F::ZERO;
            for j in 0..11 {
                let mut v: Triple = Triple::default();
                for (i, row) in rows.iter().enumerate() {
                    let e: F = point.iter().enumerate().fold(F::ONE, |a, (k, &x)| {
                        a * if i >> k & 1 != 0 { x } else { F::ONE + x }
                    });
                    v.x += e * row[j].x;
                    v.y += e * row[j].y;
                    v.z += e * row[j].z;
                }
                assert_eq!([v.x, v.y, v.z], [gates[j].x, gates[j].y, gates[j].z]);
                sum += rho[j] * (v.x * v.y + v.z);
            }
            assert_eq!(value, sum);
        }
        Ok(())
    }

    #[test]
    fn aligned_columns_include_all_active_rows() {
        for n in [1usize, 3, 7, 32, 65] {
            for w in [1usize, 65, 257, 1023] {
                let g = Group {
                    rows: n,
                    words: w,
                    ..Default::default()
                };
                let point = vec![F::new(42, 51, 172); n.next_power_of_two().ilog2() as usize];
                let eq = eq_table_serial(&point);
                let q: Vec<_> = (0..g.span()).map(|i| F64((7841 * i + 15) as u64)).collect();
                let cols = columns(&q, g, &eq);
                for (j, &v) in cols.iter().enumerate() {
                    let want: F = eq
                        .iter()
                        .enumerate()
                        .map(|(i, &e)| e.mul_base(q[i * g.width() + j]))
                        .sum();
                    assert_eq!(v, want);
                }
            }
        }
    }
}
