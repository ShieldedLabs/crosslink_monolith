//! A kinetic tournament (Basch, Guibas and Hershberger) over lines `value(p) = s·p + b`, for a
//! price `p = T / S` that only rises. It answers "which line is highest now" in O(1) and takes
//! O(log n) per line added, changed or removed, plus O(log n) per certificate that fails as the
//! price passes the point where a loser overtakes a winner.
//!
//! Under today's bank rule, an idle bank counts toward its finalizer's stake: the stake is
//! `bond_shares · p + bank_zats`, a line in `p`. The share pool keeps one tournament over the
//! finalizers with idle banks, so finding whether any of them beats the roster's N-th stake
//! costs O(k log n) for the k that do, instead of a scan of every idle bank.
//!
//! All comparisons are exact: values are compared as `s·T + b·S` (both scaled by `S`), and a
//! crossing price `(b_w − b_l) / (s_l − s_w)` is compared with `T / S` by cross-multiplying.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap};

use num_bigint::BigUint;

use crate::model::{FinId, Key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line<F> {
    f: F,
    s: u128,
    b: u128,
}

/// `a` beats `b` at price `t / sh`: higher value, ties to the larger key (the roster's order).
fn beats<F: Key>(a: &Line<F>, b: &Line<F>, t: u128, sh: u128) -> bool {
    let va = BigUint::from(a.s) * BigUint::from(t) + BigUint::from(a.b) * BigUint::from(sh);
    let vb = BigUint::from(b.s) * BigUint::from(t) + BigUint::from(b.b) * BigUint::from(sh);
    match va.cmp(&vb) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => a.f > b.f,
    }
}

/// A price as a fraction, ordered exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Price {
    num: BigUint,
    den: BigUint,
}

impl Ord for Price {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.num * &other.den).cmp(&(&other.num * &self.den))
    }
}
impl PartialOrd for Price {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug)]
pub struct Kinetic<F = FinId> {
    cap: usize,
    lines: Vec<Option<Line<F>>>,
    /// Winner slot per tree node (`1..cap` internal, `cap..2cap` leaves).
    winner: Vec<Option<usize>>,
    version: Vec<u64>,
    slot_of: BTreeMap<F, usize>,
    free: Vec<usize>,
    /// `(crossing price, strict, node, version)`: the certificate fails once the price reaches
    /// the crossing (`strict` false: the loser wins the tie there) or passes it (`strict` true).
    events: BinaryHeap<Reverse<(Price, bool, usize, u64)>>,
    /// The price the tournament is correct for.
    t: u128,
    sh: u128,
    /// Node recomputations and certificate failures so far: the cost.
    pub work: u64,
}

