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

    // Ordinary products lift in round three on the first quarter of
    // rows. Binary products lift in round five on the first sixteenth.
    pub(super) fn ext_capacity(self, index: usize, packed: usize) -> usize {
        let padded = self.rows.next_power_of_two();
        let mut n = self.gates - self.bits - self.narrow;
        if padded >= 8 && index < padded / 4 {
            n += self.narrow - packed;
        }
        if padded >= 32 && index < padded / 16 {
            n += packed;
        }
        n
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
    pub steps: Vec<proof::Step>,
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
    // Sum of consecutive narrow auxiliary words times 1, X, ... .
    // Only the prover uses this shortcut. Every bit and equality gate
    // is still present, at exactly the original index.
    Pack(u32, u8),
}

/// Public roles of direct ports assigned by the signer schedule.
/// Other ports, including all positional-factor and terminal ports,
/// are unrestricted. No private value chooses a role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PortRoles {
    pub common: std::ops::Range<usize>,
    pub counters: [std::ops::Range<usize>; 3],
}

#[derive(Default)]
pub(super) struct Tape {
    linear: Vec<Linear>,
    factors: Vec<F>,
    pub gates: Vec<[Id; 3]>,
    dots: Vec<std::ops::Range<usize>>,
    pub rows: TopRows,
    pub products: rows::Products,
    pub binary: Vec<bool>,
    pub shared: Option<rows::Shared>,
}

// Prover-only values for top-level gates. Gate identities and order stay
// on Tape::gates. The tag and buffer index follow only public wiring.
#[derive(Clone, Copy)]
enum TopGate {
    Equality,
    Bit(bool),
    Base(u32),
    Wide(u32),
}

#[derive(Default)]
pub(super) struct TopRows {
    tags: Vec<TopGate>,
    base: Vec<[F64; 3]>,
    wide: Vec<Triple>,
}

impl TopRows {
    fn record(&mut self, args: [Id; 3], values: [F; 3], checked: bool) {
        let tag = if checked && args[0] == CONST && args[1] == CONST {
            // A failed 0 * 0 = z check prevents Builder::take from returning.
            TopGate::Equality
        } else if args.iter().all(|id| !id.wide()) {
            let i = self.base.len().try_into().unwrap();
            self.base.push(values.map(|v| F64(v.c0)));
            TopGate::Base(i)
        } else {
            let i = self.wide.len().try_into().unwrap();
            let [x, y, z] = values;
            self.wide.push(Triple { x, y, z });
            TopGate::Wide(i)
        };
        self.tags.push(tag);
    }

    pub fn len(&self) -> usize {
        self.tags.len()
    }

    pub fn only_equalities(&self) -> bool {
        self.tags.iter().all(|g| matches!(g, TopGate::Equality))
    }

    // The selector multiplies x and z, leaving y unchanged. An assigned
    // bit selects either zero or the selector without a data-dependent index.
    pub fn weighted(&self, i: usize, weight: impl FnOnce() -> F) -> Triple {
        match self.tags.get(i).copied() {
            None | Some(TopGate::Equality) => Triple::default(),
            Some(TopGate::Bit(bit)) => {
                let w = weight();
                let mask = (bit as u64).wrapping_neg();
                let x = F::new(w.c0 & mask, w.c1 & mask, w.c2 & mask);
                Triple {
                    x,
                    y: F::new(bit as u64, 0, 0),
                    z: x,
                }
            }
            Some(TopGate::Base(i)) => {
                let w = weight();
                let [a, b, c] = self.base[i as usize];
                Triple {
                    x: w.mul_base(a),
                    y: F::from(b),
                    z: w.mul_base(c),
                }
            }
            Some(TopGate::Wide(i)) => {
                let w = weight();
                let Triple { x, y, z } = self.wide[i as usize];
                let [x, z] = primitives::field::mul2([x, z], [w; 2]);
                Triple { x, y, z }
            }
        }
    }

    #[cfg(test)]
    pub fn dense(wide: Vec<Triple>) -> Self {
        let tags = (0..wide.len()).map(|i| TopGate::Wide(i as u32)).collect();
        Self {
            tags,
            base: Vec::new(),
            wide,
        }
    }
}

// Multiplication by the extension generator in the same basis as
// F192x8::mul_y. The relation y³ = y + 1 needs only one XOR.
#[inline(always)]
fn times_y(w: F) -> F {
    F::new(w.c2, w.c0 ^ w.c2, w.c1)
}

