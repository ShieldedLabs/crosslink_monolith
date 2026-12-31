//! Experimental proof of a batch of public BLAKE3 compression calls.
//! The public statement contains all 36 words of each call, including the
//! eight output words. Callers supply the padded blocks and domain flags.
#![forbid(unsafe_code)]

mod circuit;
pub mod engine;
mod pcs;
mod recursive;
mod sumcheck;
mod wiring;

use anyhow::{Result, ensure};
use fiat_shamir_prover::{FiatShamirState, merkle::hash_to_scalars};
use primitives::field::F192 as F;
use primitives::multilinear::eq_table_serial;
use rayon::prelude::*;
use sumcheck::Reduction;

pub use circuit::compress;
pub use recursive::{batch_witness, recursive_witness, wired_witness};
pub use wiring::{CELLS, Wire, Wires, check as check_wires};
pub type Call = [u32; 36];
const CALL_LOG: usize = 10;
pub const CALLS: usize = 1 << CALL_LOG;
const ROW_LOG: usize = 14;
const WORDS: usize = (1 << ROW_LOG) / 64;
const IO_BITS: usize = 36 * 32;
const CARRY_BITS: usize = 336 * 32;
const USED_BITS: usize = IO_BITS + CARRY_BITS;
const PREFIX_BYTES: usize = 32 + 24 * (3 * CALL_LOG + CARRY_BITS);

fn transcript(calls: &[Call], root: &[u8; 32]) -> FiatShamirState {
    let mut input = Vec::with_capacity(8 + calls.len() * 144);
    input.extend((calls.len() as u64).to_le_bytes());
    for &word in calls.as_flattened() {
        input.extend(word.to_le_bytes());
    }
    let mut fs = FiatShamirState::from_label(b"Crosslink BLAKE3 calls/1024 v1");
    for word in hash_to_scalars(&keccak256::hash(&input))
        .into_iter()
        .chain(hash_to_scalars(root))
    {
        fs.observe(word);
    }
    fs
}

// Every padding row equals the final active row. Fold its suffix of
// equality weights once, before touching the much larger witness.
fn row_weights(point: &[F], active: usize) -> Vec<F> {
    let mut weights = eq_table_serial(point);
    weights[active - 1] = weights[active - 1..].iter().copied().sum();
    weights.truncate(active);
    weights
}

// Accumulate eq-weighted columns over the Boolean call axis. Each set bit
// selects one extension-field weight. Rows are packed little-endian.
fn fold_words(out: &mut [F], row: &[u64], factor: F) {
    for (column, &word) in out.as_chunks_mut::<64>().0.iter_mut().zip(row) {
        let mut bits = word;
        while bits != 0 {
            column[bits.trailing_zeros() as usize] += factor;
            bits &= bits - 1;
        }
    }
}

fn fold_public(calls: &[Call], point: &[F]) -> Vec<F> {
    let mut values = vec![F::ZERO; USED_BITS];
    for (row, w) in calls.iter().zip(row_weights(point, calls.len())) {
        let packed: [u64; 18] =
            core::array::from_fn(|j| u64::from(row[j * 2]) | u64::from(row[j * 2 + 1]) << 32);
        fold_words(&mut values[..IO_BITS], &packed, w);
    }
    values
}

struct Opening {
    seed: [u8; 32],
    point: Vec<F>,
    value: F,
}

fn reduce(mut fs: FiatShamirState, reduction: Reduction, folded: &[F]) -> Result<Opening> {
    reduction.finish(folded)?;
    // Public evaluations are a deterministic function of the bound statement
    // and the sumcheck challenges. Only the folded carry columns are sent.
    for &v in &folded[IO_BITS..] {
        fs.observe(v);
    }
    let mut point = fs.sample_vec(ROW_LOG);
    let value = eq_table_serial(&point)
        .into_iter()
        .zip(folded)
        .map(|(w, &x)| w * x)
        .sum();
    // The unused tail of the 2^14-bit witness row evaluates as zero.
    point.extend(reduction.point);
    let mut seed = [0u8; 32];
    for dst in seed.as_chunks_mut::<16>().0 {
        let x = fs.sample();
        dst[..8].copy_from_slice(&x.c0.to_le_bytes());
        dst[8..].copy_from_slice(&x.c1.to_le_bytes());
    }
    Ok(Opening { seed, point, value })
}

fn read_scalar(bytes: &[u8]) -> F {
    let limb = |i| u64::from_le_bytes(bytes[i..][..8].try_into().unwrap());
    F::new(limb(0), limb(8), limb(16))
}

fn build_rows(calls: &[Call], call_log: usize) -> Result<Vec<[u64; WORDS]>> {
    let capacity = 1 << call_log;
    // Padding repeats a complete checked row, including all carry columns.
    ensure!(
        (1..=capacity).contains(&calls.len()),
        "batch length out of range"
    );
    let mut rows = calls
        .par_iter()
        .enumerate()
        .map(|(i, call)| {
            circuit::try_witness(call)
                .ok_or_else(|| anyhow::anyhow!("incorrect BLAKE3 output at call {i}"))
        })
        .collect::<Result<Vec<_>>>()?;
    if rows.len() < capacity {
        rows.resize(capacity, rows[rows.len() - 1]);
    }
    Ok(rows)
}

