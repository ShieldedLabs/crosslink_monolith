//! Stream the actual Rust witness and all sumcheck linear forms to Lean.
//! Uses the two public test signatures only. Run via formal/check-agreement.sh.
use anyhow::{Result, ensure};
use native_blake3::engine::{FOLDED, TRIPLES, Triple, try_strips, wires};
use pq_statement::Batch;
use primitives::field::F192 as F;
use std::io::{BufWriter, Write};

// Emit 36 I/O words, 336 carry words, then 344 triples of packed words.
fn emit(row: &[u32], out: &mut impl Write) -> Result<()> {
    let values: Vec<_> = row
        .iter()
        .flat_map(|x| (0..32).map(move |i| if x >> i & 1 == 0 { F::ZERO } else { F::ONE }))
        .collect();
    ensure!(values.len() == FOLDED);
    let mut gates = vec![Triple::default(); TRIPLES];
    wires(&values, F::ONE, &mut gates);
    for x in row {
        write!(out, "{x} ")?;
    }
    for group in gates.as_chunks::<32>().0 {
        let mut xyz = [0u32; 3];
        for (i, g) in group.iter().enumerate() {
            for (z, v) in xyz.iter_mut().zip([g.x, g.y, g.z]) {
                ensure!(v == F::ZERO || v == F::ONE);
                *z |= u32::from(v == F::ONE) << i;
            }
        }
        write!(out, "{} {} {} ", xyz[0], xyz[1], xyz[2])?;
    }
    writeln!(out)?;
    Ok(())
}

fn main() -> Result<()> {
    crosslink_lean::use_batch()?;
    let batch: Batch = bincode::deserialize(include_bytes!("../../lean/tests/vectors/pair.batch"))?;
    let mut calls = Vec::new();
    for seat in &batch.rows {
        if let Some(sig) = &seat.signature {
            calls.extend(crosslink_lean::signature_calls(
                &seat.key,
                batch.context.vote.identity(),
                sig,
            )?);
        }
    }
    ensure!(calls.len() == 2 * 561);
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut first = None;
    for group in calls.chunks(8) {
        let rows = try_strips(std::array::from_fn(|i| &group[i % group.len()])).unwrap();
        for (lane, io) in group.iter().enumerate() {
            let row: Vec<u32> = rows
                .iter()
                .flat_map(|strip| strip[lane])
                .flat_map(|x| [x as u32, (x >> 32) as u32])
                .collect();
            ensure!(&row[..36] == io && row[FOLDED / 32..].iter().all(|&x| x == 0));
            let row = &row[..FOLDED / 32];
            emit(row, &mut out)?;
            first.get_or_insert_with(|| row.to_vec());
        }
    }
    // Force disagreement at each output position, then at carry bits
    // spanning the entire schedule including the high carry of the last add.
    let mut row = first.unwrap();
    for i in 0..8 {
        for (word, bit) in [(28 + i, i * 4), (36 + i * 335 / 7, i * 31 / 7)] {
            row[word] ^= 1 << bit;
            emit(&row, &mut out)?;
            row[word] ^= 1 << bit;
        }
    }
    out.flush()?;
    Ok(())
}