/// Signer dot products can share selectors. A top-level segment has
/// exactly one independent equality weight per gate index.
pub(super) enum Selector<'a> {
    Dense(&'a [F]),
    Point(&'a [F]),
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

    /// Only a symbolic signer template gives local wires stable IDs.
    /// A repeated sum of the same IDs is also the same operand. Its
    /// public indices suffice even when both inputs are private.
    pub fn shared_extensions(&self, group: Group, roles: &PortRoles) -> Option<rows::Shared> {
        // A constant offset is preserved by each interpolation only when
        // both halves are present. Keep every padded group on the old path.
        if group.rows != 1024 || !group.rows.is_power_of_two() {
            return None;
        }
        // Bit means exactly 0 or 1. Shifted means k + bit, where k is a
        // single field value common to this operand across all rows.
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Class {
            Other,
            Bit,
            Shifted,
        }
        use Class::*;
        // Fail closed on any new direct-port schedule. There are 20
        // per-row path words, 44 common ports (18 + 18 + 1 + 7),
        // three (8 counter bits + 2 unrestricted heads) groups and
        // one unrestricted terminal before the factor ports.
        if roles.common != (20..64)
            || roles.counters != [64..72, 74..82, 84..92]
            || group.ports != 95 + factors::PORTS
        {
            return None;
        }
        let mut ports = vec![Other; group.ports];
        ports.get_mut(roles.common.clone())?.fill(Shifted);
        for span in &roles.counters {
            ports.get_mut(span.clone())?.fill(Bit);
        }
        let mut grouped = vec![false; self.gates.len()];
        for dot in &self.dots {
            grouped[dot.clone()].fill(true);
        }
        let classify = |id: Id, aux: &[bool], locals: &[Class]| match id.0 & KIND {
            AUX if !id.wide() && aux[id.index()] => Bit,
            HASH => ports[id.index()],
            LOCAL => locals[id.index()],
            _ if id == CONST || id == ONE => Bit,
            _ => Other,
        };
        let key = |id: Id| {
            if id.local()
                && let Linear::Add(a, b) = self.linear[id.index()]
            {
                (1u8, a.0, b.0)
            } else {
                (0u8, id.0, 0u32)
            }
        };
        let mut aux = vec![false; group.words];
        let mut locals = Vec::with_capacity(self.linear.len());
        let gates = self
            .gates
            .iter()
            .zip(grouped)
            .filter_map(|(&[x, y, z], dot)| {
                for id in [x, y] {
                    while id.local() && locals.len() <= id.index() {
                        let tag = match self.linear[locals.len()] {
                            Linear::Add(a, b) => {
                                match (classify(a, &aux, &locals), classify(b, &aux, &locals)) {
                                    (Bit, Bit) => Bit,
                                    (Other, _) | (_, Other) => Other,
                                    _ => Shifted,
                                }
                            }
                            _ => Other,
                        };
                        locals.push(tag);
                    }
                }
                let left = classify(x, &aux, &locals);
                let right = classify(y, &aux, &locals);
                // Only individual equations establish a bit-valued product.
                // A dot's first output belongs to its entire sum.
                if !dot
                    && (Id::is_bit([x, y, z])
                        || (left == Bit && right == Bit && z.0 & (KIND | WIDE) == AUX))
                {
                    aux[z.index()] = true;
                }
                (x.wide() || y.wide()).then(|| [(key(x), left != Other), (key(y), right != Other)])
            });
        rows::Shared::from_keys(gates)
    }

    // Project the same disjoint product ranges onto the extension
    // operands. Filtering out bit and base gates preserves their order.
    pub fn extension_dots(&self) -> Vec<std::ops::Range<usize>> {
        let mut kinds = self.gate_kinds();
        let mut ext = 0;
        let mut cursor = 0;
        let mut dots = Vec::with_capacity(self.dots.len());
        for range in &self.dots {
            let mut count = |n| {
                kinds
                    .by_ref()
                    .take(n)
                    .filter(|&k| k == rows::Kind::Ext)
                    .count()
            };
            ext += count(range.start - cursor);
            let start = ext;
            ext += count(range.len());
            if ext > start + 1 {
                dots.push(start..ext);
            }
            cursor = range.end;
        }
        dots
    }

    // Predict which base products have two Boolean inputs using only
    // public wiring. A sum of bits is a bit in characteristic two, as is
    // a product of bits. The prover also checks the actual operands before
    // packing. This classification never changes a gate or a gate weight.
    pub fn binary_products(&self, words: usize, inputs: &[Vec<Source>]) -> Vec<bool> {
        // The eight low head bits of every WOTS layer arrive as public
        // constant ports. Classify them from the sources, without assuming
        // the offsets of any particular layout or reading private values.
        let mut ports = vec![true; inputs.first().map_or(0, Vec::len)];
        for row in inputs {
            assert_eq!(row.len(), ports.len());
            for (bit, src) in ports.iter_mut().zip(row) {
                *bit &= src.id == CONST && (src.v == F::ZERO || src.v == F::ONE);
            }
        }
        let binary = |id: Id, aux: &[bool], local: &[bool]| match id.0 & KIND {
            AUX => !id.wide() && aux[id.index()],
            LOCAL => local[id.index()],
            HASH => !id.wide() && ports.get(id.index()).copied().unwrap_or(false),
            _ => id == CONST || id == ONE,
        };
        let mut aux = vec![false; words];
        let mut local = Vec::with_capacity(self.linear.len());
        let mut flags = Vec::new();
        for &[x, y, z] in &self.gates {
            if Id::is_bit([x, y, z]) {
                aux[x.index()] = true;
            } else if !x.wide() && !y.wide() {
                for id in [x, y] {
                    while id.local() && local.len() <= id.index() {
                        let value = match self.linear[local.len()] {
                            Linear::Add(a, b) => binary(a, &aux, &local) && binary(b, &aux, &local),
                            _ => false,
                        };
                        local.push(value);
                    }
                }
                let both = binary(x, &aux, &local) && binary(y, &aux, &local);
                if both && z.0 & (KIND | WIDE) == AUX {
                    aux[z.index()] = true;
                }
                flags.push(both);
            }
        }
        flags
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
                    columns[i] + times_y(columns[i + 1]) + times_y(times_y(columns[i + 2]))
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
                Linear::Pack(start, n) => (0..usize::from(n))
                    .map(|j| columns[start as usize + j].mul_base(F64(1 << j)))
                    .sum(),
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
    pub fn transpose(&self, dst: &mut Accum, selector: Selector<'_>, point: &[F], beta: F, mix: F) {
        let mut local = vec![F::ZERO; self.linear.len()];
        let mut bias = F::ZERO;
        let mut send = |local: &mut [F], id: Id, w: F| {
            let i = id.index();
            match id.0 & KIND {
                LOCAL => local[i] += w,
                HASH => dst.weights[dst.hash + i] += w,
                AUX => {
                    let j = dst.start + i;
                    dst.weights[j] += w;
                    if id.wide() {
                        dst.weights[j + 1] += times_y(w);
                        dst.weights[j + 2] += times_y(times_y(w));
                    }
                }
                _ if id == ONE => bias += w,
                _ => debug_assert_eq!(id, CONST),
            }
        };
        // Stream contiguous blocks of the equality table. Only the
        // public point and gate index determine this factorization.
        let sq = beta * beta;
        let (lo, hi) = point.split_at(point.len().min(9));
        let low = eq_table_serial(lo);
        let high = eq_table_serial(hi);
        assert!(self.gates.len() <= low.len() * high.len());
        match selector {
            Selector::Dense(selector) => {
                assert_eq!(low.len() * high.len(), selector.len());
                for ((gates, weights), e) in self
                    .gates
                    .chunks(low.len())
                    .zip(selector.chunks(low.len()))
                    .zip(high)
                {
                    let scale = mix * e;
                    for ((&[a, b, c], &rho), &p) in gates.iter().zip(weights).zip(&low) {
                        let base = scale * p;
                        let wa = base * rho;
                        let [wb, wc] = primitives::field::mul2([base, wa], [beta, sq]);
                        send(&mut local, a, wa);
                        send(&mut local, b, wb);
                        send(&mut local, c, wc);
                    }
                }
            }
            Selector::Point(selector) => {
                // For index (i, j) write E = E_lo[i] E_hi[j] for the gate
                // point and R = R_lo[i] R_hi[j] for the selector. The three
                // coefficients are mix * E * (R, beta, R * beta^2). Keep
                // only their factors, including for a partial last block.
                assert!(self.dots.is_empty());
                assert_eq!(selector.len(), point.len());
                let (l, h) = selector.split_at(lo.len());
                let mut weighted = eq_table_serial(l);
                for (w, &p) in weighted.iter_mut().zip(&low) {
                    *w *= p;
                }
                for ((gates, e), r) in self
                    .gates
                    .chunks(low.len())
                    .zip(high)
                    .zip(eq_table_serial(h))
                {
                    let base = mix * e;
                    let x = base * r;
                    let y = base * beta;
                    let z = x * sq;
                    for ((&[a, b, c], &w), &p) in gates.iter().zip(&weighted).zip(&low) {
                        if a == CONST && b == CONST {
                            send(&mut local, c, z * w);
                        } else if a == b && b == c {
                            let [xz, by] = primitives::field::mul2([x + z, y], [w, p]);
                            send(&mut local, a, xz + by);
                        } else {
                            let [ax, by] = primitives::field::mul2([x, y], [w, p]);
                            send(&mut local, a, ax);
                            send(&mut local, b, by);
                            send(&mut local, c, z * w);
                        }
                    }
                }
            }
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
                Linear::Pack(start, n) => {
                    for j in 0..usize::from(n) {
                        let id = Id::new(AUX, start as usize + j, false);
                        send(&mut local, id, w.mul_base(F64(1 << j)));
                    }
                }
            }
        }
        dst.target += bias;
    }
}

pub(super) struct Accum {
    pub hash: usize,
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
                    out.weights[i + 1] += times_y(w);
                    out.weights[i + 2] += times_y(times_y(w));
                }
            }
            HASH => out.weights[out.hash + self.id.index()] += w,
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

