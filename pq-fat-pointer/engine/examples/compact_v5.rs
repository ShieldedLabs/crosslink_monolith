//! Explicit test and interoperability CLI. No fallback to other profiles.
use anyhow::{Result, bail, ensure};
use crosslink_engine::flat::{recursion::v5 as merge, v5};
use pq_statement::compact::{self as wire, Batch};
use pq_statement::{Context, PRECOMMIT, Vote};
use rayon::prelude::*;
use std::{
    env,
    fs::{self, File},
    io::Read,
    time::Instant,
};

#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;

fn read(path: &str, cap: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(cap as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= cap, "oversize input");
    Ok(data)
}

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let [mode, rest @ ..] = &args[..] else {
        bail!("expected mode")
    };
    match (mode.as_str(), rest) {
        // Deterministic, public test keys. Every SKIP-th seat stays silent,
        // starting with the first. Zero makes every seat sign.
        ("fixture", [seats, skip, height, output]) => {
            let (seats, skip): (u16, u16) = (seats.parse()?, skip.parse()?);
            ensure!((1..=pq_statement::MAX).contains(&seats), "bad seat count");
            let signs = |i: u16| skip == 0 || i % skip != 0;
            let vote = Vote {
                namespace: [9; 32],
                tfc_hash: [42; 32],
                height: height.parse()?,
                round: PRECOMMIT | 2,
            };
            let mut bitmap = [0; 32];
            for i in (0..seats).filter(|&i| signs(i)) {
                bitmap[usize::from(i / 32)] |= 1 << (i % 32);
            }
            let batch = Batch {
                context: Context {
                    vote,
                    seats,
                    bitmap,
                },
                rows: (0..seats)
                    .into_par_iter()
                    .map(|i| {
                        let stake = u64::from(seats - i) * 0x1_0000_0001;
                        wire::fixture_seat(&vote, i, stake, signs(i))
                    })
                    .collect(),
            };
            batch.check().map_err(anyhow::Error::msg)?;
            let out = bincode::serialize(&batch)?;
            ensure!(
                Batch::parse(&out).map_err(anyhow::Error::msg)? == batch,
                "batch encoding"
            );
            fs::write(output, out)?;
        }
        ("prove", [input, public, packet]) => {
            let raw = read(input, wire::BATCH_LIMIT)?;
            let batch = Batch::parse(&raw).map_err(anyhow::Error::msg)?;
            let now = Instant::now();
            let (statement, proof) = v5::prove(&batch, None)?;
            let elapsed = now.elapsed().as_secs_f64();
            let st = wire::encode(&statement);
            ensure!(v5::verify(&st, &proof), "v5 self-check");
            ensure!(
                batch.check().map_err(anyhow::Error::msg)? == statement,
                "witness check"
            );
            fs::write(public, st)?;
            fs::write(packet, &proof)?;
            println!(
                "flat seats={} signers={} bytes={} prove_s={elapsed:.6}",
                batch.rows.len(),
                batch.rows.iter().filter(|r| r.signature.is_some()).count(),
                proof.len()
            );
        }
        ("verify", [public, proof]) => {
            let st = read(public, wire::STATEMENT)?;
            let p = read(proof, 1 << 20)?;
            let start = Instant::now();
            ensure!(v5::verify(&st, &p), "invalid proof");
            println!(
                "verified bytes={} verify_ms={:.3}",
                p.len(),
                start.elapsed().as_secs_f64() * 1000.
            );
        }
        ("verify-for", [policy, expected, public, proof]) => {
            let pin = match policy.as_str() {
                "block" => true,
                "vote" => false,
                _ => bail!("expected block or vote"),
            };
            let trusted = read(expected, wire::STATEMENT)?;
            let st = read(public, wire::STATEMENT)?;
            let p = read(proof, 1 << 20)?;
            ensure!(
                v5::verify_for(&trusted, pin, &st, &p),
                "invalid context or proof"
            );
        }
        ("merge", [output, inputs @ ..]) => {
            ensure!(
                inputs.len().is_multiple_of(2) && (4..=16).contains(&inputs.len()),
                "expected 2 to 8 public/proof pairs"
            );
            let mut statements = Vec::new();
            let mut proofs = Vec::new();
            for pair in inputs.chunks_exact(2) {
                statements.push(
                    wire::decode(&read(&pair[0], wire::STATEMENT)?).map_err(anyhow::Error::msg)?,
                );
                proofs.push(read(&pair[1], 1 << 20)?);
            }
            let plan = merge::Plan::new(&statements)?;
            let start = Instant::now();
            let certificate = plan.prove(&statements, &proofs)?;
            let secs = start.elapsed().as_secs_f64();
            plan.verify(&statements, &certificate)?;
            fs::write(output, &certificate)?;
            println!(
                "merged children={} bytes={} prove_s={secs:.6}",
                statements.len(),
                certificate.len()
            );
        }
        ("verify-merge", [file, inputs @ ..]) => {
            ensure!(
                (2..=8).contains(&inputs.len()),
                "expected 2 to 8 public statements"
            );
            let mut statements = Vec::new();
            for path in inputs {
                statements
                    .push(wire::decode(&read(path, wire::STATEMENT)?).map_err(anyhow::Error::msg)?);
            }
            let plan = merge::Plan::new(&statements)?;
            let p = read(file, merge::MAX_ENVELOPE)?;
            let start = Instant::now();
            plan.verify(&statements, &p)?;
            println!(
                "verified children={} bytes={} verify_ms={:.3}",
                statements.len(),
                p.len(),
                start.elapsed().as_secs_f64() * 1000.
            );
        }
        _ => bail!(
            "use merge OUTPUT PUBLIC PROOF ..., verify-merge PROOF PUBLIC ..., fixture SEATS SKIP HEIGHT WITNESS, prove WITNESS PUBLIC PACKET, verify PUBLIC PACKET, or verify-for block|vote EXPECTED PUBLIC PACKET"
        ),
    }
    Ok(())
}
