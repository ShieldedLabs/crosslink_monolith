// Arithmetic expression interning. Equal keys represent the same syntax, including
// grouping and duplicates. Hash collisions are resolved by exact key equality.
#![allow(dead_code)]
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::{Add, AddAssign, Mul, MulAssign},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct F192(usize);
type F = F192;
type Node = (u8, usize, usize);
thread_local! {
    static DAG: RefCell<HashMap<Node,usize>> = RefCell::new(HashMap::new());
}
fn node(tag: u8, i: usize, j: usize) -> F {
    DAG.with(|dag| {
        let mut dag = dag.borrow_mut();
        let next = dag.len() + 2;
        F192(*dag.entry((tag, i, j)).or_insert(next))
    })
}
impl Add for F {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        node(0, self.0, other.0)
    }
}
impl Mul for F {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        node(1, self.0, other.0)
    }
}
impl AddAssign for F {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs
    }
}
impl MulAssign for F {
    fn mul_assign(&mut self, rhs: Self) {
        *self = *self * rhs
    }
}
impl F192 {
    const ZERO: Self = Self(0);
    const ONE: Self = Self(1);
    fn new(x: u64, y: u64, z: u64) -> Self {
        assert_eq!((x, y, z), (2, 0, 0));
        node(2, 0, 0)
    }
}
fn mul2(x: [F; 2], y: [F; 2]) -> [F; 2] {
    [x[0] * y[0], x[1] * y[1]]
}
// Track dispatch independently from the table expression; both primitives
// have the same symbolic coordinates. The checked implementation is modeled
// separately in RustEqChecked. This harness does not execute it.
thread_local! {
    static TABLES: RefCell<Vec<(bool,usize)>> = const {RefCell::new(Vec::new())};
}
fn expect_tables(want: &[(bool, usize)]) {
    TABLES.with(|v| assert_eq!(std::mem::take(&mut *v.borrow_mut()), want));
}
fn mock_table(p: &[F], checked: bool) -> Vec<F> {
    assert!(matches!(p.len(), 4 | 8 | 14));
    for (i, &x) in p.iter().enumerate() {
        assert_eq!(x, node(3, p.len(), i));
    }
    TABLES.with(|v| v.borrow_mut().push((checked, p.len())));
    (0..1 << p.len()).map(|i| node(4, p.len(), i)).collect()
}
mod checked_eq {
    pub(super) fn eq_table_checked(p: &[super::F]) -> Vec<super::F> {
        super::mock_table(p, true)
    }
}
fn eq_table_serial(p: &[F]) -> Vec<F> {
    mock_table(p, false)
}
mod circuit;
use circuit::{TRIPLES, Triple};
include!("body.rs");
fn main() {
    circuit::check();
    expect_tables(&[(false, 14), (false, 4)]);
}
