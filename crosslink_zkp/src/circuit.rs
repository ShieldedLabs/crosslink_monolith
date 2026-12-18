//! The step the recursive proof repeats, once per certificate in the chain's certificate sequence.
//! For a roster of `seats` seats behind `rc`, it proves: (a) the seats it counts hold a quorum of
//! the roster's stake; (b) the bitmap is exactly the seats whose signatures it checked, each over
//! its own message `m_j = h2(T, pk_j)`; (c) the signatures hash to the commitment
//! `C = h2(h2(T, bitmap), R)`; (d) the leaf `h2(C, rc)` is appended to the certificate tree. The
//! proof's state is the tree's size, its root and its frontier. That the roster is the ledger's
//! stays the syncing node's own check.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

use ff::Field;
use nova_snark::frontend::gadgets::poseidon::{Elt, IOPattern, Simplex, SpongeAPI, SpongeCircuit, SpongeOp, SpongeTrait};
use nova_snark::frontend::num::AllocatedNum;
use nova_snark::frontend::{AllocatedBit, Boolean, ConstraintSystem, Index, LinearCombination, SynthesisError, Variable};
use nova_snark::nova::{CompressedSNARK, ProverKey, PublicParams, RecursiveSNARK, VerifierKey};
use nova_snark::traits::circuit::StepCircuit;
use nova_snark::traits::snark::RelaxedR1CSSNARKTrait;

use crate::cert::{commitment_of, roster_commitment, seat_message, seat_root, tree_leaf, ROSTER_TAG};
use crate::hash::{h2, low_u64, poseidon_constants, sha, Bytes32, E1, E2, F};
use crate::lms::{chain_tweak, digits_of, Signature, CHAINS, CHAIN_STEPS, CHECK_DIGITS, KEY_TREE_HEIGHT, MSG_DIGITS};
use crate::tree::{empty, TREE_DEPTH};

pub const MAX_SEATS: usize = 16;
const QUORUM_BITS: usize = 70;

type Res<T> = Result<T, SynthesisError>;

#[derive(Clone, Debug)]
pub struct StepWitness {
    pub t: F,
    pub pks: Vec<F>,
    pub stakes: Vec<u64>,
    pub signed: Vec<bool>,
    pub sigs: Vec<Signature>,
}

impl StepWitness {
    pub fn dummy(seats: usize) -> Self {
        StepWitness {
            t: F::ZERO,
            pks: vec![F::ZERO; seats],
            stakes: vec![0; seats],
            signed: vec![false; seats],
            sigs: vec![Signature::zero(); seats],
        }
    }

    pub fn seats(&self) -> usize {
        self.pks.len()
    }

    pub fn bitmap(&self) -> u64 {
        (0..self.seats()).filter(|j| self.signed[*j]).map(|j| 1u64 << j).sum()
    }

    pub fn seat_leaves(&self) -> Vec<F> {
        let mut leaves = vec![F::ZERO; self.seats().next_power_of_two()];
        for j in 0..self.seats() {
            if self.signed[j] {
                leaves[j] = self.sigs[j].hash();
            }
        }
        leaves
    }

    /// The certificate tree leaf the step appends.
    pub fn leaf(&self) -> F {
        let c = commitment_of(self.t, self.bitmap() as u16, seat_root(&self.seat_leaves()));
        tree_leaf(c, roster_commitment(&self.pks, &self.stakes))
    }
}

#[derive(Clone, Debug)]
pub struct TfcStep {
    pub w: StepWitness,
}

fn next(id: &mut usize) -> usize {
    *id += 1;
    *id
}

fn witness<CS: ConstraintSystem<F>>(cs: &mut CS, id: &mut usize, v: F) -> Res<AllocatedNum<F>> {
    let i = next(id);
    AllocatedNum::alloc(cs.namespace(move || format!("w{i}")), move || Ok(v))
}

fn bit<CS: ConstraintSystem<F>>(cs: &mut CS, id: &mut usize, v: Option<bool>) -> Res<AllocatedBit> {
    let i = next(id);
    AllocatedBit::alloc(cs.namespace(move || format!("b{i}")), v)
}

