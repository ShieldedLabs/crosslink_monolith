//! Experimental compound certificate. The VM binds the compression table
//! through every merge. Its WHIR openings are checked outside the VM.
use super::*;
use native_blake3::{CALLS, Call};
use pq_statement::{Batch, Context, Node, Statement};
use std::fs;

const PER_VOTE: usize = 561;
const RECORD: usize = 36 * 4;
const MAGIC: &[u8] = b"CLB3v001";

fn combine(a: Hash, b: Hash) -> Hash {
    keccak256::hash(&[a, b].concat())
}
fn bind(mut claim: Claim, root: Hash) -> Claim {
    claim.kind = 4;
    claim.digest = combine(claim.digest, root);
    claim
}
fn leaf_root(rows: &[Call]) -> Hash {
    if rows.is_empty() {
        return [0; 32];
    }
    let mut digests = rows
        .iter()
        .map(|row| {
            keccak256::hash(
                &row.iter()
                    .flat_map(|&w| u64::from(w).to_le_bytes())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    // The VM pads its last group by repeating the first authenticated row.
    digests.resize(GROUPS * GROUP, digests[0]);
    let groups: Vec<_> = digests
        .as_chunks::<GROUP>()
        .0
        .iter()
        .map(|g| keccak256::hash(g.as_flattened()))
        .collect();
    keccak256::hash(groups.as_flattened())
}
fn table_root(ctx: &Context, rows: &[Call]) -> Hash {
    let mut i = 0;
    let mut level: Vec<_> = (0..ctx.seats.next_power_of_two())
        .map(|k| {
            if ctx.selected(k) {
                i += PER_VOTE;
                leaf_root(&rows[i - PER_VOTE..i])
            } else {
                [0; 32]
            }
        })
        .collect();
    while level.len() > 1 {
        level = level
            .as_chunks::<2>()
            .0
            .iter()
            .map(|x| combine(x[0], x[1]))
            .collect();
    }
    level[0]
}
fn node(batch: &Batch, start: u16, width: u16, rows: &mut Vec<Call>) -> Result<(Hash, Vec<u8>)> {
    let (mut job, digest) = if width == 1 {
        let (mut job, groups) = tree::signed_seat(batch, start)?;
        job.hints.cells("groups", vec![cells::count(groups.len())]);
        let offset = rows.len();
        rows.extend(
            groups
                .into_iter()
                .flat_map(|(_, calls)| calls)
                .take(PER_VOTE)
                .map(|c| c.words()),
        );
        (job, leaf_root(&rows[offset..]))
    } else {
        let half = width / 2;
        let (l, lp) = node(batch, start, half, rows)?;
        let (r, rp) = node(batch, start + half, half, rows)?;
        let mut job = tree::parent(
            &batch.context,
            tree::subtree(batch, start, half)?,
            tree::subtree(batch, start + half, half)?,
            [lp, rp],
        )?;
        job.hints.cells(
            "call_roots",
            [l, r].iter().flat_map(hash_to_scalars).collect(),
        );
        for ((claim, _), aux) in job.children.iter_mut().zip([l, r]) {
            *claim = bind(*claim, aux);
        }
        (job, combine(l, r))
    };
    job.claim = bind(job.claim, digest);
    Ok((digest, job.run(false)?))
}
fn append(wire: &mut Vec<u8>, proof: &[u8]) {
    wire.extend((proof.len() as u32).to_le_bytes());
    wire.extend(proof)
}
fn take<'a>(wire: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (field, rest) = wire
        .split_at_checked(n)
        .ok_or_else(|| anyhow!("truncated certificate"))?;
    *wire = rest;
    Ok(field)
}
fn read_proof<'a>(wire: &mut &'a [u8]) -> Result<&'a [u8]> {
    let size = u32::from_le_bytes(take(wire, 4)?.try_into()?) as usize;
    ensure!(size <= 1 << 20, "oversized subproof");
    take(wire, size)
}
fn prove(batch: &Batch) -> Result<Vec<u8>> {
    batch.statement().map_err(anyhow::Error::msg)?;
    let mut rows = vec![];
    let (root, vm) = node(batch, 0, batch.context.seats.next_power_of_two(), &mut rows)?;
    ensure!(root == table_root(&batch.context, &rows));
    let mut wire = MAGIC.to_vec();
    append(&mut wire, &vm);
    wire.extend(rows.as_flattened().iter().flat_map(|w| w.to_le_bytes()));
    let t = Instant::now();
    for chunk in rows.chunks(CALLS) {
        append(&mut wire, &native_blake3::prove(chunk)?);
    }
    eprintln!(
        "native_ms={:.2} calls={} vm_bytes={} table_bytes={} total_bytes={}",
        t.elapsed().as_secs_f64() * 1e3,
        rows.len(),
        vm.len(),
        rows.len() * RECORD,
        wire.len()
    );
    Ok(wire)
}
fn verify(public: &Statement, mut wire: &[u8]) -> Result<()> {
    let ctx = &public.context;
    ctx.check().map_err(anyhow::Error::msg)?;
    let n = ctx
        .bitmap
        .iter()
        .map(|w| w.count_ones() as usize)
        .sum::<usize>()
        * PER_VOTE;
    ensure!(
        n > 0 && take(&mut wire, MAGIC.len())? == MAGIC,
        "invalid certificate"
    );
    let proof = read_proof(&mut wire)?;
    let rows: Vec<Call> = take(&mut wire, n * RECORD)?
        .as_chunks::<RECORD>()
        .0
        .iter()
        .map(|row| {
            std::array::from_fn(|i| u32::from_le_bytes(row[4 * i..][..4].try_into().unwrap()))
        })
        .collect();
    let root = Node {
        start: 0,
        width: ctx.seats.next_power_of_two(),
        root: public.roster,
        total: 0,
        signed: 0,
    };
    bind(tree::claim(ctx, &root), table_root(ctx, &rows)).verify(proof)?;
    for chunk in rows.chunks(CALLS) {
        native_blake3::verify(chunk, read_proof(&mut wire)?)?;
    }
    ensure!(wire.is_empty(), "trailing certificate bytes");
    Ok(())
}
// Isolate native component cost on the exact call stream, including
// the vote message. This intentionally does not run the recursive guest.
fn hashes(batch: Batch) -> Result<()> {
    let start = Instant::now();
    batch.statement().map_err(anyhow::Error::msg)?;
    let mut rows = Vec::new();
    for i in 0..batch.context.seats {
        let (_, groups) = tree::signed_seat(&batch, i)?;
        rows.extend(
            groups
                .into_iter()
                .flat_map(|(_, calls)| calls)
                .take(PER_VOTE)
                .map(|c| c.words()),
        );
    }
    ensure!(!rows.is_empty());
    let setup = start.elapsed();
    let mut proving = std::time::Duration::ZERO;
    let mut verifying = std::time::Duration::ZERO;
    let mut bytes = 0;
    for chunk in rows.chunks(CALLS) {
        let t = Instant::now();
        let proof = native_blake3::prove(chunk)?;
        proving += t.elapsed();
        let t = Instant::now();
        native_blake3::verify(chunk, &proof)?;
        verifying += t.elapsed();
        bytes += proof.len();
    }
    eprintln!(
        "compression component only: calls={} batches={} preparation_s={:.4} prove_s={:.4} verify_s={:.4} proof_bytes={} table_bytes={}",
        rows.len(),
        rows.len().div_ceil(CALLS),
        setup.as_secs_f64(),
        proving.as_secs_f64(),
        verifying.as_secs_f64(),
        bytes,
        rows.len() * RECORD
    );
    Ok(())
}

