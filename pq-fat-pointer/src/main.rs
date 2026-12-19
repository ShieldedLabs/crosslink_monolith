use anyhow::{bail, ensure, Context as _, Result};
use pq_fat_pointer::{decode, Backend, MAX_BYTES};
use pq_statement::{Batch, Journal, Request, Statement, Task};
use rayon::prelude::*;
use serde::de::DeserializeOwned;
use std::{env, fs, io::Read, time::Instant};

fn load<T: DeserializeOwned>(path: &str) -> Result<T> {
    let mut data = Vec::new();
    fs::File::open(path)
        .with_context(|| path.to_owned())?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)?;
    decode(&data)
}

fn check_native(backend: &Backend, batch: &Batch) -> Result<()> {
    let expected = batch.statement().map_err(anyhow::Error::msg)?;
    let width = batch.context.seats.next_power_of_two();
    let image = backend.image();
    let leaves = (0..width)
        .into_par_iter()
        .map(|i| {
            backend
                .leaf(batch, i, 1)?
                .evaluate(|_| Err("unexpected merge"))
                .map_err(anyhow::Error::msg)
        })
        .collect::<Result<Vec<_>>>()?;
    let actual = if width == 1 {
        leaves[0].clone()
    } else {
        let nodes = leaves
            .iter()
            .map(|j| match j {
                Journal::Partial(_, _, n) => n.clone(),
                _ => unreachable!(),
            })
            .collect();
        let mut iter = leaves.iter();
        Request {
            image,
            context: batch.context.clone(),
            task: Task::Merge(nodes),
        }
        .evaluate(|j| {
            if Some(j) == iter.next() {
                Ok(())
            } else {
                Err("journal mismatch")
            }
        })
        .map_err(anyhow::Error::msg)?
    };
    ensure!(
        actual == Journal::Certificate(image, expected),
        "bad certificate"
    );

    Ok(())
}

const USAGE: &str = "usage: pq-fat-pointer image | native BATCH | execute BATCH START WIDTH
       pq-fat-pointer leaf BATCH START WIDTH OUT | merge OUT LEFT RIGHT [...] | verify PUBLIC RECEIPT";

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let backend = Backend::new(
        env::var("PQ_SEGMENT_PO2")
            .unwrap_or_else(|_| "19".into())
            .parse()?,
    )?;
    let start = Instant::now();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["image"] => println!("{}", risc0_zkvm::Digest::from(backend.image())),
        ["native", input] => {
            let batch: Batch = load(input)?;
            check_native(&backend, &batch)?;
            println!(
                "native_only seats={} signatures={} elapsed_ms={:.3}",
                batch.rows.len(),
                batch.rows.iter().filter(|r| r.signature.is_some()).count(),
                start.elapsed().as_secs_f64() * 1e3
            );
        }
        ["execute", input, offset, width] => {
            let req = backend.leaf(&load(input)?, offset.parse()?, width.parse()?)?;
            println!("execution_only user_cycles={}", backend.cycles(&req)?);
        }
        ["leaf", input, offset, width, out] => {
            let receipt = backend.prove_leaf(&load(input)?, offset.parse()?, width.parse()?)?;
            fs::write(out, bincode::serialize(&receipt)?)?;
        }
        ["merge", out, inputs @ ..] => {
            ensure!(
                (2..=1024).contains(&inputs.len()),
                "expected 2 to 1024 children"
            );
            let children = inputs.iter().map(|p| load(p)).collect::<Result<Vec<_>>>()?;
            fs::write(out, bincode::serialize(&backend.merge(children)?)?)?;
        }
        ["verify", public, receipt] => {
            let statement: Statement = load(public)?;
            let proof = load(receipt)?;
            let now = Instant::now();
            backend.verify(&statement, &proof)?;
            println!(
                "verified seats={} receipt_bytes={} verify_ms={:.3}",
                statement.context.seats,
                bincode::serialized_size(&proof)?,
                now.elapsed().as_secs_f64() * 1e3
            );
        }
        _ => bail!(USAGE),
    }
    Ok(())
}
