//! Project the folded BLAKE3 trace onto its two nonzero memory limbs.
use primitives::field::F192 as F;
use primitives::multilinear::eq_table_serial;

pub fn limbs(folded: &[F], memory_point: &[F]) -> [F; 3] {
    // The first 18 words are the 36 u32 I/O words, low bit first.
    // A VM cell holds two u64s and a zero high limb. Slots 9..16 are zero.
    let mut limbs = [F::ZERO; 3];
    for (pair, w) in folded[..1152]
        .as_chunks::<128>()
        .0
        .iter()
        .zip(eq_table_serial(memory_point))
    {
        for (acc, bits) in limbs.iter_mut().zip(pair.as_chunks::<64>().0) {
            let word = bits
                .iter()
                .rev()
                .fold(F::ZERO, |x, &b| x * F::new(2, 0, 0) + b);
            *acc += w * word;
        }
    }
    limbs
}