impl<F: Key> Kinetic<F> {
    pub fn new() -> Self {
        Self {
            cap: 1,
            lines: vec![None],
            winner: vec![None, None],
            version: vec![0, 0],
            slot_of: BTreeMap::new(),
            free: vec![0],
            events: BinaryHeap::new(),
            t: 0,
            sh: 1,
            work: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.slot_of.len()
    }

    /// Certificates waiting in the event heap, live or superseded.
    pub fn pending_events(&self) -> usize {
        self.events.len()
    }

    /// Recomputes node `i` from its children at the current price, with a fresh certificate.
    fn pull(&mut self, i: usize) {
        self.work += 1;
        self.version[i] += 1;
        let (l, r) = (self.winner[2 * i], self.winner[2 * i + 1]);
        let w = match (l, r) {
            (None, x) | (x, None) => {
                self.winner[i] = x;
                return;
            }
            (Some(a), Some(b)) => {
                let (la, lb) = (self.lines[a].expect("winners are live"), self.lines[b].expect("winners are live"));
                let (w, lo) = if beats(&la, &lb, self.t, self.sh) { ((a, la), lb) } else { ((b, lb), la) };
                // The loser overtakes only if it is steeper; it then does at (b_w - b_l) / (s_l - s_w).
                if lo.s > w.1.s {
                    let fail = Price { num: BigUint::from(w.1.b.saturating_sub(lo.b)), den: BigUint::from(lo.s - w.1.s) };
                    // At the crossing itself the values are equal and the larger key wins.
                    let strict = w.1.f > lo.f;
                    self.events.push(Reverse((fail, strict, i, self.version[i])));
                    // Certificates superseded by a later recompute stay in the heap until reached;
                    // drop them once they outnumber the live nodes, so the heap stays O(nodes).
                    if self.events.len() > 4 * self.winner.len() + 64 {
                        let version = &self.version;
                        self.events.retain(|Reverse((_, _, node, v))| version[*node] == *v);
                    }
                }
                w.0
            }
        };
        self.winner[i] = Some(w);
    }

    fn set_leaf(&mut self, slot: usize, line: Option<Line<F>>) {
        self.lines[slot] = line;
        let mut i = self.cap + slot;
        self.winner[i] = line.map(|_| slot);
        while i > 1 {
            i /= 2;
            self.pull(i);
        }
    }

    fn grow(&mut self) {
        let old: Vec<Line<F>> = self.lines.iter().flatten().copied().collect();
        let cap = self.cap * 2;
        *self = Self { work: self.work, t: self.t, sh: self.sh, ..Self::new() };
        self.cap = cap;
        self.lines = vec![None; cap];
        self.winner = vec![None; 2 * cap];
        self.version = vec![0; 2 * cap];
        self.free = (0..cap).rev().collect();
        for line in old {
            self.upsert(line.f, line.s, line.b);
        }
    }

    /// Adds finalizer `f`'s line, or replaces it.
    pub fn upsert(&mut self, f: F, s: u128, b: u128) {
        let slot = match self.slot_of.get(&f) {
            Some(&slot) => slot,
            None => {
                if self.free.is_empty() {
                    self.grow();
                }
                let slot = self.free.pop().expect("grown");
                self.slot_of.insert(f, slot);
                slot
            }
        };
        self.set_leaf(slot, Some(Line { f, s, b }));
    }

    pub fn remove(&mut self, f: F) {
        if let Some(slot) = self.slot_of.remove(&f) {
            self.set_leaf(slot, None);
            self.free.push(slot);
        }
    }

    /// Moves the tournament to price `t / sh`, which must not be lower than the last.
    pub fn advance(&mut self, t: u128, sh: u128) {
        assert!(
            BigUint::from(t) * BigUint::from(self.sh) >= BigUint::from(self.t) * BigUint::from(sh),
            "the price never falls while the pool has shares"
        );
        (self.t, self.sh) = (t, sh);
        let now = Price { num: BigUint::from(t), den: BigUint::from(sh) };
        while let Some(Reverse((fail, strict, i, v))) = self.events.peek().cloned() {
            if fail > now || (strict && fail == now) {
                break;
            }
            self.events.pop();
            if self.version[i] != v {
                continue;
            }
            let mut j = i;
            while j >= 1 {
                self.pull(j);
                j /= 2;
            }
        }
    }

    /// Moves to price `t / sh`: forward with [`Self::advance`], or by a rebuild if it fell.
    pub fn set_price(&mut self, t: u128, sh: u128) {
        if BigUint::from(t) * BigUint::from(self.sh) < BigUint::from(self.t) * BigUint::from(sh) {
            self.reset_price(t, sh);
        } else {
            self.advance(t, sh);
        }
    }

    /// Rebuilds every certificate for price `t / sh`; needed if the price ever falls.
    pub fn reset_price(&mut self, t: u128, sh: u128) {
        let lines: Vec<Line<F>> = self.lines.iter().flatten().copied().collect();
        let cap = self.cap;
        *self = Self { work: self.work, ..Self::new() };
        (self.t, self.sh) = (t, sh);
        self.cap = cap;
        self.lines = vec![None; cap];
        self.winner = vec![None; 2 * cap];
        self.version = vec![0; 2 * cap];
        self.free = (0..cap).rev().collect();
        for line in lines {
            self.upsert(line.f, line.s, line.b);
        }
    }

    /// Re-expresses every line in shares `2^bits` times smaller (the pool multiplied every
    /// share count by `2^bits`). Call it at the price just before the rescale. Slopes and the
    /// share count scale by `2^bits` and crossing prices by `2^-bits`, so every certificate stays
    /// valid in the same order: O(lines + certificates), nothing recomputed.
    pub fn rescale(&mut self, bits: u32) {
        let shift = |x: u128| x.checked_shl(bits).filter(|y| y >> bits == x).expect("shares are at most the pool's, which fit u128 after the rescale");
        self.sh = shift(self.sh);
        for line in self.lines.iter_mut().flatten() {
            line.s = shift(line.s);
        }
        let events = std::mem::take(&mut self.events);
        self.events = events.into_iter().map(|Reverse((p, strict, i, v))| Reverse((Price { num: p.num, den: p.den << bits }, strict, i, v))).collect();
    }

    /// Every finalizer whose value at the current price is at least `stake` zats (compared
    /// exactly as `s·T + b·S ≥ stake·S`), highest first, skipping those in `skip`.
    pub fn at_least(&mut self, stake: u128, skip: &[F]) -> Vec<F> {
        let mut found = Vec::new();
        let mut taken: Vec<Line<F>> = Vec::new();
        while let Some(w) = self.winner[1] {
            let line = self.lines[w].expect("winners are live");
            let value = BigUint::from(line.s) * BigUint::from(self.t) + BigUint::from(line.b) * BigUint::from(self.sh);
            if !skip.contains(&line.f) && value < BigUint::from(stake) * BigUint::from(self.sh) {
                break;
            }
            if !skip.contains(&line.f) {
                found.push(line.f);
            }
            taken.push(line);
            self.remove(line.f);
        }
        for line in taken {
            self.upsert(line.f, line.s, line.b);
        }
        found
    }
}

impl<F: Key> Default for Kinetic<F> {
    fn default() -> Self {
        Self::new()
    }
}
