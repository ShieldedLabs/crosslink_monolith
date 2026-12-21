//! Experimental BLINCS-128 flat profile with 64-bit stakes. Version 5
//! changes both the envelope and transcript domain. No legacy fallback.
//! The extracted portable driver lives in engine/compact. Its native
//! cryptographic backend below still needs separate correspondence proofs.
use super::*;
use compact::Kernel;
use pq_statement::compact::{self as wire, Member, ROW};
use verifier::Read;

pub const MARKER: [u8; 8] = *b"CFP\x05\x01\x01\0\0";
pub const HEADER: usize = 12;
pub const RATE: usize = 1;
const PARAMETERS: [u8; 4] = [1, 1, 0, 0];

pub(super) fn iv() -> Digest {
    Digest(proof_hash::label(
        &[b"Crosslink flat WHIR BLAKE3".as_slice(), &MARKER].concat(),
    ))
}

fn instance(st: &Statement, rows: &[u8], hints: &[u8]) -> Result<Instance> {
    st.context.check().map_err(anyhow::Error::msg)?;
    ensure!(
        rows.len() == ROW * usize::from(st.context.seats),
        "wrong roster length"
    );
    let mut paths = Vec::new();
    let (mut slots, spare) = hints.as_chunks::<HINT>();
    ensure!(spare.is_empty(), "partial hint");
    for (i, row) in rows.chunks_exact(ROW).enumerate() {
        if st.context.selected(i as u16) {
            let (slot, rest) = slots
                .split_first()
                .ok_or_else(|| anyhow::anyhow!("missing hint"))?;
            slots = rest;
            paths.push(Path {
                pk: words(row),
                digest: words(slot),
                messages: std::array::from_fn(|j| words(&slot[32 + j * 16..])),
            });
        }
    }
    ensure!(!paths.is_empty() && slots.is_empty(), "wrong hint count");
    Ok(Instance {
        key: words(&st.context.vote.identity()),
        paths,
        seed: Digest(proof_hash::hash(
            &proof_hash::STATEMENT,
            &[wire::encode(st).as_slice(), rows, hints].concat(),
        )),
    })
}

/// A standalone proof contains its complete size. Child reductions have
/// their own length field and must go through the separate merge reader.
pub(super) fn body(packet: &[u8]) -> Result<&[u8]> {
    ensure!(
        (HEADER..=MAX_BYTES).contains(&packet.len()),
        "bad proof size"
    );
    ensure!(packet[..8] == MARKER, "bad v5 marker");
    let n = u32::from_le_bytes(packet[8..12].try_into()?) as usize;
    ensure!(packet.len() - HEADER == n, "bad v5 length");
    Ok(&packet[HEADER..])
}

/// The same checks apply to a standalone child and a public reduction.
/// This is only admission. The caller must enforce the remaining obligations.
pub(super) fn parse<'a>(st: &Statement, data: &'a [u8]) -> Result<(Instance, &'a [u8])> {
    ensure!(data.len() <= MAX_BYTES - HEADER, "oversize child payload");
    let (rows, hints, tail) = compact::admit(&wire::encode(st), data)
        .ok_or_else(|| anyhow::anyhow!("invalid v5 prefix"))?;
    ensure!(Native::root(rows) == st.roster, "wrong roster");
    Ok((instance(st, rows, hints)?, tail))
}

fn witness(batch: &wire::Batch) -> Result<(Statement, Vec<u8>, SignatureCalls)> {
    let st = batch.statement().map_err(anyhow::Error::msg)?;
    let identity = st.context.vote.identity();
    let mut data = Vec::with_capacity((ROW + HINT) * batch.rows.len());
    for seat in &batch.rows {
        data.extend(seat.member().map_err(anyhow::Error::msg)?.wire());
    }
    let signatures: SignatureCalls = batch
        .rows
        .par_iter()
        .filter_map(|row| {
            row.signature
                .as_ref()
                .map(|sig| crosslink_lean::signature_calls(&row.key, identity, sig))
        })
        .collect::<Result<_>>()?;
    for calls in &signatures {
        ensure!(calls.len() == CALLS, "wrong signature trace length");
        // Digest, FORS root and the first two hypertree roots, in order.
        for (index, n) in [(3, 8), (200, 4), (318, 4), (436, 4)] {
            for word in &calls[index][28..28 + n] {
                data.extend(word.to_le_bytes());
            }
        }
    }
    Ok((st, data, signatures))
}

