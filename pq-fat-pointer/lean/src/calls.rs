//! Independent batches of BLAKE3 invocations. Every lookup commits to
//! the entire input and output, including the address and domain flags.
use crate::{Claim, GROUP, GROUPS, Hints, Job, cells, compress};
use fiat_shamir_prover::merkle::hash_to_scalars;
use pq_statement::Hash;

#[derive(Clone, Copy)]
pub(crate) struct Call {
    key: [u32; 8],
    block: [u32; 16],
    counter: u64,
    n: u32,
    flags: u32,
    answer: [u32; 8],
}

impl Call {
    pub(crate) fn words(self) -> [u32; 36] {
        let mut out = [0; 36];
        out[..8].copy_from_slice(&self.key);
        out[8..24].copy_from_slice(&self.block);
        out[24..28].copy_from_slice(&self.ctrl());
        out[28..].copy_from_slice(&self.answer);
        out
    }
    fn ctrl(self) -> [u32; 4] {
        [
            self.counter as u32,
            (self.counter >> 32) as u32,
            self.n,
            self.flags,
        ]
    }
    fn digest(self) -> Hash {
        let words = self
            .key
            .into_iter()
            .chain(self.block)
            .chain(self.ctrl())
            .chain(self.answer);
        keccak256::hash(
            &words
                .flat_map(|x| u64::from(x).to_le_bytes())
                .collect::<Vec<_>>(),
        )
    }
    fn witness(self, h: &mut Hints) {
        h.push("key", self.key.map(u64::from));
        h.push("block", self.block.map(u64::from));
        h.push("ctrl", self.ctrl().map(u64::from));
        let answer =
            compress::b3::<false>(h, self.key, self.block, self.counter, self.n, self.flags);
        assert_eq!(answer, self.answer);
    }
}

pub(crate) fn query(
    h: &mut Hints,
    key: [u32; 8],
    block: [u32; 16],
    counter: u64,
    n: u32,
    flags: u32,
) -> [u32; 8] {
    #[cfg(test)]
    if h.direct {
        return compress::b3::<false>(h, key, block, counter, n, flags);
    }
    assert_eq!(flags, 27);
    let key_bytes = key.map(u32::to_le_bytes);
    if h.keccak {
        let mut input = [0; 112];
        input[..32].copy_from_slice(key_bytes.as_flattened());
        input[32..40].copy_from_slice(&counter.to_le_bytes());
        input[40..48].copy_from_slice(&u64::from(n).to_le_bytes());
        input[48..].copy_from_slice(block.map(u32::to_le_bytes).as_flattened());
        let out = keccak256::hash(&input[..48 + n as usize]);
        return std::array::from_fn(|i| u32::from_le_bytes(out[4 * i..][..4].try_into().unwrap()));
    }
    let mut reader = blake3::Hasher::new_keyed(key_bytes.as_flattened().try_into().unwrap())
        .update(&block.map(u32::to_le_bytes).as_flattened()[..n as usize])
        .finalize_xof();
    reader.set_position(counter.checked_mul(64).unwrap());
    let mut bytes = [[0; 4]; 8];
    reader.fill(bytes.as_flattened_mut());
    let answer = bytes.map(u32::from_le_bytes);
    let call = Call {
        key,
        block,
        counter,
        n,
        flags,
        answer,
    };
    if let Some(trace) = &mut h.flat_calls {
        trace.push(call.words());
    } else {
        if !crate::packed::active() {
            h.push("answer", answer.map(u64::from));
        }
        h.cells("idx", vec![cells::count(h.calls.len())]);
        h.calls.push(call);
    }
    answer
}
pub(crate) fn groups(h: &mut Hints, identity: Hash, end: usize) -> Vec<(Claim, Vec<Call>)> {
    let mut calls = std::mem::take(&mut h.calls);
    assert_eq!(calls.len(), 561);
    calls.resize(GROUPS * GROUP, calls[0]);
    calls
        .as_chunks::<GROUP>()
        .0
        .iter()
        .map(|group| {
            let hashes = group.iter().copied().map(Call::digest).collect::<Vec<_>>();
            let digest = keccak256::hash(hashes.as_flattened());
            h.cells("rows", hashes.iter().flat_map(hash_to_scalars).collect());
            (
                Claim {
                    identity,
                    end,
                    kind: 1,
                    digest,
                },
                group.to_vec(),
            )
        })
        .collect()
}
pub(crate) fn job(claim: Claim, group: &[Call]) -> Job {
    let mut hints = Hints::default();
    for c in group {
        c.witness(&mut hints);
    }
    Job {
        claim,
        hints,
        children: vec![],
    }
}
