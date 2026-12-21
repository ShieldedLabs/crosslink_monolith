#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;
use crosslink_engine::flat;
#[cfg(any(feature = "vm-prototype", test))]
use crosslink_engine::reduction;
#[cfg(any(feature = "vm-prototype", test))]
mod guest;
use anyhow::{Result, bail, ensure};
#[cfg(any(feature = "vm-prototype", test))]
use crosslink_lean::{engine_advice, engine_public, use_batch};
#[cfg(any(feature = "vm-prototype", test))]
use lean_vm_core::{
    BaseProver,
    cpu::{prove_with, public_input_bytes},
};
#[cfg(any(feature = "vm-prototype", test))]
use native_blake3::engine::Trace;
use pq_statement::{Batch, Statement};
#[cfg(any(feature = "vm-prototype", test))]
use primitives::field::F192 as F;
#[cfg(any(feature = "vm-prototype", test))]
use reduction::Engine;
use std::{env, fs, io::Write, time::Instant};

#[cfg(any(feature = "vm-prototype", test))]
fn memory(rows: &[native_blake3::Call], log: usize) -> Vec<Vec<F>> {
    let mut result = vec![F::ZERO; 1 << (log + 4)];
    for i in 0..1 << log {
        let row = &rows[i.min(rows.len() - 1)];
        for (j, &[a, b, c, d]) in row.as_chunks::<4>().0.iter().enumerate() {
            result[i + (j << log)] = F::new(
                u64::from(a) | (u64::from(b) << 32),
                u64::from(c) | (u64::from(d) << 32),
                0,
            );
        }
    }
    result
        .as_chunks::<1024>()
        .0
        .iter()
        .map(|c| c.to_vec())
        .collect()
}

#[cfg(any(feature = "vm-prototype", test))]
fn log_calls(s: &Statement) -> Result<usize> {
    s.context.check().map_err(anyhow::Error::msg)?;
    ensure!(
        s.context.seats <= 8,
        "native integration experiment supports up to eight seats"
    );
    Ok(10 + s.context.seats.next_power_of_two().ilog2() as usize)
}

#[cfg(any(feature = "vm-prototype", test))]
fn verify(program: &isa::Program, statement: &Statement, proof: &[u8], gkr: bool) -> Result<()> {
    let log = log_calls(statement)?;
    let input = public_input_bytes(&engine_public(statement)?);
    verifier::verify_execution_with(program.bytecode(), &input, proof, log, |t| {
        reduction::verify(t, log, gkr)
    })?;
    Ok(())
}

#[cfg(any(feature = "vm-prototype", test))]
fn prove(program: &isa::Program, batch: &Batch, gkr: bool) -> Result<Vec<u8>> {
    let start = Instant::now();
    let statement = batch.statement().map_err(anyhow::Error::msg)?;
    let log = log_calls(&statement)?;
    let mut h = engine_advice(batch)?;
    h.streams.push(("io".into(), memory(&h.calls, log)));
    let engine = Engine {
        trace: Trace::new(&h.calls, log)?,
        log,
        gkr,
    };
    let prep = start.elapsed();
    let (bytes, stats) = prove_with(
        program,
        &h.streams,
        engine_public(&statement)?,
        1,
        Some(&engine),
    )?;
    let prove_time = start.elapsed();
    let now = Instant::now();
    verify(program, &statement, &bytes, gkr)?;
    eprintln!(
        "seats={} cycles={} mem={} committed={} bytes={} prep_s={:.4} prove_s={:.4} verify_ms={:.3} elapsed_s={:.4}",
        statement.context.seats,
        stats.cycles,
        stats.memory_used,
        stats.total_committed,
        bytes.len(),
        prep.as_secs_f64(),
        prove_time.as_secs_f64(),
        now.elapsed().as_secs_f64() * 1e3,
        start.elapsed().as_secs_f64()
    );
    Ok(bytes)
}

