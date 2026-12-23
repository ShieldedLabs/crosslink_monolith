//! Child compression GKR, the packed layout, signature wiring reduction,
//! ring switching and the mixed WHIR opening. Every challenge comes from
//! the in-circuit BLAKE3 reader.
use super::*;
use hash::H;
use transcript::Reader;

pub(super) struct Layout(pub usize);

impl HashLayout for Layout {
    fn active(&self) -> usize {
        self.0 * CALLS
    }
}

fn active<'a>(b: &'a Builder, point: &[W<'a>], calls: usize) -> W<'a> {
    if calls == 1 << point.len() {
        return b.one();
    }
    point.iter().enumerate().fold(b.zero(), |v, (i, &x)| {
        if calls >> i & 1 == 0 {
            (b.one() + x) * v
        } else {
            b.one() + x + x * v
        }
    })
}

#[derive(Clone, Copy, Default)]
struct Bit<'a>(Option<W<'a>>);
impl engine::Bit for Bit<'_> {
    fn xor(self, rhs: Self) -> Self {
        match (self.0, rhs.0) {
            (Some(x), Some(y)) => Self(Some(x + y)),
            (Some(_), None) => self,
            _ => rhs,
        }
    }
}

fn compression<'a>(t: &mut Reader<'a, '_>, ctx: &Layout) -> (Vec<W<'a>>, Vec<W<'a>>) {
    let b = t.b;
    let rho = t.sample();
    let mut point = Vec::with_capacity(ctx.log());
    let mut claim = b.zero();
    for selector in t.samples(ctx.log()) {
        let a = t.scalar();
        let c = t.scalar();
        let d = t.scalar();
        let x = t.sample();
        claim.equal(a + selector * (c + d));
        claim = a + x * (c + x * d);
        point.push(x);
    }
    let (gates, target) = t.reduce(14, claim);
    let [x, y, z] = std::array::from_fn(|_| t.scalar());
    target.equal(x * y + z);
    let mem = b.eq_table(&t.samples(4));
    let lo = t.scalar();
    let hi = t.scalar();
    let beta = t.sample();
    let base = x + beta * (y + beta * (z + beta * (lo + beta * hi)));
    let (word, claimed) = t.reduce(8, base);
    let slices = t.scalars(64);

    // The standalone verifier transposes this linear circuit. Equivalently
    // evaluate it forward at eq(word,j)*slice[k] for each bit (j,k).
    // The IV term on the initial claim is multiplied by each challenge of
    // the word sumcheck. Supply exactly that selector to the forward pass.
    let iv = word
        .iter()
        .fold(active(b, &point, ctx.active()), |p, &w| p * w);
    let words = b.eq_table(&word);
    let selector = b.eq_table(&gates);
    let mut sum = b.zero();
    let mut power = b.one();
    let sq = beta * beta;
    engine::for_each_wire_at(
        |i| Bit(Some(words[i / 64] * slices[i % 64])),
        Bit(Some(iv)),
        |i, Triple { x, y, z }| {
            let [a, c, d] = [x, y, z].map(|w| w.0.unwrap_or_else(|| b.zero()));
            sum = sum + selector[i] * (power * (a + sq * d) + beta * c);
            power = power * rho;
        },
    );
    let packed = b.pack(&slices);
    let memory = b.sum((0..9).map(|j| mem[j] * (words[2 * j] + beta * words[2 * j + 1])));
    claimed.equal(sum + beta * sq * packed * memory);

    // Eliminate physical zero padding, retaining the call and strip coordinates.
    let mut low = word[..6].to_vec();
    low.extend_from_slice(&point[..ctx.block_log()]);
    let strip = b.eq_table(&word[6..]);
    let calls = b.eq_table(&point[ctx.block_log()..]);
    let random = t.samples(64);
    let (high, target) = t.reduce(ctx.high_log(), b.dot(&random, &slices));
    let physical = t.scalars(64);
    let eq = b.eq_table(&high);
    let groups = ctx.groups();
    let weight = b.sum((0..3 * groups).map(|i| eq[i] * calls[i % groups] * strip[i / groups]));
    target.equal(weight * b.dot(&random, &physical));
    low.extend(high);
    (low, physical)
}

