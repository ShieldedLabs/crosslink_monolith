//! Random inputs against `reference` and the blake3 crate. `SEED` replays a run.

use super::*;
use std::hash::{BuildHasher, RandomState};

fn random() -> blake3::OutputReader {
    let seed = std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| RandomState::new().hash_one(0));
    eprintln!("SEED={seed}");
    blake3::Hasher::new()
        .update(&seed.to_le_bytes())
        .finalize_xof()
}

fn draw<const N: usize>(rng: &mut blake3::OutputReader) -> [u8; N] {
    let mut out = [0; N];
    rng.fill(&mut out);
    out
}

#[test]
fn digits_match_the_reference() {
    let mut rng = random();
    for i in 0..10_000 {
        let any = u128::from_le_bytes(draw(&mut rng));
        let bit = 1u128 << (i % 128);
        for digest in [any, any & (bit - 1), any | !(bit - 1), bit, bit - 1] {
            let bytes = digest.to_le_bytes();
            let actual = digits(words(&bytes));
            assert_eq!(actual, reference::digits_of(&bytes));
            assert_eq!(reference::digest_of(&actual), Some(bytes));
            assert_eq!(actual.iter().map(|&x| u32::from(x)).sum::<u32>(), 89);
        }
    }
}

#[test]
fn compressions_match_blake3() {
    fn compare<const N: usize>(rng: &mut blake3::OutputReader) {
        let (key, block) = (draw::<32>(rng), draw::<64>(rng));
        // The blake3 crate counts output bytes, which leaves 58 bits of its block counter.
        let counter = u64::from_le_bytes(draw(rng)) >> 6;
        let input = &block[..4 * N];
        for (mut hasher, key, flags) in [
            (blake3::Hasher::new_keyed(&key), words(&key), KEYED),
            (blake3::Hasher::new(), IV, PLAIN),
        ] {
            let mut out = hasher.update(input).finalize_xof();
            out.set_position(counter * 64);
            let ours = compress(&key, &words::<N>(input), counter, flags);
            assert_eq!(ours, words(&draw::<32>(&mut out)));
        }
    }
    let mut rng = random();
    for _ in 0..1000 {
        compare::<4>(&mut rng);
        compare::<8>(&mut rng);
        compare::<12>(&mut rng);
        compare::<15>(&mut rng);
        compare::<16>(&mut rng);
    }
}

#[test]
fn arbitrary_signatures_lead_to_the_reference_key() {
    let mut rng = random();
    for _ in 0..1000 {
        let (pk, msg) = (draw(&mut rng), draw::<32>(&mut rng));
        let mut sig: [u8; SIG_BYTES] = draw(&mut rng);
        sig[..4].copy_from_slice(&SHAPE.to_le_bytes());
        let trace = reference::trace(&pk, CONTEXT, &msg, &sig).unwrap();
        assert_eq!(signer(&pk, &msg, &sig), words(&trace.key));
        assert_eq!(trace.calls.len(), 405);
    }
}
