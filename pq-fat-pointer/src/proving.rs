use super::decode;
use anyhow::{anyhow, ensure, Result};
use pq_statement::{Batch, Context, Image, Journal, Request, Statement, Task, MAX};
use risc0_zkvm::{
    compute_image_id, Executor, ExecutorEnv, ExitCode, LocalProver, Prover, ProverOpts, Receipt,
};

use std::time::Instant;

const GUEST: &[u8] =
    include_bytes!("../guest/target/riscv32im-risc0-zkvm-elf/release/pointer-guest");
pub struct Backend {
    elf: Vec<u8>,
    image: Image,
    segment_po2: u32,
}

impl Backend {
    pub fn new(segment_po2: u32) -> Result<Self> {
        ensure!(
            (16..=20).contains(&segment_po2),
            "segment exponent must be 16..=20"
        );
        let elf =
            risc0_binfmt::ProgramBinary::new(GUEST, risc0_zkos_v1compat::V1COMPAT_ELF).encode();
        let image = compute_image_id(&elf)?.into();
        Ok(Self {
            elf,
            image,
            segment_po2,
        })
    }

    pub fn image(&self) -> Image {
        self.image
    }

    pub fn leaf(&self, batch: &Batch, start: u16, width: u16) -> Result<Request> {
        Ok(Request {
            image: self.image,
            context: batch.context.clone(),
            task: batch.leaf(start, width).map_err(anyhow::Error::msg)?,
        })
    }

    fn environment(
        &self,
        request: &Request,
        children: Vec<Receipt>,
    ) -> Result<ExecutorEnv<'static>> {
        let mut env = ExecutorEnv::builder();
        env.segment_limit_po2(self.segment_po2)
            .write_frame(&bincode::serialize(request)?);
        for proof in children {
            env.add_assumption(proof);
        }
        env.build()
    }

    /// Execute only. This path returns a cycle count and cannot produce a receipt.
    pub fn cycles(&self, request: &Request) -> Result<u64> {
        let expected = request
            .evaluate(|_| Err("leaf required"))
            .map_err(anyhow::Error::msg)?;
        let session =
            LocalProver::new("cpu").execute(self.environment(request, vec![])?, &self.elf)?;
        ensure!(session.exit_code == ExitCode::Halted(0), "guest failed");
        ensure!(
            bincode::serialize(&expected)? == session.journal.bytes,
            "guest disagreement"
        );
        Ok(session.cycles())
    }

    fn prove(&self, req: Request, children: Vec<Receipt>) -> Result<Receipt> {
        let start = Instant::now();
        let mut iter = children.iter();
        let expected = req
            .evaluate(|journal| {
                let child = iter.next().ok_or("missing child")?;
                if child.journal.bytes != bincode::serialize(journal).unwrap() {
                    return Err("different image, vote, roster length, bitmap or child");
                }
                Ok(())
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(iter.next().is_none(), "extra child");
        let info = LocalProver::new("cpu").prove_with_opts(
            self.environment(&req, children)?,
            &self.elf,
            &ProverOpts::succinct(),
        )?;
        let proof = info.receipt;
        let elapsed = start.elapsed();
        ensure!(
            proof.journal.bytes == bincode::serialize(&expected)?,
            "guest disagreement"
        );
        let verify = Instant::now();
        proof.inner.succinct()?;
        proof.verify(self.image)?;
        let check = verify.elapsed();
        eprintln!(
            "prove_s={:.4} user_cycles={} segments={} receipt_bytes={} verify_ms={:.3}",
            elapsed.as_secs_f64(),
            info.stats.user_cycles,
            info.stats.segments,
            bincode::serialized_size(&proof)?,
            check.as_secs_f64() * 1000.0
        );
        Ok(proof)
    }

    pub fn prove_leaf(&self, batch: &Batch, start: u16, width: u16) -> Result<Receipt> {
        self.prove(self.leaf(batch, start, width)?, vec![])
    }

    pub fn merge(&self, children: Vec<Receipt>) -> Result<Receipt> {
        ensure!(
            (2..=usize::from(MAX)).contains(&children.len()) && children.len().is_power_of_two(),
            "expected 2, 4, ... 1024 partial proofs"
        );
        let mut context: Option<Context> = None;
        let mut nodes = Vec::with_capacity(children.len());
        for child in &children {
            child.inner.succinct()?;
            let Journal::Partial(id, ctx, node) = decode(&child.journal.bytes)? else {
                return Err(anyhow!("a certificate cannot be a child"));
            };
            ensure!(
                id == self.image && context.get_or_insert(ctx.clone()) == &ctx,
                "inconsistent proof context"
            );
            nodes.push(node);
        }
        self.prove(
            Request {
                image: self.image,
                context: context.unwrap(),
                task: Task::Merge(nodes),
            },
            children,
        )
    }

    /// Take the expected public data from the caller, independently of the proof.
    pub fn verify(&self, expected: &Statement, proof: &Receipt) -> Result<()> {
        super::verify(self.image, expected, proof)
    }
}
