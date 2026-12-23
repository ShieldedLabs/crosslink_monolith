//! One BLAKE3 sumcheck and WHIR commitment per aligned subtree of up to eight seats.
use super::*;
use pq_statement::Batch;

pub(super) fn active() -> bool {
    guest::BENCH_MODE.get() == Some(&guest::Mode::Batch)
}

/// Select the optimized guest before initialization or verification.
pub fn use_batch() -> Result<()> {
    ensure!(
        *guest::BENCH_MODE.get_or_init(|| guest::Mode::Batch) == guest::Mode::Batch,
        "another guest already selected"
    );
    Ok(())
}

const CALLS: usize = 561;
const CHUNK: usize = 17;
const _: () = assert!(CHUNK * 33 == CALLS);
fn dummy() -> native_blake3::Call {
    let mut row = [0; 36];
    let output = native_blake3::compress(&[0; 28]);
    row[28..].copy_from_slice(&output);
    row
}

// Return the compression calls in heap order with index zero reserved.
// Compute claimed outputs independently through the reference roster tree.
fn roster_calls(batch: &Batch, start: u16, width: u16) -> Result<Vec<native_blake3::Call>> {
    let mut rows = vec![dummy(); usize::from(width) * 2];
    let leaf_key = roster_key("leaf");
    let node_key = roster_key("node");
    for pos in (1..2 * width).rev() {
        let span = width >> pos.ilog2();
        let at = start + (pos - (1 << pos.ilog2())) * span;
        let i = usize::from(pos);
        let mut row = [0; 36];
        if span == 1 {
            let Some(seat) = batch.rows.get(usize::from(at)) else {
                continue;
            };
            row[..8].copy_from_slice(&leaf_key);
            row[8..20].copy_from_slice(&tree::words::<12>(&seat.key));
            row[20] = seat.stake;
            row[26] = 56;
        } else {
            row[..8].copy_from_slice(&node_key);
            for side in 0..2 {
                let child = tree::subtree(batch, at + side * (span / 2), span / 2)?;
                let offset = 8 + 8 * usize::from(side);
                row[offset..offset + 8].copy_from_slice(&tree::words::<8>(&child.root));
            }
            row[26] = 64;
        }
        row[27] = 75;
        let node = tree::subtree(batch, at, span)?;
        row[28..].copy_from_slice(&tree::words::<8>(&node.root));
        rows[i] = row;
    }
    Ok(rows)
}

fn prepare(batch: &Batch, start: u16, width: u16) -> Result<(Job, Vec<native_blake3::Call>)> {
    ensure!(matches!(width, 1 | 2 | 4 | 8), "invalid batch width");
    let mut rows = Vec::with_capacity(usize::from(width) * (CALLS + 2));
    let node = tree::subtree(batch, start, width)?;
    let ctx = &batch.context;
    let mut job = Job {
        claim: tree::claim(ctx, &node),
        hints: Hints::default(),
        children: vec![],
    };
    let h = &mut job.hints;
    let identity = tree::words::<8>(&ctx.vote.identity());
    for i in start..start + width {
        let seat = batch.rows.get(usize::from(i));
        h.push("selected", [u64::from(ctx.selected(i))]);
        h.push("stake", [seat.map_or(0, |s| u64::from(s.stake))]);
        if let Some(s) = seat {
            h.push("stake_bits", (0..32).map(|b| u64::from((s.stake >> b) & 1)));
            h.cells("pk", cells::pack_bytes(&s.key));
            if let Some(sig) = &s.signature {
                let pk = tree::words::<12>(&s.key);
                ensure!(
                    blincs::verify_blincs(h, pk, identity, sig) == pk[8..],
                    "invalid BLINCS witness"
                );
                ensure!(
                    h.calls.len() == CALLS,
                    "unexpected BLINCS-128 compression count"
                );
                rows.extend(h.calls.drain(..).map(calls::Call::words));
                continue;
            }
        }
        // Unselected and padding seats make no signature lookups.
        rows.resize(rows.len() + CALLS, dummy());
    }
    h.push("totals", [node.total, node.signed]);
    h.push("roster", tree::words::<8>(&node.root).map(u64::from));
    tree::weight(h, node.total);
    tree::weight(h, node.signed);
    tree::finish(h, ctx, &node)?;
    Ok((job, rows))
}

