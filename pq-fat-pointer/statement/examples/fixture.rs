//! Deterministic, public test keys. Never use these keys for validator signing.
use pq_statement::*;
use rayon::prelude::*;
use std::env;

fn main() {
    let args: Vec<_> = env::args().collect();
    let n: u16 = args[1].parse().unwrap();
    assert!((1..=MAX).contains(&n));
    let vote = Vote {
        namespace: [9; 32],
        tfc_hash: [42; 32],
        height: args.get(4).map_or(10, |h| h.parse().unwrap()),
        round: PRECOMMIT | 2,
    };
    let mut context = Context {
        seats: n,
        vote,
        bitmap: [0; 32],
    };
    for i in 0..n {
        context.bitmap[usize::from(i / 32)] |= 1 << (i % 32);
    }
    let rows = (0..n)
        .into_par_iter()
        .map(|i| {
            let seed = blake3::derive_key("crosslink TEST ONLY fixture seat", &i.to_le_bytes());
            let secret = pq_blincs::FixtureKey::new(seed);
            let pk = secret.public();
            Seat {
                key: pk.to_vec(),
                stake: u32::from(n - i),
                signature: Some(secret.sign(&vote.message(&pk)).to_vec()),
            }
        })
        .collect();
    let batch = Batch { context, rows };
    std::fs::write(&args[2], bincode::serialize(&batch).unwrap()).unwrap();
    std::fs::write(
        &args[3],
        bincode::serialize(&batch.statement().unwrap()).unwrap(),
    )
    .unwrap();
}
