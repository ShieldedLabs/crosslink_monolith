//! Test-only v4 consumer of the translated portable driver's source.
//! The reader schedules the public transcript separately from the engine.
//! The equation stage replays the engine and checks the same complete tape.
use super::*;
use bincode::Options;
use rust_roster::{Kernel, verify as compact_verify};
use std::{env, fs, path::Path as FilePath};

const TAG: [u8; 8] = *b"CFP\x04\x01\x01\0\0";

fn iv() -> Digest {
    Digest(proof_hash::label(
        &[b"Crosslink flat WHIR BLAKE3".as_slice(), &TAG].concat(),
    ))
}

fn roster(rows: &[u8]) -> [u8; 32] {
    let mut level = Vec::new();
    for row in rows.chunks_exact(52) {
        let mut widened = [0; 56];
        widened[..52].copy_from_slice(row);
        level.push(blake3::derive_key(
            "crosslink_zkp_epoch 2026-12-18 roster leaf v1",
            &widened,
        ));
    }
    level.resize(level.len().next_power_of_two(), [0; 32]);
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|pair| {
                blake3::derive_key(
                    "crosslink_zkp_epoch 2026-12-18 roster node v1",
                    pair.as_flattened(),
                )
            })
            .collect();
    }
    level[0]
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

fn walk(st: &[u8], rows: &[u8], hints: &[u8], tail: &[u8]) -> Result<Vec<u8>> {
    let n = hints.len() / 80;
    ensure!((1..=1024).contains(&n), "signers");
    let log = ((561 * n - 1).ilog2() as usize + 1).max(10);
    let block = (log - 4).max(10);
    let groups = (561 * n).div_ceil(1 << block);
    let high = (3 * groups - 1).ilog2() as usize + 1;
    let mu = block + 6 + high;
    let lanes = 3 * groups * (1 << (6 - high));
    let counts = verifier::whir_queries(mu, 1).ok_or_else(|| anyhow::anyhow!("shape"))?;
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
        t.public_events.push(4);
        for field in [folds, remaining, depth, count, words] {
            t.public_events.extend((field as u64).to_le_bytes());
        }
        t.public_events.push(u8::from(last));
        t.merkle(root, depth, &qs, words, if i == 0 { 64 } else { words })?;
        if let Some(d) = next {
            root = d;
        } else {
            rounds(&mut t, remaining, 2)?;
        }
    }
    let events = std::mem::take(&mut t.public_events);
    t.finish()?;
    Ok(events)
}

fn statement(st: &[u8]) -> Result<Statement> {
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize(st)?)
}

fn checked_events(s: &Statement, body: &[u8]) -> Result<Vec<u8>> {
    let (ctx, tail) = Instance::parse(s, body)?;
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = reduce_stack(&ctx, tail, iv(), ctx.seed)?;
    verifier::verify_whir(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        1,
        target,
        root,
        &basis,
    )?;
    let events = std::mem::take(&mut transcript.public_events);
    transcript.finish()?;
    Ok(events)
}

struct Candidate;
impl Kernel for Candidate {
    type Tape = (Vec<u8>, Vec<u8>);

    fn root(rows: &[u8]) -> [u8; 32] {
        roster(rows)
    }

    fn read(st: &[u8], rows: &[u8], hints: &[u8], tail: &[u8]) -> Option<Self::Tape> {
        Some((walk(st, rows, hints, tail).ok()?, tail.to_vec()))
    }

    fn equations(st: &[u8], rows: &[u8], hints: &[u8], tape: Self::Tape) -> bool {
        let Ok(s) = statement(st) else {
            return false;
        };
        let data = [rows, hints, &tape.1].concat();
        checked_events(&s, &data).is_ok_and(|events| events == tape.0)
    }
}

// Independent envelope decoder from the pinned M3 fixture generator.
fn oracle(st: &[u8], packet: &[u8]) -> Result<()> {
    let s = statement(st)?;
    ensure!((12..=MAX_BYTES).contains(&packet.len()), "length");
    ensure!(packet[..8] == TAG, "marker");
    let size = u32::from_le_bytes(packet[8..12].try_into()?) as usize;
    ensure!(size == packet.len() - 12, "size");
    let (ctx, tail) = Instance::parse(&s, &packet[12..])?;
    verify_opening(reduce_stack(&ctx, tail, iv(), ctx.seed)?, 1)
}

fn flip(b: &[u8], i: usize) -> Vec<u8> {
    let mut out = b.to_vec();
    out[i] ^= 1;
    out
}

fn cases(stem: &str, st: &[u8], packet: &[u8], out: &FilePath) -> Result<()> {
    let (rows, hints, tail) =
        rust_roster::admit(st, &packet[12..]).ok_or_else(|| anyhow::anyhow!("roster"))?;
    let end = 12 + rows.len() + hints.len();
    let events = walk(st, rows, hints, tail)?;
    let view = [st, rows, hints, &events].concat();
    fs::write(out.join(format!("{stem}.view")), view)?;
    let mut count = 0;
    let mut check = |s: &[u8], p: &[u8], expected: bool| -> Result<()> {
        let found = compact_verify::<Candidate>(4, 1, &[1, 1, 0, 0], s, p);
        let reference = oracle(s, p).is_ok();
        ensure!(
            found == expected && found == reference,
            "{stem} case {count}: {found} {reference}"
        );
        count += 1;
        Ok(())
    };
    check(st, packet, true)?;
    for i in 0..12 {
        check(st, &flip(packet, i), false)?;
        check(st, &packet[..i], false)?;
    }
    for i in [0, 32, 64, 72, 76, 78, 206, 237] {
        check(&flip(st, i), packet, false)?;
    }
    check(&st[1..], packet, false)?;
    check(&[st, &[0]].concat(), packet, false)?;
    check(st, &vec![0; MAX_BYTES + 1], false)?;
    check(st, &packet[..packet.len() - 1], false)?;
    check(st, &[packet, &[0]].concat(), false)?;
    for i in [
        12,
        12 + 48,
        12 + rows.len(),
        end - 1,
        end,
        end + 32,
        end + 56,
        packet.len() - 1,
    ] {
        check(st, &flip(packet, i), false)?;
    }
    // Syntactically exact lengths with missing or surplus transcript material.
    for delta in [-1isize, 1] {
        let mut bad = packet.to_vec();
        bad.resize(packet.len().checked_add_signed(delta).unwrap(), 0);
        let size = (bad.len() - 12) as u32;
        bad[8..12].copy_from_slice(&size.to_le_bytes());
        check(st, &bad, false)?;
    }
    for (v, p, par) in [
        (3, 1, &[1, 1, 0, 0][..]),
        (4, 2, &[1, 1, 0, 0]),
        (4, 1, &[1, 1, 0, 1]),
        (4, 1, &[1, 1, 0]),
    ] {
        ensure!(
            !compact_verify::<Candidate>(v, p, par, st, packet),
            "config"
        );
        count += 1;
    }
    println!("{stem}\t{}\t{}\t{count}", rows.len() / 52, hints.len() / 80);
    Ok(())
}

pub fn run() -> Result<()> {
    let argv: Vec<_> = env::args().skip(1).collect();
    let [input, output] = argv.as_slice() else {
        anyhow::bail!("expected public input and output directories")
    };
    let source = FilePath::new(input);
    for stem in ["s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11"] {
        let st = fs::read(source.join(format!("{stem}.public")))?;
        let packet = fs::read(source.join(format!("{stem}.v4")))?;
        cases(stem, &st, &packet, FilePath::new(output))?;
    }
    Ok(())
}
