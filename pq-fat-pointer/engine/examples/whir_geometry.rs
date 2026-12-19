//! Measure the flat prover's largest WHIR geometry. An optional second
//! output enables an independent synthetic BLAKE3 reduction while the
//! commitment is live. Neither mode produces signatures or a quorum proof.
use anyhow::{Result, bail, ensure};
use fiat_shamir_prover::ProverState;
use lean_vm_core::{cpu::StackShape, pcs};
use native_blake3::engine;
use primitives::{
    field::{F64, F192},
    multilinear::{eq_table_serial, mle_eval_par},
};
use rayon::prelude::*;
use std::{env, fs, time::Instant};
use verifier::{Digest, E, Transcript};

#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;

const SHAPE: StackShape = StackShape {
    mu: 27,
    n_lanes: 54,
};
const LOW: usize = 22;
const GROUPS: usize = 9;
const SLICE_LOG: usize = 13;
const ACTIVE: usize = 574_464;
const BLOCK_LOG: usize = LOW - 6;
const SEED: Digest = Digest([0; 32]);

fn domain() -> Digest {
    Digest(keccak256::hash(b"Crosslink synthetic WHIR geometry v1"))
}

fn message(with_trace: bool) -> Vec<F64> {
    let mut msg: Vec<_> = vec![0u64; SHAPE.committed_len()]
        .into_iter()
        .map(F64)
        .collect();
    if with_trace {
        let strips = primitives::cast_slice_mut::<_, [u64; 64]>(&mut msg);
        let stride = GROUPS << BLOCK_LOG;
        let (a, bc) = strips.split_at_mut(stride);
        let (b, c) = bc.split_at_mut(stride);
        a.par_iter_mut()
            .zip(b)
            .zip(c)
            .take(ACTIVE)
            .enumerate()
            .for_each(|(i, ((a, b), c))| {
                let mut state = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let mut call = [0u32; 36];
                for word in &mut call[..24] {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    *word = state as u32;
                }
                call[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
                let digest = native_blake3::compress(call[..28].try_into().unwrap());
                call[28..].copy_from_slice(&digest);
                let row = engine::try_witness(&call).unwrap();
                a.copy_from_slice(&row[..64]);
                b.copy_from_slice(&row[64..128]);
                c.copy_from_slice(&row[128..192]);
            });
        return msg;
    }
    msg.par_chunks_mut(1 << 15)
        .enumerate()
        .for_each(|(i, chunk)| {
            let mut s = ((i as u64) + 1) * 0xb687799d;
            for x in chunk {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                *x = F64(s);
            }
        });
    msg
}

// Check the final gate equation, including the zero-padded IV selector.
// Retain the messages and row evaluations for byte-level comparisons.
fn reduce_trace(msg: &[F64]) -> Result<Vec<u8>> {
    let mut ps = ProverState::from_label(b"Crosslink synthetic BLAKE3 memory check");
    let (r, rows) = engine::reduce_blocks_and_fold(
        primitives::cast_slice(msg),
        ACTIVE,
        BLOCK_LOG,
        |coefficients| {
            ps.add_scalars(coefficients);
            ps.sample()
        },
    )?;
    let iv = eq_table_serial(&r.point)[..ACTIVE].iter().copied().sum();
    let mut gates = vec![engine::Triple::default(); engine::TRIPLES];
    engine::wires(&rows.folded, iv, &mut gates);
    let claim: F192 = gates
        .iter()
        .zip(r.weights())
        .map(|(g, &w)| w * (g.x * g.y + g.z))
        .sum();
    ensure!(
        claim == r.claim() && rows.blocks.len() == GROUPS,
        "bad compression reduction"
    );
    for row in rows.blocks {
        ps.add_scalars(&row);
    }
    ps.add_scalars(&rows.folded);
    Ok(ps.into_proof())
}

// Independently reconstruct the ten point claims (including OOD) and
// the ring-switched bit claim, then check the entire WHIR transcript.
fn verify(bytes: &[u8]) -> Result<()> {
    let mut t = Transcript::new(bytes, domain(), SEED, true);
    let low = t.samples(LOW);
    let mut suffix = t.samples(SLICE_LOG);
    suffix.resize(SHAPE.mu, E::ZERO);
    let root = t.next_digest()?;
    let z = t.samples(SHAPE.mu);
    let ood = t.next_scalar()?;
    let bits = t.next_scalars(64)?;
    let mut values = t.next_scalars(GROUPS)?;
    values.push(ood);
    let mut points: Vec<_> = (0..GROUPS)
        .map(|i| {
            let mut p = low.clone();
            p.extend((0..SHAPE.mu - LOW).map(|j| E::new(((i >> j) & 1) as u64, 0, 0)));
            p
        })
        .collect();
    points.push(z);
    let (target, weight) = verifier::ring_switch(suffix, &bits, &mut t);
    let a = t.sample();
    let combine = |v: &[E]| v.iter().rev().fold(E::ZERO, |s, &x| a * (s + x));
    let basis = |x: &[E]| {
        let evaluations: Vec<_> = points.iter().map(|p| verifier::eq_eval(p, x)).collect();
        weight(x) + combine(&evaluations)
    };
    verifier::verify_whir(
        &mut t,
        SHAPE.mu,
        SHAPE.n_lanes,
        1,
        target + combine(&values),
        root,
        &basis,
    )?;
    t.finish()?;
    Ok(())
}

fn run(i: usize, with_trace: bool) -> Result<(Vec<u8>, Vec<u8>)> {
    let msg = message(with_trace);
    let mut ps = ProverState::new(domain().words(), SEED.words());
    let low = ps.sample_vec(LOW);
    let claims: Vec<_> = (0..GROUPS)
        .map(|index| {
            let offset = index << LOW;
            pcs::StackClaim::Point {
                offset,
                low_point: low.clone(),
                value: mle_eval_par(&msg[offset..][..1 << LOW], &low),
            }
        })
        .collect();
    // The real circuit supplies the 64 slices. Fix the high coordinates
    // to zero so we can compute valid slices from just the first 8192 words.
    let mut suffix_point = ps.sample_vec(SLICE_LOG);
    let mut bits = [F192::ZERO; 64];
    for (word, w) in msg.iter().zip(eq_table_serial(&suffix_point)) {
        let mut x = word.0;
        while x != 0 {
            bits[x.trailing_zeros() as usize] += w;
            x &= x - 1;
        }
    }
    suffix_point.resize(SHAPE.mu, F192::ZERO);
    let ring = pcs::RingSwitchOpen {
        offset: 0,
        claims: vec![pcs::RingSwitchClaim {
            suffix_point,
            s_hat_v: Some(bits.to_vec()),
        }],
    };
    let start = Instant::now();
    let committed = pcs::commit(&mut ps, &msg, SHAPE, 1);
    let commit = start.elapsed();
    let (trace, trace_time) = if with_trace {
        let trace = reduce_trace(&msg)?;
        (trace, start.elapsed() - commit)
    } else {
        (Vec::new(), std::time::Duration::ZERO)
    };
    ps.add_scalars(&bits);
    ps.add_scalars(
        &claims
            .iter()
            .map(pcs::StackClaim::value)
            .collect::<Vec<_>>(),
    );
    pcs::open(&mut ps, committed, msg, &claims, &ring);
    let bytes = ps.into_proof();
    let total = start.elapsed();
    let check = Instant::now();
    verify(&bytes)?;
    print!(
        "{i},{},{},{},{},{}",
        commit.as_micros(),
        (total - commit - trace_time).as_micros(),
        total.as_micros(),
        check.elapsed().as_micros(),
        bytes.len()
    );
    if with_trace {
        print!(",{}", trace_time.as_micros());
    }
    println!();
    Ok((bytes, trace))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (count, path, trace) = match args.as_slice() {
        [count, path] => (count, path, None),
        [count, path, extra] if path != extra => (count, path, Some(extra)),
        _ => bail!("use whir_geometry REPETITIONS OUTPUT [TRACE_OUTPUT]"),
    };
    let count: usize = count.parse()?;
    ensure!(count > 0, "expected a positive repetition count");
    let with_trace = trace.is_some();
    let extra = if with_trace { ",trace_us" } else { "" };
    println!("iteration,commit_us,open_us,total_us,verify_us,bytes{extra}");
    let reference = run(1, with_trace)?;
    for i in 2..=count {
        ensure!(
            run(i, with_trace)? == reference,
            "transcript changed on iteration {i}"
        );
    }
    fs::write(path, reference.0)?;
    if let Some(extra) = trace {
        fs::write(extra, reference.1)?;
    }
    Ok(())
}
