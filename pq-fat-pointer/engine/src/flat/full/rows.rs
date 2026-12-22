//! Reduce many independent assignments of a single signer circuit. The
//! verifier transposes its linear wiring once, then routes the external
//! port coefficients to their respective positions in the top block.
use super::*;
use arith::{Accum, Group, Source, Tape};
use primitives::field::{F192Unreduced as Acc, mul2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Ext,
    Base,
    Bit,
}

#[derive(Default)]
pub(super) struct Products {
    pub bits: Vec<u8>,
    pub base: Vec<[F64; 2]>,
    pub ext: Vec<[F; 2]>,
}
impl Products {
    fn quadratic(&self, other: &Self, rho: &[F]) -> F {
        let mut s = Acc::ZERO;
        let (wide, base) = rho.split_at(self.ext.len());
        if other.ext.is_empty() && other.base.is_empty() {
            for (&[x, y], &w) in self.ext.iter().zip(wide) {
                s ^= (x * y).mul_unreduced(w);
            }
            for (&[x, y], &w) in self.base.iter().zip(base) {
                s ^= w.mul_base_unreduced(x * y);
            }
        } else {
            for ((&[x, y], &[u, v]), &w) in self.ext.iter().zip(&other.ext).zip(wide) {
                s ^= ((x + u) * (y + v)).mul_unreduced(w);
            }
            for ((&[x, y], &[u, v]), &w) in self.base.iter().zip(&other.base).zip(base) {
                s ^= w.mul_base_unreduced((x + u) * (y + v));
            }
        }
        s.reduce()
    }
    fn fold(&mut self, other: &Self, t: F) {
        if other.ext.is_empty() && other.base.is_empty() {
            for a in &mut self.ext {
                let [x, y] = mul2([F::ONE + t; 2], *a);
                *a = [x, y];
            }
            for &[x, y] in &self.base {
                self.ext
                    .push([(F::ONE + t).mul_base(x), (F::ONE + t).mul_base(y)]);
            }
        } else {
            for (a, b) in self.ext.iter_mut().zip(&other.ext) {
                let [x, y] = mul2([t; 2], [a[0] + b[0], a[1] + b[1]]);
                a[0] += x;
                a[1] += y;
            }
            for (&[x, y], &[u, v]) in self.base.iter().zip(&other.base) {
                self.ext.push([
                    F::new(x.0, 0, 0) + t.mul_base(x + u),
                    F::new(y.0, 0, 0) + t.mul_base(y + v),
                ]);
            }
        }
        self.base = Vec::new();
    }
}

// U_i is the rho-weighted sum of the residuals in row i. Initially each
// U_i is zero. For the next high bit, U(X) = U_0 + X(U_0 + U_1)
// + X(1+X) sum_k rho_k (A_0+A_1)_k (B_0+B_1)_k. The selector asks for
// the interpolation of U_0 and U_1, so only two scalars need transmitting.
fn prove_rows(ps: &mut ProverState, mut rows: Vec<Products>, u: &[F], rho: &[F]) -> Vec<F> {
    let n = 1 << u.len();
    // For diagonal bit gates the quadratic coefficient is a sum of
    // squares. Keep D_i = Σ_k rho_k x_ik². Initially x is a bit, and
    // squaring is additive, so folding a pair only needs D_i and D_j.
    let (rho, bit_weights) = rho.split_at(rho.len() - rows[0].bits.len());
    let mut diag: Vec<F> = rows
        .par_iter()
        .map(|row| {
            assert_eq!(row.bits.len(), bit_weights.len());
            assert_eq!(row.ext.len() + row.base.len(), rho.len());
            row.bits
                .iter()
                .zip(bit_weights)
                .fold(F::ZERO, |s, (&v, &w)| if v == 1 { s + w } else { s })
        })
        .collect();
    diag.resize(n, F::ZERO);
    rows.resize_with(n, Products::default);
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
                (
                    left[i] + right[i],
                    a.quadratic(b, rho) + diag[i] + diag[i + half],
                )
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
        if d == 0 {
            break;
        }
        let sq = x * x;
        for i in 0..half {
            diag[i] = diag[i] + sq * (diag[i] + diag[i + half]);
        }
        let t = x + sq;
        for (v, (a, c)) in left.iter_mut().zip(coeff) {
            *v += x * a + t * c;
        }
        lo.par_iter_mut()
            .zip_eq(hi.par_iter())
            .for_each(|(a, b)| a.fold(b, x));
        rows.truncate(half);
        residuals.truncate(half);
    }
    point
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

fn columns(q: &[F64], out: &mut [F], eq: &[F]) {
    let width = out.len();
    out.par_chunks_mut(256).enumerate().for_each(|(i, slice)| {
        let mut acc = [Acc::ZERO; 256];
        for (r, &weight) in q.chunks_exact(width).zip(eq) {
            for (dst, &v) in acc.iter_mut().zip(&r[256 * i..]) {
                *dst ^= weight.mul_base_unreduced(v);
            }
        }
        for (v, s) in slice.iter_mut().zip(acc) {
            *v = s.reduce();
        }
    });
}

fn placed(point: &[F], band: proof::Band) -> F {
    let log = band.width.ilog2() as usize;
    point[log..].iter().enumerate().fold(F::ONE, |v, (j, &x)| {
        v * if (band.first >> (log + j)) & 1 == 1 {
            x
        } else {
            F::ONE + x
        }
    })
}

