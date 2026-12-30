//! One WHIR opening for a bit table packed into little-endian 64-bit words.
//! The out-of-domain answer is fixed by the commitment consumed by the
//! outer reduction. The opening binds its transcript, point and claimed value
//! before sampling the ring-switch map and batching challenge.

use ::pcs::ood::ood_sample;
use ::pcs::ring_switch::fold_1b_rows;
use ::pcs::stack_open::{
    RingSwitchClaim, RingSwitchOpen, StackClaim, open_batch_mixed_whir_stacked,
};
use ::pcs::whir::{self, ProverData};
use anyhow::{Result, ensure};
use fiat_shamir_prover::ProverState;
use packed_verifier::{Digest, E, LABEL, LOG_INV_RATE};
use primitives::field::{F64, F192};
use primitives::multilinear::{eq_table, eq_table_serial};

pub struct Commitment {
    pub root: [u8; 32],
    words: Vec<F64>,
    log_n: usize,
    pub(super) transcript: ProverState,
    ood: StackClaim,
    data: ProverData,
}

pub(super) fn scalar(v: F192) -> E {
    E::new(v.c0, v.c1, v.c2)
}

/// Caller supplies a power-of-two stack within leanVM's WHIR size window.
pub(super) fn commit(bits: &[u64]) -> Commitment {
    assert!(bits.len().is_power_of_two());
    let log_n = bits.len().ilog2() as usize;
    assert!((verifier::MIN_STACKED_LOG..=verifier::MAX_STACKED_LOG).contains(&log_n));
    let transcript = ProverState::new(
        Digest(keccak256::hash(LABEL)).words(),
        packed_verifier::shape(log_n).words(),
    );
    commit_with(bits, transcript)
}

pub(super) fn commit_with(bits: &[u64], mut transcript: ProverState) -> Commitment {
    let log_n = bits.len().ilog2() as usize;
    let words: Vec<_> = bits.iter().copied().map(F64).collect();
    let (tree, data) = whir::commit(&words, log_n, LOG_INV_RATE);
    transcript.add_root(&tree.root);
    let ood = ood_sample(&mut transcript, &words, log_n);
    let root = packed_verifier::commitment(log_n, tree.root, scalar(ood.value()));
    Commitment {
        root,
        words,
        log_n,
        transcript,
        ood,
        data,
    }
}

pub(super) fn open(
    c: Commitment,
    transcript_seed: [u8; 32],
    bit_point: &[F192],
    value: F192,
) -> Result<Vec<u8>> {
    let mut c = c;
    // Standalone openings echo the public opening claim. The recursive
    // format derives this claim from the same transcript as the PCS.
    c.transcript.add_root(&transcript_seed);
    c.transcript.add_scalars(bit_point);
    c.transcript.add_scalar(value);
    open_bound(c, bit_point, value, None)
}

/// `extra` is a second claim, on the words themselves, over all of them.
pub(super) fn open_bound(
    c: Commitment,
    bit_point: &[F192],
    value: F192,
    extra: Option<(Vec<F192>, F192)>,
) -> Result<Vec<u8>> {
    ensure!(bit_point.len() == c.log_n + 6, "wrong packed point length");
    let (low, high) = bit_point.split_at(6);
    let slices = fold_1b_rows(&c.words, &eq_table(high));
    let folded: F192 = eq_table_serial(low)
        .into_iter()
        .zip(slices)
        .map(|(w, x)| w * x)
        .sum();
    ensure!(
        folded == value,
        "the packed evaluation disagrees with the reduction"
    );

    let mut t = c.transcript;
    t.add_scalars(&slices);
    let ring = RingSwitchOpen {
        offset: 0,
        claims: vec![RingSwitchClaim {
            suffix_point: high.to_vec(),
            s_hat_v: Some(slices.to_vec()),
        }],
    };
    let mut claims = vec![c.ood];
    claims.extend(extra.map(|(low_point, value)| StackClaim::Point {
        offset: 0,
        low_point,
        value,
    }));
    open_batch_mixed_whir_stacked(
        &mut t,
        c.log_n,
        c.words,
        c.data,
        &verifier::derive_config(c.log_n, LOG_INV_RATE)?,
        &claims,
        &ring,
    );
    Ok(t.into_proof())
}

pub(super) fn verify(
    root: [u8; 32],
    transcript_seed: [u8; 32],
    bit_point: &[F192],
    value: F192,
    proof: &[u8],
) -> Result<()> {
    ensure!(
        (verifier::MIN_STACKED_LOG + 6..=verifier::MAX_STACKED_LOG + 6).contains(&bit_point.len()),
        "wrong packed point length"
    );
    let point: Vec<_> = bit_point.iter().copied().map(scalar).collect();
    packed_verifier::verify(root, transcript_seed, &point, scalar(value), proof)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_opening_binds_each_input() -> Result<()> {
        // One nonzero bit gives an independent evaluation at a non-Boolean
        // point, including both nontrivial bit and word indices.
        let mut words = vec![0; 1 << 18];
        let index = 0xabcd * 64 + 39;
        words[index / 64] = 1 << (index % 64);
        let mut point: Vec<_> = (1..=24).map(|x| F192::new(x, x + 1, x * 3)).collect();
        let value: F192 = point
            .iter()
            .enumerate()
            .map(|(j, &r)| {
                if index >> j & 1 != 0 {
                    r
                } else {
                    r + F192::ONE
                }
            })
            .product();
        let c = commit(&words);
        let mut root = c.root;
        let seed = [3; 32];
        let mut proof = open(c, seed, &point, value)?;
        verify(root, seed, &point, value, &proof)?;
        assert!(verify(root, [4; 32], &point, value, &proof).is_err());
        assert!(verify(root, seed, &point, value + F192::ONE, &proof).is_err());
        point.swap(0, 23);
        assert!(verify(root, seed, &point, value, &proof).is_err());
        point.swap(0, 23);
        root[0] ^= 1;
        assert!(verify(root, seed, &point, value, &proof).is_err());
        root[0] ^= 1;
        for i in [0, 32, proof.len() / 2, proof.len() - 1] {
            proof[i] ^= 1;
            assert!(verify(root, seed, &point, value, &proof).is_err());
            proof[i] ^= 1;
        }
        assert!(verify(root, seed, &point, value, &proof[..proof.len() - 1]).is_err());
        proof.push(0);
        assert!(verify(root, seed, &point, value, &proof).is_err());
        Ok(())
    }
}
