//! A circuit over leanVM's binary extension field. All nonlinear results
//! live in the same base-field stack as the BLAKE3 calls. Linear expressions
//! only need a local tape, which is transposed and discarded at each segment.
//!
//! A wire's numeric value is advice. Only constants and public loop bounds
//! may decide the shape of a circuit. A shape pass needs no private inputs.
use super::*;
use std::{
    cell::RefCell,
    ops::{Add, Mul},
    panic::Location,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Count,
    Witness,
    Prove,
    /// Generate assignments of a fixed row without rebuilding the linear tape.
    Row,
    Verify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Size {
    pub calls: usize,
    pub words: usize,
    pub gates: usize,
    pub segments: usize,
    pub groups: [Group; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Group {
    pub rows: usize,
    pub words: usize,
    pub gates: usize,
    pub ports: usize,
    pub narrow: usize,
    pub bits: usize,
}

impl Group {
    pub fn width(self) -> usize {
        self.words.next_power_of_two()
    }
}

#[derive(Default)]
pub(super) struct Cache {
    pub values: Vec<F>,
    pub rows: Vec<rows::Products>,
}

#[derive(Default)]
pub(super) struct Data {
    pub size: Size,
    pub calls: Vec<Call>,
    pub words: Vec<F64>,
    pub uppers: Vec<usize>,
    pub blocks: Vec<Vec<Vec<F64>>>,
    pub tables: Vec<Cache>,
}

// IDs of auxiliary words are relative to the start of the arithmetic area.
// IDs for hash words are the physical indices in the first strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Id(u32);
const INDEX: u32 = (1 << 29) - 1;
const WIDE: u32 = 1 << 29;
const KIND: u32 = 3 << 30;
const AUX: u32 = 1 << 30;
const HASH: u32 = 2 << 30;
const LOCAL: u32 = 3 << 30;
const CONST: Id = Id(0);
const ONE: Id = Id(1);

impl Id {
    fn new(kind: u32, pos: usize, wide: bool) -> Self {
        assert!(pos <= INDEX as usize);
        Self(kind | if wide { WIDE } else { 0 } | pos as u32)
    }
    fn index(self) -> usize {
        (self.0 & INDEX) as usize
    }
    fn wide(self) -> bool {
        self.0 & WIDE != 0
    }
    // Only committed auxiliary words have unique stable identities here.
    // In assignment mode unrelated temporary linear expressions can alias.
    fn is_bit([a, b, c]: [Id; 3]) -> bool {
        a.0 & (KIND | WIDE) == AUX && a == b && b == c
    }
    fn local(self) -> bool {
        self.0 & KIND == LOCAL
    }
}

#[derive(Clone, Copy)]
enum Linear {
    Add(Id, Id),
    Scale(Id, u32),
    Constant(u32),
}

#[derive(Default)]
pub(super) struct Tape {
    linear: Vec<Linear>,
    factors: Vec<F>,
    pub gates: Vec<[Id; 3]>,
    dots: Vec<std::ops::Range<usize>>,
    pub rows: Vec<Triple>,
    pub products: rows::Products,
}

impl Tape {
    fn factor(&mut self, k: F) -> u32 {
        let i = self.factors.len();
        self.factors.push(k);
        i.try_into().unwrap()
    }
    fn push(&mut self, op: Linear, wide: bool) -> Id {
        let id = Id::new(LOCAL, self.linear.len(), wide);
        self.linear.push(op);
        id
    }
    fn id(&mut self, w: W<'_>) -> Id {
        if w.id != CONST || w.v == F::ZERO {
            w.id
        } else if w.v == F::ONE {
            ONE
        } else {
            let k = self.factor(w.v);
            self.push(Linear::Constant(k), w.wide())
        }
    }

    /// One selector per equation. All summands of a dot product
    /// contribute to a single residual, in disjoint ranges.
    pub fn selectors(&self, mut weights: Vec<F>) -> Vec<F> {
        for entries in &self.dots {
            let w = weights[entries.start];
            weights[entries.clone()].fill(w);
        }
        weights
    }
    pub fn gate_kinds(&self) -> impl Iterator<Item = rows::Kind> + '_ {
        self.gates.iter().map(|&ids| {
            if Id::is_bit(ids) {
                rows::Kind::Bit
            } else if !ids[0].wide() && !ids[1].wide() {
                rows::Kind::Base
            } else {
                rows::Kind::Ext
            }
        })
    }

    // An affine map commutes with the row fold if each constant is
    // multiplied by the mass of the active rows. This evaluates the
    // template only once at the final folded assignment.
    pub fn evaluate(&self, ports: &[F], columns: &[F], active: F) -> Vec<Triple> {
        let mut local = Vec::with_capacity(self.linear.len());
        let value = |id: Id, local: &[F]| {
            let i = id.index();
            match id.0 & KIND {
                LOCAL => local[i],
                HASH => ports[i],
                AUX if id.wide() => {
                    columns[i] + columns[i + 1] * F::Y + columns[i + 2] * F::new(0, 0, 1)
                }
                AUX => columns[i],
                _ if id == ONE => active,
                _ => F::ZERO,
            }
        };
        for &op in &self.linear {
            let item = match op {
                Linear::Add(a, b) => value(a, &local) + value(b, &local),
                Linear::Scale(a, k) => value(a, &local) * self.factors[k as usize],
                Linear::Constant(k) => active * self.factors[k as usize],
            };
            local.push(item);
        }
        self.gates
            .iter()
            .map(|triple| {
                let [x, y, z] = triple.map(|id| value(id, &local));
                Triple { x, y, z }
            })
            .collect()
    }

    /// Distribute the random terminal gate weights back to stack words.
    /// The constant contribution moves to the claim in characteristic two.
    pub fn transpose(&self, dst: &mut Accum, selector: &[F], point: &[F], beta: F, mix: F) {
        let mut local = vec![F::ZERO; self.linear.len()];
        let mut bias = F::ZERO;
        let mut send = |local: &mut [F], id: Id, w: F| {
            let i = id.index();
            match id.0 & KIND {
                LOCAL => local[i] += w,
                HASH => dst.weights[i] += w,
                AUX => {
                    let j = dst.start + i;
                    dst.weights[j] += w;
                    if id.wide() {
                        dst.weights[j + 1] += w * F::Y;
                        dst.weights[j + 2] += w * F::new(0, 0, 1);
                    }
                }
                _ if id == ONE => bias += w,
                _ => debug_assert_eq!(id, CONST),
            }
        };
        let sq = beta * beta;
        for ((&[a, b, c], &e), &rho) in self.gates.iter().zip(point).zip(selector) {
            let base = mix * e;
            let wa = base * rho;
            send(&mut local, a, wa);
            send(&mut local, b, base * beta);
            send(&mut local, c, wa * sq);
        }
        for (i, &op) in self.linear.iter().enumerate().rev() {
            let w = local[i];
            match op {
                Linear::Add(a, b) => {
                    send(&mut local, a, w);
                    send(&mut local, b, w);
                }
                Linear::Scale(a, k) => send(&mut local, a, w * self.factors[k as usize]),
                Linear::Constant(k) => dst.target += w * self.factors[k as usize],
            }
        }
        dst.target += bias;
    }
}

pub(super) struct Accum {
    pub start: usize,
    pub weights: Vec<F>,
    pub target: F,
}

/// A row port refers only to a committed top-level word or a public constant.
#[derive(Clone, Copy)]
pub(super) struct Source {
    id: Id,
    pub v: F,
}

impl Source {
    pub fn forward(self, out: &mut Accum, w: F) {
        match self.id.0 & KIND {
            AUX => {
                let i = out.start + self.id.index();
                out.weights[i] += w;
                if self.id.wide() {
                    out.weights[i + 1] += w * F::Y;
                    out.weights[i + 2] += w * F::new(0, 0, 1);
                }
            }
            HASH => out.weights[self.id.index()] += w,
            _ => {
                assert_eq!(self.id, CONST);
                out.target += w * self.v;
            }
        }
    }
    pub fn wide(self) -> bool {
        if self.id == CONST {
            self.v.as_base().is_none()
        } else {
            self.id.wide()
        }
    }
}

#[derive(Default)]
struct State {
    data: Data,
    tape: Tape,
    epoch: u32,
    first: usize,
    failure: Option<(usize, &'static Location<'static>)>,
}

pub(super) struct Builder {
    mode: Mode,
    state: RefCell<State>,
}

#[derive(Clone, Copy)]
pub(super) struct W<'a> {
    c: &'a Builder,
    id: Id,
    epoch: u32,
    v: F,
}

impl Builder {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            state: RefCell::default(),
        }
    }
    pub fn row(mode: Mode, group: Group) -> Self {
        let b = Self::new(mode);
        if mode == Mode::Row {
            let mut state = b.state.borrow_mut();
            state.tape.products.base.reserve_exact(group.narrow);
            state
                .tape
                .products
                .ext
                .reserve_exact(group.gates - group.bits);
            state.tape.products.bits.reserve_exact(group.bits);
            drop(state);

            b.state.borrow_mut().data.words.reserve_exact(group.words);
        }
        b
    }
    pub fn terminals(&self, index: usize) -> Vec<F> {
        self.state.borrow().data.tables[index].values.clone()
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn group(&self, g: Group, words: Vec<Vec<F64>>, table: Cache) -> usize {
        let mut s = self.state.borrow_mut();
        let index = s.data.blocks.len();
        s.data.size.groups[index] = g;
        s.data.blocks.push(words);
        s.data.tables.push(table);
        index
    }
    /// A row uses the hash address space for its external ports. It never
    /// allocates a compression. Port widths are fixed by the template.
    pub fn port(&self, pos: usize, wide: bool, value: F) -> W<'_> {
        self.wire(Id::new(HASH, pos, wide), value)
    }
    pub fn values(&self) -> bool {
        matches!(self.mode, Mode::Witness | Mode::Prove | Mode::Row)
    }
    fn recording(&self) -> bool {
        matches!(self.mode, Mode::Prove | Mode::Verify)
    }
    fn wire(&self, id: Id, v: F) -> W<'_> {
        W {
            c: self,
            id,
            epoch: if id.local() {
                self.state.borrow().epoch
            } else {
                0
            },
            v,
        }
    }
    pub fn k(&self, v: F) -> W<'_> {
        self.wire(CONST, v)
    }
    pub fn num(&self, n: u64) -> W<'_> {
        self.k(F::new(n, 0, 0))
    }
    pub fn zero(&self) -> W<'_> {
        self.k(F::ZERO)
    }
    pub fn one(&self) -> W<'_> {
        self.k(F::ONE)
    }
    fn alloc(&self, v: F, wide: bool) -> W<'_> {
        let mut s = self.state.borrow_mut();
        let pos = s.data.size.words;
        let n = if wide { 3 } else { 1 };
        s.data.size.words += n;
        if matches!(self.mode, Mode::Witness | Mode::Row) {
            s.data
                .words
                .extend(v.to_limbs()[..n].iter().copied().map(F64));
        }
        self.wire(Id::new(AUX, pos, wide), v)
    }
    pub fn word(&self, n: u64) -> W<'_> {
        self.alloc(F::new(n, 0, 0), false)
    }
    pub fn element(&self, v: F) -> W<'_> {
        self.alloc(v, true)
    }
    pub fn bit(&self, bit: bool) -> W<'_> {
        let w = self.word(bit as u64);
        // The only two values of a Rust bool already satisfy this equation.
        self.term(w, w, w, false);
        w
    }
    #[track_caller]
    pub fn gate(&self, a: W<'_>, b: W<'_>, c: W<'_>) {
        self.term(a, b, c, true);
    }

    /// A full sum of products is one equation with one committed output.
    /// A term in isolation need not have zero residual.
    pub fn products<'a>(&'a self, pairs: &[(W<'a>, W<'a>)]) -> W<'a> {
        assert!(matches!(self.mode, Mode::Verify | Mode::Row));
        if pairs.is_empty() {
            return self.zero();
        }
        let mut value = F::ZERO;
        for &(x, y) in pairs {
            value += x.v * y.v;
        }
        let result = self.element(value);
        let first = self.state.borrow().data.size.gates;
        for (i, &(x, y)) in pairs.iter().enumerate() {
            self.term(x, y, if i == 0 { result } else { self.zero() }, false);
        }
        if self.mode == Mode::Verify {
            self.state
                .borrow_mut()
                .tape
                .dots
                .push(first..first + pairs.len());
        }
        result
    }

    // Always record the term. Check independently supplied outputs here.
    // Constructed products and Boolean assignments satisfy their own
    // equations by construction. Dot products are checked as a group.
    #[track_caller]
    fn term(&self, a: W<'_>, b: W<'_>, c: W<'_>, check: bool) {
        let mut s = self.state.borrow_mut();
        for w in [a, b, c] {
            w.check(self, s.epoch);
        }
        let n = s.data.size.gates;
        s.data.size.gates += 1;
        if check
            && matches!(self.mode, Mode::Witness | Mode::Row)
            && a.v * b.v != c.v
            && s.failure.is_none()
        {
            s.failure = Some((n, Location::caller()));
        }
        if self.recording() {
            let args = [a, b, c].map(|w| s.tape.id(w));
            s.tape.gates.push(args);
        }
        if self.mode == Mode::Row {
            if Id::is_bit([a.id, b.id, c.id]) {
                // This is a Boolean assignment or a checked a² = a gate.
                s.tape.products.bits.push(a.v.c0 as u8);
            } else if !a.wide() && !b.wide() {
                s.tape.products.base.push([F64(a.v.c0), F64(b.v.c0)]);
            } else {
                s.tape.products.ext.push([a.v, b.v]);
            }
        } else if self.mode == Mode::Prove {
            s.tape.rows.push(Triple {
                x: a.v,
                y: b.v,
                z: c.v,
            });
        }
    }
    /// One real compression. Four low output words alias the packed row.
    /// The four upper words are separately bound at the same random point.
    pub fn compress<'a>(&'a self, input: [W<'a>; 14]) -> [W<'a>; 8] {
        let row = self.state.borrow().data.size.calls;
        let mut call = [0; 36];
        for (j, w) in input.into_iter().enumerate() {
            assert!(!w.wide());
            let lo = w.v.c0;
            call[2 * j] = lo as u32;
            call[2 * j + 1] = (lo >> 32) as u32;
            let slot = self.wire(Id::new(HASH, 64 * row + j, false), w.v);
            slot.equal(w);
        }
        let output = if self.values() {
            engine::compress_xof(call.first_chunk().unwrap())
        } else {
            [0; 16]
        };
        call[28..].copy_from_slice(&output[..8]);
        {
            let mut s = self.state.borrow_mut();
            s.data.size.calls += 1;
            let offset = s.data.size.words;
            if matches!(self.mode, Mode::Witness | Mode::Row) {
                s.data.calls.push(call);
            }
            if matches!(self.mode, Mode::Witness | Mode::Count) {
                s.data.uppers.push(offset);
            }
        }
        std::array::from_fn(|i| {
            let v = u64::from(output[2 * i]) | (u64::from(output[2 * i + 1]) << 32);
            if i < 4 {
                self.wire(Id::new(HASH, 64 * row + 14 + i, false), F::new(v, 0, 0))
            } else {
                self.word(v)
            }
        })
    }

    #[cfg(test)]
    pub fn size(&self) -> Size {
        self.state.borrow().data.size
    }
    pub fn take(&self) -> Result<Tape> {
        let mut s = self.state.borrow_mut();
        if let Some((gate, at)) = s.failure {
            anyhow::bail!("unsatisfied parent constraint {gate} at {at}");
        }
        let gates = s.data.size.gates - s.first;
        ensure!(gates > 0, "empty constraint segment");
        s.epoch += 1;
        s.data.size.segments += 1;
        s.first += gates;
        Ok(std::mem::take(&mut s.tape))
    }
    pub fn finish(self) -> Result<Data> {
        let s = self.state.into_inner();
        ensure!(
            s.first == s.data.size.gates && s.failure.is_none(),
            "unclosed circuit segment"
        );
        Ok(s.data)
    }
}

