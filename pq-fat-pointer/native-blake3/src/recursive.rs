//! One continuous leanVM transcript for the recursive compression verifier.
//! The caller's guest must bind the digest and the folded I/O to the same calls.

use crate::{
    CALL_LOG, Call, F, IO_BITS, ROW_LOG, Reduction, USED_BITS, build_rows, fold_public, fold_rows,
    pcs, sumcheck,
    wiring::{self, CELLS, SENT, Wires},
};
use anyhow::{Result, ensure};
use fiat_shamir_prover::ProverState;
use packed_verifier::{Digest, E, Transcript};
use primitives::multilinear::eq_table_serial;
use rayon::prelude::*;
use verifier::{K, MerklePath};

const RECURSIVE_CALLS: usize = 565;
const CALLS_PER_SEAT: usize = 563;

#[derive(Clone, Copy)]
enum Protocol<'a> {
    Single,
    Batch,
    /// The calls of a circuit, whose cells a second sumcheck holds to its wires.
    Wired(&'a [Wires]),
}

impl Protocol<'_> {
    fn parameters(self, count: usize) -> Result<(usize, [u64; 4])> {
        match self {
            Self::Single => {
                ensure!(
                    count == RECURSIVE_CALLS,
                    "expected exactly 565 recursive calls"
                );
                Ok((CALL_LOG, [0x33424c43, 1, 0, 0]))
            }
            Self::Batch => {
                let seats = count / CALLS_PER_SEAT;
                ensure!(
                    matches!(seats, 1 | 2 | 4 | 8)
                        && (count == seats * CALLS_PER_SEAT
                            || count == seats * (CALLS_PER_SEAT + 1)),
                    "expected 563 or 564 calls for each of 1, 2, 4 or 8 seats"
                );
                let call_log = CALL_LOG + seats.ilog2() as usize;
                Ok((call_log, [0x33424c43, 2, call_log as u64, 0]))
            }
            Self::Wired(_) => {
                ensure!(
                    count.is_power_of_two() && (1 << 10..=1 << 20).contains(&count),
                    "a circuit fills a power of two rows, 1,024 or more"
                );
                let call_log = count.ilog2() as usize;
                Ok((call_log, [0x33424c43, 3, call_log as u64, 0]))
            }
        }
    }
}

// Serialize in field order, low limb first. Each independently hashed
// chunk contains exactly 64 fields. The root hashes all 186 digests.
fn folded_digest(folded: &[F]) -> [u8; 32] {
    const CHUNK: usize = 64;
    const _: () = assert!(USED_BITS == 186 * CHUNK);
    assert_eq!(folded.len(), USED_BITS);
    let hashes: Vec<[u8; 32]> = folded
        .par_chunks_exact(CHUNK)
        .map(|part| {
            let mut bytes = [0u8; CHUNK * 24];
            for (dst, x) in bytes
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .zip(part.iter().flat_map(|x| x.to_limbs()))
            {
                *dst = x.to_le_bytes();
            }
            keccak256::hash(&bytes)
        })
        .collect();
    keccak256::hash(hashes.as_flattened())
}

struct Proof {
    bytes: Vec<u8>,
    // For the batch protocol the transcript carries just a digest,
    // and the recursive guest gets the full preimage as advice.
    preimage: Vec<F>,
}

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

fn fused_proof(protocol: Protocol, calls: &[Call], digest: Digest) -> Result<Proof> {
    let (call_log, iv) = protocol.parameters(calls.len())?;
    let rows = build_rows(calls, call_log)?;
    let mut commitment =
        pcs::commit_with(rows.as_flattened(), ProverState::new(iv, digest.words()));
    let t = &mut commitment.transcript;
    let (reduction, _) = sumcheck::prove(
        |coeff| {
            t.add_scalars(coeff);
            t.sample()
        },
        &rows,
        calls.len(),
    )?;
    let folded = fold_rows(&rows[..calls.len()], &reduction.point);
    reduction.finish(&folded)?;
    match protocol {
        Protocol::Single => t.add_scalars(&folded),
        Protocol::Batch | Protocol::Wired(_) => t.add_root(&folded_digest(&folded)),
    }
    let mut point = t.sample_vec(ROW_LOG);
    let value = opening_value(&point, &folded);
    point.extend(reduction.point);
    let mut extra = None;
    if let Protocol::Wired(wires) = protocol {
        let at = t.sample_vec(call_log);
        let columns: [F; CELLS] = std::array::from_fn(|_| t.sample());
        let (end, sent) = wiring::prove(&rows, wires, &at, &columns, |message| {
            t.add_scalars(&message);
            t.sample()
        });
        t.add_scalars(&sent);
        let select = t.sample_vec(SENT.ilog2() as usize);
        extra = Some(wiring::claim(&end, &sent, &select));
    }
    Ok(Proof {
        bytes: pcs::open_bound(commitment, &point, value, extra)?,
        preimage: if matches!(protocol, Protocol::Single) {
            Vec::new()
        } else {
            folded
        },
    })
}

