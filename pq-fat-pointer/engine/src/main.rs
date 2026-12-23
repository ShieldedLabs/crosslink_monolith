#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;
use anyhow::{Result, bail, ensure};
use crosslink_engine::flat;
use pq_statement::{Batch, Statement};
use std::{env, fs, io::Write, time::Instant};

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
    bail!("choose flat or merge")
}
