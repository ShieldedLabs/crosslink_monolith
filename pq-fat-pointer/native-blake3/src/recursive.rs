//! One continuous leanVM transcript for the recursive compression verifier.
//! The caller's guest must bind the digest and the folded I/O to the same calls.

use crate::{
    CALL_LOG, Call, F, IO_BITS, ROW_LOG, Reduction, USED_BITS, build_rows, fold_public, fold_rows,
    pcs, sumcheck,
};
use anyhow::{Result, ensure};
use fiat_shamir_prover::ProverState;
use packed_verifier::{Digest, E, Transcript};
use primitives::multilinear::eq_table_serial;
use verifier::{K, MerklePath};

const IV: [u64; 4] = [0x33424c43, 1, 0, 0];
const RECURSIVE_CALLS: usize = 565;
const LOG_WORDS: usize = CALL_LOG + ROW_LOG - 6;

fn field(x: E) -> F {
    F::new(x.c0, x.c1, x.c2)
}

fn opening_value(row_point: &[F], folded: &[F]) -> F {
    // The final 4,480 bits of each row are zero.
    eq_table_serial(row_point)
        .into_iter()
        .zip(folded)
        .map(|(w, &x)| w * x)
        .sum()
}

fn fused_proof(calls: &[Call], digest: Digest) -> Result<Vec<u8>> {
    ensure!(
        calls.len() == RECURSIVE_CALLS,
        "expected exactly 565 recursive calls"
    );
    let rows = build_rows(calls)?;
    let mut commitment =
        pcs::commit_with(rows.as_flattened(), ProverState::new(IV, digest.words()));
    let t = &mut commitment.transcript;
    let (reduction, _) = sumcheck::prove(
        |coeff| {
            t.add_scalars(coeff);
            t.sample()
        },
        &rows,
    )?;
    let folded = fold_rows(&rows, &reduction.point);
    reduction.finish(&folded)?;
    t.add_scalars(&folded);
    let mut point = t.sample_vec(ROW_LOG);
    let value = opening_value(&point, &folded);
    point.extend(reduction.point);
    pcs::open_bound(commitment, &point, value)
}

fn replay(calls: &[Call], digest: Digest, proof: &[u8]) -> Result<packed_verifier::Read> {
    let mut iv = [0; 32];
    for (bytes, word) in iv.as_chunks_mut::<8>().0.iter_mut().zip(IV) {
        *bytes = word.to_le_bytes();
    }
    let mut t = Transcript::new(proof, Digest(iv), digest, true);
    let root = t.next_digest()?;
    let z = t.samples(LOG_WORDS);
    let ood = t.next_scalar()?;
    let mut reduction = Reduction::new(
        field(t.sample()),
        core::array::from_fn(|_| field(t.sample())),
    );
    for _ in 0..CALL_LOG {
        let coeff = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(field);
        reduction.round(coeff, field(t.sample()))?;
    }
    let folded = t
        .next_scalars(USED_BITS)?
        .into_iter()
        .map(field)
        .collect::<Vec<_>>();
    let expected = fold_public(calls, &reduction.point);
    ensure!(
        folded[..IO_BITS] == expected[..IO_BITS],
        "incorrect folded calls"
    );
    reduction.finish(&folded)?;
    let mut point = t.samples(ROW_LOG);
    let coords = point.iter().copied().map(field).collect::<Vec<_>>();
    let value = opening_value(&coords, &folded);
    point.extend(reduction.point.into_iter().map(pcs::scalar));
    Ok(packed_verifier::verify_tail(
        t,
        root,
        &z,
        ood,
        &point,
        pcs::scalar(value),
    )?)
}

/// Build and verify the recursive guest's advice for exactly 565 calls,
/// repeating call 564 to fill 1,024 rows. The caller supplies the external
/// digest binding these calls. The guest must enforce that binding.
pub fn recursive_witness(
    calls: &[Call],
    digest: [u8; 32],
) -> Result<(Vec<F>, Vec<Vec<MerklePath>>)> {
    let digest = Digest(digest);
    let proof = fused_proof(calls, digest)?;
    let read = replay(calls, digest, &proof)?;
    let scalars = read.scalars.into_iter().map(field).collect();
    let openings = read
        .openings
        .into_iter()
        .map(|level| {
            level
                .into_iter()
                .map(|path| MerklePath {
                    leaf_index: path.leaf_index,
                    leaf: path.leaf.into_iter().map(|k| K(k.0)).collect(),
                    siblings: path.siblings,
                })
                .collect()
        })
        .collect();
    Ok((scalars, openings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress;

    #[test]
    fn checked_guest_advice() -> Result<()> {
        let mut calls: Vec<Call> = (0..RECURSIVE_CALLS)
            .map(|i| {
                let mut row: Call =
                    core::array::from_fn(|j| (i as u32 * 36 + j as u32).wrapping_mul(0x89513221));
                row[26] = 64;
                row[27] = 27;
                let answer = compress(row[..28].try_into().unwrap());
                row[28..].copy_from_slice(&answer);
                row
            })
            .collect();
        let digest = Digest([13; 32]);
        let (scalars, paths) = recursive_witness(&calls, digest.0)?;
        assert_eq!(
            paths.iter().map(Vec::len).collect::<Vec<_>>(),
            [223, 56, 32]
        );
        assert_eq!(scalars.len(), 12_062);
        assert!(recursive_witness(&calls[1..], digest.0).is_err());
        let mut proof = fused_proof(&calls, digest)?;
        assert!(replay(&calls, Digest([14; 32]), &proof).is_err());
        calls.swap(1, 2);
        assert!(replay(&calls, digest, &proof).is_err());
        calls.swap(1, 2);
        for i in [
            0,
            32,
            56,
            56 + 30 * 24,
            56 + (30 + USED_BITS) * 24,
            proof.len() - 1,
        ] {
            proof[i] ^= 1;
            assert!(replay(&calls, digest, &proof).is_err());
            proof[i] ^= 1;
        }
        calls[0][35] ^= 1;
        assert!(recursive_witness(&calls, digest.0).is_err());
        Ok(())
    }
}