/// `cond ? yes : no`, for a `cond` already known to be 0 or 1.
fn pick<CS: ConstraintSystem<F>>(
    cs: &mut CS,
    id: &mut usize,
    cond: &LinearCombination<F>,
    cond_val: Option<bool>,
    yes: &AllocatedNum<F>,
    no: &AllocatedNum<F>,
) -> Res<AllocatedNum<F>> {
    let i = next(id);
    let out = AllocatedNum::alloc(cs.namespace(move || format!("p{i}")), || {
        let v = if cond_val.ok_or(SynthesisError::AssignmentMissing)? { yes.get_value() } else { no.get_value() };
        v.ok_or(SynthesisError::AssignmentMissing)
    })?;
    cs.enforce(
        move || format!("pc{i}"),
        |_| cond.clone(),
        |lc| lc + yes.get_variable() - no.get_variable(),
        |lc| lc + out.get_variable() - no.get_variable(),
    );
    Ok(out)
}

/// `hash::h2` over circuit variables.
fn h2c<CS: ConstraintSystem<F>>(cs: &mut CS, id: &mut usize, a: Elt<F>, b: Elt<F>) -> Res<AllocatedNum<F>> {
    let i = next(id);
    let mut ns = cs.namespace(move || format!("h{i}"));
    let out = {
        let mut sponge = SpongeCircuit::new_with_constants(poseidon_constants(), Simplex);
        let acc = &mut ns;
        sponge.start(IOPattern(vec![SpongeOp::Absorb(2), SpongeOp::Squeeze(1)]), None, acc);
        SpongeAPI::absorb(&mut sponge, 2, &[a, b], acc);
        let out = SpongeAPI::squeeze(&mut sponge, 1, acc);
        sponge.finish(acc).unwrap();
        out
    };
    let allocated = Elt::ensure_allocated(&out[0], &mut ns.namespace(|| "out"));
    allocated
}

fn var(x: &AllocatedNum<F>) -> Elt<F> {
    Elt::Allocated(x.clone())
}

fn constant<CS: ConstraintSystem<F>>(x: F) -> Elt<F> {
    Elt::num_from_fr::<CS>(x)
}

/// A base-4 digit as four bits of which exactly one is set.
struct Digit {
    bits: Vec<AllocatedBit>,
    val: u8,
}

impl Digit {
    fn alloc<CS: ConstraintSystem<F>>(cs: &mut CS, id: &mut usize, val: u8) -> Res<Digit> {
        let mut bits = Vec::with_capacity(4);
        for k in 0..4 {
            bits.push(bit(cs, id, Some(val as usize == k))?);
        }
        let i = next(id);
        cs.enforce(
            move || format!("ds{i}"),
            |lc| bits.iter().fold(lc, |lc, b| lc + b.get_variable()),
            |lc| lc + CS::one(),
            |lc| lc + CS::one(),
        );
        Ok(Digit { bits, val })
    }

    fn value_lc(&self) -> LinearCombination<F> {
        let mut lc = LinearCombination::<F>::zero();
        for (k, b) in self.bits.iter().enumerate() {
            lc = lc + (F::from(k as u64), b.get_variable());
        }
        lc
    }

    /// 1 when the digit is at most `step`: the chain step a verifier still has to apply.
    fn active_lc(&self, step: usize) -> LinearCombination<F> {
        let mut lc = LinearCombination::<F>::zero();
        for b in &self.bits[..=step] {
            lc = lc + b.get_variable();
        }
        lc
    }
}