fn open(band: proof::Band, p: &[F], r: &[F], value: F) -> pcs::StackClaim {
    let mut low_point = p[..band.width.ilog2() as usize].to_vec();
    low_point.extend_from_slice(r);
    pcs::StackClaim::Point {
        offset: band.offset,
        low_point,
        value,
    }
}

// The row point is fixed before the gate reduction. The gate point fixes
// the linear combination of committed columns. Only then can the prover
// send its inner product and reduce it to the aligned column bands.
pub(super) fn reduce(
    s: &mut Session<'_, '_>,
    index: usize,
    g: Group,
    tape: Tape,
    rows: Vec<Products>,
    inputs: Vec<Vec<Source>>,
    factors: &factors::Factors,
) -> Result<()> {
    let log = g.rows.next_power_of_two().ilog2() as usize;
    let depth = g.gates.next_power_of_two().ilog2() as usize;
    let mut cols = Vec::new();
    let wired = g.ports - factors::PORTS;
    let (r, rho, p, terminal, beta) = match s {
        Session::Prepare => return Ok(()),
        Session::Write(ps, _, claims) => {
            let u = ps.sample_vec(log);
            let rho = tape.selectors(eq_table_serial(&ps.sample_vec(depth)));
            let mut order = Vec::with_capacity(g.gates);
            for kind in [Kind::Ext, Kind::Base, Kind::Bit] {
                order.extend(
                    tape.gate_kinds()
                        .zip(&rho)
                        .filter_map(|(base, &w)| (base == kind).then_some(w)),
                );
            }
            let r = prove_rows(ps, rows, &u, &order);
            let eq = eq_table_serial(&r);
            cols.resize(g.width(), F::ZERO);
            for &band in &claims.bands[index] {
                let q = &claims.q[band.offset..][..band.span(g)];
                columns(q, &mut cols[band.range()], &eq);
            }
            let mut folded = vec![Acc::ZERO; g.ports];
            for (src, &e) in inputs.iter().zip(&eq) {
                for (v, x) in folded.iter_mut().zip(src) {
                    *v ^= e.mul_unreduced(x.v);
                }
            }
            let mut ports = folded.into_iter().map(Acc::reduce).collect::<Vec<_>>();
            factors.fold(&eq[..g.rows], &mut ports[wired..]);
            let mut gates = tape.evaluate(&ports, &cols, active_weight(&r, g.rows));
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
            let rho = tape.selectors(eq_table_serial(&samples(t, depth)));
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
    let (direct, implicit) = ports.split_at(wired);
    let positional = factors.check(s, &eq[..g.rows], implicit)?;
    let (linear, mix, out) = match s {
        Session::Prepare => unreachable!(),
        Session::Write(ps, out, claims) => {
            let linear = cols
                .iter()
                .zip(internal)
                .fold(Acc::ZERO, |v, (&x, &w)| v ^ x.mul_unreduced(w))
                .reduce();
            ps.add_scalar(linear);
            let mut products = cols
                .iter()
                .copied()
                .zip(internal)
                .map(|(y, &x)| Triple { x, y, z: F::ZERO })
                .collect();
            let p = gkr::prove_layer::<1>(ps, &mut products);
            let mut sum = F::ZERO;
            for &band in &claims.bands[index] {
                let weights = eq_table_serial(&p[..band.width.ilog2() as usize]);
                let v = cols[band.range()]
                    .iter()
                    .zip(weights)
                    .fold(Acc::ZERO, |a, (&x, w)| a ^ x.mul_unreduced(w))
                    .reduce();
                ps.add_scalar(v);
                sum += placed(&p, band) * v;
                claims.points.push(open(band, &p, &r, v));
            }
            ensure!(sum == products[0].y, "misplaced signer columns");
            (linear, ps.sample(), out)
        }
        Session::Read(t, out, claims) => {
            let linear = from_scalar(t.next_scalar()?);
            let (p, claim) = gkr::read_layer(t, g.width().ilog2() as usize, linear)?;
            let mut value = F::ZERO;
            for &band in &claims.bands[index] {
                let v = from_scalar(t.next_scalar()?);
                value += placed(&p, band) * v;
                claims.points.push(open(band, &p, &r, v));
            }
            let w = internal
                .iter()
                .zip(eq_table_serial(&p))
                .fold(Acc::ZERO, |v, (&x, y)| v ^ x.mul_unreduced(y))
                .reduce();
            ensure!(w * value == claim, "invalid signer columns");
            (linear, from_scalar(t.sample()), out)
        }
    };
    let [x, y, z] = terminal;
    out.target += mix
        * (x + beta * (y + beta * z) + linear + positional + a.target * active_weight(&r, g.rows));
    for (src, e) in inputs.into_iter().zip(eq) {
        let w = mix * e;
        assert_eq!(src.len(), wired);
        for (v, &k) in src.into_iter().zip(direct) {
            v.forward(out, w * k);
        }
    }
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
                            if j >= 9 {
                                let x = F::new(((i >> (j - 9)) & 1) as u64, 0, 0);
                                return Triple { x, y: x, z: x };
                            }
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
            let products = rows
                .iter()
                .map(|row| Products {
                    base: Vec::new(),
                    bits: row[9..].iter().map(|v| v.x.c0 as u8).collect(),
                    ext: row[..9].iter().map(|v| [v.x, v.y]).collect(),
                })
                .collect();
            let point = prove_rows(&mut ps, products, &u, &rho[..11]);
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
                let q: Vec<_> = (0..g.width() * eq.len())
                    .map(|i| F64((7841 * i + 15) as u64))
                    .collect();
                let mut cols = vec![F::ZERO; g.width()];
                columns(&q, &mut cols, &eq);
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
