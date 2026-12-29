//! Time a chain of equal certificates: `measure SEATS LENGTH`. Every finalizer signs.

use pq_blincs::FixtureKey;
use pq_statement::compact::{Batch, Seat};
use pq_statement::{Context, PRECOMMIT, Vote};
use rayon::prelude::*;
use recursion_vm::{Chain, init, prove_quorum, verify_chain};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let seats: u16 = args[1].parse()?;
    let length: u64 = args[2].parse()?;
    let now = Instant::now();
    init();
    eprintln!("compiled the program in {:.2} s", now.elapsed().as_secs_f64());
    let keys: Vec<_> = (0..seats)
        .into_par_iter()
        .map(|i| FixtureKey::new([i as u8; 32]))
        .collect();
    let mut bitmap = [0; 32];
    for i in 0..seats {
        bitmap[usize::from(i / 32)] |= 1 << (i % 32);
    }
    let mut chain: Option<Chain> = None;
    let (mut quorum_s, mut step_s) = (0.0, 0.0);
    for height in 1..=length {
        let vote = Vote {
            namespace: [9; 32],
            tfc_hash: *blake3::hash(&height.to_le_bytes()).as_bytes(),
            height,
            round: PRECOMMIT,
        };
        let rows = keys.par_iter().enumerate().map(|(i, key)| {
            let finalizer = [i as u8; 32];
            Seat {
                key: key.public().to_vec(),
                stake: 1_000_000_000 + i as u64,
                finalizer,
                signature: Some(key.sign(&vote.finalizer_message(&finalizer)).to_vec()),
            }
        });
        let context = Context {
            vote,
            seats,
            bitmap,
        };
        let batch = Batch {
            context,
            rows: rows.collect(),
        };
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        let now = Instant::now();
        let quorum = prove_quorum(&batch)?;
        quorum_s += now.elapsed().as_secs_f64();
        let now = Instant::now();
        let next = Chain::extend(chain.as_ref(), &st, &quorum)?;
        step_s += now.elapsed().as_secs_f64();
        if height == 1 || height == 8 || height == length {
            let now = Instant::now();
            for _ in 0..10 {
                verify_chain(next.list.commitment(), &next.proof)?;
            }
            println!(
                "seats={seats} length={height} quorum_bytes={} chain_bytes={} verify_ms={:.1} mean_quorum_s={:.3} mean_step_s={:.3}",
                quorum.len(),
                next.proof.len(),
                now.elapsed().as_secs_f64() * 100.0,
                quorum_s / height as f64,
                step_s / height as f64,
            );
        }
        chain = Some(next);
    }
    Ok(())
}