/// One seat: its message and digits, the signature's verification under the seat's key when the
/// seat signed, and the seat's leaf, which is the signature's hash if it signed and zero if not.
/// Returns the signed bit, the leaf and the stake counted.
fn seat<CS: ConstraintSystem<F>>(
    cs: &mut CS,
    id: &mut usize,
    w: &StepWitness,
    j: usize,
    t: &AllocatedNum<F>,
    pk: &AllocatedNum<F>,
    stake: &AllocatedNum<F>,
) -> Res<(AllocatedBit, AllocatedNum<F>, AllocatedNum<F>)> {
    let one = CS::one();
    let sig = &w.sigs[j];
    let signed = bit(&mut cs.namespace(|| "signed"), id, Some(w.signed[j]))?;

    let (digits, dv) = {
        let cs = &mut cs.namespace(|| "message");
        let m = h2c(cs, id, var(t), var(pk))?;
        let m_bits = m.to_bits_le_strict(cs.namespace(|| "m bits"))?;
        let dv = digits_of(&seat_message(w.t, w.pks[j]));
        let mut digits = Vec::with_capacity(CHAINS);
        for c in 0..CHAINS {
            digits.push(Digit::alloc(cs, id, dv[c])?);
        }
        let mut lc = LinearCombination::<F>::zero();
        let mut coeff = F::ONE;
        for c in 0..MSG_DIGITS {
            lc = lc + (coeff, &digits[c].value_lc());
            coeff *= F::from(4u64);
        }
        let mut coeff = F::ONE;
        for b in 0..2 * MSG_DIGITS {
            lc = lc - &m_bits[b].lc(one, coeff);
            coeff = coeff.double();
        }
        cs.enforce(|| "message digits", |_| lc, |l| l + one, |l| l);
        let mut lc = LinearCombination::<F>::zero();
        for c in 0..MSG_DIGITS {
            lc = lc - &digits[c].value_lc();
        }
        lc = lc + (F::from(3 * MSG_DIGITS as u64), one);
        let mut coeff = F::ONE;
        for c in 0..CHECK_DIGITS {
            lc = lc - (coeff, &digits[MSG_DIGITS + c].value_lc());
            coeff *= F::from(4u64);
        }
        cs.enforce(|| "checksum", |_| lc, |l| l + one, |l| l);
        (digits, dv)
    };

    let mut chain_in = Vec::with_capacity(CHAINS);
    let mut ends = Vec::with_capacity(CHAINS);
    {
        let cs = &mut cs.namespace(|| "chains");
        for c in 0..CHAINS {
            let start = witness(cs, id, sig.chain[c])?;
            let mut cur = start.clone();
            for step in 0..CHAIN_STEPS {
                let h = h2c(cs, id, var(&cur), constant::<CS>(chain_tweak(c, step)))?;
                let active = Some(dv[c] as usize <= step);
                cur = pick(cs, id, &digits[c].active_lc(step), active, &h, &cur)?;
            }
            chain_in.push(start);
            ends.push(cur);
        }
    }

    let mut siblings = Vec::with_capacity(KEY_TREE_HEIGHT);
    let mut q_lc = LinearCombination::<F>::zero();
    {
        let cs = &mut cs.namespace(|| "path");
        let mut cur = ends[0].clone();
        for end in &ends[1..] {
            cur = h2c(cs, id, var(&cur), var(end))?;
        }
        let mut coeff = F::ONE;
        for l in 0..KEY_TREE_HEIGHT {
            let side_bit = bit(cs, id, Some((sig.q >> l) & 1 == 1))?;
            q_lc = q_lc + (coeff, side_bit.get_variable());
            coeff = coeff.double();
            let side = Boolean::from(side_bit);
            let sibling = witness(cs, id, sig.path[l])?;
            let i = next(id);
            let (left, right) =
                AllocatedNum::conditionally_reverse(cs.namespace(move || format!("r{i}")), &cur, &sibling, &side)?;
            cur = h2c(cs, id, var(&left), var(&right))?;
            siblings.push(sibling);
        }
        cs.enforce(
            || "key",
            |lc| lc + signed.get_variable(),
            |lc| lc + cur.get_variable() - pk.get_variable(),
            |lc| lc,
        );
    }

    let leaf = {
        let cs = &mut cs.namespace(|| "sighash");
        let q = witness(cs, id, F::from(sig.q as u64))?;
        cs.enforce(|| "q", |_| q_lc, |l| l + one, |l| l + q.get_variable());
        let mut acc = q;
        for x in chain_in.iter().chain(siblings.iter()) {
            acc = h2c(cs, id, var(&acc), var(x))?;
        }
        let leaf = witness(cs, id, if w.signed[j] { sig.hash() } else { F::ZERO })?;
        cs.enforce(
            || "seat leaf",
            |lc| lc + signed.get_variable(),
            |lc| lc + acc.get_variable(),
            |lc| lc + leaf.get_variable(),
        );
        leaf
    };

    let counted = {
        let cs = &mut cs.namespace(|| "stake");
        let counted = witness(cs, id, if w.signed[j] { F::from(w.stakes[j]) } else { F::ZERO })?;
        cs.enforce(
            || "counted",
            |lc| lc + signed.get_variable(),
            |lc| lc + stake.get_variable(),
            |lc| lc + counted.get_variable(),
        );
        counted
    };
    Ok((signed, leaf, counted))
}

