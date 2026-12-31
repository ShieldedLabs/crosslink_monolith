//! Flat profile for BLINCS votes with layers of height 14 and 20 and
//! 64-bit stakes. No fallback to any other signature shape.
//! The extracted portable driver lives in engine/compact. Its native
//! cryptographic backend below still needs separate correspondence proofs.
use super::*;
use compact::Kernel;
use pq_statement::compact::{self as wire, ROW};
use verifier::Read;

mod binding;
mod decode;
#[cfg(test)]
mod decode_tests;
mod geometry;
mod intro;
#[cfg(test)]
mod intro_tests;
mod level;
#[cfg(test)]
mod level_tests;
mod ood;
mod outer;
pub(super) mod paths;
mod phase;

const _: () = assert!(decode::BYTES == wire::STATEMENT);
const _: () = assert!(geometry::CALLS_PER_SIGNER == CALLS);

pub const MARKER: [u8; 8] = compact::V5_MARKER;
pub const HEADER: usize = 12;
pub const RATE: usize = 1;
const PARAMETERS: [u8; 4] = [1, 1, 0, 0];

pub(super) fn iv() -> Digest {
    Digest(compact::v5_initial_domain())
}

// The field-to-struct mapping is checked against the existing bincode codec.
// Admission (including vote and bitmap validity) remains in instance().
fn decode_statement(raw: &[u8]) -> Option<Statement> {
    let f = decode::statement(raw)?;
    Some(Statement {
        context: pq_statement::Context {
            vote: pq_statement::Vote {
                namespace: f.namespace,
                tfc_hash: f.tfc_hash,
                height: f.height,
                round: f.round,
            },
            seats: f.seats,
            bitmap: f.bitmap,
        },
        roster: f.roster,
    })
}

const _: () = assert!(paths::ROW == ROW && paths::HINT == wire::HINT);

fn instance(st: &Statement, rows: &[u8], hints: &[u8]) -> Result<Instance> {
    st.context.check().map_err(anyhow::Error::msg)?;
    let paths = paths::read_vec(
        usize::from(st.context.seats),
        &st.context.bitmap,
        rows,
        hints,
    )
    .map_err(|e| {
        anyhow::Error::msg(match e {
            paths::Error::Roster => "wrong roster length",
            paths::Error::PartialHint => "partial hint",
            paths::Error::MissingHint => "missing hint",
            paths::Error::HintCount => "wrong hint count",
        })
    })?;
    Ok(Instance {
        key: words(&st.context.vote.identity()),
        paths,
        seed: Digest(
            compact::statement_hash(&wire::encode(st), rows, hints)
                .ok_or_else(|| anyhow::anyhow!("oversized statement hash input"))?,
        ),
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
    ensure!(compact::standard_root(rows) == st.roster, "wrong roster");
    Ok((instance(st, rows, hints)?, tail))
}

pub(super) fn witness(batch: &wire::Batch) -> Result<(Statement, Vec<u8>, SignatureCalls)> {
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
                .map(|sig| crate::signature_trace::finalizer_calls(&row.key, identity, &row.finalizer, sig))
        })
        .collect::<Result<_>>()?;
    let signed = batch.rows.iter().filter_map(|row| row.signature.as_ref());
    for (sig, calls) in signed.zip(&signatures) {
        push_hint(&mut data, sig, calls)?;
    }
    Ok((st, data, signatures))
}

/// P and the salt, then the outputs of the selector, the last FORS fold and
/// the last node of each layer.
pub(super) fn push_hint(data: &mut Vec<u8>, signature: &[u8], calls: &[Call]) -> Result<()> {
    ensure!(calls.len() == CALLS, "wrong signature trace length");
    let (p, salt, _) = crate::signature_trace::parts(signature)?;
    data.extend(p);
    data.extend(salt);
    for (index, n) in [(3, 8), (150, 4), (274, 4), (404, 4)] {
        for word in &calls[index][28..28 + n] {
            data.extend(word.to_le_bytes());
        }
    }
    Ok(())
}

/// Generate the flat proof. Always verify the returned bytes independently.
/// The optional workspace is reusable across jobs.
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

/// Screen a relay input with the unchanged standalone verifier before
/// recovering its advice. Native::equations requires the event walk and
/// the complete arithmetic replay to return identical Reads. Repeating
/// only the deterministic walk on these same bytes therefore yields the
/// checked tape. No caller-provided seed, count or cached state is used.
pub(super) fn verified_advice<'a>(
    st: &Statement,
    packet: &'a [u8],
) -> Result<(&'a [u8], Instance, Read)> {
    ensure!(verify(&wire::encode(st), packet), "invalid child proof");
    let data = body(packet)?;
    let (ctx, tail) = parse(st, data)?;
    let tape = walk(ctx.paths.len(), ctx.seed, tail)?;
    Ok((&data[..data.len() - tail.len()], ctx, tape))
}