impl<'a> W<'a> {
    fn check(self, c: &Builder, epoch: u32) {
        assert!(std::ptr::eq(self.c, c), "mixed circuit builders");
        if self.id.local() {
            assert_eq!(self.epoch, epoch, "unlatched linear expression");
        }
    }
    fn wide(self) -> bool {
        if self.id == CONST {
            self.v.as_base().is_none()
        } else {
            self.id.wide()
        }
    }
    pub fn value(self) -> F {
        self.v
    }
    pub fn base(self) -> u64 {
        assert!(!self.wide());
        self.v.c0
    }
    pub fn source(self) -> Source {
        assert!(!self.id.local(), "unlatched port");
        Source {
            id: self.id,
            v: self.v,
        }
    }
    pub fn builder(self) -> &'a Builder {
        self.c
    }
    #[track_caller]
    pub fn equal(self, b: Self) {
        (self + b).is_zero();
    }
    #[track_caller]
    pub fn is_zero(self) {
        self.c.gate(self.c.zero(), self.c.zero(), self);
    }
    #[track_caller]
    pub fn nonzero(self) {
        let v = if self.wide() {
            self.v.inv()
        } else {
            F::new(F64(self.v.c0).inv().0, 0, 0)
        };
        let inv = self.c.alloc(v, self.wide());
        self.c.gate(self, inv, self.c.one());
    }
    /// Materialize a linear expression that crosses a segment boundary.
    pub fn pin(self) -> Self {
        if !self.id.local() {
            return self;
        }
        let x = self.c.alloc(self.v, self.wide());
        x.equal(self);
        x
    }
    pub fn scale(self, k: F) -> Self {
        if k == F::ZERO {
            return self.c.zero();
        }
        if k == F::ONE {
            return self;
        }
        let v = self.v * k;
        if self.id == CONST {
            return self.c.k(v);
        }
        let wide = self.wide() || k.as_base().is_none();
        let id = if self.c.recording() {
            let mut s = self.c.state.borrow_mut();
            self.check(self.c, s.epoch);
            let k = s.tape.factor(k);
            s.tape.push(Linear::Scale(self.id, k), wide)
        } else {
            Id::new(LOCAL, 0, wide)
        };
        self.c.wire(id, v)
    }
}