impl StepCircuit<F> for TfcStep {
    fn arity(&self) -> usize {
        2 + TREE_DEPTH
    }

    fn synthesize<CS: ConstraintSystem<F>>(&self, cs: &mut CS, z: &[AllocatedNum<F>]) -> Res<Vec<AllocatedNum<F>>> {
        assert_eq!(z.len(), 2 + TREE_DEPTH);
        let w = &self.w;
        let seats = w.seats();
        assert!(seats >= 1 && seats <= MAX_SEATS);
        let id = &mut 0usize;
        let one = CS::one();

        let t = witness(&mut cs.namespace(|| "t"), id, w.t)?;
        let mut pks = Vec::with_capacity(seats);
        let mut stakes = Vec::with_capacity(seats);
        let rc = {
            let cs = &mut cs.namespace(|| "roster");
            for j in 0..seats {
                pks.push(witness(cs, id, w.pks[j])?);
                stakes.push(witness(cs, id, F::from(w.stakes[j]))?);
            }
            let mut rc = h2c(cs, id, constant::<CS>(F::from(ROSTER_TAG)), var(&pks[0]))?;
            rc = h2c(cs, id, var(&rc), var(&stakes[0]))?;
            for j in 1..seats {
                rc = h2c(cs, id, var(&rc), var(&pks[j]))?;
                rc = h2c(cs, id, var(&rc), var(&stakes[j]))?;
            }
            rc
        };

        let mut signed_stake = LinearCombination::<F>::zero();
        let mut bitmap_lc = LinearCombination::<F>::zero();
        let mut leaves: Vec<Elt<F>> = Vec::with_capacity(seats.next_power_of_two());
        for j in 0..seats {
            let (signed, leaf, counted) = seat(&mut cs.namespace(|| format!("seat{j}")), id, w, j, &t, &pks[j], &stakes[j])?;
            bitmap_lc = bitmap_lc + (F::from(1u64 << j), signed.get_variable());
            signed_stake = signed_stake + counted.get_variable();
            leaves.push(var(&leaf));
        }
        while leaves.len() < seats.next_power_of_two() {
            leaves.push(constant::<CS>(F::ZERO));
        }

        // Quorum: 3 * signed > 2 * total, as 3 * signed - 2 * total - 1 fitting in QUORUM_BITS bits.
        {
            let cs = &mut cs.namespace(|| "quorum");
            let total: u128 = w.stakes.iter().map(|s| *s as u128).sum();
            let signed: u128 = (0..seats).filter(|j| w.signed[*j]).map(|j| w.stakes[j] as u128).sum();
            let margin = (3 * signed).checked_sub(2 * total + 1).unwrap_or(0);
            let mut lc = LinearCombination::<F>::zero();
            let mut coeff = F::ONE;
            for i in 0..QUORUM_BITS {
                let b = bit(cs, id, Some((margin >> i) & 1 == 1))?;
                lc = lc + (coeff, b.get_variable());
                coeff = coeff.double();
            }
            lc = lc - (F::from(3u64), &signed_stake);
            for stake in &stakes {
                lc = lc + (F::from(2u64), stake.get_variable());
            }
            lc = lc + (F::ONE, one);
            cs.enforce(|| "quorum", |_| lc, |l| l + one, |l| l);
        }

        let leaf = {
            let cs = &mut cs.namespace(|| "commit");
            let bitmap = witness(cs, id, F::from(w.bitmap()))?;
            cs.enforce(|| "bitmap", |_| bitmap_lc, |l| l + one, |l| l + bitmap.get_variable());
            let mut level = leaves;
            while level.len() > 1 {
                let mut up = Vec::with_capacity(level.len() / 2);
                for pair in level.chunks(2) {
                    up.push(var(&h2c(cs, id, pair[0].clone(), pair[1].clone())?));
                }
                level = up;
            }
            let r = Elt::ensure_allocated(&level[0], &mut cs.namespace(|| "r"))?;
            let tb = h2c(cs, id, var(&t), var(&bitmap))?;
            let c = h2c(cs, id, var(&tb), var(&r))?;
            h2c(cs, id, var(&c), var(&rc))?
        };

        // Append the leaf at index n. Level by level, `cur` is the node on the new leaf's path; where
        // n's bit is 1 its left sibling is the frontier, where it is 0 its right sibling is empty.
        let cs = &mut cs.namespace(|| "append");
        let n = &z[0];
        let n_val = n.get_value().map(|v| low_u64(&v));
        let mut n_bits = Vec::with_capacity(TREE_DEPTH);
        {
            let mut lc = LinearCombination::<F>::zero();
            let mut coeff = F::ONE;
            for l in 0..TREE_DEPTH {
                let b = bit(cs, id, n_val.map(|n| (n >> l) & 1 == 1))?;
                lc = lc + (coeff, b.get_variable());
                coeff = coeff.double();
                n_bits.push(Boolean::from(b));
            }
            lc = lc - n.get_variable();
            cs.enforce(|| "n bits", |_| lc, |l| l + one, |l| l);
        }
        let mut carry = Boolean::constant(true);
        let mut cur = leaf;
        let mut frontier = Vec::with_capacity(TREE_DEPTH);
        for l in 0..TREE_DEPTH {
            let old = &z[2 + l];
            let side = &n_bits[l];
            let not_side = side.not();
            let i = next(id);
            let lands = Boolean::and(cs.namespace(move || format!("a{i}")), &carry, &not_side)?;
            frontier.push(pick(cs, id, &lands.lc(one, F::ONE), lands.get_value(), &cur, old)?);
            let left = pick(cs, id, &side.lc(one, F::ONE), side.get_value(), old, &cur)?;
            let e = empty(l);
            let i = next(id);
            let right = AllocatedNum::alloc(cs.namespace(move || format!("e{i}")), || {
                if side.get_value().ok_or(SynthesisError::AssignmentMissing)? {
                    cur.get_value().ok_or(SynthesisError::AssignmentMissing)
                } else {
                    Ok(e)
                }
            })?;
            cs.enforce(
                move || format!("ec{i}"),
                |_| side.lc(one, F::ONE),
                |lc| lc + cur.get_variable() - (e, one),
                |lc| lc + right.get_variable() - (e, one),
            );
            cur = h2c(cs, id, var(&left), var(&right))?;
            let i = next(id);
            carry = Boolean::and(cs.namespace(move || format!("c{i}")), &carry, side)?;
        }
        let n_next = AllocatedNum::alloc(cs.namespace(|| "n next"), || {
            n.get_value().map(|v| v + F::ONE).ok_or(SynthesisError::AssignmentMissing)
        })?;
        cs.enforce(|| "n next", |lc| lc + n.get_variable() + one - n_next.get_variable(), |lc| lc + one, |lc| lc);

        let mut out = Vec::with_capacity(2 + TREE_DEPTH);
        out.push(n_next);
        out.push(cur);
        out.extend(frontier);
        Ok(out)
    }
}