pub fn native(args: &[String]) -> Result<()> {
    guest::BENCH_MODE
        .set(guest::Mode::Native)
        .map_err(|_| anyhow!("use a fresh process"))?;
    init();
    if let [mode, path] = args
        && mode == "hashes"
    {
        return hashes(bincode::deserialize(&fs::read(path)?)?);
    }
    let [mode, path, out] = args else {
        anyhow::bail!("native prove BATCH PROOF | native verify PUBLIC PROOF | native hashes BATCH")
    };
    let data = fs::read(path)?;
    let (statement, wire) = match mode.as_str() {
        "prove" => {
            let batch: Batch = bincode::deserialize(&data)?;
            let t = Instant::now();
            let wire = prove(&batch)?;
            eprintln!("prove_s={:.4}", t.elapsed().as_secs_f64());
            (batch.statement().map_err(anyhow::Error::msg)?, wire)
        }
        "verify" => (bincode::deserialize(&data)?, fs::read(out)?),
        _ => anyhow::bail!("expected prove or verify"),
    };
    let t = Instant::now();
    verify(&statement, &wire)?;
    eprintln!(
        "verified bytes={} verify_ms={:.2}",
        wire.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    if mode == "prove" {
        fs::write(out, wire)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "proves two full BLINCS votes with real native openings"]
    fn native_roundtrip() -> Result<()> {
        let batch: Batch = bincode::deserialize(include_bytes!("../tests/vectors/pair.batch"))?;
        let public = batch.statement().map_err(anyhow::Error::msg)?;
        guest::BENCH_MODE.set(guest::Mode::Native).unwrap();
        init();
        let mut wire = prove(&batch)?;
        verify(&public, &wire)?;
        let first = 12 + u32::from_le_bytes(wire[8..12].try_into()?) as usize;
        for i in [
            0,
            12,
            first,
            first + PER_VOTE * RECORD,
            first + 2 * PER_VOTE * RECORD + 4,
            wire.len() - 1,
        ] {
            wire[i] ^= 1;
            assert!(verify(&public, &wire).is_err(), "modified byte {i}");
            wire[i] ^= 1;
        }
        let mut other = public.clone();
        other.context.vote.height += 1;
        assert!(verify(&other, &wire).is_err());
        // One actual signer, two unsigned entries and one padding leaf.
        let mut sparse = batch;
        sparse.context.seats = 3;
        sparse.context.bitmap[0] = 1;
        sparse.rows[0].stake = 5;
        sparse.rows[1].signature = None;
        let mut third = sparse.rows[1].clone();
        third.key[0] ^= 1;
        sparse.rows.push(third);
        let sparse_wire = prove(&sparse)?;
        verify(
            &sparse.statement().map_err(anyhow::Error::msg)?,
            &sparse_wire,
        )?;
        sparse.rows[0].stake = 4;
        assert!(prove(&sparse).is_err());
        wire.push(0);
        assert!(verify(&public, &wire).is_err());
        Ok(())
    }
}