/// Generate the flat proof. Always verify the returned bytes independently.
/// The optional workspace is reusable across jobs, just like the v3 API.
pub fn prove(
    batch: &wire::Batch,
    mut workspace: Option<&mut Workspace>,
) -> Result<(Statement, Vec<u8>)> {
    let start = Instant::now();
    let (st, mut data, signatures) = witness(batch)?;
    let (ctx, tail) = parse(&st, &data)?;
    ensure!(
        tail.is_empty() && signatures.len() == ctx.paths.len(),
        "wrong witness layout"
    );
    if let Some(w) = &mut workspace {
        w.release_unless_fits(ctx.active());
    }
    let stride = ctx.groups() << ctx.block_log();
    let stack = witness_stack(&signatures, ctx.active(), stride)?;
    drop(signatures);
    ensure!(
        stack.len() == ctx.shape().committed_len(),
        "wrong stack dimensions"
    );
    prove_stack(
        &ctx,
        iv(),
        ctx.seed,
        RATE,
        stack,
        &mut data,
        workspace,
        start,
    )?;
    ensure!(data.len() <= MAX_BYTES - HEADER, "oversize v5 proof");
    let mut packet = Vec::with_capacity(HEADER + data.len());
    packet.extend(MARKER);
    packet.extend((data.len() as u32).to_le_bytes());
    packet.extend(data);
    Ok((st, packet))
}

/// Standalone mathematical verification, without contextual authorization.
pub fn verify(statement: &[u8], packet: &[u8]) -> bool {
    compact::verify::<Native>(5, 1, &PARAMETERS, statement, packet)
}

/// Pin the independent chain context as well as verifying the full proof.
/// The expected and supplied statements both have the 238-byte encoding.
pub fn verify_for(expected: &[u8], pin_bitmap: bool, statement: &[u8], packet: &[u8]) -> bool {
    compact::verify_for::<Native>(5, 1, &PARAMETERS, expected, pin_bitmap, statement, packet)
}

/// A checked read with every scalar and opening, plus the original tail
/// for replay by the engine's equation checker. Only read can produce one.
pub struct Tape {
    values: Read,
    tail: Vec<u8>,
}

/// This adapter uses the optimized leanVM fork. Its two traversals check
/// the schedule and the equations against identical submitted bytes.
pub struct Native;

impl Kernel for Native {
    type Tape = Tape;
    fn root(rows: &[u8]) -> [u8; 32] {
        // The portable driver checks length, unique keys and nonzero weights
        // before dispatching. Keep this method total on other inputs too.
        if !rows.len().is_multiple_of(ROW) || rows.len() > 1024 * ROW {
            return [0; 32];
        }
        rows.chunks_exact(ROW)
            .map(Member::parse)
            .collect::<Result<Vec<_>, _>>()
            .and_then(|entries| wire::roster_digest(&entries))
            .unwrap_or_default()
    }

    fn read(st: &[u8], rows: &[u8], hints: &[u8], tail: &[u8]) -> Option<Tape> {
        let values = walk(st, rows, hints, tail).ok()?;
        Some(Tape {
            values,
            tail: tail.to_vec(),
        })
    }

    fn equations(st: &[u8], rows: &[u8], hints: &[u8], events: Tape) -> bool {
        let Ok(statement) = wire::decode(st) else {
            return false;
        };
        let Ok(ctx) = instance(&statement, rows, hints) else {
            return false;
        };
        read_equations(&ctx, &events.tail).is_ok_and(|r| r == events.values)
    }
}

