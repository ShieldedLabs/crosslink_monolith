//! A single proof over the WHIR openings of an ordered set of flat votes.
//! The public reductions, transcript and terminal checks run natively.
//! The parent proves the child Merkle paths and their row equations using
//! the same standard BLAKE3 circuit and WHIR backend as a flat vote.
mod tree;
pub mod v5;

use super::{Call, HashLayout, MAX_BYTES, Opening, prove_stack, reduce_stack, witness_with};
use anyhow::{Result, anyhow, ensure};
use pq_statement::Statement;
use rayon::prelude::*;
use std::time::Instant;
use tree::{Forest, Tree};
use verifier::{Digest, E, RowChecks};

const MAX_CHILDREN: usize = 8;
// Bind the entire ordered public statement and every byte of each child
// reduction, including the projected row values, before the parent commits.
fn seed(rate: usize, statements: &[Statement], records: &[u8]) -> Result<Digest> {
    let mut bytes = vec![rate as u8, statements.len() as u8];
    for s in statements {
        let encoded = bincode::serialize(s)?;
        bytes.extend((encoded.len() as u64).to_le_bytes());
        bytes.extend(encoded);
    }
    bytes.extend((records.len() as u64).to_le_bytes());
    bytes.extend_from_slice(records);
    Ok(Digest(proof_hash::hash(&proof_hash::MERGE, &bytes)))
}

struct Child {
    prefix: usize,
    batches: Vec<E>,
    trees: Vec<Tree>,
    // Retain each tree's allocation until the witness has been packed.
    traces: Vec<Vec<Call>>,
}

fn finish_child(
    rate: usize,
    proof: &[u8],
    supplied: Option<&[E]>,
    opening: Opening<'_, impl Fn(&[E]) -> E>,
) -> Result<Child> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = opening;
    let requests = verifier::reduce_whir_for_merge(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        rate,
        target,
        root,
        &basis,
        supplied,
    )?;
    let prefix = proof.len() - transcript.path_bytes();
    let paths = transcript.finish()?.openings;
    ensure!(
        paths.len()
            == if supplied.is_none() {
                requests.len()
            } else {
                0
            },
        "unexpected opening count"
    );
    let mut trees = Vec::new();
    let mut traces = Vec::new();
    let mut batches = Vec::new();
    for (level, request) in requests.into_iter().enumerate() {
        if let RowChecks::Batched { value, .. } = request.checks {
            batches.push(value);
        }
        let (tree, trace) = Tree::build(request, paths.get(level).map(Vec::as_slice))?;
        trees.push(tree);
        if !trace.is_empty() {
            traces.push(trace);
        }
    }
    Ok(Child {
        prefix,
        batches,
        trees,
        traces,
    })
}

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (x, rest) = data
        .split_at_checked(size)
        .ok_or_else(|| anyhow!("short merge proof"))?;
    *data = rest;
    Ok(x)
}

fn read_batches(data: &mut &[u8], count: usize) -> Result<Vec<E>> {
    Ok(take(data, count * 24)?
        .as_chunks::<24>()
        .0
        .iter()
        .map(|cell| {
            let [a, b, c] = super::words(cell);
            E::new(a, b, c)
        })
        .collect())
}

fn forest(trees: Vec<Tree>) -> Result<Forest> {
    let forest = Forest(trees);
    ensure!(
        (1..=1 << 18).contains(&forest.active()),
        "unsupported authentication trace size"
    );
    Ok(forest)
}
fn shape(statements: &[Statement]) -> Result<(usize, Option<usize>)> {
    ensure!(
        (2..=MAX_CHILDREN).contains(&statements.len()),
        "expected 2 to 8 children"
    );
    let mut log = None;
    let mut lanes = None;
    for s in statements {
        s.context.check().map_err(anyhow::Error::msg)?;
        let n: usize = s
            .context
            .bitmap
            .iter()
            .map(|x| x.count_ones() as usize)
            .sum();
        ensure!(n > 0, "empty bitmap");
        let active = n * super::CALLS;
        let shape = super::stack_shape(active);
        let mu = shape.mu;
        if log.is_none() {
            lanes = Some(shape.n_lanes);
        }
        if lanes != Some(shape.n_lanes) {
            lanes = None;
        }
        ensure!(log.is_none_or(|m| m == mu), "different stack sizes");
        log = Some(mu);
    }
    Ok((log.unwrap(), lanes))
}

/// Reuse the public dimensions across votes. Every use checks the
/// ordered statements and derives the actual authentication layout.
struct MergePlan {
    rate: usize,
    mu: usize,
    lanes: Option<usize>,
    count: usize,
    batch_count: usize,
}

impl MergePlan {
    fn new(statements: &[Statement], rate: usize) -> Result<Self> {
        let (mu, lanes) = shape(statements)?;
        let batch_count = verifier::derive_config(mu, rate)?.folds.len() - 1;
        Ok(Self {
            rate,
            mu,
            lanes,
            count: statements.len(),
            batch_count,
        })
    }

    fn check(&self, statements: &[Statement]) -> Result<()> {
        ensure!(
            self.count == statements.len() && shape(statements)? == (self.mu, self.lanes),
            "statements do not match merge dimensions"
        );
        Ok(())
    }

    fn assemble(
        &self,
        statements: &[Statement],
        mut cert: Vec<u8>,
        trees: Vec<Tree>,
        traces: Vec<Vec<Call>>,
        iv: Digest,
        start: Instant,
    ) -> Result<Vec<u8>> {
        let seed = seed(self.rate, statements, &cert)?;
        let ctx = forest(trees)?;
        // Index the original calls in forest order. Moving the calls into
        // one vector per child and then into a second vector for the forest
        // would copy every authentication block twice.
        let mut calls = Vec::with_capacity(ctx.active());
        for trace in &traces {
            calls.extend(trace.iter());
        }
        ensure!(calls.len() == ctx.active(), "missing authentication calls");
        let stride = ctx.groups() << ctx.block_log();
        let stack = witness_with(ctx.active(), stride, |i| calls[i])?;
        drop(calls);
        drop(traces);
        let prep = start.elapsed();
        let (c, h, w, end) = prove_stack(&ctx, iv, seed, self.rate, stack, &mut cert, None, start)?;
        eprintln!(
            "children={} mu={} calls={} prep_ms={:.3} commit_ms={:.3} hash_ms={:.3} links_ms={:.3} open_ms={:.3} auth_ms={:.3} prove_ms={:.3}",
            self.count,
            self.mu,
            ctx.active(),
            prep.as_secs_f64() * 1000.,
            (c - prep).as_secs_f64() * 1000.,
            (h - c).as_secs_f64() * 1000.,
            (w - h).as_secs_f64() * 1000.,
            (end - w).as_secs_f64() * 1000.,
            (end - prep).as_secs_f64() * 1000.,
            end.as_secs_f64() * 1000.
        );
        Ok(cert)
    }
}