// A signer dot contains an extension operand in each term. The verifier
// records full wire identities. An assignment needs their values only,
// which fit directly in the layout consumed by the row reducer.
pub(super) enum Dot<'a> {
    Symbolic(Vec<(W<'a>, W<'a>)>),
    Assigned {
        owner: &'a Builder,
        epoch: u32,
        values: &'a mut Vec<[F; 2]>,
        emit: Option<std::ops::Range<usize>>,
        n: usize,
        sum: primitives::field::F192Unreduced,
    },
}

impl<'a> Dot<'a> {
    pub fn new(owner: &'a Builder, values: &'a mut Vec<[F; 2]>, n: usize, index: usize) -> Self {
        if owner.mode == Mode::Row {
            values.clear();
            let emit = owner.state.borrow().tape.products.dot_range(index);
            if emit.is_none() {
                values.reserve_exact(n);
            }
            Self::Assigned {
                emit,
                n,
                owner,
                epoch: owner.state.borrow().epoch,
                values,
                sum: primitives::field::F192Unreduced::ZERO,
            }
        } else {
            Self::Symbolic(Vec::with_capacity(n))
        }
    }

    pub fn push(&mut self, (x, y): (W<'a>, W<'a>)) {
        match self {
            Self::Symbolic(v) => v.push((x, y)),
            Self::Assigned {
                owner,
                epoch,
                values,
                emit,
                n: _,
                sum,
            } => {
                x.check(owner, *epoch);
                y.check(owner, *epoch);
                assert!(x.wide() || y.wide());
                *sum ^= x.v.mul_unreduced(y.v);
                if rows::DIRECT
                    && let Some(range) = emit
                {
                    let i = range.next().expect("too many extension dot terms");
                    owner
                        .state
                        .borrow_mut()
                        .tape
                        .products
                        .emit_term(i, [x.v, y.v]);
                } else {
                    values.push([x.v, y.v]);
                }
            }
        }
    }