fn replay(
    protocol: Protocol,
    calls: &[Call],
    digest: Digest,
    proof: &Proof,
) -> Result<packed_verifier::Read> {
    let (call_log, words) = protocol.parameters(calls.len())?;
    let mut iv = [0; 32];
    for (bytes, word) in iv.as_chunks_mut::<8>().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    let mut t = Transcript::new(&proof.bytes, Digest(iv), digest, true);
    let root = t.next_digest()?;
    let z = t.samples(call_log + ROW_LOG - 6);
    let ood = t.next_scalar()?;
    let mut reduction = Reduction::new(
        field(t.sample()),
        (0..call_log).map(|_| field(t.sample())).collect(),
    );
    for _ in 0..call_log {
        let coeff = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(field);
        reduction.round(coeff, field(t.sample()))?;
    }
    let offset = t.scalars_read();
    let inline;
    let folded: &[F] = match protocol {
        Protocol::Single => {
            inline = t
                .next_scalars(USED_BITS)?
                .into_iter()
                .map(field)
                .collect::<Vec<_>>();
            &inline
        }
        Protocol::Batch | Protocol::Wired(_) => {
            ensure!(
                proof.preimage.len() == USED_BITS,
                "wrong folded field count"
            );
            ensure!(
                t.next_digest()?.0 == folded_digest(&proof.preimage),
                "incorrect folded digest"
            );
            &proof.preimage
        }
    };
    if !matches!(protocol, Protocol::Wired(_)) {
        let expected = fold_public(calls, &reduction.point);
        ensure!(
            folded[..IO_BITS] == expected[..IO_BITS],
            "incorrect folded calls"
        );
    }
    reduction.finish(folded)?;
    let mut point = t.samples(ROW_LOG);
    let coords = point.iter().copied().map(field).collect::<Vec<_>>();
    let value = opening_value(&coords, folded);
    point.extend(reduction.point.into_iter().map(pcs::scalar));
    let mut extra = None;
    if let Protocol::Wired(_) = protocol {
        // The guest alone evaluates the wires, so the rounds go unchecked here.
        t.samples(call_log + CELLS);
        let mut end = Vec::with_capacity(call_log);
        for _ in 0..call_log {
            t.next_scalars(2)?;
            end.push(field(t.sample()));
        }
        let sent: Vec<F> = t.next_scalars(SENT)?.into_iter().map(field).collect();
        let select: Vec<F> = t
            .samples(SENT.ilog2() as usize)
            .into_iter()
            .map(field)
            .collect();
        let (point, value) = wiring::claim(&end, &sent, &select);
        let point: Vec<E> = point.into_iter().map(pcs::scalar).collect();
        extra = Some((point, pcs::scalar(value)));
    }
    let extra = extra.as_ref().map(|(point, value)| (&point[..], *value));
    let value = pcs::scalar(value);
    let mut read = packed_verifier::verify_tail(t, root, &z, ood, &point, value, extra)?;
    if !matches!(protocol, Protocol::Single) {
        // Remove both root halves and give the guest their preimage instead.
        read.scalars
            .splice(offset..offset + 2, folded.iter().copied().map(pcs::scalar));
    }
    Ok(read)
}

/// Build and verify the recursive guest's advice for exactly 565 calls,
/// repeating call 564 to fill 1,024 rows. The caller supplies the external
/// digest binding these calls. The guest must enforce that binding.
pub fn recursive_witness(
    calls: &[Call],
    digest: [u8; 32],
) -> Result<(Vec<F>, Vec<Vec<MerklePath>>)> {
    witness(Protocol::Single, calls, digest)
}

/// Build checked guest advice for 1, 2, 4 or 8 seats, 561 signature slots each, then two
/// roster slots each for 56-byte roster rows or three for 88-byte ones.
/// The guest binds all calls to the external digest and hashes the 11,904
/// folded fields in 186 consecutive groups of 64 before sampling the bit point.
pub fn batch_witness(calls: &[Call], digest: [u8; 32]) -> Result<(Vec<F>, Vec<Vec<MerklePath>>)> {
    witness(Protocol::Batch, calls, digest)
}

/// Build the guest's advice for a circuit of calls. The opening and the calls' hashing are checked.
/// The guest computes the public cells itself and compares them, so a wrong one shows up only there.
pub fn wired_witness(
    calls: &[Call],
    wires: &[Wires],
    digest: [u8; 32],
) -> Result<(Vec<F>, Vec<Vec<MerklePath>>)> {
    wiring::check(calls, wires)?;
    witness(Protocol::Wired(wires), calls, digest)
}

