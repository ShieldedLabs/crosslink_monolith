//! Deterministic, public test keys. Never use these keys for validator signing.
use pq_statement::*;
use rayon::prelude::*;
use std::env;

fn check(batch: &Batch) {
    batch
        .statement()
        .expect("well-formed roster and signer bitmap");
    let id = batch.context.vote.identity();
    batch.rows.par_iter().enumerate().for_each(|(i, row)| {
        assert!(batch.context.selected(i as u16));
        let pk = row.key.as_slice().try_into().unwrap();
        let msg = keccak_fixture::vote_message(&id, pk);
        assert!(
            keccak_fixture::verify(
                pk,
                &msg,
                row.signature.as_deref().unwrap().try_into().unwrap()
            ),
            "invalid seat {i}"
        );
    });
}

// Build the benchmark roster independently of the prover, bottom-up.
fn public(batch: &Batch) -> Statement {
    let mut statement = batch.statement().unwrap();
    let mut level: Vec<_> = batch
        .rows
        .iter()
        .map(|row| {
            let mut block = [0u8; 80];
            block[0] = 1;
            block[16..64].copy_from_slice(&row.key);
            block[64..68].copy_from_slice(&row.stake.to_le_bytes());
            keccak256::hash(&block)
        })
        .collect();
    assert!(level.len().is_power_of_two());
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|pair| keccak256::hash(pair.as_flattened()))
            .collect();
    }
    statement.roster = level[0];
    statement
}

fn main() {
    let args: Vec<_> = env::args().collect();
    if let [_, subcommand, path, out] = args.as_slice()
        && subcommand == "public"
    {
        let batch: Batch = bincode::deserialize(&std::fs::read(path).unwrap()).unwrap();
        check(&batch);
        std::fs::write(out, bincode::serialize(&public(&batch)).unwrap()).unwrap();
        return;
    }
    if let [_, subcommand, path] = args.as_slice()
        && subcommand == "check"
    {
        let batch: Batch = bincode::deserialize(&std::fs::read(path).unwrap()).unwrap();
        let start = std::time::Instant::now();
        check(&batch);
        eprintln!(
            "Verified {} signatures in {:?}",
            batch.rows.len(),
            start.elapsed()
        );
        return;
    }
    assert_eq!(
        args.len(),
        4,
        "usage: keccak-fixture COUNT BATCH PUBLIC | check BATCH"
    );
    let n: u16 = args[1].parse().unwrap();
    assert!((1..=MAX).contains(&n) && n.is_power_of_two());
    let vote = Vote {
        namespace: [9; 32],
        tfc_hash: [42; 32],
        height: 10,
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
    let count = std::sync::atomic::AtomicUsize::new(0);
    let start = std::time::Instant::now();
    let rows = (0..n)
        .into_par_iter()
        .map(|i| {
            let seed = blake3::derive_key("crosslink TEST ONLY fixture seat", &i.to_le_bytes());
            let mut expanded = [0; 64];
            blake3::Hasher::new_derive_key("crosslink-pq-blincs-fixture-v1")
                .update(&seed)
                .finalize_xof()
                .fill(&mut expanded);
            let secret = keccak_fixture::SigningKey::from_seed(&expanded);
            let pk = secret.public();
            let seat = Seat {
                key: pk.to_vec(),
                stake: u32::from(n - i),
                signature: Some(secret.sign(
                    &keccak_fixture::vote_message(&vote.identity(), &pk),
                    &[0; 32],
                )),
            };
            let k = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if k.is_multiple_of(32) || k == usize::from(n) {
                eprintln!("{k}/{n}: {:?}", start.elapsed());
            }
            seat
        })
        .collect();
    let batch = Batch { context, rows };
    check(&batch);
    std::fs::write(&args[2], bincode::serialize(&batch).unwrap()).unwrap();
    std::fs::write(&args[3], bincode::serialize(&public(&batch)).unwrap()).unwrap();
}
