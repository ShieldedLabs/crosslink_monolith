//! M3 conformance fixtures only. This module is compiled in a scratch copy
//! of the engine. No verifier accepts a configuration selected by the proof.
use super::*;
use anyhow::bail;
use bincode::Options;
use std::{env, fs};

const TAG: [u8; 8] = *b"CFP\x04\x01\x01\0\0";
const RATE: usize = 1;

fn iv(tag: &[u8; 8]) -> Digest {
    Digest(proof_hash::label(
        &[b"Crosslink flat WHIR BLAKE3".as_slice(), tag].concat(),
    ))
}

fn frame(body: &[u8]) -> Result<Vec<u8>> {
    ensure!(body.len() <= MAX_BYTES - 12, "oversize");
    let mut packet = TAG.to_vec();
    packet.extend(u32::try_from(body.len())?.to_le_bytes());
    packet.extend(body);
    Ok(packet)
}

fn parse(packet: &[u8]) -> Result<&[u8]> {
    ensure!((12..=MAX_BYTES).contains(&packet.len()), "frame length");
    ensure!(packet[..8] == TAG, "unsupported configuration");
    let size = u32::from_le_bytes(packet[8..12].try_into()?);
    ensure!(size as usize == packet.len() - 12, "payload length");
    Ok(&packet[12..])
}

fn generate(batch: &Batch) -> Result<Vec<u8>> {
    let start = Instant::now();
    let (s, mut body, calls) = prepare(batch)?;
    let (ctx, _) = Instance::parse(&s, &body)?;
    let stride = ctx.groups() << ctx.block_log();
    let stack = witness_stack(&calls, ctx.active(), stride)?;
    drop(calls);
    prove_stack(
        &ctx,
        iv(&TAG),
        ctx.seed,
        RATE,
        stack,
        &mut body,
        None,
        start,
    )?;
    frame(&body)
}

fn check_inner(s: &Statement, body: &[u8], domain: Digest) -> Result<()> {
    let (ctx, tail) = Instance::parse(s, body)?;
    verify_opening(reduce_stack(&ctx, tail, domain, ctx.seed)?, RATE)
}

fn check(s: &Statement, packet: &[u8]) -> Result<()> {
    check_inner(s, parse(packet)?, iv(&TAG))
}

// Check the digest and first challenge separately from final acceptance.
// Lean recomputes them from the actual packet.
fn compare(s: &Statement, packet: &[u8], legacy: &[u8]) -> Result<Vec<u8>> {
    check(s, packet)?;
    let body = parse(packet)?;
    let (ctx, tail) = Instance::parse(s, body)?;
    verify_at(s, legacy, RATE)?;
    ensure!(check(s, &frame(legacy)?).is_err(), "relabelled v3");
    ensure!(verify_at(s, body, RATE).is_err(), "stripped v4");
    let mut t = Transcript::new(tail, iv(&TAG), ctx.seed, true);
    t.next_digest()?;
    let first = t.sample().to_bytes();
    let mut vector = iv(&TAG).0.to_vec();
    vector.extend(first);
    for i in 3..=5 {
        let mut other = TAG;
        other[i] ^= 1;
        let mut altered = packet.to_vec();
        altered[..8].copy_from_slice(&other);
        ensure!(parse(&altered).is_err(), "header byte {i}");
        // Keep every proof byte fixed. Only the initial domain changes.
        ensure!(check_inner(s, body, iv(&other)).is_err(), "domain byte {i}");
        let mut t = Transcript::new(tail, iv(&other), ctx.seed, true);
        t.next_digest()?;
        ensure!(first != t.sample().to_bytes(), "challenge byte {i}");
    }
    Ok(vector)
}

pub fn run() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let codec = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes();
    match args.as_slice() {
        [cmd, batch, file] if cmd == "prove" => {
            let b = codec.deserialize(&fs::read(batch)?)?;
            fs::write(file, generate(&b)?)?;
        }
        [cmd, public, file, old, vector] if cmd == "compare" => {
            let s = codec.deserialize(&fs::read(public)?)?;
            let bytes = compare(&s, &fs::read(file)?, &fs::read(old)?)?;
            fs::write(vector, bytes)?;
        }
        _ => bail!("use prove BATCH V4 or compare STATEMENT V4 V3 VECTOR"),
    }
    Ok(())
}
