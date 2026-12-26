//! Standard BLAKE3 keyed hashes with public, distinct domain tags.
//! No secret keys. Internal nodes hash 64 bytes, leaves hash their full
//! zero-padded WHIR images. Both use the standard single-chunk root flags.
#![forbid(unsafe_code)]

use blake3::{IncrementCounter, platform::Platform};
use std::mem::MaybeUninit;

pub type Hash = [u8; 32];
const fn domain(name: &[u8]) -> Hash {
    let mut dst = [0; 32];
    let mut i = 0;
    while i < name.len() {
        dst[i] = name[i];
        i += 1;
    }
    dst
}

// These domain bytes are part of the deployed proof transcript.
pub const LEAF: Hash = domain(b"Crosslink/v3/WHIR/leaf");
pub const NODE: Hash = domain(b"Crosslink/v3/WHIR/node");
pub const STATEMENT: Hash = domain(b"Crosslink/v3/flat/input");
pub const MERGE: Hash = domain(b"Crosslink/v3/merge/input");
pub const INIT: Hash = domain(b"Crosslink/v3/FS/init");
pub const STEP: Hash = domain(b"Crosslink/v3/FS/step");
const LABEL: Hash = domain(b"Crosslink/v3/domain");

pub fn hash(key: &Hash, data: &[u8]) -> Hash {
    *blake3::keyed_hash(key, data).as_bytes()
}

pub fn label(data: &[u8]) -> Hash {
    hash(&LABEL, data)
}

pub fn leaf(data: &[u8]) -> Hash {
    hash(&LEAF, data)
}

pub fn hash_pair(a: &Hash, b: &Hash) -> Hash {
    hash(&NODE, [*a, *b].as_flattened())
}

pub fn words(key: &Hash) -> [u32; 8] {
    std::array::from_fn(|i| u32::from_le_bytes(key.as_chunks::<4>().0[i]))
}

/// One full block of a single-chunk keyed hash. The returned words are
/// the next chaining value, or the digest when the block carries ROOT.
///
/// Pass the value from [`flags`]. Values outside a byte panic.
pub fn full_block(mut cv: [u32; 8], message: [u64; 8], flags: u32) -> [u32; 8] {
    let bytes = message.map(u64::to_le_bytes);
    Platform::detect().compress_in_place(
        &mut cv,
        bytes.as_flattened().first_chunk().unwrap(),
        64,
        0,
        u8::try_from(flags).expect("single-byte BLAKE3 flags"),
    );
    cv
}

pub fn lanes() -> usize {
    Platform::detect().simd_degree()
}

const START: u8 = 1;
const END: u8 = 2;
const ROOT: u8 = 8;
const KEYED: u8 = 16;

/// Flags of a full block of a one-chunk keyed BLAKE3 hash. Used by the
/// recursive constraint system and by the prover generating its witness.
pub fn flags(first: bool, last: bool) -> u32 {
    u32::from(KEYED | if first { START } else { 0 } | if last { END | ROOT } else { 0 })
}

#[derive(Clone, Copy)]
pub struct Prefix {
    cv: [u32; 8],
    start: u8,
}

impl Prefix {
    pub fn new(key: &Hash, prefix: &[[u8; 64]]) -> Self {
        let mut cv = words(key);
        let mut start = START;
        let platform = Platform::detect();
        for block in prefix {
            platform.compress_in_place(&mut cv, block, 64, 0, KEYED | start);
            start = 0;
        }
        Self { cv, start }
    }

    pub fn zero_leaf(blocks: usize) -> Self {
        Self::new(&LEAF, &[[0; 64]; 16][..blocks])
    }

    /// The chaining value entering the next block.
    pub fn chaining_value(&self) -> [u32; 8] {
        self.cv
    }

    /// Whether the next block is the first of the chunk.
    pub fn starts_chunk(&self) -> bool {
        self.start != 0
    }

    #[inline]
    fn batch<const N: usize>(&self, platform: Platform, inputs: &[&[u8; N]], out: &mut [u8]) {
        platform.hash_many(
            inputs,
            &self.cv,
            0,
            IncrementCounter::No,
            KEYED,
            self.start,
            END | ROOT,
            out,
        );
    }

