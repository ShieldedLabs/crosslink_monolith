use crate::{
    F, GATE_LOG, LANES, Reduction, WORD_LOG, expect_tables, node, wiring, wiring_with, xof_weights,
};
use std::ops::BitXor;

fn to_scalar(x: &F) -> F {
    *x
}
fn from_scalar(x: F) -> F {
    x
}
struct F192Unreduced(F);
impl F192Unreduced {
    const ZERO: Self = Self(F::ZERO);
    fn reduce(self) -> F {
        node(13, self.0.0, 0)
    }
}
impl F {
    fn mul_unreduced(self, b: F) -> F192Unreduced {
        F192Unreduced(node(11, self.0, b.0))
    }
}
impl BitXor for F192Unreduced {
    type Output = Self;
    fn bitxor(self, b: Self) -> Self {
        Self(node(12, self.0.0, b.0.0))
    }
}
#[derive(Debug)]
pub(super) enum VerifierError {
    Blake3,
}
#[derive(Debug, PartialEq)]
pub(super) struct BlakeOpening {
    point: Vec<F>,
    slices: Vec<F>,
    memory_point: Vec<F>,
    memory_values: [F; 3],
}
fn pt(n: usize) -> Vec<F> {
    (0..n).map(|i| node(3, n, i)).collect()
}
fn slices() -> Vec<F> {
    (0..64).map(|j| node(14, j, 0)).collect()
}
pub(super) struct Transcript<'a> {
    step: usize,
    events: &'a [F; 5],
    gate: F,
    word: F,
    start: F,
    beta: F,
    first: F,
}
impl Transcript<'_> {
    fn at(&mut self, i: usize) {
        assert_eq!(self.step, i);
        self.step += 1;
    }
    fn samples(&mut self, n: usize) -> Vec<F> {
        self.at(4);
        assert_eq!(n, 4);
        pt(4)
    }
    fn sample(&mut self) -> F {
        self.at(7);
        self.beta
    }
    fn next_scalar(&mut self) -> Result<F, VerifierError> {
        let index = match self.step {
            1..=3 => self.step - 1,
            5..=6 => self.step - 2,
            _ => panic!(),
        };
        self.step += 1;
        Ok(self.events[index])
    }
    fn next_scalars(&mut self, n: usize) -> Result<Vec<F>, VerifierError> {
        self.at(9);
        assert_eq!(n, 64);
        Ok(slices())
    }
}
fn read_layer(t: &mut Transcript<'_>, n: usize, initial: F) -> Result<(Vec<F>, F), VerifierError> {
    match n {
        14 => {
            t.at(0);
            assert_eq!(initial, t.first);
            Ok((pt(14), t.gate))
        }
        8 => {
            t.at(8);
            assert_eq!(initial, t.start);
            Ok((pt(8), t.word))
        }
        _ => panic!(),
    }
}
include!("controller.rs");

pub(super) fn test() {
    let rho = node(8, 0, 0);
    let beta = node(9, 0, 0);
    let mut r = Reduction::new(rho, vec![]);
    r.point = pt(19);
    r.claim = node(15, 0, 0);
    let active = node(6, 0, 0);
    let [x, y, z, lo, hi] = std::array::from_fn(|i| node(10, i, 0));
    let (coeff, bias) = wiring(&r, &pt(14), &pt(4), beta, false);
    expect_tables(&[(false, 14), (false, 4)]);
    let start = (active * bias + x) + beta * (y + beta * (z + beta * (lo + beta * hi)));
    let mut word = F::ZERO;
    for b in 0..256 {
        let mut acc = F::ZERO;
        for j in 0..64 {
            let product = node(11, coeff[64 * b + j].0, node(14, j, 0).0);
            acc = node(12, acc.0, product.0);
        }
        word += node(4, 8, b) * node(13, acc.0, 0);
    }
    let events = [x, y, z, lo, hi];
    let mut t = Transcript {
        step: 0,
        events: &events,
        gate: x * y + z,
        word,
        start,
        beta,
        first: r.claim,
    };
    let expected = BlakeOpening {
        point: [pt(8), pt(19)].concat(),
        slices: slices(),
        memory_point: [pt(19), pt(4)].concat(),
        memory_values: [lo, hi, F::ZERO],
    };
    assert_eq!(verify_scaled(&mut t, &r, active).unwrap(), expected);
    assert_eq!(t.step, 10);
    expect_tables(&[(true, 14), (true, 4), (true, 8)]);
    let mut bad_gate = Transcript {
        step: 0,
        gate: F::ZERO,
        ..t
    };
    assert!(verify_scaled(&mut bad_gate, &r, active).is_err());
    assert_eq!(bad_gate.step, 4);
    expect_tables(&[]);
    let mut bad_word = Transcript {
        step: 0,
        word: F::ZERO,
        ..t
    };
    assert!(verify_scaled(&mut bad_word, &r, active).is_err());
    assert_eq!(bad_word.step, 10);
    expect_tables(&[(true, 14), (true, 4), (true, 8)]);
    println!(
        "Symbolic controller checked serial and checked table dispatch, gate and slice conditions, 16,384 product calls, layer arguments and opening layout."
    );
}
