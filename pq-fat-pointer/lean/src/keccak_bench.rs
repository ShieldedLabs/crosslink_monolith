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
        if matches!(name.as_str(), "bbits" | "ranks" | "kdigits") {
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
        .set(guest::Mode::Keccak)
        .map_err(|_| anyhow!("benchmark requires a fresh process"))?;
    let cold = Instant::now();
    init();
    let start = Instant::now();
    match args {
        [mode, path, number, fan, out] if mode == "worker" => {
            // The roster order fixes which contiguous range each worker proves.
            let batch: Batch = bincode::deserialize(&fs::read(path)?)?;
            let expected = batch.statement().map_err(anyhow::Error::msg)?;
            let ctx = check(&expected)?;
            let number: usize = number.parse()?;
            let fan: usize = fan.parse()?;
            ensure!(matches!(fan, 2 | 4 | 8 | 16) && number < fan && fan <= ctx.end);
            let width = ctx.end / fan;
            ensure!(width <= 256);
            let rows = &batch.rows[width * number..width * (number + 1)];
            let (child, proof) = build(ctx.identity, rows, width, fan, false)?;
            let mut wire = child.digest.to_vec();
            wire.extend(proof);
            fs::write(out, &wire)?;
            eprintln!(
                "worker={number} votes={width} bytes={} elapsed_s={:.4} cold_s={:.4}",
                wire.len(),
                start.elapsed().as_secs_f64(),
                cold.elapsed().as_secs_f64()
            );
        }
        [mode, path, out, inputs @ ..] if mode == "merge" => {
            // Only the public statement and ordered child files reach the parent.
            let public: Statement = bincode::deserialize(&fs::read(path)?)?;
            let claim = check(&public)?;
            ensure!(matches!(inputs.len(), 2 | 4 | 8 | 16) && inputs.len() <= claim.end);
            let width = claim.end / inputs.len();
            let mut hints = Hints::default();
            hints.cells("width", vec![cells::count(width)]);
            let mut children = Vec::new();
            let mut roots = Vec::new();
            for file in inputs {
                let wire = fs::read(file)?;
                ensure!(
                    (33..=32 + (1 << 20)).contains(&wire.len()),
                    "bad child length"
                );
                let digest: Hash = wire[..32].try_into()?;
                roots.push(digest);
                hints.cells("root", hash_to_scalars(&digest).to_vec());
                children.push((
                    Claim {
                        end: width,
                        digest,
                        ..claim
                    },
                    wire[32..].to_vec(),
                ));
            }
            while roots.len() > 1 {
                roots = roots
                    .chunks_exact(2)
                    .map(|p| keccak256::hash(p.as_flattened()))
                    .collect();
            }
            ensure!(roots[0] == claim.digest, "child order or roster mismatch");
            let proof = Job {
                claim,
                hints,
                children,
            }
            .run(false)?;
            fs::write(out, proof)?;
            eprintln!(
                "merged={} elapsed_s={:.4} cold_s={:.4}",
                inputs.len(),
                start.elapsed().as_secs_f64(),
                cold.elapsed().as_secs_f64()
            );
        }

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
            ensure!(limit.is_power_of_two() && limit <= 256 && matches!(fan, 2 | 4 | 8 | 16));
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
            "keccak prove|execute BATCH COUNT LEAF_SIZE FAN_IN OUTPUT_PREFIX | keccak verify PUBLIC PROOF | keccak worker BATCH INDEX FAN OUT | keccak merge PUBLIC OUT CHILD..."
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lean_vm_core::cpu::execute;

    #[test]
    fn guest_rejects_inconsistent_rank_digits_and_paths() {
        let batch: Batch =
            bincode::deserialize(include_bytes!("../tests/vectors/keccak-2.batch")).unwrap();
        let mut h = Hints::default();
        let id = batch.context.vote.identity();
        leaf(&mut h, &batch.rows[0], id).unwrap();
        h.cells("id", hash_to_scalars(&id).to_vec());
        h.cells(
            "expected",
            hash_to_scalars(&root(&batch.rows[..1])).to_vec(),
        );
        let source = format!(
            r#"from snark_lib import *
Y_TOWER = {}
INV_GEN = {}
{}
def main():
    id = StackBuf(2)
    expected = StackBuf(2)
    hint_witness(id, "id")
    hint_witness(expected, "expected")
    a, b = verify_vote(tables(), id[0], id[1])
    assert a == expected[0]
    assert b == expected[1]
    return
"#,
            crate::placeholders::placeholder_map(18)["Y_TOWER_PLACEHOLDER"],
            crate::placeholders::placeholder_map(18)["INV_GEN_PLACEHOLDER"],
            include_str!("../guest/keccak_blincs.py")
        );
        let program = isa::Program::from(zkdsl_compiler::compile(
            &zkdsl_compiler::parse(&source).unwrap(),
        ));
        let run = |h: &Hints| execute(&program, &h.streams, [F192::ZERO; 2]);
        assert!(run(&h).unwrap().unconstrained_reads.is_empty());
        for (name, n, index) in [
            ("ranks", 0, 7),
            ("ranks", 1, 8),
            ("ranks", 2, 12),
            ("ranks", 2, 17),
            ("sig", 0, 14),
            ("sig", 0, 412),
            ("kdigits", 1, 5),
            ("bbits", 0, 176),
        ] {
            let stream = h.streams.iter().position(|(key, _)| key == name).unwrap();
            let old = h.streams[stream].1[n][index];
            h.streams[stream].1[n][index] = old + F192::ONE;
            assert!(run(&h).is_err(), "{name} {n} {index}");
            h.streams[stream].1[n][index] = old;
        }
        // A permutation preserves every digit count and must still reject.
        let ds = &mut h
            .streams
            .iter_mut()
            .find(|(n, _)| n == "kdigits")
            .unwrap()
            .1[0];
        let j = ds.iter().position(|&d| d != ds[0]).unwrap();
        ds.swap(0, j);
        assert!(run(&h).is_err());
    }
}