pub(super) fn leaf(batch: &Batch, start: u16, width: u16) -> Result<Job> {
    let (mut job, mut rows) = prepare(batch, start, width)?;
    let h = &mut job.hints;
    let mut hashes = Vec::with_capacity((rows.len() / CHUNK + 1) * 32);
    let mut emit = |bytes: &[u8]| {
        hashes.extend_from_slice(&keccak256::hash(bytes));
        h.cells("record", cells::pack_bytes(bytes));
    };
    for seat in rows.as_chunks::<CALLS>().0 {
        let mut data = Vec::with_capacity(CALLS * 144);
        for col in 0..9 {
            for row in seat {
                for x in &row[4 * col..4 * col + 4] {
                    data.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
        for bytes in data.as_chunks::<{ CHUNK * 144 }>().0 {
            emit(bytes);
        }
    }
    let tail = roster_calls(batch, start, width)?;
    let bytes: Vec<_> = tail
        .as_flattened()
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    emit(&bytes);
    rows.extend(tail);
    let (mut stream, paths) = native_blake3::batch_witness(&rows, keccak256::hash(&hashes))?;
    let cap = 11904 + child::STREAM_CAP;
    ensure!(stream.len() <= cap, "batch proof exceeds guest stream");
    stream.resize(cap, F192::ZERO);
    job.hints.cells("packed", stream);
    let (cfg, _, depth) = child::whir_levels(18 + width.ilog2() as usize, 1).unwrap();
    job.hints
        .extend(child::merkle_hints(cfg.queries, &depth, 0, &paths));
    Ok(job)
}

/// Join a chosen number of equally sized, consecutive worker proofs.
pub fn join_batch(
    batch: &Batch,
    start: u16,
    width: u16,
    dir: &std::path::Path,
    fan: u16,
) -> Result<Vec<u8>> {
    ensure!(active(), "select the batch guest first");
    batch.statement().map_err(anyhow::Error::msg)?;
    tree::subtree(batch, start, width)?;
    packed::merge(batch, start, width, Some(dir), fan)
}

/// Trace a single selected vote without allocating an execution proof.
/// The vote's message hashes the public key, as in the u32 batches.
pub fn signature_calls(
    key: &[u8],
    identity: [u8; 32],
    signature: &[u8],
) -> Result<Vec<native_blake3::Call>> {
    named_calls(key, identity, key, signature)
}

/// The v5 trace, where the vote's message hashes the finalizer's name.
pub fn finalizer_calls(
    key: &[u8],
    identity: [u8; 32],
    finalizer: &[u8; 32],
    signature: &[u8],
) -> Result<Vec<native_blake3::Call>> {
    named_calls(key, identity, finalizer, signature)
}

fn named_calls(
    key: &[u8],
    identity: [u8; 32],
    name: &[u8],
    signature: &[u8],
) -> Result<Vec<native_blake3::Call>> {
    ensure!(
        key.len() == 48 && signature.len() == 6656,
        "bad signature trace input"
    );
    let mut trace = Vec::with_capacity(CALLS);
    let pk = tree::words::<12>(key);
    let name: Vec<_> = name
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| u32::from_le_bytes(w))
        .collect();
    let identity = tree::words::<8>(&identity);
    let root = blincs::verify_named(&mut trace, pk, identity, &name, signature);
    ensure!(root == pk[8..] && trace.len() == CALLS, "invalid signature");
    Ok(trace)
}

/// Advice for the experimental single-commitment backend. The engine
/// generates the BLAKE3 reduction and the memory image from these calls.
pub struct EngineAdvice {
    pub streams: Vec<(String, Vec<Vec<F192>>)>,
    pub calls: Vec<native_blake3::Call>,
}

pub fn engine_advice(batch: &Batch) -> Result<EngineAdvice> {
    ensure!(active(), "select the batch witness format first");
    batch.statement().map_err(anyhow::Error::msg)?;
    let width = batch.context.seats.next_power_of_two();
    let (mut job, mut calls) = prepare(batch, 0, width)?;
    calls.extend(roster_calls(batch, 0, width)?);
    job.hints
        .cells("identity", hash_to_scalars(&job.claim.identity).to_vec());
    job.hints.cells("end", vec![cells::count(job.claim.end)]);
    Ok(EngineAdvice {
        streams: job.hints.streams,
        calls,
    })
}

pub fn engine_public(statement: &pq_statement::Statement) -> Result<[F192; 2]> {
    let ctx = &statement.context;
    ctx.check().map_err(anyhow::Error::msg)?;
    let node = pq_statement::Node {
        start: 0,
        width: ctx.seats.next_power_of_two(),
        root: statement.roster,
        total: 0,
        signed: 0,
    };
    let c = tree::claim(ctx, &node);
    let mut input = c.identity.to_vec();
    input.extend(cells::cell_bytes([cells::count(c.end)]));
    input.extend(c.digest);
    Ok(hash_to_scalars(&keccak256::hash(&input)))
}

/// Derivation key embedded as a constant in the native engine's vote guest.
pub fn roster_key(tag: &str) -> [u32; 8] {
    tree::context_key(&format!("crosslink_zkp_epoch 2026-12-18 roster {tag} v1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "guest selection requires a separate process"]
    fn flat_calls_match_guest_lookups() -> Result<()> {
        use_batch()?;
        let batch: Batch = bincode::deserialize(include_bytes!("../tests/vectors/pair.batch"))?;
        let identity = batch.context.vote.identity();
        let mut checked = 0;
        for seat in &batch.rows {
            let Some(sig) = &seat.signature else { continue };
            let pk = tree::words::<12>(&seat.key);
            let mut guest = Hints::default();
            let root = blincs::verify_blincs(&mut guest, pk, tree::words(&identity), sig);
            assert_eq!(root, pk[8..]);
            let expected: Vec<_> = guest.calls.into_iter().map(calls::Call::words).collect();
            assert_eq!(expected.len(), CALLS);
            assert_eq!(signature_calls(&seat.key, identity, sig)?, expected);
            let mut bad = sig.clone();
            bad[0] ^= 1;
            assert!(signature_calls(&seat.key, identity, &bad).is_err());
            checked += 1;
        }
        assert!(checked > 0);
        Ok(())
    }

    #[test]
    #[ignore = "guest selection requires a separate process"]
    fn batch_guest_constraints() -> Result<()> {
        use_batch()?;
        init();
        let batch: Batch = bincode::deserialize(include_bytes!("../tests/vectors/pair.batch"))?;
        let job = leaf(&batch, 0, 2)?;
        let execute = |hints| {
            Job {
                hints,
                claim: job.claim,
                children: vec![],
            }
            .run(true)
        };
        execute(job.hints.clone())?;
        // Tamper with advice after both native verifiers have succeeded.
        let folded = 3 + 3 * 11;
        for (name, row, col) in [
            ("record", 0, 0),
            ("record", 33, 0),
            ("record", 65, 152),
            ("record", 66, 9),
            ("record", 66, 35),
            ("packed", 0, 0),
            ("packed", 0, 2),
            ("packed", 0, 3),
            ("packed", 0, folded),
            ("packed", 0, folded + 1152),
            ("packed", 0, folded + 11903),
            ("packed", 0, folded + 11904),
            ("merkle_leaf_rows", 0, 0),
            ("merkle_children", 0, 0),
            ("idx", 561, 0),
            ("pk", 1, 2),
            ("sig", 1, 415),
            ("kdigits", 4, 2),
            ("ranks", 4, 0),
            ("bbits", 1, 0),
            ("selected", 1, 0),
            ("stake_bits", 1, 0),
            ("totals", 0, 1),
            ("slack", 0, 0),
            ("roster", 0, 3),
        ] {
            let mut h = job.hints.clone();
            let (_, entries) = h.streams.iter_mut().find(|(k, _)| k == name).unwrap();
            entries[row][col] += F192::ONE;
            ensure!(execute(h).is_err(), "accepted altered {name}[{row}][{col}]");
        }
        Ok(())
    }
}