/// A constraint system that keeps every value and constraint, so a step's constraints can be
/// checked directly and each value changed alone to see that some constraint refuses it.
pub struct CheckCs {
    pub inputs: Vec<F>,
    pub aux: Vec<F>,
    pub aux_names: Vec<String>,
    constraints: Vec<(LinearCombination<F>, LinearCombination<F>, LinearCombination<F>)>,
    by_aux: Vec<Vec<usize>>,
    path: Vec<String>,
}

impl CheckCs {
    pub fn new() -> Self {
        CheckCs { inputs: vec![F::ONE], aux: Vec::new(), aux_names: Vec::new(), constraints: Vec::new(), by_aux: Vec::new(), path: Vec::new() }
    }

    fn eval(&self, lc: &LinearCombination<F>) -> F {
        let mut acc = F::ZERO;
        for (v, coeff) in lc.iter() {
            let x = match v.get_unchecked() {
                Index::Input(i) => self.inputs[i],
                Index::Aux(i) => self.aux[i],
            };
            acc += x * coeff;
        }
        acc
    }

    fn holds(&self, k: usize) -> bool {
        let (a, b, c) = &self.constraints[k];
        self.eval(a) * self.eval(b) == self.eval(c)
    }

    pub fn num_constraints(&self) -> usize {
        self.constraints.len()
    }