    pub fn product(&self, b: &'a Builder) -> W<'a> {
        match self {
            Self::Symbolic(v) => b.products(v),
            Self::Assigned {
                owner,
                epoch,
                values,
                emit,
                n,
                sum,
            } => {
                assert!(std::ptr::eq(*owner, b));
                if emit.is_none() && values.is_empty() {
                    return b.zero();
                }
                // Publish each complete dot in circuit order, including
                // every summand, even those with zero operands.
                let mut s = b.state.borrow_mut();
                assert_eq!(s.epoch, *epoch);
                if rows::DIRECT
                    && let Some(range) = emit
                {
                    s.tape.products.publish_dot(range, *n);
                    s.data.size.gates += n;
                } else {
                    s.tape.products.ext.extend_from_slice(values);
                    s.data.size.gates += values.len();
                }
                drop(s);
                b.element(sum.reduce())
            }
        }
    }
}

impl Builder {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            state: RefCell::default(),
        }
    }
    pub fn row(mode: Mode, group: Group, index: usize, mask: Option<&rows::Mask>) -> Self {
        Self::row_reusing(mode, group, index, mask, Vec::new(), None, None)
    }
    pub fn row_reusing(
        mode: Mode,
        group: Group,
        index: usize,
        mask: Option<&rows::Mask>,
        mut words: Vec<F64>,
        dense: Option<Vec<[F; 2]>>,
        emit: Option<&std::sync::Arc<rows::Emission>>,
    ) -> Self {
        let b = Self::new(mode);
        if mode == Mode::Row {
            let mut state = b.state.borrow_mut();
            let packed = state.tape.products.reserve_base(group.narrow, mask);
            if rows::DIRECT
                && let Some(plan) = emit
            {
                state
                    .tape
                    .products
                    .begin_emission(plan, group, index, packed);
            } else if let Some(mut buf) = dense {
                // This assignment is temporary. Only its packed successor
                // needs to reserve space for later base-to-extension lifts.
                buf.clear();
                buf.reserve_exact(group.gates - group.narrow - group.bits);
                state.tape.products.ext = buf;
            } else {
                state
                    .tape
                    .products
                    .ext
                    .reserve_exact(group.ext_capacity(index, packed));
            }
            state.tape.products.bits.reserve_exact(group.bits);
            words.clear();
            words.reserve_exact(group.words);
            state.data.words = words;
        }
        b
    }
    /// Append a fixed subcircuit's assignment in row order. The symbolic
    /// template still defines every wire and check. This is available only
    /// to the prover and must produce the same words and product operands.
    #[track_caller]
    pub(super) fn assign_row(&self, f: impl FnOnce(&mut Vec<F64>, &mut rows::Products) -> bool) {
        assert!(self.mode == Mode::Row);
        let s = &mut *self.state.borrow_mut();
        let p = &mut s.tape.products;
        if !f(&mut s.data.words, p) && s.failure.is_none() {
            s.failure = Some((s.data.size.gates, Location::caller()));
        }
        s.data.size.words = s.data.words.len();
        s.data.size.gates = p.bits.len() + p.narrow() + p.ext_count();
    }
    /// Carry a computed extension value into another row expression.
    /// Just as in W::add, local IDs can alias in assignment mode.
    pub(super) fn row_local(&self, value: F) -> W<'_> {
        assert!(self.mode == Mode::Row);
        self.wire(Id::new(LOCAL, 0, true), value)
    }
    #[cfg(any(test, all(target_arch = "aarch64", target_os = "macos")))]
    /// These values are already assigned and checked inside the row.
    /// Keep them distinct from compile-time constants when used later.
    pub(super) fn row_bytes<const N: usize>(&self, values: [u8; N]) -> [W<'_>; N] {
        assert!(self.mode == Mode::Row);
        let base = self.wire(Id::new(LOCAL, 0, false), F::ZERO);
        values.map(|x| W {
            v: F::new(u64::from(x), 0, 0),
            ..base
        })
    }
    pub fn record(&self, step: proof::Step) {
        assert!(self.mode == Mode::Witness);
        self.state.borrow_mut().data.steps.push(step);
    }
    // The next segment can be synthesized while signer assignments are
    // being generated. The only allocations still needed here are the
    // three committed limbs per terminal. Its addresses are determined
    // before the values are known. No placeholder enters a gate.
    pub fn tail(&self, words: usize, f: impl FnOnce() -> Result<()>) -> Result<Data> {
        assert!(self.mode == Mode::Witness);
        let head = self.state.take();
        {
            let mut tail = self.state.borrow_mut();
            tail.epoch = head.epoch + 1;
            tail.data.size.words = head.data.size.words + words;
            tail.data.size.calls = head.data.size.calls;
        }
        let done = f();
        let tail = self.state.replace(head);
        done?;
        ensure!(
            tail.first == tail.data.size.gates && tail.failure.is_none(),
            "unclosed witness tail"
        );
        Ok(tail.data)
    }

    pub fn append_tail(&self, tail: Data) -> Result<()> {
        let mut state = self.state.borrow_mut();
        ensure!(
            tail.tables.is_empty() && tail.blocks.is_empty(),
            "unexpected tail assignment"
        );
        ensure!(
            state.data.size.calls + tail.calls.len() == tail.size.calls
                && state.data.size.words + tail.words.len() == tail.size.words,
            "incorrect witness tail offsets"
        );
        state.epoch += tail.size.segments as u32;
        state.first += tail.size.gates;
        let d = &mut state.data;
        d.size.calls = tail.size.calls;
        d.size.words = tail.size.words;
        d.size.segments += tail.size.segments;
        d.size.gates += tail.size.gates;
        d.uppers.extend(tail.uppers);
        d.words.extend(tail.words);
        d.calls.extend(tail.calls);
        d.steps.extend(tail.steps);
        Ok(())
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
        matches!(self.mode, Mode::Witness | Mode::Row)
    }
    fn recording(&self) -> bool {
        matches!(self.mode, Mode::Witness | Mode::Verify)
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
        if matches!(self.mode, Mode::Row | Mode::Witness) {
            // One committed word and one diagonal gate, with the same bit
            // in all three slots. Record them in one borrow of the state.
            let mut s = self.state.borrow_mut();
            let id = Id::new(AUX, s.data.size.words, false);
            s.data.words.push(F64(bit as u64));
            if self.mode == Mode::Row {
                s.tape.products.bits.push(bit as u8);
            } else {
                s.tape.gates.push([id; 3]);
                s.tape.rows.tags.push(TopGate::Bit(bit));
            }
            s.data.size.words += 1;
            s.data.size.gates += 1;
            return self.wire(id, F::new(bit as u64, 0, 0));
        }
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
        if self.mode == Mode::Row {
            use primitives::field::F192Unreduced as Acc;
            // The output of a dot is wide. Its remaining summands have a
            // zero constant as their third input. Neither form is a bit
            // gate, even when the two product operands are the same bit.
            let mut s = self.state.borrow_mut();
            let mut sum = Acc::ZERO;
            for &(x, y) in pairs {
                x.check(self, s.epoch);
                y.check(self, s.epoch);
                sum ^= x.v.mul_unreduced(y.v);
                if x.wide() || y.wide() {
                    s.tape.products.push_ext([x.v, y.v]);
                } else {
                    s.tape.products.push_base([F64(x.v.c0), F64(y.v.c0)]);
                }
            }
            s.data.size.gates += pairs.len();
            drop(s);
            return self.element(sum.reduce());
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
            if self.mode == Mode::Witness {
                s.tape.rows.record(args, [a.v, b.v, c.v], check);
            }
        }
        if self.mode == Mode::Row {
            if Id::is_bit([a.id, b.id, c.id]) {
                // This is a Boolean assignment or a checked a² = a gate.
                s.tape.products.bits.push(a.v.c0 as u8);
            } else if !a.wide() && !b.wide() {
                s.tape.products.push_base([F64(a.v.c0), F64(b.v.c0)]);
            } else {
                s.tape.products.push_ext([a.v, b.v]);
            }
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
        // Collapse a run of narrow, consecutive stack words into one
        // affine tape operation. Selection depends only on wiring. Use
        // base-field products so even nonbinary words keep their value.
        if self.mode == Mode::Witness && bits.len() >= 2 {
            let first = bits[0].id.index();
            let packed = bits.iter().enumerate().try_fold(F64::ZERO, |v, (j, w)| {
                (w.id.0 & (KIND | WIDE) == AUX
                    && w.id.index() == first + j
                    && std::ptr::eq(w.c, self))
                .then(|| v + F64(w.v.c0) * F64(1 << j))
            });
            if let Some(value) = packed {
                let op = Linear::Pack(first as u32, bits.len() as u8);
                let id = self.state.borrow_mut().tape.push(op, false);
                return self.wire(id, F::from(value));
            }
        }
        // Only assigned bit words qualify. Keep constants, nonbinary
        // values, the empty sum and singletons on the general path.
        if self.mode == Mode::Row && bits.len() >= 2 {
            let packed = bits.iter().enumerate().try_fold(0u64, |v, (j, w)| {
                (w.id.0 & (KIND | WIDE) == AUX && w.v.c0 <= 1 && std::ptr::eq(w.c, self))
                    .then_some(v | (w.v.c0 << j))
            });
            if let Some(v) = packed {
                return self.wire(Id::new(LOCAL, 0, false), F::new(v, 0, 0));
            }
        }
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
    fn factored_top_transpose_matches_dense_selectors() -> Result<()> {
        let f = |i: u64| F::new(i.wrapping_mul(53), i.rotate_left(61), i ^ 117);
        for n in [1, 7, 511, 512, 513, 1024, 8123] {
            let b = Builder::new(Mode::Verify);
            let x = b.word(17);
            let y = b.element(f(42));
            let port = b.port(1, false, f(9));
            for i in 0..n {
                match i % 6 {
                    0 => (y + port.scale(f(i))).equal(b.num(i)),
                    1 => b.gate(x, x, x),
                    2 => b.gate(x, y, port),
                    3 => b.gate(b.one(), x, b.one()),
                    4 => b.gate(y, y, y),
                    _ => b.gate(x.scale(f(i)), y, b.k(f(57))),
                }
            }
            let tape = b.take()?;
            let log = n.next_power_of_two().ilog2() as u64;
            let point: Vec<_> = (0..log).map(|i| f(i + 1)).collect();
            let selectors = [
                (0..log).map(|i| f(i + 23)).collect(),
                vec![F::ZERO; log as usize],
                vec![F::ONE; log as usize],
            ];
            for selector in selectors {
                for (beta, mix) in [(f(11), f(13)), (F::ZERO, F::ONE), (F::ONE, F::ZERO)] {
                    let run = |sel| {
                        let mut out = Accum {
                            hash: 2,
                            start: 7,
                            weights: vec![f(87); 15],
                            target: f(4),
                        };
                        tape.transpose(&mut out, sel, &point, beta, mix);
                        (out.target, out.weights)
                    };
                    assert_eq!(
                        run(Selector::Dense(&eq_table_serial(&selector))),
                        run(Selector::Point(&selector))
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn consecutive_top_packs_match_every_gate_and_weight() -> Result<()> {
        let f = |i: usize| F::new(i as u64 + 1, 3 * i as u64, 117 ^ i as u64);
        for n in 0..=64 {
            for mode in 0..3 {
                let run = |compact: bool| -> Result<_> {
                    let b = Builder::new(Mode::Witness);
                    b.word(17);
                    let mut inputs = (0..n)
                        .map(|i| match mode {
                            0 => b.bit(i % 3 == 0),
                            _ => b.word(u64::MAX.wrapping_sub(i as u64 * 319)),
                        })
                        .collect::<Vec<_>>();
                    if mode == 2 {
                        inputs.reverse();
                    }
                    let value = inputs.iter().enumerate().fold(F::ZERO, |sum, (i, w)| {
                        sum + w.value() * F::new(1 << i, 0, 0)
                    });
                    let packed = if compact {
                        b.pack(&inputs)
                    } else {
                        inputs
                            .iter()
                            .enumerate()
                            .fold(b.zero(), |sum, (i, &w)| sum + w.scale(F::new(1 << i, 0, 0)))
                    };
                    packed.equal(b.k(value));
                    let tape = b.take()?;
                    assert_eq!(
                        tape.linear
                            .iter()
                            .filter(|op| matches!(op, Linear::Pack(..)))
                            .count(),
                        usize::from(compact && n >= 2 && mode != 2)
                    );
                    let data = b.finish()?;
                    // Evaluate on unrelated extension values to exercise the
                    // entire linear map, including its adjoint at a shift.
                    let columns: Vec<_> = (0..data.words.len()).map(f).collect();
                    let values = tape.evaluate(&[], &columns, f(19));
                    let log = tape.gates.len().next_power_of_two().ilog2() as usize;
                    let point: Vec<_> = (0..log).map(f).collect();
                    let mut out = Accum {
                        hash: 0,
                        start: 5,
                        weights: vec![f(47); data.words.len() + 8],
                        target: f(237),
                    };
                    tape.transpose(&mut out, Selector::Point(&point), &point, f(13), f(31));
                    Ok((data.size, data.words, values, out.weights, out.target))
                };
                assert_eq!(run(true)?, run(false)?);
            }
        }
        Ok(())
    }

    #[test]
    fn basis_weights_match_generic_multiplication() {
        for bit in 0..192 {
            let mut limbs = [0_u64; 3];
            limbs[bit / 64] = 1_u64 << (bit % 64);
            let w = F::new(limbs[0], limbs[1], limbs[2]);
            assert_eq!(times_y(w), w * F::Y);
            assert_eq!(times_y(times_y(w)), w * F::new(0, 0, 1));
        }
    }
    #[test]
    fn compact_dots_reuse_scratch_and_match_wire_products() -> Result<()> {
        let mut buffer = Vec::new();
        for n in [0, 1, 561, 0, 17] {
            let run = |buf: Option<&mut Vec<[F; 2]>>| -> Result<_> {
                let b = Builder::new(Mode::Row);
                let pairs = (0..n)
                    .map(|i| {
                        let x = b.port(i, true, F::new(i as u64, 41, 72));
                        let y = b.word(i as u64);
                        match i % 3 {
                            0 => (x, y),
                            1 => (y, x),
                            _ => (x + y, x),
                        }
                    })
                    .collect::<Vec<_>>();
                let z = if let Some(slot) = buf {
                    let mut dot = Dot::new(&b, slot, n, 0);
                    for pair in pairs {
                        dot.push(pair);
                    }
                    dot.product(&b)
                } else {
                    b.products(&pairs)
                };
                z.equal(z);
                let value = z.value();
                let p = b.take()?.products;
                let a = b.finish()?;
                Ok((value, a.size, a.words, p.bits, p.base, p.ext))
            };
            assert_eq!(run(Some(&mut buffer))?, run(None)?);
            assert_eq!(buffer.len(), n);
        }
        Ok(())
    }

    #[test]
    fn only_rows_that_lift_base_products_reserve_extension_space() {
        for (rows, grown) in [
            (1, 0),
            (2, 0),
            (3, 0),
            (4, 0),
            (5, 2),
            (8, 2),
            (9, 4),
            (512, 128),
            (513, 256),
            (1023, 256),
            (1024, 256),
        ] {
            let g = Group {
                rows,
                gates: 23,
                bits: 5,
                narrow: 11,
                ..Default::default()
            };
            for i in 0..rows {
                assert_eq!(g.ext_capacity(i, 0), if i < grown { 18 } else { 7 });
                let deferred = rows.next_power_of_two() >= 32 && i < rows.next_power_of_two() / 16;
                assert_eq!(
                    g.ext_capacity(i, 8),
                    7 + if i < grown { 3 } else { 0 } + if deferred { 8 } else { 0 }
                );
            }
        }
    }

    #[test]
    fn assigned_bit_packs_and_dots_match_gate_by_gate() -> Result<()> {
        let run = |fast: bool| -> Result<_> {
            let b = Builder::new(Mode::Row);
            let mut values = Vec::new();
            for n in 0..=64 {
                let mut bits = (0..n)
                    .map(|i| {
                        let value = 0xc392_12fe_b509_98adu64 >> i & 1 != 0;
                        if fast {
                            b.bit(value)
                        } else {
                            let w = b.word(value as u64);
                            b.term(w, w, w, false);
                            w
                        }
                    })
                    .collect::<Vec<_>>();
                let pack = |xs: &[W<'_>]| {
                    if fast {
                        b.pack(xs).value()
                    } else {
                        xs.iter()
                            .enumerate()
                            .fold(b.zero(), |v, (j, &x)| v + x.scale(F::new(1 << j, 0, 0)))
                            .value()
                    }
                };
                values.push(pack(&bits));
                let x = b.port(0, true, F::new(1, 2, 3));
                let y = b.port(1, false, F::new(789, 0, 0));
                let mut pairs = vec![(x, y), (x + y, x), (b.one(), y)];
                pairs.extend(bits.iter().map(|&w| (w, w)));
                let dot = if fast {
                    b.products(&pairs)
                } else {
                    let out = b.element(pairs.iter().map(|(u, v)| u.value() * v.value()).sum());
                    for (i, &(u, v)) in pairs.iter().enumerate() {
                        b.term(u, v, if i == 0 { out } else { b.zero() }, false);
                    }
                    out
                };
                values.push(dot.value());
                if n >= 2 {
                    bits[1] = b.word(u64::MAX);
                    values.push(pack(&bits));
                }
            }
            let p = b.take()?.products;
            let a = b.finish()?;
            Ok((values, a.size, a.words, p.bits, p.base, p.ext))
        };
        assert_eq!(run(true)?, run(false)?);
        Ok(())
    }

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
