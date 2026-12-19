//! End-to-end benchmark for a separate, all-signers Keccak variant.
use super::*;
use pq_statement::{Batch, Seat, Statement};
use std::fs;

fn packed(bytes: &[u8]) -> Vec<F192> {
    assert!(bytes.len().is_multiple_of(16));
    bytes
        .chunks_exact(16)
        .map(|b| {
            F192::new(
                u64::from_le_bytes(b[..8].try_into().unwrap()),
                u64::from_le_bytes(b[8..].try_into().unwrap()),
                0,
            )
        })
        .collect()
}
fn root(rows: &[Seat]) -> Hash {
    if rows.len() == 1 {
        let row = &rows[0];
        let mut input = 1u128.to_le_bytes().to_vec();
        input.extend(&row.key);
        input.extend(u128::from(row.stake).to_le_bytes());
        return keccak256::hash(&input);
    }
    let (l, r) = rows.split_at(rows.len() / 2);
    keccak256::hash(&[root(l), root(r)].concat())
}
fn leaf(h: &mut Hints, row: &Seat, identity: Hash) -> Result<()> {
    let pk: [u32; 12] =
        std::array::from_fn(|i| u32::from_le_bytes(row.key[4 * i..][..4].try_into().unwrap()));
    let id =
        std::array::from_fn(|i| u32::from_le_bytes(identity[4 * i..][..4].try_into().unwrap()));
    let sig = row
        .signature
        .as_ref()
        .ok_or_else(|| anyhow!("all entries must sign"))?;
    ensure!(sig.len() == 6656);
    let mut advice = Hints {
        keccak: true,
        ..Default::default()
    };
    ensure!(
        blincs::verify_blincs(&mut advice, pk, id, sig) == pk[8..],
        "invalid Keccak signature"
    );
    h.cells("pk", packed(&row.key));
    h.cells("sig", packed(sig));
    for (name, entries) in advice.streams {
        if matches!(name.as_str(), "bbits" | "wbits" | "wdigits") {
            for entry in entries {
                h.cells(&name, entry);
            }
        }
    }
    h.push("stake", [u64::from(row.stake)]);
    h.push(
        "stake_bits",
        (0..32).map(|i| u64::from((row.stake >> i) & 1)),
    );
    Ok(())
}
fn build(
    identity: Hash,
    rows: &[Seat],
    limit: usize,
    fan: usize,
    execute: bool,
) -> Result<(Claim, Vec<u8>)> {
    let mut h = Hints::default();
    let mut children = vec![];
    if rows.len() <= limit {
        h.cells("width", vec![cells::count(0)]);
        for row in rows {
            leaf(&mut h, row, identity)?;
        }
    } else {
        let width = rows.len() / fan.min(rows.len() / limit);
        h.cells("width", vec![cells::count(width)]);
        for chunk in rows.chunks_exact(width) {
            let child = build(identity, chunk, limit, fan, execute)?;
            h.cells("root", hash_to_scalars(&child.0.digest).to_vec());
            children.push(child);
        }
    }
    let claim = Claim {
        identity,
        kind: 3,
        end: rows.len(),
        digest: root(rows),
    };
    let proof = Job {
        claim,
        hints: h,
        children,
    }
    .run(execute)?;
    Ok((claim, proof))
}
fn check(public: &Statement) -> Result<Claim> {
    let ctx = &public.context;
    ctx.check().map_err(anyhow::Error::msg)?;
    ensure!(
        ctx.seats.is_power_of_two() && (0..ctx.seats).all(|i| ctx.selected(i)),
        "expected all signers"
    );
    Ok(Claim {
        identity: ctx.vote.identity(),
        kind: 3,
        end: ctx.seats.into(),
        digest: public.roster,
    })
}
pub fn benchmark(args: &[String]) -> Result<()> {
    guest::BENCH_MODE
        .set(true)
        .map_err(|_| anyhow!("benchmark requires a fresh process"))?;
    let cold = Instant::now();
    init();
    let start = Instant::now();
    match args {
        [mode, path, out] if mode == "verify" => {
            let public: Statement = bincode::deserialize(&fs::read(path)?)?;
            let proof = fs::read(out)?;
            let now = Instant::now();
            check(&public)?.verify(&proof)?;
            eprintln!(
                "verified bytes={} verify_ms={:.3} cold_s={:.4}",
                proof.len(),
                now.elapsed().as_secs_f64() * 1e3,
                cold.elapsed().as_secs_f64()
            );
        }
        [mode, path, num, leaf_size, fan, out] if mode == "prove" || mode == "execute" => {
            let mut batch: Batch = bincode::deserialize(&fs::read(path)?)?;
            let count: usize = num.parse()?;
            let limit: usize = leaf_size.parse()?;
            let fan: usize = fan.parse()?;
            ensure!(count.is_power_of_two() && count <= 1024 && count <= batch.rows.len());
            ensure!(limit.is_power_of_two() && limit <= 64 && matches!(fan, 2 | 4 | 8 | 16));
            ensure!(mode == "prove" || count <= limit);
            batch.rows.truncate(count);
            batch.context.seats = count as u16;
            for i in count..1024 {
                batch.context.bitmap[i / 32] &= !(1 << (i % 32));
            }
            let mut public = batch.statement().map_err(anyhow::Error::msg)?;
            public.roster = root(&batch.rows);
            let claim = check(&public)?;
            let (_, proof) = build(claim.identity, &batch.rows, limit, fan, mode == "execute")?;
            let elapsed = start.elapsed().as_secs_f64();
            let cold_s = cold.elapsed().as_secs_f64();
            if mode == "prove" {
                let now = Instant::now();
                claim.verify(&proof)?;
                let verify_ms = now.elapsed().as_secs_f64() * 1e3;
                fs::write(format!("{out}.proof"), &proof)?;
                fs::write(format!("{out}.public"), bincode::serialize(&public)?)?;
                eprintln!(
                    "votes={count} leaf={limit} fan={fan} bytes={} elapsed_s={elapsed:.4} cold_s={cold_s:.4} verify_ms={verify_ms:.3}",
                    proof.len()
                );
            }
        }
        _ => anyhow::bail!(
            "keccak prove|execute BATCH COUNT LEAF_SIZE FAN_IN OUTPUT_PREFIX | keccak verify PUBLIC PROOF"
        ),
    }
    Ok(())
}
