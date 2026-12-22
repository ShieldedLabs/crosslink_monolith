//! Experimental full 2-to-1 prover and standalone recipient process.
//! The two public files are supplied by a trusted caller in vote order.
use anyhow::{Result, bail, ensure};
use crosslink_engine::flat::{full, set_low_memory};
use pq_statement::compact::STATEMENT;
use std::{
    env,
    fs::{self, File},
    io::Read,
    time::Instant,
};

#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;

fn read(path: &str, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "oversized file");
    Ok(data)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [mode, a, b, one, two, out] if mode == "prove" => {
            let x = read(a, STATEMENT)?;
            let y = read(b, STATEMENT)?;
            let p = read(one, 1 << 20)?;
            let q = read(two, 1 << 20)?;
            // Retain the level-zero codeword on Apple Silicon. The full
            // parent fits the 8 GiB budget with this setting on the M4 Pro.
            let default_tier = if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
                "0"
            } else {
                "2"
            };
            let tier = env::var("CROSSLINK_LOW_MEMORY")
                .unwrap_or_else(|_| default_tier.into())
                .parse::<u8>()?;
            ensure!(tier <= 2, "expected memory tier 0, 1 or 2");
            set_low_memory(tier);
            let start = Instant::now();
            let parent = full::prove([&x, &y], [&p, &q])?;
            let elapsed = start.elapsed().as_secs_f64();
            fs::write(out, &parent)?;
            println!(
                "full_pair prove_s={elapsed:.6} parent_bytes={} public_bytes={}",
                parent.len(),
                x.len() + y.len()
            );
        }
        [mode, a, b, certificate] if mode == "verify" => {
            let x = read(a, STATEMENT)?;
            let y = read(b, STATEMENT)?;
            let parent = read(certificate, full::LIMIT)?;
            let start = Instant::now();
            ensure!(
                full::verify(&full::PROFILE, [&x, &y], &parent),
                "rejected full parent"
            );
            let elapsed = start.elapsed().as_secs_f64();
            println!(
                "full_pair verified_s={elapsed:.6} parent_bytes={} public_bytes={}",
                parent.len(),
                x.len() + y.len()
            );
        }
        _ => bail!("use prove A.public B.public A.v5 B.v5 OUT or verify A.public B.public PARENT"),
    }
    Ok(())
}
