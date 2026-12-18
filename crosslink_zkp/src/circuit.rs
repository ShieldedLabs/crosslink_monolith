//! The step the recursive proof repeats, once per trailing finality certificate: a quorum of the
//! roster behind `rc` signed the vote `t`, and the leaf `leaf_of(t, rc, signers)` is appended to the
//! certificate tree. The proof's state is the tree's size, its root and its frontier.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

use ff::Field;
use nova_snark::frontend::gadgets::poseidon::{Elt, IOPattern, Simplex, SpongeAPI, SpongeCircuit, SpongeOp, SpongeTrait};
use nova_snark::frontend::num::AllocatedNum;
use nova_snark::frontend::{AllocatedBit, Boolean, ConstraintSystem, LinearCombination, SynthesisError};
use nova_snark::nova::{CompressedSNARK, ProverKey, PublicParams, RecursiveSNARK, VerifierKey};
use nova_snark::traits::circuit::StepCircuit;
use nova_snark::traits::snark::RelaxedR1CSSNARKTrait;

use crate::hash::{h2, low_u64, poseidon_constants, sha, Bytes32, E1, E2, F};
use crate::lms::{chain_tweak, digits_of, Signature, CHAINS, CHAIN_STEPS, KEY_TREE_HEIGHT, MSG_DIGITS};
use crate::tree::{empty, TREE_DEPTH};

pub const ROSTER: usize = 4;
pub const ROSTER_TAG: u64 = 0x524F53;
const QUORUM_BITS: usize = 68;

type Res<T> = Result<T, SynthesisError>;

pub fn roster_commitment(pks: &[F; ROSTER], stakes: &[u64; ROSTER]) -> F {
    let mut acc = F::from(ROSTER_TAG);
    for j in 0..ROSTER {
        acc = h2(acc, pks[j]);
        acc = h2(acc, F::from(stakes[j]));
    }
    acc
}

/// A certificate's leaf in the certificate tree: the vote, the roster, and which seats signed.
pub fn leaf_of(t: F, rc: F, signers: u8) -> F {
    h2(h2(t, rc), F::from(signers as u64))
}

#[derive(Clone, Debug)]
pub struct StepWitness {
    pub t: F,
    pub pks: [F; ROSTER],
    pub stakes: [u64; ROSTER],
    pub signed: [bool; ROSTER],
    pub sigs: [Signature; ROSTER],
}

impl StepWitness {
    pub fn dummy() -> Self {
        StepWitness {
            t: F::ZERO,
            pks: [F::ZERO; ROSTER],
            stakes: [0; ROSTER],
            signed: [false; ROSTER],
            sigs: std::array::from_fn(|_| Signature::zero()),
        }
    }

