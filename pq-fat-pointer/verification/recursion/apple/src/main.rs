//! Deterministic, public test keys. Never use these keys for validator signing.
//!
//! `fixtures SEATS SIGNERS STAKES HEIGHT BATCH PUBLIC` writes one flat batch and its
//! public statement. SIGNERS is `all`, `first:K` (seats 0..K sign) or `skip:M` (every
//! seat whose index is not a multiple of M signs). STAKES is `desc` (seat i has stake
//! SEATS - i, as the statement crate's fixture) or `equal` (every seat has stake 1).
//! The keys are those of `statement/examples/fixture.rs`, so `all desc` reproduces it.
use pq_statement::*;
use rayon::prelude::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 7, "fixtures SEATS SIGNERS STAKES HEIGHT BATCH PUBLIC");
    let n: u16 = args[1].parse().unwrap();
    assert!((1..=MAX).contains(&n));
    let signs: Box<dyn Fn(u16) -> bool + Sync> = match args[2].split_once(':') {
        None if args[2] == "all" => Box::new(|_| true),
        Some(("first", k)) => {
            let k: u16 = k.parse().unwrap();
            Box::new(move |i| i < k)
        }
        Some(("skip", m)) => {
            let m: u16 = m.parse().unwrap();
            Box::new(move |i| i % m != 0)
        }
        _ => panic!("unknown signer pattern"),
    };
    let equal = match args[3].as_str() {
        "desc" => false,
        "equal" => true,
        _ => panic!("unknown stake pattern"),
    };
    let vote = Vote {
        namespace: [9; 32],
        tfc_hash: [42; 32],
        height: args[4].parse().unwrap(),
        round: PRECOMMIT | 2,
    };
    let mut context = Context { seats: n, vote, bitmap: [0; 32] };
    for i in (0..n).filter(|&i| signs(i)) {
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
                stake: if equal { 1 } else { u32::from(n - i) },
                signature: signs(i).then(|| secret.sign(&vote.message(&pk)).to_vec()),
            }
        })
        .collect();
    let batch = Batch { context, rows };
    std::fs::write(&args[5], bincode::serialize(&batch).unwrap()).unwrap();
    // `statement` checks the layout only. A batch without a strict quorum still has a
    // statement; refusing it is the prover's and the verifier's job; the run checks the prover's refusal.
    match batch.statement() {
        Ok(s) => std::fs::write(&args[6], bincode::serialize(&s).unwrap()).unwrap(),
        Err(e) => {
            eprintln!("no statement: {e}");
            std::process::exit(3);
        }
    }
}
