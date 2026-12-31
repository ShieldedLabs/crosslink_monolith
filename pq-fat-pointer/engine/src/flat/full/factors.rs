//! Factor the four positional weights used throughout a signature row.
//! All tables come from the child transcript inside the parent circuit.
//! The only varying indices are public. A product over the low and high
//! tables can therefore be checked once for all 406 calls of every row.
use super::*;
use arith::Source;
use primitives::field::F192Unreduced as Acc;

const WIDTH: usize = 1024;
const COUNT: usize = 4;
pub(super) const PORTS: usize = COUNT * CALLS;

struct Table {
    low: Vec<Source>,
    high: Vec<Source>,
    // For R(k) E(k-1) at k divisible by 1024, the predecessor
    // belongs to the preceding high block. Position zero is unused.
    boundary: Option<Vec<Source>>,
}
pub(super) struct Factors([Table; COUNT]);

struct Slice {
    local: usize,
    low: usize,
    len: usize,
    high: Source,
}

impl Table {
    // Only one signer here. The 406 consecutive positions can cross
    // one low-table boundary. The predecessor term can split once more.
    fn slices(&self, i: usize, mut f: impl FnMut(Slice)) {
        let mut local = 0;
        while local < CALLS {
            let k = i * CALLS + local;
            let low = k % WIDTH;
            let h = k / WIDTH;
            let (high, len) = match &self.boundary {
                Some(edge) if low == 0 => (edge[h], 1),
                _ => (self.high[h], (WIDTH - low).min(CALLS - local)),
            };
            f(Slice {
                local,
                low,
                len,
                high,
            });
            local += len;
        }
    }

    fn row<'a>(&self, b: &'a Builder, row: usize, start: usize) -> Vec<W<'a>> {
        let mut ports = Vec::with_capacity(CALLS);
        self.slices(row, |r| {
            for (j, x) in self.low[r.low..][..r.len].iter().enumerate() {
                ports.push(b.port(start + r.local + j, true, x.v * r.high.v));
            }
        });
        ports
    }

    fn fold(&self, eq: &[F], out: &mut [F]) {
        let mut sums = [Acc::ZERO; CALLS];
        for (i, &e) in eq.iter().enumerate() {
            self.slices(i, |r| {
                let c = e * r.high.v;
                for (v, x) in sums[r.local..].iter_mut().zip(&self.low[r.low..][..r.len]) {
                    *v ^= c.mul_unreduced(x.v);
                }
            });
        }
        for (x, v) in out.iter_mut().zip(sums) {
            *x = v.reduce();
        }
    }

    // Pull the weights of each virtual port onto the shared high table,
    // leaving one product for each low coordinate.
    fn reduce(&self, eq: &[F], ports: &[F], gates: &mut [Triple]) {
        let mut sums = [Acc::ZERO; WIDTH];
        for (i, &e) in eq.iter().enumerate() {
            self.slices(i, |r| {
                let c = e * r.high.v;
                for (v, &x) in sums[r.low..].iter_mut().zip(&ports[r.local..][..r.len]) {
                    *v ^= c.mul_unreduced(x);
                }
            });
        }
        for ((gate, lo), y) in gates.iter_mut().zip(&self.low).zip(sums) {
            gate.x = lo.v;
            gate.y = y.reduce();
        }
    }

    // The coefficient at CALLS - 1 + low - local is the dot product
    // for that shift, clipped to the two array bounds. Multiply the
    // reversed ports by the equality polynomial, one binomial at a time.
    // In characteristic two the factor for bit i is 1 + r + r X^(2^i).
    fn correlations(&self, point: &[F], ports: &[F], first: F) -> Vec<F> {
        let mut c = vec![F::ZERO; CALLS + WIDTH - 1];
        c[..CALLS].copy_from_slice(ports);
        c[..CALLS].reverse();
        for (i, &r) in point.iter().enumerate() {
            let step = 1 << i;
            // Descend so c[k-step] is still the preceding coefficient.
            for k in (step..CALLS + 2 * step - 1).rev() {
                let delta = c[k] + c[k - step];
                c[k] += r * delta;
            }
            for v in &mut c[..step] {
                *v += r * *v;
            }
        }
        if self.boundary.is_some() {
            // The predecessor table forwards low index zero separately
            // to the preceding high block. Cancel its term at each shift.
            for (v, &w) in c[..CALLS].iter_mut().rev().zip(ports) {
                *v += first * w;
            }
        }
        c
    }

    fn transpose(
        &self,
        eq: &[F],
        ports: &[F],
        point: &[F],
        p: &[F],
        [x, y]: [F; 2],
        out: &mut arith::Accum,
    ) {
        for (v, &e) in self.low.iter().zip(p) {
            v.forward(out, x * e);
        }
        // The direct loop is cheaper for a short list of signers.
        let shifts = (eq.len() >= 32).then(|| self.correlations(point, ports, p[0]));
        for (i, &w) in eq.iter().enumerate() {
            self.slices(i, |r| {
                let weight = match &shifts {
                    Some(_) if r.low == 0 && self.boundary.is_some() => {
                        debug_assert_eq!(r.len, 1);
                        p[0] * ports[r.local]
                    }
                    Some(c) => c[CALLS - 1 + r.low - r.local],
                    None => p[r.low..]
                        .iter()
                        .zip(&ports[r.local..][..r.len])
                        .fold(Acc::ZERO, |a, (&e, &v)| a ^ e.mul_unreduced(v))
                        .reduce(),
                };
                r.high.forward(out, y * w * weight);
            });
        }
    }
}