impl Add for W<'_> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        let c = self.c;
        if self.id == CONST && self.v == F::ZERO {
            return rhs;
        }
        if rhs.id == CONST && rhs.v == F::ZERO {
            return self;
        }
        let v = self.v + rhs.v;
        if self.id == CONST && rhs.id == CONST {
            return c.k(v);
        }
        let wide = self.wide() || rhs.wide();
        let id = if c.recording() {
            let mut s = c.state.borrow_mut();
            self.check(c, s.epoch);
            rhs.check(c, s.epoch);
            let a = s.tape.id(self);
            let b = s.tape.id(rhs);
            s.tape.push(Linear::Add(a, b), wide)
        } else {
            Id::new(LOCAL, 0, wide)
        };
        c.wire(id, v)
    }
}

impl Mul for W<'_> {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        if self.id == CONST {
            return rhs.scale(self.v);
        }
        if rhs.id == CONST {
            return self.scale(rhs.v);
        }
        let w = self.c.alloc(self.v * rhs.v, self.wide() || rhs.wide());
        self.c.term(self, rhs, w, false);
        w
    }
}

impl<'a> W<'a> {
    /// Exact binary decomposition, low bit first. Equality in the extension
    /// implies equality of all 64 coefficients of the base limb.
    pub fn bits<const N: usize>(self) -> [Self; N] {
        const { assert!(N <= 64) };
        let bits = std::array::from_fn(|j| self.c.bit(self.base() >> j & 1 != 0));
        self.equal(self.c.pack(&bits));
        bits
    }

