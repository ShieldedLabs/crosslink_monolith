//! Time a chain of certificates of one roster: `measure SEATS LENGTH [SIGNERS FILE]`. Each is signed by
//! SIGNERS finalizers drawn at random. The chain is kept in FILE after every step, and one found there is
//! checked against the list its certificates give, as a joining node would, and then goes on.

use pq_blincs::FixtureKey;
use pq_statement::compact::{Batch, Seat, roster_digest};
use pq_statement::{Context, PRECOMMIT, Statement, Vote};
use rayon::prelude::*;
use recursion_vm::{Chain, List, init, line, prove_quorum, verify_chain};
use std::path::Path;
use std::time::Instant;

fn context(seats: u16, signers: u16, height: u64) -> Context {
    let hash = |seat: u16| {
        *blake3::hash(&[&height.to_le_bytes()[..], &seat.to_le_bytes()].concat()).as_bytes()
    };
    let mut order: Vec<_> = (0..seats).collect();
    order.sort_by_key(|&seat| hash(seat));
    let mut bitmap = [0; 32];
    for seat in &order[..usize::from(signers)] {
        bitmap[usize::from(seat / 32)] |= 1 << (seat % 32);
    }
    let vote = Vote {
        namespace: [9; 32],
        tfc_hash: *blake3::hash(&height.to_le_bytes()).as_bytes(),
        height,
        round: PRECOMMIT,
    };
    Context {
        vote,
        seats,
        bitmap,
    }
}

/// The length, the list's roots and the proof.
fn load(path: &Path) -> anyhow::Result<Chain> {
    let raw = std::fs::read(path)?;
    anyhow::ensure!(raw.len() > 1028, "short chain file");
    let len = u32::from_le_bytes(raw[..4].try_into()?);
    let roots = std::array::from_fn(|i| raw[4 + 32 * i..][..32].try_into().unwrap());
    Ok(Chain {
        list: List::from_parts(len, roots),
        proof: raw[1028..].to_vec(),
    })
}

fn save(path: &Path, chain: &Chain) -> anyhow::Result<()> {
    let list = &chain.list;
    let raw = [
        &list.len().to_le_bytes()[..],
        list.roots().as_flattened(),
        &chain.proof,
    ]
    .concat();
    let partial = path.with_extension("partial");
    std::fs::write(&partial, raw)?;
    Ok(std::fs::rename(partial, path)?)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let seats: u16 = args[1].parse()?;
    let length: u64 = args[2].parse()?;
    let signers = args.get(3).map_or(Ok(seats), |s| s.parse())?;
    let file = args.get(4).map(Path::new);
    let now = Instant::now();
    init();
    eprintln!(
        "compiled the program in {:.2} s",
        now.elapsed().as_secs_f64()
    );
    let keys: Vec<_> = (0..seats)
        .into_par_iter()
        .map(|i| FixtureKey::new([i as u8; 32]))
        .collect();
    let seat = |i: usize| Seat {
        key: keys[i].public().to_vec(),
        stake: 1_000_000_000 + i as u64,
        finalizer: [i as u8; 32],
        signature: None,
    };
    let members: Result<Vec<_>, _> = (0..keys.len()).map(|i| seat(i).member()).collect();
    let roster = members
        .and_then(|m| roster_digest(&m))
        .map_err(anyhow::Error::msg)?;

    let mut chain = None;
    if let Some(path) = file.filter(|path| path.exists()) {
        let found = load(path)?;
        let now = Instant::now();
        let mut list = List::default();
        for height in 1..=found.list.len().into() {
            let context = context(seats, signers, height);
            list.push(line(&Statement { context, roster })?)?;
        }
        verify_chain(list.commitment(), &found.proof)?;
        anyhow::ensure!(list == found.list, "the file is of another chain");
        println!(
            "joined at length={} in {:.3} s, reading no signature",
            list.len(),
            now.elapsed().as_secs_f64()
        );
        chain = Some(found);
    }
    let first = chain
        .as_ref()
        .map_or(1, |c: &Chain| u64::from(c.list.len()) + 1);
    for height in first..=length {
        let context = context(seats, signers, height);
        let rows = (0..keys.len()).into_par_iter().map(|i| {
            let mut seat = seat(i);
            let message = context.vote.finalizer_message(&seat.finalizer);
            seat.signature = context
                .selected(i as u16)
                .then(|| keys[i].sign(&message).to_vec());
            seat
        });
        let rows = rows.collect();
        let batch = Batch { context, rows };
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        anyhow::ensure!(st.roster == roster, "roster digest mismatch");
        let now = Instant::now();
        let quorum = prove_quorum(&batch)?;
        let quorum_s = now.elapsed().as_secs_f64();
        let now = Instant::now();
        let next = Chain::extend(chain.as_ref(), &st, &quorum)?;
        let step_s = now.elapsed().as_secs_f64();
        let now = Instant::now();
        for _ in 0..10 {
            verify_chain(next.list.commitment(), &next.proof)?;
        }
        println!(
            "seats={seats} signers={signers} length={height} quorum_bytes={} chain_bytes={} verify_ms={:.1} quorum_s={quorum_s:.3} step_s={step_s:.3}",
            quorum.len(),
            next.proof.len(),
            now.elapsed().as_secs_f64() * 100.0,
        );
        if let Some(path) = file {
            save(path, &next)?;
        }
        chain = Some(next);
    }
    Ok(())
}