pub(super) struct Links<'a> {
    pub random: Vec<W<'a>>,
    pub columns: [W<'a>; 18],
    pub point: Vec<W<'a>>,
    pub last: Vec<W<'a>>,
    pub multiplier: W<'a>,
    pub offset: W<'a>,
}

pub(super) struct Child<'a> {
    root: H<'a>,
    z: Vec<W<'a>>,
    ood: W<'a>,
    ring: Vec<W<'a>>,
    slices: Vec<W<'a>>,
    pub links: Links<'a>,
}

fn pins(v: Vec<W<'_>>) -> Vec<W<'_>> {
    v.into_iter().map(W::pin).collect()
}

pub(super) fn begin<'a>(t: &mut Reader<'a, '_>, ctx: &Layout) -> Child<'a> {
    let b = t.b;
    let root = t.digest();
    let z = pins(t.samples(ctx.shape().mu));
    let ood = t.scalar().pin();
    let (ring, slices) = compression(t, ctx);
    let random = pins(t.samples(ctx.log()));
    let columns = std::array::from_fn(|_| t.sample().pin());
    // The link sumcheck starts at the constant part of the signature
    // wiring. Its terminal is affine in that constant.
    let (mut point, offset) = t.reduce(ctx.log(), b.zero());
    let multiplier = point.iter().fold(b.one(), |p, &x| p * x).pin();
    point.reverse();
    let links = Links {
        random,
        columns,
        point: pins(point),
        last: pins(t.scalars(32)),
        multiplier,
        offset: offset.pin(),
    };
    Child {
        root,
        z,
        ood,
        ring: pins(ring),
        slices: pins(slices),
        links,
    }
}

struct Ring<'a> {
    target: W<'a>,
    coeff: Vec<W<'a>>,
    point: Vec<W<'a>>,
}
fn square8(mut x: W<'_>) -> W<'_> {
    for _ in 0..8 {
        x = x * x;
    }
    x
}

impl<'a> Ring<'a> {
    fn read(t: &mut Reader<'a, '_>, point: Vec<W<'a>>, slices: &[W<'a>]) -> Self {
        let b = t.b;
        let f = t.samples(8);
        let mut g = t.samples(8);
        let images: Vec<_> = slices
            .iter()
            .map(|&s| {
                let mut x = s;
                b.sum(g.iter().map(|&c| {
                    let term = c * x;
                    x = x * x;
                    term
                }))
            })
            .collect();
        let mut target = b.zero();
        let mut z = b.num(2);
        for p in (0..8).rev() {
            z = square8(z);
            let mut image = images.iter().rev().fold(b.zero(), |a, &x| a * z + x);
            for _ in 0..p {
                image = square8(image);
            }
            target = target + f[p] * image;
        }
        let mut coeff = Vec::with_capacity(64);
        for x in f {
            for c in &mut g {
                coeff.push(x * *c);
                *c = square8(*c);
            }
        }
        Self {
            target,
            coeff,
            point,
        }
    }
    fn weight(mut self, b: &'a Builder, x: &[W<'a>]) -> W<'a> {
        let mut total = b.zero();
        for c in self.coeff {
            total = total + c * b.eq_eval(&self.point, x);
            for v in &mut self.point {
                *v = *v * *v;
            }
        }
        total
    }
}

fn batch<'a>(mix: W<'a>, first: W<'a>, rest: impl DoubleEndedIterator<Item = W<'a>>) -> W<'a> {
    first + rest.rev().fold(mix.builder().zero(), |p, x| mix * (p + x))
}

