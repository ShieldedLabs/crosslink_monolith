//! Derive sparse test votes from a trusted all-signer fixture on stdin.
//! Only for public test data. Reuse the vote and per-key signatures, and
//! recompute the commitment for each new ordered stake assignment.
#![forbid(unsafe_code)]

use bincode::Options;
use pq_statement::{Batch, MAX};
use std::env;
use std::io::{self, Read, Write};

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let seats: u16 = args.next().unwrap().parse().unwrap();
    let weight: u32 = args.next().unwrap().parse().unwrap();
    assert!((1..=MAX).contains(&seats) && weight > 0);
    let mut bytes = Vec::new();
    io::stdin().take(6_886_615).read_to_end(&mut bytes)?;
    assert_eq!(bytes.len(), 6_886_614);
    let mut batch: Batch = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(6_886_614)
        .reject_trailing_bytes()
        .deserialize(&bytes)
        .unwrap();
    assert_eq!(batch.context.seats, MAX);
    assert_eq!(batch.rows.len(), usize::from(MAX));
    assert_eq!(batch.context.bitmap, [u32::MAX; 32]);

    batch.context.seats = seats;
    batch.context.bitmap.fill(0);
    for index in args {
        let i: u16 = index.parse().unwrap();
        assert!(i < seats && !batch.context.selected(i));
        batch.context.bitmap[usize::from(i / 32)] |= 1 << (i % 32);
    }
    batch.rows.truncate(usize::from(seats));
    for (i, row) in (0..seats).zip(&mut batch.rows) {
        assert!(row.signature.is_some());
        if batch.context.selected(i) {
            row.stake = weight;
        } else {
            row.stake = 1;
            row.signature = None;
        }
    }
    let statement = batch.statement().unwrap();
    let mut out = io::stdout().lock();
    out.write_all(&bincode::serialize(&statement).unwrap())?;
    out.write_all(&bincode::serialize(&batch).unwrap())
}
