use super::deferred::DeferredBytecodeClaim;
use primitives::field::F192;

// Wire format: the deferred claim (each coordinate of its point, then its value, as three u64 limbs, all little-endian),
// then the VM proof, the rest of the bytes. The point's length is the guest's `bytecode_vars()`, so it is not sent.

pub(super) fn encode(defer: &DeferredBytecodeClaim, proof: &[u8]) -> Vec<u8> {
    let words = defer.to_words();
    let claim = words
        .iter()
        .flat_map(|x| x.to_limbs())
        .flat_map(u64::to_le_bytes);
    claim.chain(proof.iter().copied()).collect()
}

/// The deferred claim, its point `vars` long, and the VM proof's bytes, `None` if the bytes are shorter than the claim.
pub(super) fn decode(bytes: &[u8], vars: usize) -> Option<(DeferredBytecodeClaim, &[u8])> {
    let (limbs, proof) = bytes.split_at_checked((vars + 1) * 24)?;
    let word = |limbs: &[[u8; 8]; 3]| F192::from_limbs(limbs.map(u64::from_le_bytes));
    let (value, point) = limbs.as_chunks::<8>().0.as_chunks::<3>().0.split_last()?;
    let defer = DeferredBytecodeClaim {
        bytecode_point: point.iter().map(word).collect(),
        bytecode_value: word(value),
    };
    Some((defer, proof))
}