pub(super) fn finish<'a>(t: &mut Reader<'a, '_>, ctx: &Layout, child: Child<'a>) -> Result<()> {
    let b = t.b;
    let Child {
        root,
        z,
        ood,
        ring,
        slices,
        links,
    } = child;
    let mut low = t.samples(5);
    let value = b.mle(links.last, &low);
    low.push(b.zero());
    low.extend_from_slice(&links.point[..ctx.block_log()]);
    let high = b.eq_table(&links.point[ctx.block_log()..]);
    let values = t.scalars(ctx.groups());
    value.equal(b.dot(&values, &high[..values.len()]));
    let ring = Ring::read(t, ring, &slices);
    let mix = t.sample();
    let target = batch(mix, ring.target, values.iter().copied().chain([ood]));
    whir::check(t, ctx.shape(), root, target, |x| {
        let (a, c) = x.split_at(low.len());
        let common = b.eq_eval(&low, a);
        let groups = b.eq_table(c);
        batch(
            mix,
            ring.weight(b, x),
            groups[..values.len()]
                .iter()
                .map(|&v| v * common)
                .chain([b.eq_eval(&z, x)]),
        )
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use pq_statement::compact as wire;

    pub fn pair() -> Result<(Statement, Vec<u8>)> {
        let mut batch = wire::Batch::from(bincode::deserialize::<pq_statement::Batch>(
            include_bytes!("../../../../lean/tests/vectors/pair.batch"),
        )?);
        for row in &mut batch.rows {
            row.stake *= 0x1_0000_0001;
        }
        v5::prove(&batch, None)
    }

    /// This is an oracle for testing the non-link stages independently.
    /// It is never a prover input or a verifier decision.
    fn compare(st: &Statement, proof: &[u8]) -> Result<()> {
        let body = v5::body(proof)?;
        let (ctx, tail) = v5::parse(st, body)?;
        let read = v5::read_equations(&ctx, tail)?;
        let prefix = &body[..body.len() - tail.len()];
        let b = Builder::new(arith::Mode::Witness);
        let mut session = Session::Prepare;
        let input = roster::admit(&b, st, Some(prefix), &mut session)?;
        let shape = Layout(input.paths.len());
        let mut t = Reader::new(&b, Some(&read), input.seed, prefix.len());
        let child = begin(&mut t, &shape);
        session.flush(&b)?;
        let l = &child.links;
        let (constant, weights) = wiring::evaluate(
            &ctx.paths,
            &l.random.iter().map(|w| w.value()).collect::<Vec<_>>(),
            &l.point.iter().map(|w| w.value()).collect::<Vec<_>>(),
            &l.columns.map(W::value),
            ctx.key,
        )?;
        let dot: F = weights
            .iter()
            .zip(&l.last)
            .map(|(&x, w)| x * w.value())
            .sum();
        assert_eq!(l.offset.value() + l.multiplier.value() * constant, dot);
        signature::check(&b, &mut session, l, ctx.key, &input.paths)?;
        finish(&mut t, &shape, child)?;
        t.finish()?;
        session.flush(&b)?;
        eprintln!(
            "signers={} prefix={} full verifier circuit {:?}",
            shape.0,
            prefix.len(),
            b.finish()?.size
        );
        Ok(())
    }

    #[test]
    fn match_standalone_schedule_including_whir() -> Result<()> {
        let (st, proof) = pair()?;
        compare(&st, &proof)
    }

    #[test]
    #[ignore = "requires the pinned v5 fixture directory"]
    fn match_all_standalone_schedules() -> Result<()> {
        let home = std::path::PathBuf::from(std::env::var("CROSSLINK_FULL_FIXTURES")?);
        for name in ["s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11"] {
            let st = wire::decode(&std::fs::read(home.join(format!("{name}.public")))?)
                .map_err(anyhow::Error::msg)?;
            compare(&st, &std::fs::read(home.join(format!("{name}.v5")))?)?;
        }
        Ok(())
    }
}