impl Factors {
    pub fn new<'a>(b: &'a Builder, random: &[W<'a>], point: &[W<'a>]) -> Self {
        assert_eq!(random.len(), point.len());
        let split = |r: &[W<'a>]| {
            let (lo, hi) = r.split_at(WIDTH.ilog2() as usize);
            let make = |p: &[W<'a>]| b.eq_table(p).into_iter().map(W::pin).collect::<Vec<_>>();
            (make(lo), make(hi))
        };
        let (r, s) = split(random);
        let (e, t) = split(point);
        let src = |v: &[W<'a>]| v.iter().copied().map(W::source).collect::<Vec<_>>();
        let common = |a: &[W<'a>], b: &[W<'a>]| {
            a.iter()
                .zip(b)
                .map(|(&x, &y)| (x * y).pin().source())
                .collect::<Vec<_>>()
        };
        let d = common(&s, &t);
        let edge = s
            .iter()
            .enumerate()
            .map(|(h, &x)| {
                if h == 0 {
                    b.zero().source()
                } else {
                    (x * t[h - 1]).pin().source()
                }
            })
            .collect();
        let prev = r
            .iter()
            .enumerate()
            .map(|(i, &x)| (x * e[(i + WIDTH - 1) % WIDTH]).pin().source())
            .collect();
        Self([
            Table {
                low: src(&r),
                high: src(&s),
                boundary: None,
            },
            Table {
                low: src(&e),
                high: src(&t),
                boundary: None,
            },
            Table {
                low: common(&r, &e),
                high: d.clone(),
                boundary: None,
            },
            Table {
                low: prev,
                high: d,
                boundary: Some(edge),
            },
        ])
    }

    pub fn row<'a>(&self, b: &'a Builder, i: usize, start: usize) -> [Vec<W<'a>>; 4] {
        std::array::from_fn(|k| self.0[k].row(b, i, start + k * CALLS))
    }
    pub fn fold(&self, eq: &[F], dst: &mut [F]) {
        assert_eq!(dst.len(), PORTS);
        dst.par_chunks_mut(CALLS)
            .enumerate()
            .for_each(|(i, a)| self.0[i].fold(eq, a));
    }

    pub fn check(&self, session: &mut Session<'_, '_>, eq: &[F], ports: &[F]) -> Result<F> {
        assert_eq!(ports.len(), PORTS);
        let (value, p, x, y, beta, mix, out) = match session {
            Session::Prepare => unreachable!(),
            Session::Write(ps, out, _) => {
                let mut rows = vec![Triple::default(); COUNT * WIDTH];
                rows.par_chunks_mut(WIDTH)
                    .zip_eq(ports.par_chunks(CALLS))
                    .enumerate()
                    .for_each(|(i, (g, a))| self.0[i].reduce(eq, a, g));
                let value = rows
                    .iter()
                    .fold(Acc::ZERO, |v, t| v ^ t.x.mul_unreduced(t.y))
                    .reduce();
                ps.add_scalar(value);
                let p = gkr::prove_layer::<1>(ps, &mut rows);
                let Triple { x, y, .. } = rows[0];
                ps.add_scalars(&[x, y]);
                (value, p, x, y, ps.sample(), ps.sample(), out)
            }
            Session::Read(t, out, _) => {
                let value = from_scalar(t.next_scalar()?);
                let (p, claim) = gkr::read_layer(t, (COUNT * WIDTH).ilog2() as usize, value)?;
                let [x, y] = [t.next_scalar()?, t.next_scalar()?].map(from_scalar);
                ensure!(x * y == claim, "invalid positional weights");
                (
                    value,
                    p,
                    x,
                    y,
                    from_scalar(t.sample()),
                    from_scalar(t.sample()),
                    out,
                )
            }
        };
        out.target += mix * (x + beta * y);
        self.transpose(eq, ports, &p, mix, beta, out);
        Ok(value)
    }

    fn transpose(
        &self,
        eq: &[F],
        ports: &[F],
        point: &[F],
        mix: F,
        beta: F,
        out: &mut arith::Accum,
    ) {
        // Low variables select the coordinate, high variables the table.
        let (lo, hi) = point.split_at(WIDTH.ilog2() as usize);
        let selector = eq_table_serial(lo);
        let scales = eq_table_serial(hi);
        assert_eq!(scales.len(), COUNT);
        for ((block, w), scale) in self.0.iter().zip(ports.chunks_exact(CALLS)).zip(scales) {
            let x = mix * scale;
            block.transpose(eq, w, lo, &selector, [x, x * beta], out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arith::Mode;
    #[test]
    fn position_tables_match_all_calls_including_predecessor_boundaries() {
        for n in [1usize, 3, 1024] {
            let b = Builder::new(Mode::Witness);
            let log = ((n * CALLS).next_power_of_two().ilog2() as usize).max(WIDTH.ilog2() as usize);
            let build = |u: u64| {
                let values = (0..log)
                    .map(|i| F::new(i as u64 + u, u ^ 0x23, 8 * u))
                    .collect::<Vec<_>>();
                let wires = values.iter().map(|&x| b.element(x)).collect::<Vec<_>>();
                (eq_table_serial(&values), wires)
            };
            let (r, random) = build(19);
            let (e, point) = build(63);
            let factors = Factors::new(&b, &random, &point);
            let mut expected = [F::ZERO; PORTS];
            let weights: Vec<_> = (0..n).map(|i| F::new(i as u64 + 1, 7, 0)).collect();
            for (i, &w) in weights.iter().enumerate() {
                let table = factors.row(&b, i, 0);
                for j in 0..CALLS {
                    let k = i * CALLS + j;
                    let prev = if k == 0 { F::ZERO } else { e[k - 1] };
                    let direct = [r[k], e[k], r[k] * e[k], r[k] * prev];
                    for (t, &want) in direct.iter().enumerate() {
                        assert_eq!(table[t][j].value(), want, "position {k}, table {t}");
                        expected[t * CALLS + j] += w * want;
                    }
                }
            }
            let mut actual = [F::ZERO; PORTS];
            factors.fold(&weights, &mut actual);
            assert_eq!(actual.as_slice(), expected.as_slice());
        }
    }

    #[test]
    fn transpose_matches_scalar_slices_across_signer_counts_and_boundaries() {
        let value = |i: usize| {
            let u = i as u64 + 1;
            F::new(u.rotate_right(7), (u * u).rotate_right(11), !u)
        };
        let ports = (0..PORTS).map(value).collect::<Vec<_>>();
        let mix = value(43);
        let beta = value(197);
        for n in [1usize, 31, 32, 33, 65, 1024] {
            let b = Builder::new(Mode::Witness);
            let bits = ((n * CALLS).next_power_of_two().ilog2() as usize).max(WIDTH.ilog2() as usize);
            let input = |k: usize| {
                (0..bits)
                    .map(|j| b.element(value(k + j)))
                    .collect::<Vec<_>>()
            };
            let factors = Factors::new(&b, &input(7), &input(29));
            let eq = (0..n).map(|i| value(i + 59)).collect::<Vec<_>>();
            let point = (0..(COUNT * WIDTH).ilog2() as usize)
                .map(|i| match n {
                    32 => F::ZERO,
                    33 => F::ONE,
                    _ => value(131 + i),
                })
                .collect::<Vec<_>>();
            let accum = || arith::Accum {
                hash: 0,
                start: 4,
                weights: vec![mix; b.size().words + 4],
                target: beta,
            };
            let (mut actual, mut expected) = (accum(), accum());
            factors.transpose(&eq, &ports, &point, mix, beta, &mut actual);
            // Original computation with the full, unsplit selector and
            // each ordinary or predecessor slice summed individually.
            let selector = eq_table_serial(&point);
            for (j, block) in factors.0.iter().enumerate() {
                let p = &selector[j * WIDTH..][..WIDTH];
                let w = &ports[j * CALLS..][..CALLS];
                for (v, &e) in block.low.iter().zip(p) {
                    v.forward(&mut expected, mix * e);
                }
                for (i, &e) in eq.iter().enumerate() {
                    block.slices(i, |r| {
                        let mut weight = F::ZERO;
                        for k in 0..r.len {
                            weight += p[r.low + k] * w[r.local + k];
                        }
                        r.high.forward(&mut expected, mix * beta * e * weight);
                    });
                }
            }
            assert_eq!(actual.target, expected.target, "rows={n}");
            assert_eq!(actual.weights, expected.weights, "rows={n}");
        }
    }
}