fn fold_rows(rows: &[[u64; WORDS]], point: &[F]) -> Vec<F> {
    let mut folded = vec![F::ZERO; USED_BITS];
    let weights = row_weights(point, rows.len());
    // Each task keeps 256 field accumulators in L1. The last stripe
    // contains only 128 columns, still a whole number of packed words.
    folded
        .par_chunks_mut(256)
        .enumerate()
        .for_each(|(stripe, part)| {
            for (row, &w) in rows.iter().zip(&weights) {
                fold_words(part, &row[4 * stripe..], w);
            }
        });
    folded
}

/// Prove 1..=1024 public calls. Repeating the last call fills an incomplete batch.
pub fn prove(calls: &[Call]) -> Result<Vec<u8>> {
    let rows = build_rows(calls, CALL_LOG)?;
    let commitment = pcs::commit(rows.as_flattened());
    let mut fs = transcript(calls, &commitment.root);
    let (reduction, rounds) = sumcheck::prove(
        |coeff| {
            for &c in coeff {
                fs.observe(c);
            }
            fs.sample()
        },
        &rows,
        calls.len(),
    )?;
    let folded = fold_rows(&rows[..calls.len()], &reduction.point);
    let Opening { seed, point, value } = reduce(fs, reduction, &folded)?;
    let mut proof = Vec::with_capacity(PREFIX_BYTES + 200 * 1024);
    proof.extend(commitment.root);
    for v in rounds.iter().chain(&folded[IO_BITS..]) {
        for x in v.to_limbs() {
            proof.extend(x.to_le_bytes());
        }
    }
    proof.extend(pcs::open(commitment, seed, &point, value)?);
    Ok(proof)
}

/// Verify an opening against independently supplied calls, in the exact order proved.
pub fn verify(calls: &[Call], proof: &[u8]) -> Result<()> {
    ensure!(
        (1..=CALLS).contains(&calls.len()),
        "batch length out of range"
    );
    let (prefix, pcs_proof) = proof
        .split_at_checked(PREFIX_BYTES)
        .ok_or_else(|| anyhow::anyhow!("short proof"))?;
    let root = prefix[..32].try_into().unwrap();
    let mut fields = prefix[32..]
        .as_chunks::<24>()
        .0
        .iter()
        .map(|chunk| read_scalar(chunk));
    let mut fs = transcript(calls, &root);
    let mut reduction = Reduction::new(fs.sample(), fs.sample_vec(CALL_LOG));
    for _ in 0..CALL_LOG {
        let coeff = core::array::from_fn(|_| fields.next().unwrap());
        for c in coeff {
            fs.observe(c);
        }
        reduction.round(coeff, fs.sample())?;
    }
    let mut folded = fold_public(calls, &reduction.point);
    for (x, v) in folded[IO_BITS..].iter_mut().zip(fields) {
        *x = v;
    }
    let Opening { seed, point, value } = reduce(fs, reduction, &folded)?;
    pcs::verify(root, seed, &point, value, pcs_proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_reject_changes() {
        let mut calls: Vec<Call> = (0..CALLS)
            .map(|i| {
                let mut row: Call =
                    core::array::from_fn(|j| ((i * 137 + j) as u32).wrapping_mul(0xc7ce_0159));
                row[26] = 64;
                row[27] = 27;
                let output = compress(row[..28].try_into().unwrap());
                row[28..].copy_from_slice(&output);
                row
            })
            .collect();
        let mut proof = prove(&calls).unwrap();
        verify(&calls, &proof).unwrap();
        assert!(verify(&calls[1..], &proof).is_err());
        calls.swap(0, 1);
        assert!(verify(&calls, &proof).is_err());
        calls.swap(0, 1);
        for index in 0..36 {
            calls[27][index] ^= 4;
            assert!(
                verify(&calls, &proof).is_err(),
                "accepted changed word {index}"
            );
            assert!(
                prove(&calls).is_err(),
                "proved invalid call at word {index}"
            );
            calls[27][index] ^= 4;
        }
        // A different but internally consistent compression must also fail.
        let original = calls[27];
        calls[27][24] ^= 1;
        let output = compress(calls[27][..28].try_into().unwrap());
        calls[27][28..].copy_from_slice(&output);
        assert!(verify(&calls, &proof).is_err());
        calls[27] = original;
        assert!(verify(&calls, &proof[..PREFIX_BYTES - 1]).is_err());
        for byte in [0, 32, 32 + 24 * 3 * CALL_LOG, PREFIX_BYTES, proof.len() - 1] {
            proof[byte] ^= 1;
            assert!(
                verify(&calls, &proof).is_err(),
                "accepted corrupted byte {byte}"
            );
            proof[byte] ^= 1;
        }
        assert!(verify(&calls, &proof[..proof.len() - 1]).is_err());
        proof.push(0);
        assert!(verify(&calls, &proof).is_err());
        let short = prove(&calls[..561]).unwrap();
        verify(&calls[..561], &short).unwrap();
        assert!(verify(&calls[..560], &short).is_err());
        assert!(prove(&[]).is_err());
        assert!(verify(&[], &short).is_err());
        calls.push(calls[0]);
        assert!(prove(&calls).is_err());
        assert!(verify(&calls, &proof).is_err());
    }
}