/// Pin the independent chain context as well as verifying the full proof.
/// The expected and supplied statements both have the 238-byte encoding.
pub fn verify_for(expected: &[u8], pin_bitmap: bool, statement: &[u8], packet: &[u8]) -> bool {
    compact::verify_for::<Native>(5, 1, &PARAMETERS, expected, pin_bitmap, statement, packet)
}

/// Only the first pass can construct a tape with its exact original suffix.
/// The fields and both passes are defined in the extracted binding module.
pub type Tape = binding::Tape<Read>;

struct Solver;

impl binding::Replay for Solver {
    type Values = Read;
    type Statement = Statement;
    type Instance = Instance;

    fn walk(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Read> {
        walk(count, Digest(seed), tail).ok()
    }

    fn decode(st: &[u8]) -> Option<Statement> {
        decode_statement(st)
    }

    fn instance(st: Statement, rows: &[u8], hints: &[u8]) -> Option<Instance> {
        instance(&st, rows, hints).ok()
    }

    fn solve(ctx: Instance, tail: &[u8]) -> Option<Read> {
        read_equations(&ctx, tail).ok()
    }
}

/// This adapter uses the local WHIR verifier. Its two traversals check
/// the schedule and the equations against identical submitted bytes.
pub struct Native;

impl Kernel for Native {
    type Tape = Tape;

    fn read(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Tape> {
        binding::read::<Solver>(count, seed, tail)
    }

    fn equations(st: &[u8], rows: &[u8], hints: &[u8], events: Tape) -> bool {
        binding::equations::<Solver>(st, rows, hints, events)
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

use intro::{draw, rounds};

impl intro::Reader for Transcript<'_> {
    type Error = verifier::VerifierError;

    fn sample_one(&mut self) {
        self.sample();
    }

    fn values(&mut self, count: usize) -> std::result::Result<(), Self::Error> {
        self.next_scalars(count).map(|_| ())
    }
}

impl geometry::Sampler for Transcript<'_> {
    fn sample_words(&mut self) -> (u64, u64, u64) {
        let x = self.sample();
        (x.c0, x.c1, x.c2)
    }
}

fn positions(t: &mut Transcript<'_>, depth: usize, count: usize) -> Result<Vec<u64>> {
    geometry::positions(t, depth, count).map_err(|error| match error {
        geometry::PositionError::Depth => anyhow::anyhow!("position depth"),
        geometry::PositionError::Index => anyhow::anyhow!("position index"),
    })
}

// Keep the actual callback errors and the original transcript. The phase
// controller owns the query vector only until merkle authenticates it.
impl phase::Reader for Transcript<'_> {
    type Error = anyhow::Error;
    type Root = Digest;
    type Indices = Vec<u64>;

    fn rounds(&mut self, count: usize, width: usize) -> Result<()> {
        rounds(self, count, width)?;
        Ok(())
    }

    fn values(&mut self, count: usize) -> Result<()> {
        intro::Reader::values(self, count)?;
        Ok(())
    }

    fn block(&mut self, remaining: usize) -> Result<Digest> {
        Ok(ood::read(self, remaining)?)
    }

    fn nonce(&mut self, bits: u32) -> Result<()> {
        self.grind_check(bits)?;
        Ok(())
    }

    fn positions(&mut self, depth: usize, count: usize) -> Result<Vec<u64>> {
        positions(self, depth, count)
    }

    fn draw_one(&mut self) {
        draw(self, 1);
    }

    fn open(
        &mut self,
        root: Digest,
        depth: usize,
        positions: Vec<u64>,
        words: usize,
        padded: usize,
    ) -> Result<()> {
        self.merkle(root, depth, &positions, words, padded)?;
        Ok(())
    }
}

impl outer::Reader for Transcript<'_> {
    type Error = anyhow::Error;
    type Root = Digest;
    type Schedule = level::Schedule;

    fn schedule(
        &mut self,
        mu: usize,
        lanes: usize,
        index: usize,
        length: usize,
        count: usize,
    ) -> Result<level::Schedule> {
        level::schedule(mu, lanes, index, length, count).ok_or_else(|| anyhow::anyhow!("level"))
    }

    fn phase(
        &mut self,
        root: &Digest,
        schedule: level::Schedule,
        count: usize,
    ) -> Result<Option<Digest>> {
        phase::run(self, *root, schedule, count)
    }
}

fn walk(n: usize, seed: Digest, tail: &[u8]) -> Result<Read> {
    let (log, _block, groups, high, mu, lanes) =
        geometry::shape(n).ok_or_else(|| anyhow::anyhow!("signers"))?;
    let counts = verifier::whir_queries(mu, RATE).ok_or_else(|| anyhow::anyhow!("shape"))?;
    let mut t = Transcript::new(tail, iv(), seed, true);
    let root = ood::read(&mut t, mu)?;
    intro::run(&mut t, log, high, groups)?;
    outer::run(&mut t, root, mu, lanes, counts)?;
    Ok(t.finish()?)
}