    /// The caller establishes that self is a bit.
    pub fn choose(self, zero: Self, one: Self) -> Self {
        zero + self * (zero + one)
    }
}

impl Builder {
    pub fn pack<'a>(&'a self, bits: &[W<'a>]) -> W<'a> {
        assert!(bits.len() <= 64);
        bits.iter().enumerate().fold(self.zero(), |v, (j, &bit)| {
            v + bit.scale(F::new(1 << j, 0, 0))
        })
    }

    pub fn scalar<'a>(&'a self, [x, y, z]: [W<'a>; 3]) -> W<'a> {
        assert!(!x.wide() && !y.wide() && !z.wide());
        x + y.scale(F::Y) + z.scale(F::new(0, 0, 1))
    }

    pub fn sum<'a>(&'a self, xs: impl IntoIterator<Item = W<'a>>) -> W<'a> {
        xs.into_iter().fold(self.zero(), |a, b| a + b)
    }
}

impl Builder {
    /// Basis values in the low-coordinate-first order used by leanVM.
    pub fn eq_table<'a>(&'a self, point: &[W<'a>]) -> Vec<W<'a>> {
        let n = 1usize << point.len();
        let mut table = Vec::with_capacity(n);
        table.push(self.one());
        for &r in point {
            for i in 0..table.len() {
                let high = table[i] * r;
                table[i] = table[i] + high;
                table.push(high);
            }
        }
        table
    }
    pub fn dot<'a>(&'a self, x: &[W<'a>], y: &[W<'a>]) -> W<'a> {
        assert_eq!(x.len(), y.len());
        self.sum(x.iter().zip(y).map(|(&u, &v)| u * v))
    }
    pub fn eq_eval<'a>(&'a self, x: &[W<'a>], y: &[W<'a>]) -> W<'a> {
        assert_eq!(x.len(), y.len());
        x.iter()
            .zip(y)
            .fold(self.one(), |prod, (&u, &v)| prod * (self.one() + u + v))
    }
    pub fn powers<'a>(&'a self, x: W<'a>, n: usize) -> Vec<W<'a>> {
        let mut out = Vec::with_capacity(n);
        if n != 0 {
            out.push(self.one());
        }
        for i in 1..n {
            out.push(out[i - 1] * x);
        }
        out
    }
    pub fn mle<'a>(&'a self, mut values: Vec<W<'a>>, point: &[W<'a>]) -> W<'a> {
        assert_eq!(values.len(), 1usize << point.len());
        for &x in point {
            for i in 0..values.len() / 2 {
                values[i] = x.choose(values[2 * i], values[2 * i + 1]);
            }
            values.truncate(values.len() / 2);
        }
        values[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouped_products_get_exactly_one_distinct_selector_each() -> Result<()> {
        let b = Builder::new(Mode::Verify);
        let p = b.port(0, true, F::ZERO);
        let q = b.port(1, false, F::ZERO);
        let a = b.products(&[(p, q), (p + b.one(), q), (p, p)]);
        let d = b.products(&[(q, q), (p, b.one())]);
        a.equal(a);
        d.equal(d);
        let t = b.take()?;
        let selectors = t.selectors((1..=8).map(|i| F::new(i, 0, 0)).collect());
        assert_eq!(selectors, [1, 1, 1, 4, 4, 6, 7, 8].map(|x| F::new(x, 0, 0)));
        let x = F::new(5, 8, 2);
        let y = F::new(7, 0, 0);
        let ax = y + x * x;
        let dx = y * y + x;
        let mut cols = [ax, dx].map(|v| v.to_limbs().map(|limb| F::new(limb, 0, 0)));
        let residual = |table: &[F]| {
            t.evaluate(&[x, y], table, F::ONE)
                .into_iter()
                .zip(&selectors)
                .map(|(r, &w)| w * (r.x * r.y + r.z))
                .sum::<F>()
        };
        assert_eq!(residual(cols.as_flattened()), F::ZERO);
        cols[1][2] += F::ONE;
        assert_ne!(residual(cols.as_flattened()), F::ZERO);
        Ok(())
    }
}
