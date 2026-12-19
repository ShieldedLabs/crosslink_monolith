//! A layered reduction for the packed BLAKE3 circuit. The first sumcheck
//! has already folded the call dimension. Reduce the parallel carry gates,
//! then the linear wiring back to a single 64-slice ring opening.
use fiat_shamir_prover::ProverState;
use lean_vm_core::cpu::{from_scalar, to_scalar};
use native_blake3::engine::{Reduction, TRIPLES, Triple, transpose, wires};
use primitives::{field::F192 as F, multilinear::eq_table_serial};
use verifier::{BlakeOpening, Transcript, VerifierError};

const GATE_LOG: usize = 14;
const LANES: usize = 64;
const WORD_LOG: usize = 8;

// Sum over all lanes of x*y + z. In characteristic two, q(0)+q(1)
// fixes the linear coefficient once the quadratic coefficient is known.
pub(super) fn prove_layer(ps: &mut ProverState, rows: &mut Vec<Triple>, lanes: usize) -> Vec<F> {
    let mut point = Vec::new();
    while rows.len() > lanes {
        let mut a = F::ZERO;
        let mut c = F::ZERO;
        for pair in rows.chunks_exact(2 * lanes) {
            let (left, right) = pair.split_at(lanes);
            for (l, r) in left.iter().zip(right) {
                a += l.x * l.y + l.z;
                c += (l.x + r.x) * (l.y + r.y);
            }
        }
        ps.add_scalars(&[a, c]);
        let t = ps.sample();
        point.push(t);
        for i in 0..rows.len() / 2 {
            let j = i + (i / lanes) * lanes;
            let (l, r) = (rows[j], rows[j + lanes]);
            rows[i] = Triple {
                x: l.x + t * (l.x + r.x),
                y: l.y + t * (l.y + r.y),
                z: l.z + t * (l.z + r.z),
            };
        }
        rows.truncate(rows.len() / 2);
    }
    point
}
pub(super) fn read_layer(
    t: &mut Transcript<'_>,
    log: usize,
    mut claim: F,
) -> Result<(Vec<F>, F), VerifierError> {
    let mut point = Vec::with_capacity(log);
    for _ in 0..log {
        let a = from_scalar(t.next_scalar()?);
        let c = from_scalar(t.next_scalar()?);
        let r = from_scalar(t.sample());
        claim = a + r * (claim + c + r * c);
        point.push(r);
    }
    Ok((point, claim))
}

// Combine the three gate-wire evaluations and both nonzero memory
// limbs. The high limb and unused slots are constrained to zero.
fn wiring(r: &Reduction, gates: &[F], memory: &[F], beta: F) -> (Vec<F>, F) {
    let b2 = beta * beta;
    let weights: Vec<_> = eq_table_serial(gates)
        .into_iter()
        .zip(r.weights())
        .map(|(eq, &rho)| Triple {
            x: eq * rho,
            y: eq * beta,
            z: eq * rho * b2,
        })
        .collect();
    let (mut linear, constant) = transpose(&weights);
    for (pair, w) in linear[..1152]
        .as_chunks_mut::<128>()
        .0
        .iter_mut()
        .zip(eq_table_serial(memory))
    {
        let mut base = w * b2 * beta;
        for limb in pair.as_chunks_mut::<64>().0 {
            let mut power = base;
            for x in limb {
                *x += power;
                power *= F::new(2, 0, 0);
            }
            base *= beta;
        }
    }
    linear.resize(LANES << WORD_LOG, F::ZERO);
    (linear, constant)
}
fn opening(
    r: &Reduction,
    mut point: Vec<F>,
    slices: Vec<F>,
    mut mem: Vec<F>,
    limbs: [F; 2],
) -> BlakeOpening {
    point.extend(&r.point);
    mem.splice(0..0, r.point.iter().copied());
    BlakeOpening {
        point: point.iter().map(to_scalar).collect(),
        slices: slices.iter().map(to_scalar).collect(),
        memory_point: mem.iter().map(to_scalar).collect(),
        memory_values: [limbs[0], limbs[1], F::ZERO].map(|x| to_scalar(&x)),
    }
}

pub fn prove(ps: &mut ProverState, r: &Reduction, folded: &[F]) -> BlakeOpening {
    prove_scaled(ps, r, folded, F::ONE)
}

// In a zero-padded trace the IV is present only on active calls.
pub fn prove_scaled(ps: &mut ProverState, r: &Reduction, folded: &[F], active: F) -> BlakeOpening {
    let mut triples = vec![Triple::default(); TRIPLES];
    wires(folded, active, &mut triples);
    for (g, &a) in triples.iter_mut().zip(r.weights()) {
        g.x *= a;
        g.z *= a;
    }
    triples.resize(1 << GATE_LOG, Triple::default());
    let gates = prove_layer(ps, &mut triples, 1);
    let Triple { x, y, z } = triples[0];
    ps.add_scalars(&[x, y, z]);
    let mem = ps.sample_vec(4);
    let [low, high, _] = super::reduction::limbs(folded, &mem);
    ps.add_scalars(&[low, high]);
    let (linear, _) = wiring(r, &gates, &mem, ps.sample());
    let mut words: Vec<_> = linear
        .into_iter()
        .enumerate()
        .map(|(i, x)| Triple {
            x,
            y: folded.get(i).copied().unwrap_or_default(),
            z: F::ZERO,
        })
        .collect();
    let point = prove_layer(ps, &mut words, LANES);
    let slices: Vec<_> = words.iter().map(|s| s.y).collect();
    ps.add_scalars(&slices);
    opening(r, point, slices, mem, [low, high])
}
pub fn verify(t: &mut Transcript<'_>, r: &Reduction) -> Result<BlakeOpening, VerifierError> {
    verify_scaled(t, r, F::ONE)
}

pub fn verify_scaled(
    t: &mut Transcript<'_>,
    r: &Reduction,
    active: F,
) -> Result<BlakeOpening, VerifierError> {
    let (gates, value) = read_layer(t, GATE_LOG, r.claim())?;
    let [x, y, z] = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
    if value != x * y + z {
        return Err(VerifierError::Blake3);
    }
    let mem: Vec<_> = t.samples(4).into_iter().map(from_scalar).collect();
    let limbs = [t.next_scalar()?, t.next_scalar()?].map(from_scalar);
    let beta = from_scalar(t.sample());
    let (linear, constant) = wiring(r, &gates, &mem, beta);
    let claim =
        active * constant + x + beta * (y + beta * (z + beta * (limbs[0] + beta * limbs[1])));
    let (point, target) = read_layer(t, WORD_LOG, claim)?;
    let slices: Vec<_> = t
        .next_scalars(LANES)?
        .into_iter()
        .map(from_scalar)
        .collect();
    let mut check = F::ZERO;
    for (block, w) in linear
        .as_chunks::<LANES>()
        .0
        .iter()
        .zip(eq_table_serial(&point))
    {
        let dot: F = block.iter().zip(&slices).map(|(&a, &b)| a * b).sum();
        check += w * dot;
    }
    if check != target {
        return Err(VerifierError::Blake3);
    }
    Ok(opening(r, point, slices, mem, limbs))
}