    pub fn first_unsatisfied(&self) -> Option<usize> {
        (0..self.constraints.len()).find(|k| !self.holds(*k))
    }

    /// Whether some constraint refuses private value `i` changed by `delta`, the rest unchanged.
    pub fn refuses_change(&mut self, i: usize, delta: F) -> bool {
        self.aux[i] += delta;
        let refused = self.by_aux[i].iter().any(|k| !self.holds(*k));
        self.aux[i] -= delta;
        refused
    }
}

impl ConstraintSystem<F> for CheckCs {
    type Root = Self;

    fn alloc<Fn, A, AR>(&mut self, annotation: A, f: Fn) -> Result<Variable, SynthesisError>
    where
        Fn: FnOnce() -> Result<F, SynthesisError>,
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        let v = f()?;
        self.aux.push(v);
        self.by_aux.push(Vec::new());
        let mut name = self.path.join("/");
        name.push('/');
        name.push_str(&annotation().into());
        self.aux_names.push(name);
        Ok(Variable::new_unchecked(Index::Aux(self.aux.len() - 1)))
    }

    fn alloc_input<Fn, A, AR>(&mut self, _annotation: A, f: Fn) -> Result<Variable, SynthesisError>
    where
        Fn: FnOnce() -> Result<F, SynthesisError>,
        A: FnOnce() -> AR,
        AR: Into<String>,
    {
        self.inputs.push(f()?);
        Ok(Variable::new_unchecked(Index::Input(self.inputs.len() - 1)))
    }

    fn enforce<A, AR, LA, LB, LC>(&mut self, _annotation: A, a: LA, b: LB, c: LC)
    where
        A: FnOnce() -> AR,
        AR: Into<String>,
        LA: FnOnce(LinearCombination<F>) -> LinearCombination<F>,
        LB: FnOnce(LinearCombination<F>) -> LinearCombination<F>,
        LC: FnOnce(LinearCombination<F>) -> LinearCombination<F>,
    {
        let k = self.constraints.len();
        let lcs = (a(LinearCombination::zero()), b(LinearCombination::zero()), c(LinearCombination::zero()));
        for lc in [&lcs.0, &lcs.1, &lcs.2] {
            for (v, _) in lc.iter() {
                if let Index::Aux(i) = v.get_unchecked() {
                    if self.by_aux[i].last() != Some(&k) {
                        self.by_aux[i].push(k);
                    }
                }
            }
        }
        self.constraints.push(lcs);
    }

    fn push_namespace<NR, N>(&mut self, name_fn: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        self.path.push(name_fn().into());
    }

    fn pop_namespace(&mut self) {
        self.path.pop();
    }

    fn get_root(&mut self) -> &mut Self::Root {
        self
    }
}

/// The step's constraints over `w`, appended to a tree in state `z`, with every value kept.
pub fn check_step(w: &StepWitness, z: &[F]) -> Result<CheckCs, SynthesisError> {
    let mut cs = CheckCs::new();
    let mut zv = Vec::with_capacity(z.len());
    for (i, x) in z.iter().enumerate() {
        let x = *x;
        zv.push(AllocatedNum::alloc(cs.namespace(move || format!("z{i}")), move || Ok(x))?);
    }
    TfcStep { w: w.clone() }.synthesize(&mut cs, &zv)?;
    Ok(cs)
}

pub type EE1 = nova_snark::provider::ipa_pc::EvaluationEngine<E1>;
pub type EE2 = nova_snark::provider::ipa_pc::EvaluationEngine<E2>;
pub type S1 = nova_snark::spartan::snark::RelaxedR1CSSNARK<E1, EE1>;
pub type S2 = nova_snark::spartan::snark::RelaxedR1CSSNARK<E2, EE2>;
pub type Ivc = RecursiveSNARK<E1, E2, TfcStep>;
pub type Compressed = CompressedSNARK<E1, E2, TfcStep, S1, S2>;

pub struct Params {
    pub pp: PublicParams<E1, E2, TfcStep>,
    pub pk: ProverKey<E1, E2, TfcStep, S1, S2>,
    pub vk: VerifierKey<E1, E2, TfcStep, S1, S2>,
}