// This measures throughput only. Each proof binds a distinct eight-seat
// subroster, with its own bitmap and quorum. No native merge is implied.
#[cfg(feature = "vm-prototype")]
fn throughput(file: &str, method: &str, gkr: bool) -> Result<()> {
    let cold = Instant::now();
    BaseProver::set_low_memory(false);
    BaseProver::init();
    let program = guest::compile_leaf(13);
    let batch: Batch = bincode::deserialize(&fs::read(file)?)?;
    batch.statement().map_err(anyhow::Error::msg)?;
    ensure!(
        batch.rows.len().is_multiple_of(8) && batch.rows.iter().all(|s| s.signature.is_some()),
        "expected a multiple of eight seats, all signed"
    );
    let mut context = batch.context.clone();
    context.seats = 8;
    context.bitmap = [0; 32];
    context.bitmap[0] = 255;
    let mut bytes = 0;
    let start = Instant::now();
    for rows in batch.rows.as_chunks::<8>().0 {
        let part = Batch {
            context: context.clone(),
            rows: rows.to_vec(),
        };
        bytes += prove(&program, &part, gkr)?.len();
    }
    eprintln!(
        "method={method} signatures={} independent_proofs={} sum_bytes={bytes} warm_s={:.4} cold_s={:.4}",
        batch.rows.len(),
        batch.rows.len() / 8,
        start.elapsed().as_secs_f64(),
        cold.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() -> Result<()> {
    use bincode::Options;
    let encoding = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes();
    let args: Vec<_> = env::args().skip(1).collect();
    let mut args = args.as_slice();
    let mut rate = 1;
    let mut jobs_at_once = 1usize;
    // Options before the method, in any order.
    loop {
        match args {
            [flag, value, rest @ ..] if flag == "--jobs" => {
                jobs_at_once = value.parse::<usize>()?;
                ensure!((1..=16).contains(&jobs_at_once), "expected 1 to 16 jobs at once");
                args = rest;
            }
            [flag, value, rest @ ..] if flag == "--log-inv-rate" => {
                rate = value.parse::<usize>()?;
                ensure!(
                    (verifier::MIN_LOG_INV_RATE..=verifier::MAX_LOG_INV_RATE).contains(&rate),
                    "expected log inverse rate 1 through 4"
                );
                args = rest;
            }
            [flag, value, rest @ ..] if flag == "--low-memory" => {
                let tier = value.parse::<u8>()?;
                ensure!(tier <= 2, "expected low-memory tier 0 through 2");
                flat::set_low_memory(tier);
                args = rest;
            }
            _ => break,
        }
    }
    if let Some(tier) = env::var("CROSSLINK_LOW_MEMORY")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|_| !env::args().any(|a| a == "--low-memory"))
    {
        ensure!(tier <= 2, "expected CROSSLINK_LOW_MEMORY 0 through 2");
        flat::set_low_memory(tier);
    }
    let [method, mode, file, rest @ ..] = args else {
        bail!(
            "use [--log-inv-rate N] [--low-memory N] [--jobs K] flat prove|prove-many|verify or merge prove|prove-many|verify ..."
        )
    };
    if method == "merge" {
        return flat::recursion::run(rate, mode, file, rest);
    }
    crosslink_engine::spans::Spans::install();
    // Metal setup costs a fresh process some 40 ms of CPU. A flat proof hides
    // it behind reading the batch and building the witness, and a list of
    // merges amortizes it; one fresh merge is faster on the CPU alone.
    #[cfg(target_os = "macos")]
    if method == "flat" || mode == "prove-many" {
        crosslink_metal::warm();
    }
    if let Some(n) = env::var("CROSSLINK_POOL_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        lean_vm_core::BaseProver::set_num_threads(n);
    }
    if method == "flat" {
        let start = Instant::now();
        match (mode.as_str(), rest) {
            ("prove", [path]) => {
                let batch: Batch = encoding.deserialize(&fs::read(file)?)?;
                fs::write(path, flat::prove_at(&batch, rate)?)?;
            }
            ("prove-many", _) => {
                let (jobs, tail) = args[2..].as_chunks::<2>();
                ensure!(tail.is_empty(), "expected one output path per batch");
                // Reuse storage only. Each job starts a new transcript and
                // verifies its proof before writing it. With `--jobs K`, K
                // proofs are in flight on the process's shared pools, each
                // with its own storage: one proof leaves cores, the GPU and
                // the matrix unit idle in turn, which the others fill.
                let next = std::sync::atomic::AtomicUsize::new(0);
                let outcome: Vec<Result<()>> = std::thread::scope(|scope| {
                    let workers: Vec<_> = (0..jobs_at_once.min(jobs.len()))
                        .map(|_| {
                            scope.spawn(|| -> Result<()> {
                                let mut workspace = flat::Workspace::default();
                                loop {
                                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    let Some([input, output]) = jobs.get(i) else { return Ok(()) };
                                    let batch: Batch = encoding.deserialize(&fs::read(input)?)?;
                                    let proof = flat::prove_with(&batch, rate, Some(&mut workspace))?;
                                    fs::File::create_new(output)?.write_all(&proof)?;
                                }
                            })
                        })
                        .collect();
                    workers.into_iter().map(|w| w.join().expect("a prover thread finished")).collect()
                });
                outcome.into_iter().collect::<Result<()>>()?;
            }
            ("verify", [path]) => {
                let st: Statement = encoding.deserialize(&fs::read(file)?)?;
                let proof = fs::read(path)?;
                let now = Instant::now();
                flat::verify_at(&st, &proof, rate)?;
                eprintln!(
                    "verified bytes={} verify_ms={:.3}",
                    proof.len(),
                    now.elapsed().as_secs_f64() * 1e3
                );
            }
            _ => bail!(
                "use flat prove BATCH PROOF, flat prove-many BATCH PROOF ... or flat verify PUBLIC PROOF"
            ),
        }
        eprintln!("cold_s={:.4}", start.elapsed().as_secs_f64());
        crosslink_engine::spans::Spans::report("flat");
        return Ok(());
    }
    #[cfg(feature = "vm-prototype")]
    return vm_prototype(rate, method, mode, file, rest);
    #[cfg(not(feature = "vm-prototype"))]
    bail!("choose flat or merge")
}

#[cfg(feature = "vm-prototype")]
fn vm_prototype(rate: usize, method: &str, mode: &str, file: &str, rest: &[String]) -> Result<()> {
    ensure!(rate == 1, "rate selection applies to flat and merge");
    let gkr = match method {
        "gkr" => true,
        "direct" => false,
        _ => bail!("choose flat, direct or gkr"),
    };
    use_batch()?;
    if mode == "throughput" && rest.is_empty() {
        return throughput(file, method, gkr);
    }
    let [path] = rest else {
        bail!("expected one proof path")
    };
    let start = Instant::now();
    match mode {
        "prove" => {
            BaseProver::set_low_memory(false);
            BaseProver::init();
            let b: Batch = bincode::deserialize(&fs::read(file)?)?;
            let s = b.statement().map_err(anyhow::Error::msg)?;
            let p = guest::compile_leaf(log_calls(&s)?);
            fs::write(path, prove(&p, &b, gkr)?)?;
        }
        "verify" => {
            let s: Statement = bincode::deserialize(&fs::read(file)?)?;
            let p = guest::compile_leaf(log_calls(&s)?);
            let proof = fs::read(path)?;
            let now = Instant::now();
            verify(&p, &s, &proof, gkr)?;
            eprintln!(
                "verified bytes={} verify_ms={:.3}",
                proof.len(),
                now.elapsed().as_secs_f64() * 1e3
            );
        }
        _ => bail!("invalid command"),
    }
    eprintln!("cold_s={:.4}", start.elapsed().as_secs_f64());
    Ok(())
}

#[cfg(test)]
fn select_test_guest() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| use_batch().unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use lean_vm_core::cpu::execute;
    use native_blake3::engine::{FOLDED, TRIPLES, Triple, transpose, wires};

    #[test]
    fn transpose_matches_forward_blake3() {
        let f = |i: usize| {
            let n = (i as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
            F::new(n, n.rotate_left(11), n.rotate_right(15))
        };
        let vals: Vec<_> = (0..FOLDED).map(f).collect();
        let weights: Vec<_> = (0..TRIPLES)
            .map(|i| Triple {
                x: f(3 * i + 1),
                y: f(3 * i + 2),
                z: f(3 * i + 3),
            })
            .collect();
        let mut triples = vec![Triple::default(); TRIPLES];
        wires(&vals, F::ONE, &mut triples);
        let forward: F = weights
            .iter()
            .zip(triples)
            .map(|(a, b)| a.x * b.x + a.y * b.y + a.z * b.z)
            .sum();
        let (adj, c) = transpose(&weights);
        assert_eq!(adj.len(), FOLDED);
        let reverse: F = adj.into_iter().zip(vals).map(|(a, b)| a * b).sum();
        assert_eq!(forward, reverse + c);
    }

    #[test]
    fn proof_binds_statement_and_native_trace() -> Result<()> {
        super::select_test_guest();
        BaseProver::init();
        let mut batch: Batch =
            bincode::deserialize(include_bytes!("../../lean/tests/vectors/pair.batch"))?;
        let st = batch.statement().unwrap();
        let log = log_calls(&st)?;
        let p = guest::compile_leaf(log);
        let pi = engine_public(&st)?;
        let input = public_input_bytes(&pi);
        let mut h = engine_advice(&batch)?;
        h.streams.push(("io".into(), memory(&h.calls, log)));
        let execution = execute(&p, &h.streams, pi)?;
        ensure!(execution.unconstrained_reads.is_empty());
        for gkr in [false, true] {
            let proof = prove(&p, &batch, gkr)?;
            ensure!(verify(&p, &st, &proof, !gkr).is_err());
            ensure!(verifier::verify_execution(p.bytecode(), &input, &proof).is_err());
            for i in [0, 24, proof.len() / 2, proof.len() - 1] {
                let mut bad = proof.clone();
                bad[i] ^= 1;
                ensure!(verify(&p, &st, &bad, gkr).is_err());
            }
            ensure!(verify(&p, &st, &proof[..proof.len() - 1], gkr).is_err());
            let mut trailing = proof.clone();
            trailing.push(0);
            ensure!(verify(&p, &st, &trailing, gkr).is_err());
            let changes: &[fn(&mut Statement)] = &[
                |s| s.context.vote.height += 1,
                |s| s.context.bitmap[0] ^= 2,
                |s| s.roster[0] ^= 1,
                |s| s.context.seats = 3,
            ];
            for change in changes {
                let mut bad = st.clone();
                change(&mut bad);
                ensure!(verify(&p, &bad, &proof, gkr).is_err());
            }
            // The VM execution and the native trace are individually valid.
            // Swap two complete compressions on one side of their binding.
            let mut swapped = h.calls.clone();
            swapped.swap(0, 1);
            let engine = Engine {
                trace: Trace::new(&swapped, log)?,
                log,
                gkr,
            };
            let (bad, _) = prove_with(&p, &h.streams, pi, 1, Some(&engine))?;
            ensure!(
                verify(&p, &st, &bad, gkr).is_err(),
                "accepted unrelated BLAKE3 trace"
            );
            for i in 0..4 {
                let check =
                    verifier::verify_execution_with(p.bytecode(), &input, &proof, log, |t| {
                        let mut claims = reduction::verify(t, log, gkr)?;
                        if i == 3 {
                            claims.slices[17] += verifier::E::ONE;
                        } else {
                            claims.memory_values[i] += verifier::E::ONE;
                        }
                        Ok(claims)
                    });
                ensure!(check.is_err(), "accepted altered opening");
            }
        }
        batch.rows[0].stake = 5;
        batch.rows[1].stake = 1;
        batch.rows[1].signature = None;
        batch.context.bitmap[0] = 1;
        let mut third = batch.rows[1].clone();
        third.key[0] ^= 1;
        batch.rows.push(third);
        batch.context.seats = 3;
        let p = guest::compile_leaf(log_calls(&batch.statement().unwrap())?);
        prove(&p, &batch, true)?;
        batch.rows[0].stake = 4;
        ensure!(prove(&p, &batch, true).is_err());
        Ok(())
    }
}