fn witness(
    protocol: Protocol,
    calls: &[Call],
    digest: [u8; 32],
) -> Result<(Vec<F>, Vec<Vec<MerklePath>>)> {
    let digest = Digest(digest);
    let proof = fused_proof(protocol, calls, digest)?;
    let read = replay(protocol, calls, digest, &proof)?;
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

    fn example(count: usize) -> Vec<Call> {
        (0..count)
            .map(|i| {
                let mut row: Call =
                    core::array::from_fn(|j| (i as u32 * 36 + j as u32).wrapping_mul(0x89513221));
                row[26] = 64;
                row[27] = 27;
                let answer = compress(row[..28].try_into().unwrap());
                row[28..].copy_from_slice(&answer);
                row
            })
            .collect()
    }

    #[test]
    fn checked_guest_advice() -> Result<()> {
        let mut calls = example(RECURSIVE_CALLS);
        let digest = Digest([13; 32]);
        let (scalars, paths) = recursive_witness(&calls, digest.0)?;
        assert_eq!(
            paths.iter().map(Vec::len).collect::<Vec<_>>(),
            [223, 56, 32]
        );
        assert_eq!(scalars.len(), 12_062);
        assert!(recursive_witness(&calls[1..], digest.0).is_err());
        let mut proof = fused_proof(Protocol::Single, &calls, digest)?;
        assert!(replay(Protocol::Single, &calls, Digest([14; 32]), &proof).is_err());
        calls.swap(1, 2);
        assert!(replay(Protocol::Single, &calls, digest, &proof).is_err());
        calls.swap(1, 2);
        for i in [
            0,
            32,
            56,
            56 + 30 * 24,
            56 + (30 + USED_BITS) * 24,
            proof.bytes.len() - 1,
        ] {
            proof.bytes[i] ^= 1;
            assert!(replay(Protocol::Single, &calls, digest, &proof).is_err());
            proof.bytes[i] ^= 1;
        }
        calls[0][35] ^= 1;
        assert!(recursive_witness(&calls, digest.0).is_err());
        Ok(())
    }

    #[test]
    fn checked_batch_advice() -> Result<()> {
        let calls = example(8 * CALLS_PER_SEAT);
        for k in 0..=3 {
            let n = CALLS_PER_SEAT << k;
            let (scalars, paths) = batch_witness(&calls[..n], [13; 32])?;
            assert_eq!(scalars.len(), [12_062, 12_083, 12_064, 12_073][k]);
            let call_log = CALL_LOG + k;
            let params = verifier::derive_config(call_log + ROW_LOG - 6, 1)?;
            assert_eq!(
                paths.iter().map(Vec::len).collect::<Vec<_>>(),
                params.queries
            );
            // Replay the guest's scalar stream through the 64 bit slices.
            // This independently checks the offset and two-level encoding.
            let mut t = fiat_shamir_prover::FiatShamirState::new(
                [0x33424c43, 2, call_log as u64, 0],
                Digest([13; 32]).words(),
            );
            t.observe(scalars[0]);
            t.observe(scalars[1]);
            t.sample_vec(call_log + ROW_LOG - 6);
            t.observe(scalars[2]);
            t.sample_vec(call_log + 1);
            let start = 3 + 3 * call_log;
            let mut point = Vec::new();
            for round in scalars[3..start].as_chunks::<3>().0 {
                for &x in round {
                    t.observe(x);
                }
                point.push(t.sample());
            }
            let mut padded = calls[..n].to_vec();
            padded.resize(1 << call_log, calls[n - 1]);
            let public = fold_public(&padded, &point);
            let folded = &scalars[start..start + USED_BITS];
            assert_eq!(&folded[..IO_BITS], &public[..IO_BITS]);

            let leaves: Vec<u8> = folded
                .as_chunks::<64>()
                .0
                .iter()
                .flat_map(|chunk| {
                    let bytes: Vec<u8> = chunk
                        .iter()
                        .flat_map(|&f| pcs::scalar(f).to_bytes())
                        .collect();
                    keccak256::hash(&bytes)
                })
                .collect();
            assert_eq!(leaves.len(), 186 * 32);
            for half in fiat_shamir_prover::merkle::hash_to_scalars(&keccak256::hash(&leaves)) {
                t.observe(half);
            }
            let row_point = t.sample_vec(ROW_LOG);
            let slices = &scalars[start + USED_BITS..][..64];
            assert_eq!(
                opening_value(&row_point, folded),
                opening_value(&row_point[..6], slices)
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_wrong_batch_shape_and_digest() -> Result<()> {
        let mut calls = example(CALLS_PER_SEAT * 3);
        for n in [0, 560, 565, CALLS_PER_SEAT * 3] {
            assert!(batch_witness(&calls[..n], [13; 32]).is_err());
        }
        calls.truncate(CALLS_PER_SEAT);
        let digest = Digest([13; 32]);
        let mut proof = fused_proof(Protocol::Batch, &calls, digest)?;
        proof.preimage[USED_BITS - 1] += F::ONE;
        assert!(replay(Protocol::Batch, &calls, digest, &proof).is_err());
        proof.preimage[USED_BITS - 1] += F::ONE;
        assert!(replay(Protocol::Batch, &calls, Digest([14; 32]), &proof).is_err());
        calls[CALLS_PER_SEAT - 1][35] ^= 1;
        assert!(batch_witness(&calls, digest.0).is_err());
        Ok(())
    }
}