/// Derived from the circuit for `seats` seats alone, with no secret: every node computes the same
/// ones. Kept for the life of the process, one set a roster size.
pub fn params(seats: usize) -> &'static Params {
    static PARAMS: OnceLock<Mutex<HashMap<usize, &'static Params>>> = OnceLock::new();
    let map = PARAMS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = map.lock().unwrap();
    *map.entry(seats).or_insert_with(|| {
        let step = TfcStep { w: StepWitness::dummy(seats) };
        let pp = PublicParams::<E1, E2, TfcStep>::setup(&step, &*S1::ck_floor(), &*S2::ck_floor()).expect("setup");
        let (pk, vk) = Compressed::setup(&pp).expect("compression setup");
        Box::leak(Box::new(Params { pp, pk, vk }))
    })
}

/// The state before any certificate: an empty tree.
pub fn z0() -> Vec<F> {
    let mut z = vec![F::ZERO, empty(TREE_DEPTH)];
    z.extend(std::iter::repeat(F::ZERO).take(TREE_DEPTH));
    z
}

pub fn ivc_new(w: &StepWitness) -> Result<Ivc, String> {
    let p = params(w.seats());
    let step = TfcStep { w: w.clone() };
    let mut ivc = RecursiveSNARK::new(&p.pp, &step, &z0()).map_err(|e| format!("{e:?}"))?;
    ivc.prove_step(&p.pp, &step).map_err(|e| format!("{e:?}"))?;
    Ok(ivc)
}

pub fn ivc_step(ivc: &mut Ivc, w: &StepWitness) -> Result<(), String> {
    ivc.prove_step(&params(w.seats()).pp, &TfcStep { w: w.clone() }).map_err(|e| format!("{e:?}"))
}

/// The certificate tree's root after `n` certificates, if the running proof holds.
pub fn ivc_verify(ivc: &Ivc, seats: usize, n: u64) -> Option<F> {
    let zn = ivc.verify(&params(seats).pp, n as usize, &z0()).ok()?;
    (zn[0] == F::from(n)).then_some(zn[1])
}

fn bincode_config() -> impl bincode::config::Config {
    bincode::config::legacy().with_limit::<{ 256 * 1024 * 1024 }>()
}

pub fn ivc_encode(ivc: &Ivc) -> Vec<u8> {
    bincode::serde::encode_to_vec(ivc, bincode_config()).expect("encode")
}

pub fn ivc_decode(bytes: &[u8]) -> Option<Ivc> {
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        bincode::serde::decode_from_slice::<Ivc, _>(bytes, bincode_config()).ok().map(|(ivc, _)| ivc)
    }));
    decoded.ok().flatten()
}

pub fn compress(ivc: &Ivc, seats: usize) -> Result<Vec<u8>, String> {
    let p = params(seats);
    let snark = Compressed::prove(&p.pp, &p.pk, ivc).map_err(|e| format!("{e:?}"))?;
    bincode::serde::encode_to_vec(&snark, bincode_config()).map_err(|e| format!("{e:?}"))
}

/// The certificate tree's root after `n` certificates, if `bytes` is a valid compressed proof of
/// it. Answers are remembered, since a node sees the same proof many times. A panic inside the
/// prover library on malformed bytes counts as a refusal.
pub fn verify_compressed(bytes: &[u8], seats: usize, n: u64) -> Option<F> {
    static SEEN: OnceLock<Mutex<HashMap<Bytes32, Option<F>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let key = sha(&[&(seats as u64).to_le_bytes(), &n.to_le_bytes(), bytes]);
    if let Some(answer) = seen.lock().unwrap().get(&key) {
        return *answer;
    }
    let answer = if n == 0 {
        None
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            let (snark, used) = bincode::serde::decode_from_slice::<Compressed, _>(bytes, bincode_config()).ok()?;
            if used != bytes.len() {
                return None;
            }
            let zn = snark.verify(&params(seats).vk, n as usize, &z0()).ok()?;
            (zn[0] == F::from(n)).then_some(zn[1])
        }))
        .ok()
        .flatten()
    };
    seen.lock().unwrap().insert(key, answer);
    answer
}

/// A one-step proof, compressed: the per-certificate aggregate. It verifies to the root of a tree
/// holding that one leaf.
pub fn aggregate(w: &StepWitness) -> Result<Vec<u8>, String> {
    compress(&ivc_new(w)?, w.seats())
}
