//! The prover and proof verifier as a program a node may run beside itself. It answers requests on
//! stdin, in order, with one reply each on stdout, until stdin closes.
//!
//! A request is a u32 LE length, then that many bytes: an operation (u8) and its body.
//! - 1, prove: a certificate as `prover_input` writes it (`zcash_primitives::bft::proof_input`).
//!   The reply's body is the 238-byte statement, then the proof.
//! - 2, merge: `n` (u8, 2 to 8), `n` statements, then `n` proofs of one certificate each, every one
//!   a u32 LE length and its bytes. The reply's body is one proof of all `n`.
//! - 3, verify: `n` (u8, 1 to 8), `n` statements, then one proof of all of them. The reply's body
//!   is empty.
//!
//! A reply is a u32 LE length, then a status (u8, 0 for done and 1 for refused) and its body, which
//! for a refusal is the reason as text. A merge is refused when its proofs differ in dimensions.
//!
//! Requests are handled one at a time and a proof can take seconds, so a node that proves should
//! run a second copy to verify with.

use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use anyhow::{Context, Result, bail, ensure};
use crosslink_engine::flat::{Workspace, recursion::v5 as merge, v5};
use pq_statement::Statement;
use pq_statement::compact::{self as wire, Batch, STATEMENT};

#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;

const MAX_CHILDREN: usize = 8;
const MAX_FLAT_PROOF: usize = 1 << 20;
/// A merge request, the largest: every statement, and every proof with its length.
const MAX_REQUEST: usize = 2 + MAX_CHILDREN * (STATEMENT + 4 + MAX_FLAT_PROOF);
const _: () = assert!(MAX_REQUEST > 1 + wire::BATCH_LIMIT);

const DONE: u8 = 0;
const REFUSED: u8 = 1;

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, rest) = data.split_at_checked(n).context("the request is cut short")?;
    *data = rest;
    Ok(head)
}

fn statements(data: &mut &[u8]) -> Result<Vec<Statement>> {
    let n = usize::from(take(data, 1)?[0]);
    ensure!((1..=MAX_CHILDREN).contains(&n), "a proof covers 1 to 8 certificates");
    (0..n)
        .map(|_| wire::decode(take(data, STATEMENT)?).map_err(anyhow::Error::msg))
        .collect()
}

fn verify(statements: &[Statement], proof: &[u8]) -> Result<()> {
    if let [statement] = statements {
        ensure!(v5::verify(&wire::encode(statement), proof), "the proof does not verify");
        return Ok(());
    }
    merge::Plan::new(statements)?.verify(statements, proof)
}

fn answer(request: &[u8], workspace: &mut Workspace) -> Result<Vec<u8>> {
    let mut data = request;
    match take(&mut data, 1)?[0] {
        1 => {
            let batch = Batch::parse(data).map_err(anyhow::Error::msg)?;
            let (statement, proof) = v5::prove(&batch, Some(workspace))?;
            // A fault while proving must not leave this program as a proof.
            verify(std::slice::from_ref(&statement), &proof)?;
            Ok([&wire::encode(&statement)[..], &proof].concat())
        }
        2 => {
            let statements = statements(&mut data)?;
            ensure!(statements.len() >= 2, "a merge joins 2 to 8 proofs");
            let mut proofs = Vec::with_capacity(statements.len());
            for _ in &statements {
                let len = u32::from_le_bytes(take(&mut data, 4)?.try_into()?) as usize;
                proofs.push(take(&mut data, len)?);
            }
            ensure!(data.is_empty(), "the request has trailing bytes");
            let proof = merge::Plan::new(&statements)?.prove(&statements, &proofs)?;
            verify(&statements, &proof)?;
            Ok(proof)
        }
        3 => {
            let statements = statements(&mut data)?;
            verify(&statements, data)?;
            Ok(Vec::new())
        }
        operation => bail!("unknown operation {operation}"),
    }
}

/// The next request, or `None` when stdin has closed between requests.
fn read_request(input: &mut impl Read) -> Result<Option<Vec<u8>>> {
    let mut len = [0; 4];
    if input.read(&mut len[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut len[1..])?;
    let len = u32::from_le_bytes(len) as usize;
    ensure!(len <= MAX_REQUEST, "a request of {len} bytes is too large");
    let mut request = vec![0; len];
    input.read_exact(&mut request)?;
    Ok(Some(request))
}

fn main() -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut workspace = Workspace::default();
    while let Some(request) = read_request(&mut input)? {
        // The proofs to verify come from peers, so a panic in the verifier is a refusal.
        let answered = catch_unwind(AssertUnwindSafe(|| answer(&request, &mut workspace))).unwrap_or_else(|_| {
            workspace = Workspace::default();
            bail!("the engine panicked")
        });
        let (status, body) = match answered {
            Ok(body) => (DONE, body),
            Err(error) => (REFUSED, format!("{error:#}").into_bytes()),
        };
        output.write_all(&(1 + body.len() as u32).to_le_bytes())?;
        output.write_all(&[status])?;
        output.write_all(&body)?;
        output.flush()?;
    }
    Ok(())
}
