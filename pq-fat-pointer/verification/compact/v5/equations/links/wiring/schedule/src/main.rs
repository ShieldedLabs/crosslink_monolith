mod run {
    // Execute the pinned wiring schedule on a ring of formal monomials.
    // Up to one selected random coordinate, evaluation coordinate, column,
    // and base-field literal occur in each term. Addition retains every term.
    // We compare all terms including repeated contributions, without cancellation.
    use rayon::prelude::*;
    use std::{
        io::{BufWriter, Write},
        iter::Sum,
        ops::{Add, AddAssign, BitXorAssign, Mul},
        sync::Mutex,
    };
    type Result<T> = std::result::Result<T, &'static str>;
    macro_rules! ensure {
        ($e:expr,$m:literal) => {
            if !$e {
                return Err($m);
            }
        };
    }
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Term {
        random: Option<usize>,
        eq: Option<usize>,
        col: Option<usize>,
        literal: Option<u64>,
    }
    fn disjoint<T>(x: Option<T>, y: Option<T>) -> Option<T> {
        assert!(x.is_none() || y.is_none());
        x.or(y)
    }
    impl Term {
        fn times(self, other: Self) -> Self {
            Self {
                random: disjoint(self.random, other.random),
                eq: disjoint(self.eq, other.eq),
                col: disjoint(self.col, other.col),
                literal: disjoint(self.literal, other.literal),
            }
        }
    }
    #[derive(Clone, Copy, Debug)]
    enum Node {
        Zero,
        One,
        Var(Term),
        Coordinate(bool, usize),
        Low(bool, usize),
        High(bool, usize),
        Add(F, F),
        Mul(F, F),
    }
    #[derive(Clone, Copy, Debug)]
    pub struct F(usize);
    static STORE: Mutex<Vec<Node>> = Mutex::new(Vec::new());
    fn clear() {
        let mut nodes = STORE.lock().unwrap();
        nodes.clear();
        nodes.extend([Node::Zero, Node::One]);
    }
    fn alloc(n: Node) -> F {
        let mut nodes = STORE.lock().unwrap();
        let i = nodes.len();
        nodes.push(n);
        F(i)
    }
    fn get(x: F) -> Node {
        STORE.lock().unwrap()[x.0]
    }
    fn selector(random: bool, index: usize) -> Term {
        if random {
            Term {
                random: Some(index),
                ..Default::default()
            }
        } else {
            Term {
                eq: Some(index),
                ..Default::default()
            }
        }
    }
    impl F {
        const ZERO: Self = Self(0);
        const ONE: Self = Self(1);
        fn mul_base_unreduced(self, x: F64) -> F192Unreduced {
            F192Unreduced(if x.0 == 0 {
                Self::ZERO
            } else {
                self * alloc(Node::Var(Term {
                    literal: Some(x.0),
                    ..Default::default()
                }))
            })
        }
        fn mul_unreduced(self, x: F) -> F192Unreduced {
            F192Unreduced(self * x)
        }
    }
    struct F64(u64);
    #[derive(Clone, Copy)]
    struct F192Unreduced(F);
    impl F192Unreduced {
        const ZERO: Self = Self(F::ZERO);
        fn reduce(self) -> F {
            self.0
        }
    }
    impl BitXorAssign for F192Unreduced {
        fn bitxor_assign(&mut self, x: Self) {
            self.0 += x.0;
        }
    }
    impl Add for F {
        type Output = Self;
        fn add(self, x: Self) -> Self {
            alloc(Node::Add(self, x))
        }
    }
    impl AddAssign for F {
        fn add_assign(&mut self, b: Self) {
            *self = *self + b
        }
    }
    impl Mul for F {
        type Output = Self;
        fn mul(self, b: Self) -> Self {
            match (get(self), get(b)) {
                (Node::High(a, j), Node::Low(a2, i)) => {
                    assert_eq!(a, a2);
                    assert!(i < 1024);
                    alloc(Node::Var(selector(a, 1024 * j + i)))
                }
                (Node::One, Node::Low(a, i)) => alloc(Node::Var(selector(a, i))),
                _ => alloc(Node::Mul(self, b)),
            }
        }
    }
    impl Sum for F {
        fn sum<I: Iterator<Item = Self>>(xs: I) -> Self {
            xs.fold(Self::ZERO, |a, b| a + b)
        }
    }
    fn mul4(a: [F; 4], b: [F; 4]) -> [F; 4] {
        std::array::from_fn(|i| a[i] * b[i])
    }
    fn coordinates(random: bool, log: usize) -> Vec<F> {
        (0..log)
            .map(|j| alloc(Node::Coordinate(random, j)))
            .collect()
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
    #[allow(unused_imports)]
    use checked_eq::eq_table_checked;
    fn eq_table_serial(x: &[F]) -> Vec<F> {
        let Some(first) = x.first() else {
            return vec![F::ONE];
        };
        let Node::Coordinate(random, base) = get(*first) else {
            panic!()
        };
        assert!(base == 0 && x.len() == 10 || base == 10);
        for (i, x) in x.iter().enumerate() {
            assert!(matches!(get(*x),Node::Coordinate(a,j)if a==random&&j==base+i));
        }
        (0..1 << x.len())
            .map(|i| {
                alloc(if base == 0 {
                    Node::Low(random, i)
                } else {
                    Node::High(random, i)
                })
            })
            .collect()
    }

    fn expand(nodes: &[Node], root: F) -> Vec<Term> {
        let mut out = Vec::new();
        let mut pending = vec![root];
        while let Some(x) = pending.pop() {
            match nodes[x.0] {
                Node::Zero => {}
                Node::One => out.push(Term::default()),
                Node::Var(v) => out.push(v),
                Node::Add(a, b) => {
                    pending.push(a);
                    pending.push(b);
                }
                Node::Mul(a, b) => {
                    let ys = expand(nodes, b);
                    for x in expand(nodes, a) {
                        for y in &ys {
                            out.push(x.times(*y));
                        }
                    }
                }
                _ => panic!("unresolved equality weights"),
            }
        }
        out.sort();
        out
    }

    include!("projection.rs");

    struct Record {
        offset: usize,
        seen: [[bool; 18]; 561],
        ordered: Vec<String>,
        expected: [Vec<Term>; 19],
    }
    impl Record {
        fn new(rank: usize) -> Self {
            Self {
                offset: rank * 561,
                seen: [[false; 18]; 561],
                ordered: Vec::new(),
                expected: Default::default(),
            }
        }
        fn own(&mut self, i: usize, j: usize) {
            assert!(!self.seen[i][j]);
            self.seen[i][j] = true;
            let index = self.offset + i;
            self.expected[j].push(Term {
                random: Some(index),
                col: Some(j),
                eq: Some(index),
                literal: None,
            });
        }
    }
    impl Wiring for Record {
        fn fix(&mut self, i: usize, j: usize, x: u64) {
            self.own(i, j);
            self.ordered.push(format!("{i} {j} F {x}"));
            if x != 0 {
                self.expected[18].push(Term {
                    random: Some(self.offset + i),
                    eq: None,
                    col: Some(j),
                    literal: Some(x),
                });
            }
        }
        fn copy(&mut self, i: usize, j: usize, prev: usize, n: usize) {
            assert!(prev < i && n <= 4);
            for k in 0..n {
                self.own(i, j + k);
                self.ordered.push(format!("{i} {} C {prev} {k}", j + k));
                self.expected[14 + k].push(Term {
                    random: Some(self.offset + i),
                    eq: Some(self.offset + prev),
                    col: Some(j + k),
                    literal: None,
                });
            }
        }
    }
    fn record(i: usize, key: [u64; 4], p: &Path) -> Record {
        let mut b = Builder {
            sink: Record::new(i),
            key,
            next: 0,
        };
        b.signature(p);
        b.sink
    }
    fn compare(paths: &[Path], key: [u64; 4]) {
        for checked in [false, true] {
            compare_dispatch(paths, key, checked);
        }
    }
    fn compare_dispatch(paths: &[Path], key: [u64; 4], checked: bool) {
        clear();
        let log = (paths.len() * 561).next_power_of_two().ilog2() as usize;
        let columns = std::array::from_fn(|j| {
            alloc(Node::Var(Term {
                col: Some(j),
                ..Default::default()
            }))
        });
        let random = coordinates(true, log);
        let point = coordinates(false, log);
        let mut visits = Vec::new();
        let (c, w) = if checked {
            let counter = std::cell::RefCell::new(&mut visits);
            evaluate_with(paths, &random, &point, &columns, key, |p| {
                counter.borrow_mut().push(p.len());
                eq_table_checked(p)
            })
        } else {
            evaluate(paths, &random, &point, &columns, key)
        }
        .unwrap();
        if checked {
            assert_eq!(visits, [10, log - 10, 10, log - 10]);
        }
        let mut expected: [Vec<Term>; 19] = Default::default();
        for (i, path) in paths.iter().enumerate() {
            for (e, weights) in expected.iter_mut().zip(record(i, key, path).expected) {
                e.extend(weights);
            }
        }
        let nodes = STORE.lock().unwrap();
        for (i, (x, mut terms)) in w.into_iter().chain([c]).zip(expected).enumerate() {
            terms.sort();
            let actual = expand(&nodes, x);
            assert_eq!(actual.len(), terms.len(), "column {i}");
            for (a, b) in actual.into_iter().zip(terms) {
                assert_eq!(a, b, "column {i}");
            }
        }
    }

    fn windows() {
        clear();
        let table = Weights::new(&coordinates(true, 20), eq_table_checked);
        for k in 0..1024 {
            let start = k * 561;
            let weights = table.at(start);
            for (j, w) in weights.into_iter().enumerate() {
                let Node::Var(term) = get(w) else { panic!() };
                assert_eq!(term, selector(true, start + j));
            }
        }
    }
    fn collision() {
        for row in [0, 560] {
            for j in 0..18 {
                let mut d = Destinations::new();
                d.mark_span(row, 0, j.min(8));
                d.mark_span(row, 12, 0);
                d.mark(row, j);
                assert_eq!(d.overlap, 0);
                d.mark_span(row, j, 1);
                d.mark(1, 0);
                assert_eq!(d.overlap, 1u32 << j);
            }
        }
    }
    fn words<const N: usize>(b: &[u8]) -> [u64; N] {
        std::array::from_fn(|i| u64::from_le_bytes(b[8 * i..8 * i + 8].try_into().unwrap()))
    }
    pub(super) fn main() {
        let mut stdout = BufWriter::new(std::io::stdout());
        windows();
        collision();
        let mut paths = Vec::new();
        for line in std::fs::read_to_string("cases.tsv").unwrap().lines() {
            let b: Vec<u8> = line
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            assert_eq!(b.len(), 160);
            let key = words(&b);
            let path = Path {
                pk: words(&b[32..]),
                digest: words(&b[80..]),
                messages: std::array::from_fn(|j| words(&b[112 + 16 * j..])),
            };
            let record = record(0, key, &path);
            writeln!(stdout, "561 {}", record.ordered.len()).unwrap();
            for e in record.ordered {
                writeln!(stdout, "{e}").unwrap();
            }
            compare(&[path], key);
            paths.push(path);
        }
        for k in [2, 3, 7, 16] {
            compare(&paths[..k], [0, 1, 2, 3]);
        }
        eprintln!(
            "Checked 1,024 tiled windows, overlap branches and 20 symbolic batches with serial and checked dispatch."
        );
    }
}
fn main() {
    run::main();
}
