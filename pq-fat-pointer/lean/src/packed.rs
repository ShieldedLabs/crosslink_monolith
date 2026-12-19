//! The BLAKE3 proof is witness data. Only the recursive VM proof leaves the prover.
use super::*;

/// Select the recursive BLAKE3 guest once, before calling `init`, `prove` or
/// `verify`. This mode has its own fixed bytecode and verifier identity.
pub fn use_packed() -> Result<()> {
    guest::BENCH_MODE
        .set(guest::Mode::Packed)
        .map_err(|_| anyhow!("guest already selected"))
}

pub(crate) fn active() -> bool {
    matches!(
        guest::BENCH_MODE.get(),
        Some(guest::Mode::Packed | guest::Mode::Batch)
    )
}

// The guest shape fixes both the number of records and the WHIR stack.
const _: () = assert!(GROUP * GROUPS == 565);
const STACK_LOG: usize = 18;
const FOLDED_COLUMNS: usize = (36 + 336) * 32;

fn prepare(h: &mut Hints) -> Result<()> {
    if h.calls.is_empty() {
        return Ok(());
    }
    let mut rows: Vec<_> = std::mem::take(&mut h.calls)
        .into_iter()
        .map(calls::Call::words)
        .collect();
    ensure!(rows.len() == 561, "unexpected BLINCS-128 compression count");
    rows.resize(GROUP * GROUPS, rows[0]);
    let mut hashes = Vec::with_capacity(GROUPS * 32);
    for part in rows.as_chunks::<GROUP>().0 {
        let mut data = Vec::with_capacity(GROUP * 36 * 8);
        for row in part {
            h.push("record", row.map(u64::from));
            for &w in row {
                data.extend_from_slice(&u64::from(w).to_le_bytes());
            }
        }
        hashes.extend_from_slice(&keccak256::hash(&data));
    }
    let (mut stream, paths) = native_blake3::recursive_witness(&rows, keccak256::hash(&hashes))?;
    let cap = FOLDED_COLUMNS + child::STREAM_CAP;
    ensure!(stream.len() <= cap, "packed proof exceeds guest stream");
    stream.resize(cap, F192::ZERO);
    h.cells("packed", stream);
    let (cfg, _, depth) = child::whir_levels(STACK_LOG, 1).unwrap();
    h.extend(child::merkle_hints(cfg.queries, &depth, 0, &paths));
    Ok(())
}

// Each job binds one index and width. All other positions follow from
// the roster tree, even where a single job folds several binary levels.
fn append(hints: &mut Hints, sub: Hints) {
    for (name, entries) in sub.streams {
        if name != "width" && name != "index" {
            for entry in entries {
                hints.cells(&name, entry);
            }
        }
    }
}
fn seat(batch: &pq_statement::Batch, start: u16) -> Result<Job> {
    let (mut job, _) = tree::signed_seat(batch, start)?;
    prepare(&mut job.hints)?;
    Ok(job)
}
fn branch(batch: &pq_statement::Batch, start: u16, width: u16) -> Result<Job> {
    let half = width / 2;
    tree::branch(
        &batch.context,
        &tree::subtree(batch, start, half)?,
        &tree::subtree(batch, start + half, half)?,
    )
}

pub(super) fn build(
    batch: &pq_statement::Batch,
    start: u16,
    width: u16,
    input: Option<&std::path::Path>,
) -> Result<Vec<u8>> {
    let batched = crate::batch::active();
    if batched && width <= 8 && input.is_none() {
        return crate::batch::leaf(batch, start, width)?.run(false);
    }
    if width == 1 {
        ensure!(!batched, "join requires at least two seats");
        return seat(batch, start)?.run(false);
    }
    if width == 2 && input.is_none() {
        let mut job = branch(batch, start, width)?;
        for i in 0..2 {
            append(&mut job.hints, seat(batch, start + i)?.hints);
        }
        return job.run(false);
    }
    let leaf_width = if batched { 8 } else { 2 };
    merge(batch, start, width, input, (width / leaf_width).clamp(2, 8))
}

pub(super) fn merge(
    batch: &pq_statement::Batch,
    start: u16,
    width: u16,
    input: Option<&std::path::Path>,
    fan: u16,
) -> Result<Vec<u8>> {
    ensure!(
        matches!(fan, 2 | 4 | 8) && width.is_power_of_two() && width >= fan,
        "expected 2, 4 or 8 equal subtrees"
    );
    let mut job = branch(batch, start, width)?;
    let hints = &mut job.hints;
    let unit = width / fan;
    hints.cells("unit", vec![cells::count(unit.into())]);
    let mut span = width / 2;
    while span > unit {
        for i in 0..width / span {
            append(hints, branch(batch, start + i * span, span)?.hints);
        }
        span /= 2;
    }
    for i in 0..fan {
        let s = start + i * unit;
        let child = tree::subtree(batch, s, unit)?;
        let proof = match input {
            Some(dir) => std::fs::read(dir.join(format!("node-{s}-{unit}")))?,
            None => build(batch, s, unit, None)?,
        };
        job.children
            .push((tree::claim(&batch.context, &child), proof));
    }
    job.run(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pq_statement::Batch;

    // The guest is selected exactly once per process, so run this test
    // in isolation. Mutate the advice after all native checks have run.
    #[test]
    #[ignore = "requires a separate process for the packed guest"]
    fn packed_guest_constraints() -> Result<()> {
        use_packed()?;
        init();
        let batch: Batch = bincode::deserialize(include_bytes!("../tests/vectors/pair.batch"))?;
        let job = seat(&batch, 0)?;
        let execute = |hints| {
            Job {
                hints,
                claim: job.claim,
                children: vec![],
            }
            .run(true)
        };
        execute(job.hints.clone())?;
        for (name, row, col) in [
            ("record", 0, 0),          // key
            ("record", 128, 8),        // message word
            ("record", 253, 24),       // counter
            ("record", 560, 27),       // flags
            ("record", 564, 35),       // padded output
            ("packed", 0, 0),          // WHIR root
            ("packed", 0, 2),          // out-of-domain value
            ("packed", 0, 5),          // first round polynomial
            ("packed", 0, 33),         // folded input bit
            ("packed", 0, 33 + 1152),  // folded carry
            ("packed", 0, 33 + 11904), // first slice
            ("merkle_leaf_rows", 0, 0),
            ("merkle_children", 0, 0),
            ("bytes", 12, 1),
            ("carry", 0, 0),
            ("bsig", 0, 0),
            ("wdigits", 0, 0),
            ("selected", 0, 0),
        ] {
            let mut h = job.hints.clone();
            let (_, stream) = h.streams.iter_mut().find(|(k, _)| k == name).unwrap();
            stream[row][col] += F192::ONE;
            ensure!(
                execute(h).is_err(),
                "guest accepted modified {name}[{row}][{col}]"
            );
        }
        Ok(())
    }
}