    fn fixed<const N: usize>(&self, rows: &[u8], out: &mut [MaybeUninit<Hash>]) {
        const TILE: usize = 64;
        let platform = Platform::detect();
        let (rows, tail) = rows.as_chunks::<N>();
        assert!(tail.is_empty() && rows.len() == out.len());
        // Only fixed-size Merkle images opt into streaming mode. The
        // platform implementation covers every remainder and fallback.
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let (rows, out) = {
            let done = crosslink_sme::stream::hash_prefix(
                self.cv, self.starts_chunk(), N, rows.as_flattened(), out,
            );
            // Complete four-row groups left by a busy or unavailable
            // streaming unit. Smaller tails still use the platform path.
            let (rows, out) = (&rows[done..], &mut out[done..]);
            let done = crosslink_sme::neon::hash_prefix(
                self.cv, self.starts_chunk(), N, rows.as_flattened(), out,
            );
            (&rows[done..], &mut out[done..])
        };
        let mut result = [[0u8; 32]; TILE];
        for (group, dst) in rows.chunks(TILE).zip(out.chunks_mut(TILE)) {
            let mut inputs = [&group[0]; TILE];
            for (slot, data) in inputs.iter_mut().zip(group) {
                *slot = data;
            }
            self.batch(
                platform,
                &inputs[..group.len()],
                result[..group.len()].as_flattened_mut(),
            );
            for (slot, digest) in dst.iter_mut().zip(&result) {
                slot.write(*digest);
            }
        }
    }

    /// The WHIR domains have at most eight 64-byte blocks. Other images
    /// use the ordinary BLAKE3 path with no prefix elision.
    pub fn leaves(&self, rows: &[u8], width: usize, out: &mut [MaybeUninit<Hash>]) {
        match width {
            64 => self.fixed::<64>(rows, out),
            128 => self.fixed::<128>(rows, out),
            192 => self.fixed::<192>(rows, out),
            256 => self.fixed::<256>(rows, out),
            320 => self.fixed::<320>(rows, out),
            384 => self.fixed::<384>(rows, out),
            448 => self.fixed::<448>(rows, out),
            512 => self.fixed::<512>(rows, out),
            _ => {
                assert!(self.start == START && rows.len() == width * out.len());
                for (slot, row) in out.iter_mut().zip(rows.chunks_exact(width)) {
                    slot.write(leaf(row));
                }
            }
        }
    }
}

pub fn parents(children: &[u8], out: &mut [MaybeUninit<Hash>]) {
    Prefix::new(&NODE, &[]).fixed::<64>(children, out);
}

/// A frame starts with the previous 32-byte chaining digest, followed
/// by at most four 32-byte tagged messages. Zero-fill to a multiple of
/// 64 bytes. A real slot never has a zero tag, even for a zero scalar.
/// The first half of a standard 64-byte XOF gives the challenge and
/// grinding bits. Only the other half becomes the next chaining digest.
#[derive(Clone)]
pub struct Transcript {
    buffer: compact::TapeBuffer,
}

impl std::fmt::Debug for Transcript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (blocks, pending) = self.buffer.snapshot();
        f.debug_struct("Transcript")
            .field("blocks", &blocks.as_chunks::<64>().0)
            .field("pending", &pending)
            .finish()
    }
}

struct Step;

impl compact::TapeXof for Step {
    #[inline]
    fn output(frame: &[u8]) -> (Hash, Hash) {
        let mut out = [0; 64];
        blake3::Hasher::new_keyed(&STEP)
            .update(frame)
            .finalize_xof()
            .fill(&mut out);
        let halves = out.as_chunks::<32>().0;
        (halves[0], halves[1])
    }
}

impl Transcript {
    pub fn new(iv: &Hash, public_input: &Hash) -> Self {
        let chain = hash(&INIT, [*iv, *public_input].as_flattened());
        Self {
            buffer: compact::tape_buffer(&chain),
        }
    }