pub(super) fn read_equations(ctx: &Instance, tail: &[u8]) -> Result<Read> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = reduce_stack(ctx, tail, iv(), ctx.seed)?;
    verifier::verify_whir(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        RATE,
        target,
        root,
        &basis,
    )?;
    Ok(transcript.finish()?)
}
fn draw(t: &mut Transcript<'_>, n: usize) {
    for _ in 0..n {
        t.sample();
    }
}

fn rounds(t: &mut Transcript<'_>, n: usize, width: usize) -> Result<()> {
    for _ in 0..n {
        t.next_scalars(width)?;
        t.sample();
    }
    Ok(())
}

// Read little-endian position bits one at a time. Retain repeated queries.
fn positions(t: &mut Transcript<'_>, depth: usize, count: usize) -> Vec<u64> {
    let mut qs = Vec::with_capacity(count);
    while qs.len() < count {
        let x = t.sample().to_bytes();
        for j in 0..(192 / depth).min(count - qs.len()) {
            let mut q = 0u64;
            for k in 0..depth {
                let i = j * depth + k;
                q |= u64::from(x[i / 8] >> (i % 8) & 1) << k;
            }
            qs.push(q);
        }
    }
    qs
}

fn walk(st: &[u8], rows: &[u8], hints: &[u8], tail: &[u8]) -> Result<Read> {
    let n = hints.len() / HINT;
    ensure!((1..=1024).contains(&n), "signers");
    let log = ((CALLS * n - 1).ilog2() as usize + 1).max(10);
    let block = (log - 4).max(10);
    let groups = (CALLS * n).div_ceil(1 << block);
    let high = (3 * groups - 1).ilog2() as usize + 1;
    let mu = block + 6 + high;
    let lanes = 3 * groups * (1 << (6 - high));
    let counts = verifier::whir_queries(mu, RATE).ok_or_else(|| anyhow::anyhow!("shape"))?;
    let seed = Digest(proof_hash::hash(
        &proof_hash::STATEMENT,
        &[st, rows, hints].concat(),
    ));
    let mut t = Transcript::new(tail, iv(), seed, true);
    let mut root = t.next_digest()?;
    draw(&mut t, mu);
    t.next_scalar()?;
    draw(&mut t, 1 + log);
    rounds(&mut t, log, 3)?;
    rounds(&mut t, 14, 2)?;
    t.next_scalars(3)?;
    draw(&mut t, 4);
    t.next_scalars(2)?;
    draw(&mut t, 1);
    rounds(&mut t, 8, 2)?;
    t.next_scalars(64)?;
    draw(&mut t, 64);
    rounds(&mut t, high, 2)?;
    t.next_scalars(64)?;
    draw(&mut t, 18 + log);
    rounds(&mut t, log, 2)?;
    t.next_scalars(32)?;
    draw(&mut t, 5);
    t.next_scalars(groups)?;
    draw(&mut t, 17);
    for (i, &count) in counts.iter().enumerate() {
        let folds = if i == 0 { 6 } else { 4 };
        let remaining = mu - (6 + i * 4);
        let depth = remaining + 1 + 3 * i;
        let words = if i == 0 { lanes } else { 48 };
        let last = i + 1 == counts.len();
        rounds(&mut t, folds, 2)?;
        let next = if last {
            t.next_scalars(1 << remaining)?;
            None
        } else {
            let d = t.next_digest()?;
            draw(&mut t, remaining);
            t.next_scalar()?;
            Some(d)
        };
        t.grind_check(17)?;
        let qs = positions(&mut t, depth, count);
        if !last {
            draw(&mut t, 1);
        }
        t.merkle(root, depth, &qs, words, if i == 0 { 64 } else { words })?;
        if let Some(d) = next {
            root = d;
        } else {
            rounds(&mut t, remaining, 2)?;
        }
    }
    Ok(t.finish()?)
}