    pub fn signers(&self) -> u8 {
        (0..ROSTER).filter(|j| self.signed[*j]).map(|j| 1u8 << j).sum()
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

/// A base-16 digit as sixteen bits of which exactly one is set.
struct Digit {
    bits: Vec<AllocatedBit>,
    val: u8,
}

impl Digit {
    fn alloc<CS: ConstraintSystem<F>>(cs: &mut CS, id: &mut usize, val: u8) -> Res<Digit> {
        let mut bits = Vec::with_capacity(16);
        for k in 0..16 {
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

impl StepCircuit<F> for TfcStep {
    fn arity(&self) -> usize {
        2 + TREE_DEPTH
    }

    fn synthesize<CS: ConstraintSystem<F>>(&self, cs: &mut CS, z: &[AllocatedNum<F>]) -> Res<Vec<AllocatedNum<F>>> {
        assert_eq!(z.len(), 2 + TREE_DEPTH);
        let w = &self.w;
        let id = &mut 0usize;
        let one = CS::one();

        let t = witness(cs, id, w.t)?;
        let t_bits = t.to_bits_le_strict(cs.namespace(|| "t bits"))?;
        let digit_vals = digits_of(&w.t);
        let mut digits = Vec::with_capacity(CHAINS);
        for c in 0..CHAINS {
            digits.push(Digit::alloc(cs, id, digit_vals[c])?);
        }
        {
            let mut lc = LinearCombination::<F>::zero();
            let mut coeff = F::ONE;
            for c in 0..MSG_DIGITS {
                lc = lc + (coeff, &digits[c].value_lc());
                coeff *= F::from(16u64);
            }
            let mut coeff = F::ONE;
            for b in 0..4 * MSG_DIGITS {
                lc = lc - &t_bits[b].lc(one, coeff);
                coeff = coeff.double();
            }
            cs.enforce(|| "message digits", |_| lc, |l| l + one, |l| l);
        }
        {
            let mut lc = LinearCombination::<F>::zero();
            for c in 0..MSG_DIGITS {
                lc = lc + &digits[c].value_lc();
            }
            lc = lc + &digits[MSG_DIGITS].value_lc();
            lc = lc + (F::from(16u64), &digits[MSG_DIGITS + 1].value_lc());
            lc = lc - (F::from(15 * MSG_DIGITS as u64), one);
            cs.enforce(|| "checksum", |_| lc, |l| l + one, |l| l);
        }

        let mut pks = Vec::with_capacity(ROSTER);
        let mut stakes = Vec::with_capacity(ROSTER);
        for j in 0..ROSTER {
            pks.push(witness(cs, id, w.pks[j])?);
            stakes.push(witness(cs, id, F::from(w.stakes[j]))?);
        }
        let mut rc = h2c(cs, id, Elt::num_from_fr::<CS>(F::from(ROSTER_TAG)), var(&pks[0]))?;
        rc = h2c(cs, id, var(&rc), var(&stakes[0]))?;
        for j in 1..ROSTER {
            rc = h2c(cs, id, var(&rc), var(&pks[j]))?;
            rc = h2c(cs, id, var(&rc), var(&stakes[j]))?;
        }

        let mut signed_stake = LinearCombination::<F>::zero();
        let mut signers_lc = LinearCombination::<F>::zero();
        for j in 0..ROSTER {
            let sig = &w.sigs[j];
            let signed = bit(cs, id, Some(w.signed[j]))?;
            signers_lc = signers_lc + (F::from(1u64 << j), signed.get_variable());
            let mut ends = Vec::with_capacity(CHAINS);
            for c in 0..CHAINS {
                let mut cur = witness(cs, id, sig.chain[c])?;
                for step in 0..CHAIN_STEPS {
                    let h = h2c(cs, id, var(&cur), Elt::num_from_fr::<CS>(chain_tweak(c, step)))?;
                    let active = Some(digits[c].val as usize <= step);
                    cur = pick(cs, id, &digits[c].active_lc(step), active, &h, &cur)?;
                }
                ends.push(cur);
            }
            let mut cur = ends[0].clone();
            for end in &ends[1..] {
                cur = h2c(cs, id, var(&cur), var(end))?;
            }
            for l in 0..KEY_TREE_HEIGHT {
                let side = Boolean::from(bit(cs, id, Some((sig.q >> l) & 1 == 1))?);
                let sibling = witness(cs, id, sig.path[l])?;
                let i = next(id);
                let (left, right) =
                    AllocatedNum::conditionally_reverse(cs.namespace(move || format!("r{i}")), &cur, &sibling, &side)?;
                cur = h2c(cs, id, var(&left), var(&right))?;
            }
            let i = next(id);
            cs.enforce(
                move || format!("key{i}"),
                |lc| lc + signed.get_variable(),
                |lc| lc + cur.get_variable() - pks[j].get_variable(),
                |lc| lc,
            );
            let counted = witness(cs, id, if w.signed[j] { F::from(w.stakes[j]) } else { F::ZERO })?;
            let i = next(id);
            cs.enforce(
                move || format!("stake{i}"),
                |lc| lc + signed.get_variable(),
                |lc| lc + stakes[j].get_variable(),
                |lc| lc + counted.get_variable(),
            );
            signed_stake = signed_stake + counted.get_variable();
        }

        // Quorum: 3 * signed > 2 * total, as 3 * signed - 2 * total - 1 fitting in QUORUM_BITS bits.
        {
            let total: u128 = w.stakes.iter().map(|s| *s as u128).sum();
            let signed: u128 = (0..ROSTER).filter(|j| w.signed[*j]).map(|j| w.stakes[j] as u128).sum();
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

        let signers = witness(cs, id, F::from(w.signers() as u64))?;
        cs.enforce(|| "signers", |_| signers_lc, |l| l + one, |l| l + signers.get_variable());
        let leaf = h2c(cs, id, var(&t), var(&rc))?;
        let leaf = h2c(cs, id, var(&leaf), var(&signers))?;

        // Append the leaf at index n. Level by level, `cur` is the node on the new leaf's path; where
        // n's bit is 1 its left sibling is the frontier, where it is 0 its right sibling is empty.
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

/// Derived from the circuit alone, with no secret: every node computes the same ones.
pub fn params() -> &'static Params {
    static PARAMS: OnceLock<Params> = OnceLock::new();
    PARAMS.get_or_init(|| {
        let step = TfcStep { w: StepWitness::dummy() };
        let pp = PublicParams::<E1, E2, TfcStep>::setup(&step, &*S1::ck_floor(), &*S2::ck_floor()).expect("setup");
        let (pk, vk) = Compressed::setup(&pp).expect("compression setup");
        Params { pp, pk, vk }
    })
}

/// The state before any certificate: an empty tree.
pub fn z0() -> Vec<F> {
    let mut z = vec![F::ZERO, empty(TREE_DEPTH)];
    z.extend(std::iter::repeat(F::ZERO).take(TREE_DEPTH));
    z
}

pub fn ivc_new(w: &StepWitness) -> Result<Ivc, String> {
    let p = params();
    let step = TfcStep { w: w.clone() };
    let mut ivc = RecursiveSNARK::new(&p.pp, &step, &z0()).map_err(|e| format!("{e:?}"))?;
    ivc.prove_step(&p.pp, &step).map_err(|e| format!("{e:?}"))?;
    Ok(ivc)
}

pub fn ivc_step(ivc: &mut Ivc, w: &StepWitness) -> Result<(), String> {
    ivc.prove_step(&params().pp, &TfcStep { w: w.clone() }).map_err(|e| format!("{e:?}"))
}

/// The certificate tree's root after `n` certificates, if the running proof holds.
pub fn ivc_verify(ivc: &Ivc, n: u64) -> Option<F> {
    let zn = ivc.verify(&params().pp, n as usize, &z0()).ok()?;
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

pub fn compress(ivc: &Ivc) -> Result<Vec<u8>, String> {
    let p = params();
    let snark = Compressed::prove(&p.pp, &p.pk, ivc).map_err(|e| format!("{e:?}"))?;
    bincode::serde::encode_to_vec(&snark, bincode_config()).map_err(|e| format!("{e:?}"))
}

/// The certificate tree's root after `n` certificates, if `bytes` is a valid compressed proof of
/// it. Answers are remembered, since a node sees the same proof many times. A panic inside the
/// prover library on malformed bytes counts as a refusal.
pub fn verify_compressed(bytes: &[u8], n: u64) -> Option<F> {
    static SEEN: OnceLock<Mutex<HashMap<Bytes32, Option<F>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let key = sha(&[&n.to_le_bytes(), bytes]);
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
            let zn = snark.verify(&params().vk, n as usize, &z0()).ok()?;
            (zn[0] == F::from(n)).then_some(zn[1])
        }))
        .ok()
        .flatten()
    };
    seen.lock().unwrap().insert(key, answer);
    answer
}
