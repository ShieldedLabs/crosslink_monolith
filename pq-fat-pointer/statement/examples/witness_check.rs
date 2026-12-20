//! Compare the existing Rust application predicate with the Lean specification.
//! Inputs are public test fixtures containing the signatures, never proof files.
use bincode::Options;
use pq_statement::{leaf, quorum, Batch, Statement};
use std::env;
use std::fs;
use std::io;

fn agrees(statement: &[u8], witness: &[u8]) -> bool {
    let encoding = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes();
    let Ok(expected) = encoding.deserialize::<Statement>(statement) else {
        return false;
    };
    let Ok(batch) = encoding.deserialize::<Batch>(witness) else {
        return false;
    };
    let Ok(actual) = batch.statement() else {
        return false;
    };
    if actual != expected {
        return false;
    }
    let ctx = &batch.context;
    let Ok(root) = leaf(ctx, 0, ctx.seats.next_power_of_two(), &batch.rows) else {
        return false;
    };
    root.root == expected.roster && quorum(root.signed, root.total)
}

fn main() -> io::Result<()> {
    let files: Vec<_> = env::args_os().skip(1).collect();
    if files.is_empty() || !files.len().is_multiple_of(2) {
        return Err(io::Error::other(
            "usage: witness_check STATEMENT BATCH [STATEMENT BATCH ...]",
        ));
    }
    for pair in files.chunks_exact(2) {
        let valid = agrees(&fs::read(&pair[0])?, &fs::read(&pair[1])?);
        println!("{}", if valid { "accept" } else { "reject" });
    }
    Ok(())
}
