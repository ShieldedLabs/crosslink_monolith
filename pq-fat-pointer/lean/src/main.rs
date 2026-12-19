use anyhow::{Result, bail};
use crosslink_lean::{group, init, prove, verify};
use pq_statement::{Batch, Statement};
use std::{env, fs, path::Path, time::Instant};
fn main() -> Result<()> {
    let mut args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "batch") {
        args.remove(0);
        crosslink_lean::use_batch()?;
    } else if args.first().is_some_and(|s| s == "packed") {
        args.remove(0);
        crosslink_lean::use_packed()?;
    } else if args.first().is_some_and(|s| s == "native") {
        return crosslink_lean::native(&args[1..]);
    } else if args.first().is_some_and(|s| s == "keccak") {
        return crosslink_lean::benchmark(&args[1..]);
    }
    let read = |path: &str| -> Result<Batch> { Ok(bincode::deserialize(&fs::read(path)?)?) };
    let start = Instant::now();
    init();
    let time = Instant::now();
    match args.as_slice() {
        [mode, path] if mode == "check" => {
            let batch = read(path)?;
            let public = batch.statement().map_err(anyhow::Error::msg)?;
            let ctx = &batch.context;
            let node = pq_statement::leaf(ctx, 0, ctx.seats.next_power_of_two(), &batch.rows)
                .map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                node.root == public.roster && pq_statement::quorum(node.signed, node.total),
                "invalid batch"
            );
            let signed = ctx.bitmap.iter().map(|w| w.count_ones()).sum::<u32>();
            eprintln!(
                "native check only entries={} signatures={} elapsed_ms={:.2}",
                ctx.seats,
                signed,
                time.elapsed().as_secs_f64() * 1e3
            );
        }
        [mode, path, out] if mode == "prove" => {
            let batch = read(path)?;
            batch.context.check().map_err(anyhow::Error::msg)?;
            let proof = prove(&batch, 0, batch.context.seats.next_power_of_two(), None)?;
            fs::write(out, &proof)?;
            eprintln!(
                "seats={} proof_bytes={} elapsed_s={:.4} cold_s={:.4}",
                batch.context.seats,
                proof.len(),
                time.elapsed().as_secs_f64(),
                start.elapsed().as_secs_f64()
            );
        }
        [mode, path, proof] if mode == "verify" => {
            let public: Statement = bincode::deserialize(&fs::read(path)?)?;
            let bytes = fs::read(proof)?;
            let now = Instant::now();
            verify(&public, &bytes)?;
            eprintln!(
                "verified bytes={} verify_ms={:.3} cold_s={:.4}",
                bytes.len(),
                now.elapsed().as_secs_f64() * 1e3,
                start.elapsed().as_secs_f64()
            );
        }
        [mode, path, s, n, dir, fan] if mode == "join" => {
            let batch = read(path)?;
            let dir = Path::new(dir);
            let start = s.parse()?;
            let width = n.parse()?;
            let proof = crosslink_lean::join_batch(&batch, start, width, dir, fan.parse()?)?;
            fs::write(dir.join(format!("node-{start}-{width}")), proof)?;
        }
        [mode, path, s, n, dir] if mode == "group" || mode == "join" || mode == "subtree" => {
            let batch = read(path)?;
            batch.context.check().map_err(anyhow::Error::msg)?;
            let dir = Path::new(dir);
            fs::create_dir_all(dir)?;
            let start: u16 = s.parse()?;
            let number: u16 = n.parse()?;
            let (name, proof) = if mode == "group" {
                ("group", group(&batch, start, number.into())?)
            } else {
                (
                    "node",
                    prove(&batch, start, number, (mode == "join").then_some(dir))?,
                )
            };
            fs::write(dir.join(format!("{name}-{start}-{number}")), proof)?;
        }
        _ => bail!(
            "use [packed|batch] check BATCH | [packed|batch] prove BATCH PROOF | [packed|batch] verify PUBLIC PROOF | group BATCH SEAT INDEX DIR | [packed|batch] join|subtree BATCH START WIDTH DIR | batch join BATCH START WIDTH DIR FAN"
        ),
    }
    Ok(())
}
