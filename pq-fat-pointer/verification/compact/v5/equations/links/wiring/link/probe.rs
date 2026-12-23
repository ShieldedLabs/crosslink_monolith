// The transcript, evaluation callback and comparison oracle are instrumented.
// All field expressions carry structural identities, with no simplification.
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, VecDeque},
    iter::Sum,
    ops::{Add, Mul},
};
type Result<T> = std::result::Result<T, &'static str>;
const IO: usize = 18;
type Row = [F; IO];
#[derive(Clone, Copy, Debug)]
struct F(usize);
mod verifier {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct E(pub(super) usize);
    impl E {
        pub(super) fn new(a: u64, b: u64, c: u64) -> Self {
            assert!(a <= 1 && b == 0 && c == 0);
            E(a as usize)
        }
    }
}
use verifier::E;
fn from_scalar(x: E) -> F {
    F(x.0)
}
fn to_scalar(x: &F) -> E {
    E(x.0)
}
type Test = (usize, usize, bool);
thread_local! {
    static DAG:RefCell<HashMap<(u8,usize,usize),usize>>=RefCell::new(HashMap::new());
    static GUARDS:RefCell<VecDeque<Test>>=RefCell::new(VecDeque::new());
}
fn node(op: u8, i: usize, j: usize) -> F {
    DAG.with(|m| {
        let mut m = m.borrow_mut();
        let id = m.len() + 2;
        F(*m.entry((op, i, j)).or_insert(id))
    })
}
impl F {
    const ZERO: Self = F(0);
}
impl Add for F {
    type Output = Self;
    fn add(self, x: Self) -> Self {
        node(0, self.0, x.0)
    }
}
impl Mul for F {
    type Output = Self;
    fn mul(self, x: Self) -> Self {
        node(1, self.0, x.0)
    }
}
impl std::ops::AddAssign for F {
    fn add_assign(&mut self, x: Self) {
        *self = *self + x;
    }
}
impl Sum for F {
    fn sum<I: Iterator<Item = Self>>(xs: I) -> Self {
        xs.fold(Self::ZERO, |a, b| a + b)
    }
}
impl PartialEq for F {
    fn eq(&self, b: &Self) -> bool {
        GUARDS.with(|g| {
            let (left, right, answer) = g.borrow_mut().pop_front().expect("unexpected guard");
            assert_eq!((self.0, b.0), (left, right));
            answer
        })
    }
}
// The equality-table primitive is a symbolic callback in this harness.
// The verifier-only alias must preserve the same input coordinates.
#[allow(dead_code)]
mod checked_eq {
    use super::F;
    pub(super) fn eq_table_checked(p: &[F]) -> Vec<F> {
        super::eq_table_serial(p)
    }
}
fn eq_table_serial(p: &[F]) -> Vec<F> {
    let table = p.iter().fold(0, |a, x| node(2, a, x.0).0);
    (0..1 << p.len()).map(|i| node(3, table, i)).collect()
}
macro_rules! ensure {
    ($e:expr,$why:literal) => {
        if !$e {
            return Err($why);
        }
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error {
    None,
    Scalar(usize),
    Callback,
    Wiring,
    Packed,
}
#[derive(Debug, PartialEq, Eq)]
enum Read {
    Sample(usize),
    Scalar,
    Array(usize),
}
struct Transcript<'a> {
    reads: &'a mut Vec<Read>,
    taken: usize,
    failure: Error,
}
impl Transcript<'_> {
    fn samples(&mut self, n: usize) -> Vec<E> {
        self.reads.push(Read::Sample(n));
        (0..n).map(|j| E(node(4, self.reads.len(), j).0)).collect()
    }
    fn sample(&mut self) -> E {
        self.samples(1)[0]
    }
    fn scalar(&mut self, j: usize) -> Result<E> {
        self.taken += 1;
        if self.failure == Error::Scalar(self.taken) {
            return Err("scalar");
        }
        Ok(E(node(5, self.reads.len(), j).0))
    }
    fn next_scalar(&mut self) -> Result<E> {
        self.reads.push(Read::Scalar);
        self.scalar(0)
    }
    fn next_scalars(&mut self, n: usize) -> Result<Vec<E>> {
        self.reads.push(Read::Array(n));
        (0..n).map(|j| self.scalar(j)).collect()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Layout {
    log: usize,
    block: usize,
    groups: usize,
    high: usize,
}
struct Instance {
    key: [u64; 4],
    paths: Layout,
}
impl Instance {
    fn log(&self) -> usize {
        self.paths.log
    }
}
trait HashLayout {
    fn groups(&self) -> usize;
    fn block_log(&self) -> usize;
    fn high_log(&self) -> usize;
}
impl HashLayout for Instance {
    fn groups(&self) -> usize {
        self.paths.groups
    }
    fn block_log(&self) -> usize {
        self.paths.block
    }
    fn high_log(&self) -> usize {
        self.paths.high
    }
}
fn point(l: Layout) -> Vec<F> {
    (0..l.log).rev().map(|i| node(4, 5 + 3 * i, 0)).collect()
}
fn constant() -> F {
    node(6, 0, 0)
}
fn weight(i: usize) -> F {
    node(7, i, 0)
}
mod wiring {
    use super::*;
    pub(super) fn evaluate_with(
        l: &Layout,
        random: &[F],
        p: &[F],
        col: &Row,
        key: [u64; 4],
        table: impl Fn(&[F]) -> Vec<F>,
    ) -> Result<(F, Row)> {
        assert_eq!(
            table(&p[..3]).iter().map(to_scalar).collect::<Vec<_>>(),
            eq_table_serial(&p[..3])
                .iter()
                .map(to_scalar)
                .collect::<Vec<_>>()
        );
        assert_eq!(random.len(), l.log);
        for (i, x) in random.iter().enumerate() {
            assert_eq!(x.0, node(4, 1, i).0)
        }
        for (i, x) in col.iter().enumerate() {
            assert_eq!(x.0, node(4, 2, i).0)
        }
        assert_eq!(
            p.iter().map(to_scalar).collect::<Vec<_>>(),
            point(*l).iter().map(to_scalar).collect::<Vec<_>>()
        );
        assert_eq!(key[..3], [33, 34, 35]);
        if key[3] == 1 {
            return Err("callback");
        }
        Ok((constant(), std::array::from_fn(weight)))
    }
}
mod controller {
    use super::*;
    include!("projection.rs");
}
fn run(l: Layout, fail: Error) {
    let mut expected = vec![Read::Sample(l.log), Read::Sample(18)];
    let mut claim = constant();
    for i in 0..l.log {
        expected.extend([Read::Scalar, Read::Scalar, Read::Sample(1)]);
        let a = node(5, 3 + 3 * i, 0);
        let c = node(5, 4 + 3 * i, 0);
        let t = node(4, 5 + 3 * i, 0);
        claim = a + t * ((claim + c) + t * c);
    }
    let p = point(l);
    let last = |j| node(5, 3 + 3 * l.log, j);
    let q: Vec<_> = (0..5).map(|i| node(4, 4 + 3 * l.log, i)).collect();
    let values = |i| node(5, 5 + 3 * l.log, i);
    let first = (0..18).fold(F::ZERO, |s, j| s + weight(j) * last(j));
    let low = eq_table_serial(&q);
    let full = (0..32).fold(F::ZERO, |s, j| s + low[j] * last(j));
    let top = eq_table_serial(&p[l.block..]);
    let grouped = (0..l.groups).fold(F::ZERO, |s, i| s + top[i] * values(i));
    let cases = vec![
        (claim.0, first.0, fail != Error::Wiring),
        (grouped.0, full.0, fail != Error::Packed),
    ];
    GUARDS.with(|g| *g.borrow_mut() = cases.into());
    let mut reads = Vec::new();
    let mut t = Transcript {
        reads: &mut reads,
        taken: 0,
        failure: fail,
    };
    let ctx = Instance {
        key: [33, 34, 35, (fail == Error::Callback) as u64],
        paths: l,
    };
    let result = controller::verify(&mut t, &ctx).and_then(|(point, value)| {
        assert_eq!(point.len(), l.log + 8);
        assert_eq!(
            point.iter().map(to_scalar).collect::<Vec<_>>(),
            q.iter()
                .chain(&[F::ZERO; 3])
                .chain(&p)
                .map(to_scalar)
                .collect::<Vec<_>>()
        );
        assert_eq!(value.0, full.0);
        controller::verify_points(&mut t, &ctx, &point, value)
    });
    let first_guard = match fail {
        Error::Scalar(k) => k > 2 * l.log + 32,
        Error::Callback => false,
        _ => true,
    };
    let second_guard = matches!(fail, Error::None | Error::Packed);
    GUARDS.with(|g| {
        assert_eq!(
            g.borrow().len(),
            2 - first_guard as usize - second_guard as usize
        )
    });
    match fail {
        Error::Scalar(k) => {
            assert_eq!(result.unwrap_err(), "scalar");
            if k <= 2 * l.log {
                expected.truncate(2 + 3 * ((k - 1) / 2) + 1 + (k - 1) % 2)
            } else if k <= 2 * l.log + 32 {
                expected.push(Read::Array(32))
            } else {
                expected.extend([Read::Array(32), Read::Sample(5), Read::Array(l.groups)])
            }
        }
        Error::Callback => assert_eq!(result.unwrap_err(), "callback"),
        Error::Wiring => {
            assert_eq!(result.unwrap_err(), "packed wiring failed");
            expected.push(Read::Array(32))
        }
        Error::None | Error::Packed => {
            expected.extend([Read::Array(32), Read::Sample(5), Read::Array(l.groups)]);
            if fail == Error::Packed {
                assert_eq!(result.unwrap_err(), "incorrect packed I/O opening")
            } else {
                let outputs = result.unwrap();
                assert_eq!(outputs.len(), l.groups);
                for (i, (bits, x)) in outputs.into_iter().enumerate() {
                    let mut want: Vec<_> = q.iter().map(to_scalar).collect();
                    want.push(E(0));
                    want.extend(p[..l.block].iter().map(to_scalar));
                    want.extend((0..l.high).map(|j| E((i >> j) & 1)));
                    assert_eq!(bits, want);
                    assert_eq!(x, to_scalar(&values(i)));
                }
            }
        }
    }
    assert_eq!(reads, expected);
}
fn main() {
    let mut layouts = BTreeSet::new();
    for k in 1..=1024usize {
        let active = k * 561;
        let log = 10.max(active.next_power_of_two().ilog2() as usize);
        let block = 10.max(log - 4);
        let groups = active.div_ceil(1 << block);
        let high = (3 * groups).next_power_of_two().ilog2() as usize;
        layouts.insert(Layout {
            log,
            block,
            groups,
            high,
        });
    }
    let mut n = 0;
    for &l in &layouts {
        for fail in [Error::None, Error::Callback, Error::Wiring, Error::Packed]
            .into_iter()
            .chain((1..=2 * l.log + 32 + l.groups).map(Error::Scalar))
        {
            run(l, fail);
            n += 1;
        }
    }
    println!(
        "{n} controller traces passed across {} distinct layouts",
        layouts.len()
    );
}
