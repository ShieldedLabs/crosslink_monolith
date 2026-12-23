//! A layered reduction for the packed BLAKE3 circuit. The first sumcheck
//! has already folded the call dimension. Reduce the parallel carry gates,
//! then the linear wiring back to a single 64-slice ring opening.
use crate::checked_eq::eq_table_checked;
use fiat_shamir_prover::ProverState;
use lean_vm_core::cpu::{from_scalar, to_scalar};
use native_blake3::engine::{Reduction, TRIPLES, Triple, transpose, wires};
use primitives::{
    field::{F192 as F, F192Unreduced, mul2},
    multilinear::eq_table_serial,
};
use verifier::{BlakeOpening, Transcript, VerifierError};

const GATE_LOG: usize = 14;
const LANES: usize = 64;
const WORD_LOG: usize = 8;

// Sum over all lanes of x*y + z. In characteristic two, q(0)+q(1)
// fixes the linear coefficient once the quadratic coefficient is known.
pub(super) fn prove_layer<const WIDTH: usize>(
    ps: &mut ProverState,
    rows: &mut Vec<Triple>,
) -> Vec<F> {
    // The gate layer folds adjacent pairs and the word layer folds
    // adjacent 64-lane blocks. A constant width removes division in both.
    debug_assert!(WIDTH.is_power_of_two() && rows.len().is_power_of_two() && WIDTH <= rows.len());
    let mut point = Vec::new();
    while rows.len() > WIDTH {
        // Field reduction is linear. Reduce once per round and add
        // the already-reduced z sum after the two product sums.
        let mut a = F192Unreduced::ZERO;
        let mut c = a;
        let mut z = F::ZERO;
        for pair in rows.chunks_exact(2 * WIDTH) {
            let (left, right) = pair.split_at(WIDTH);
            for (l, r) in left.iter().zip(right) {
                a ^= l.x.mul_unreduced(l.y);
                c ^= (l.x + r.x).mul_unreduced(l.y + r.y);
                z += l.z;
            }
        }
        ps.add_scalars(&[a.reduce() + z, c.reduce()]);
        let t = ps.sample();
        point.push(t);
        for i in 0..rows.len() / 2 {
            let j = i + (i / WIDTH) * WIDTH;
            let (l, r) = (rows[j], rows[j + WIDTH]);
            let [x, y] = mul2([t; 2], [l.x + r.x, l.y + r.y]);
            rows[i] = Triple {
                x: l.x + x,
                y: l.y + y,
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
    let mut remaining = log;
    while remaining != 0 {
        let a = from_scalar(t.next_scalar()?);
        let c = from_scalar(t.next_scalar()?);
        let r = from_scalar(t.sample());
        claim = a + r * (claim + c + r * c);
        point.push(r);
        remaining -= 1;
    }
    Ok((point, claim))
}

// Combine the three gate-wire evaluations and both nonzero memory
// limbs. The high limb and unused slots are constrained to zero.
// The first five powers already bind the gate and memory claims.
// Only full recursion requests the four upper words of the XOF.
fn xof_weights(beta: F) -> [F; 4] {
    let square = beta * beta;
    let mut power = square * square;
    std::array::from_fn(|_| {
        power *= beta;
        power
    })
}

fn wiring(r: &Reduction, gates: &[F], memory: &[F], beta: F, xof: bool) -> (Vec<F>, F) {
    wiring_with(r, gates, memory, beta, xof, eq_table_serial)
}

fn wiring_with(
    r: &Reduction,
    gates: &[F],
    memory: &[F],
    beta: F,
    xof: bool,
    table: impl Fn(&[F]) -> Vec<F>,
) -> (Vec<F>, F) {
    let b2 = beta * beta;
    let weights: Vec<_> = table(gates)
        .into_iter()
        .zip(r.weights())
        .map(|(eq, &rho)| {
            let [x, y] = mul2([eq; 2], [rho, beta]);
            Triple { x, y, z: x * b2 }
        })
        .collect();
    let (mut linear, constant) = if xof {
        native_blake3::engine::transpose_with_xof(&weights, Some(xof_weights(beta)))
    } else {
        transpose(&weights)
    };
    for (pair, w) in linear[..1152]
        .as_chunks_mut::<128>()
        .0
        .iter_mut()
        .zip(table(memory))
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

// In a zero-padded trace the IV is present only on active calls.
pub fn prove_scaled(ps: &mut ProverState, r: &Reduction, folded: &[F], active: F) -> BlakeOpening {
    prove_outputs(ps, r, folded, active, None)
}

/// Bind the same four folded upper words that the arithmetic layer opens
/// against its committed auxiliary words, at the call reduction point.
pub(super) fn prove_outputs(
    ps: &mut ProverState,
    r: &Reduction,
    folded: &[F],
    active: F,
    upper: Option<[F; 4]>,
) -> BlakeOpening {
    let mut triples = vec![Triple::default(); TRIPLES];
    wires(folded, active, &mut triples);
    for (g, &a) in triples.iter_mut().zip(r.weights()) {
        [g.x, g.z] = mul2([g.x, g.z], [a; 2]);
    }
    triples.resize(1 << GATE_LOG, Triple::default());
    let gates = prove_layer::<1>(ps, &mut triples);
    let Triple { x, y, z } = triples[0];
    ps.add_scalars(&[x, y, z]);
    let mem = ps.sample_vec(4);
    let [low, high, _] = super::reduction::limbs(folded, &mem);
    ps.add_scalars(&[low, high]);
    if let Some(words) = upper {
        ps.add_scalars(&words);
    }
    let (linear, _) = wiring(r, &gates, &mem, ps.sample(), upper.is_some());
    let mut words: Vec<_> = linear
        .into_iter()
        .enumerate()
        .map(|(i, x)| Triple {
            x,
            y: folded.get(i).copied().unwrap_or_default(),
            z: F::ZERO,
        })
        .collect();
    let point = prove_layer::<LANES>(ps, &mut words);
    let slices: Vec<_> = words.iter().map(|s| s.y).collect();
    ps.add_scalars(&slices);
    opening(r, point, slices, mem, [low, high])
}
pub fn verify_scaled(
    t: &mut Transcript<'_>,
    r: &Reduction,
    active: F,
) -> Result<BlakeOpening, VerifierError> {
    Ok(verify_outputs(t, r, active, false)?.0)
}

pub(super) fn verify_outputs(
    t: &mut Transcript<'_>,
    r: &Reduction,
    active: F,
    xof: bool,
) -> Result<(BlakeOpening, [F; 4]), VerifierError> {
    let (gates, value) = read_layer(t, GATE_LOG, r.claim())?;
    let [x, y, z] = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
    if value != x * y + z {
        return Err(VerifierError::Blake3);
    }
    let mem: Vec<_> = t.samples(4).into_iter().map(from_scalar).collect();
    let limbs = [t.next_scalar()?, t.next_scalar()?].map(from_scalar);
    let mut upper = [F::ZERO; 4];
    if xof {
        for word in &mut upper {
            *word = from_scalar(t.next_scalar()?);
        }
    }
    let beta = from_scalar(t.sample());
    let (linear, constant) = wiring_with(r, &gates, &mem, beta, xof, eq_table_checked);
    let mut claim =
        active * constant + x + beta * (y + beta * (z + beta * (limbs[0] + beta * limbs[1])));
    if xof {
        for (w, v) in xof_weights(beta).into_iter().zip(upper) {
            claim += w * v;
        }
    }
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
        .zip(eq_table_checked(&point))
    {
        let dot = block
            .iter()
            .zip(&slices)
            .fold(F192Unreduced::ZERO, |acc, (&a, &b)| {
                acc ^ a.mul_unreduced(b)
            })
            .reduce();
        check += w * dot;
    }
    if check != target {
        return Err(VerifierError::Blake3);
    }
    Ok((opening(r, point, slices, mem, limbs), upper))
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_blake3::engine::FOLDED;
    use verifier::Digest;

    #[test]
    fn transpose_matches_forward_blake3() {
        let f = |i: usize| {
            let n = (i as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
            F::new(n, n.rotate_left(11), n.rotate_right(15))
        };
        let vals: Vec<_> = (0..FOLDED).map(f).collect();
        let weights: Vec<_> = (0..TRIPLES)
            .map(|i| Triple {
                x: f(3 * i + 1),
                y: f(3 * i + 2),
                z: f(3 * i + 3),
            })
            .collect();
        let mut triples = vec![Triple::default(); TRIPLES];
        wires(&vals, F::ONE, &mut triples);
        let forward: F = weights
            .iter()
            .zip(triples)
            .map(|(a, b)| a.x * b.x + a.y * b.y + a.z * b.z)
            .sum();
        let (adj, c) = transpose(&weights);
        assert_eq!(adj.len(), FOLDED);
        let reverse: F = adj.into_iter().zip(vals).map(|(a, b)| a * b).sum();
        assert_eq!(forward, reverse + c);
    }

    // Construct a single equality weight directly, low bit first.
    fn basis(t: &[F], i: usize) -> F {
        t.iter()
            .enumerate()
            .map(|(k, &x)| if i >> k & 1 == 0 { F::ONE + x } else { x })
            .product()
    }

    fn layer<const WIDTH: usize>(
        mut rows: Vec<Triple>,
        log: usize,
        claim: F,
    ) -> (Vec<F>, Vec<Triple>) {
        let seed = Digest([71; 32]);
        let mut ps = ProverState::new(seed.words(), seed.words());
        let input = rows.clone();
        let t = prove_layer::<WIDTH>(&mut ps, &mut rows);
        let proof = ps.into_proof();
        let mut reader = Transcript::new(&proof, seed, seed, true);
        let (point, target) = read_layer(&mut reader, log, claim).unwrap();
        reader.finish().unwrap();
        assert_eq!(point, t);
        assert_eq!(rows.len(), WIDTH);
        assert_eq!(target, rows.iter().map(|v| v.x * v.y + v.z).sum());
        let mut direct = vec![Triple::default(); WIDTH];
        for (i, group) in input.as_chunks::<WIDTH>().0.iter().enumerate() {
            let weight = basis(&t, i);
            for (out, u) in direct.iter_mut().zip(group) {
                out.x += weight * u.x;
                out.y += weight * u.y;
                out.z += weight * u.z;
            }
        }
        assert_eq!(rows, direct);
        (t, rows)
    }

    #[test]
    fn folded_upper_outputs_are_constrained() {
        let seed = Digest([23; 32]);
        let input: [u32; 28] = std::array::from_fn(|i| (i as u32 + 17).rotate_left(i as u32));
        let out = native_blake3::engine::compress_xof(&input);
        let mut io = [0; 36];
        io[..28].copy_from_slice(&input);
        io[28..].copy_from_slice(&out[..8]);
        let row = native_blake3::engine::try_witness(&io).unwrap();
        let q: Vec<_> = (0..FOLDED)
            .map(|j| F::new((row[j / 64] >> (j % 64)) & 1, 0, 0))
            .collect();
        let r = Reduction::new(F::new(77, 13, 21), vec![]);
        r.finish(&q).unwrap();
        for wrong in 0..=4 {
            let mut upper = std::array::from_fn(|i| {
                F::new(
                    out[8 + 2 * i] as u64 | ((out[9 + 2 * i] as u64) << 32),
                    0,
                    0,
                )
            });
            if wrong < 4 {
                upper[wrong] += F::ONE;
            }
            let mut ps = ProverState::new(seed.words(), seed.words());
            prove_outputs(&mut ps, &r, &q, F::ONE, Some(upper));
            let proof = ps.into_proof();
            let mut t = Transcript::new(&proof, seed, seed, true);
            let result = verify_outputs(&mut t, &r, F::ONE, true);
            if wrong < 4 {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap().1, upper);
                t.finish().unwrap();
            }
        }
    }

    #[test]
    fn both_layers_match_direct_wires_and_slices() {
        // Arbitrary extension-field coordinates, including partial IV
        // selectors. No Boolean-row identities are assumed here.
        let q: Vec<_> = (1..=FOLDED as u64)
            .map(|i| F::new(i * i, i.rotate_left(37), i * 17 + 3))
            .collect();
        let memory: Vec<_> = (1..=4).map(|i| F::new(i, i + 9, i * i)).collect();
        let mut limbs = [F::ZERO; 3];
        for (i, &bit) in q[..1152].iter().enumerate() {
            limbs[i / 64 % 2] += basis(&memory, i / 128) * F::new(1 << (i % 64), 0, 0) * bit;
        }
        assert_eq!(limbs, crate::reduction::limbs(&q, &memory));
        let reduction = Reduction::new(F::new(11, 17, 19), vec![]);
        for active in [F::ZERO, F::ONE, F::new(7, 8, 9)] {
            let mut gates = vec![Triple::default(); 1 << GATE_LOG];
            wires(&q, active, &mut gates[..TRIPLES]);
            let mut claim = F::ZERO;
            for (g, &w) in gates.iter_mut().zip(reduction.weights()) {
                claim += w * (g.x * g.y + g.z);
                g.x *= w;
                g.z *= w;
            }
            let (t, last) = layer::<1>(gates, GATE_LOG, claim);
            let Triple { x, y, z } = last[0];
            for b in [F::ZERO, F::ONE, F::new(23, 29, 31)] {
                let (c, iv) = wiring(&reduction, &t, &memory, b, false);
                assert!(c[FOLDED..].iter().all(|&a| a == F::ZERO));
                let value = active * iv + x + b * (y + b * (z + b * (limbs[0] + b * limbs[1])));
                assert_eq!(value, c.iter().zip(&q).map(|(&a, &v)| a * v).sum());
                let words = c
                    .iter()
                    .enumerate()
                    .map(|(i, &x)| Triple {
                        x,
                        y: q.get(i).copied().unwrap_or_default(),
                        z: F::ZERO,
                    })
                    .collect();
                let (p, last) = layer::<LANES>(words, WORD_LOG, value);
                let check = c
                    .as_chunks::<LANES>()
                    .0
                    .iter()
                    .enumerate()
                    .map(|(i, row)| {
                        basis(&p, i) * row.iter().zip(&last).map(|(&a, v)| a * v.y).sum::<F>()
                    })
                    .sum::<F>();
                assert_eq!(check, last.iter().map(|v| v.x * v.y).sum());
            }
        }
    }
}