    pub fn absorb(&mut self, limbs: [u64; 3], tag: u64) {
        assert_ne!(tag, 0);
        let mut slot = [0; 32];
        slot[..24].copy_from_slice(limbs.map(u64::to_le_bytes).as_flattened());
        slot[24..].copy_from_slice(&tag.to_le_bytes());
        compact::tape_absorb::<Step>(&mut self.buffer, &slot);
    }

    pub fn squeeze(&mut self) -> [u64; 4] {
        let out = compact::tape_squeeze::<Step>(&mut self.buffer);
        std::array::from_fn(|i| u64::from_le_bytes(out.as_chunks::<8>().0[i]))
    }

    /// Called after absorbing a zero nonce with its own domain tag.
    pub fn nonce_search(&self) -> NonceSearch {
        let (data, pending) = self.buffer.snapshot();
        let blocks = data.as_chunks::<64>().0;
        assert!(pending > 0);
        let last = pending / 2;
        let offset = (pending % 2) * 32;
        let block = blocks[last];
        assert_eq!(&block[offset..offset + 8], &[0; 8]);
        NonceSearch {
            prefix: Prefix::new(&STEP, &blocks[..last]),
            block,
            offset,
        }
    }
}

pub struct NonceSearch {
    prefix: Prefix,
    block: [u8; 64],
    offset: usize,
}

impl NonceSearch {
    /// Test 64 consecutive nonce candidates, returning the first hit.
    pub fn first(&self, start: u64, mask: u64) -> Option<u64> {
        const WIDTH: usize = blake3::platform::MAX_SIMD_DEGREE;
        let mut blocks = [self.block; WIDTH];
        let mut output = [[0u8; 32]; WIDTH];
        let platform = Platform::detect();
        for offset in (0..64).step_by(WIDTH) {
            let base = start + offset as u64;
            for (i, block) in blocks.iter_mut().enumerate() {
                block[self.offset..][..8].copy_from_slice(&(base + i as u64).to_le_bytes());
            }
            self.prefix
                .batch(platform, &blocks.each_ref(), output.as_flattened_mut());
            if let Some(i) = output
                .iter()
                .position(|x| u64::from_le_bytes(x[24..].try_into().unwrap()) & mask == 0)
            {
                return Some(base + i as u64);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_matches_direct_framing() {
        let iv = [23; 32];
        let public = [51; 32];
        let mut state = Transcript::new(&iv, &public);
        let mut chain = blake3::keyed_hash(&INIT, &[iv, public].concat())
            .as_bytes()
            .to_vec();
        for n in [0, 1, 2, 3, 4, 5, 6, 8, 9, 0, 17] {
            let mut msgs = vec![vec![]];
            for j in 0..n {
                if j != 0 && j % 4 == 0 {
                    msgs.push(vec![]);
                }
                let limbs = [0, j, j * 123];
                state.absorb(limbs, 1);
                for limb in [0, j, j * 123, 1] {
                    msgs.last_mut()
                        .unwrap()
                        .extend_from_slice(&limb.to_le_bytes());
                }
            }
            let mut buf = [0; 64];
            for msg in msgs {
                chain.extend(msg);
                chain.resize(chain.len().next_multiple_of(64), 0);
                blake3::Hasher::new_keyed(&STEP)
                    .update(&chain)
                    .finalize_xof()
                    .fill(&mut buf);
                chain = buf[32..].to_vec();
            }
            assert_eq!(
                state.squeeze().map(u64::to_le_bytes).as_flattened(),
                &buf[..32]
            );
        }
    }

    #[test]
    fn nonce_batches_match_scalar_search_every_fill() {
        let mut state = Transcript::new(&[50; 32], &[199; 32]);
        for n in 0..=12 {
            let mut probe = state.clone();
            probe.absorb([0; 3], 4);
            let search = probe.nonce_search();
            for start in [0, 64, 1024, 1 << 40] {
                for bits in [0, 1, 4, 6, 8, 12, 17] {
                    let mask = (1u64 << bits) - 1;
                    let reference = (start..start + 64).find(|&k| {
                        let mut trial = state.clone();
                        trial.absorb([k, 0, 0], 4);
                        trial.squeeze()[3] & mask == 0
                    });
                    assert_eq!(search.first(start, mask), reference);
                }
            }
            state.absorb([n, n * n, 0], 1);
        }
    }
}
