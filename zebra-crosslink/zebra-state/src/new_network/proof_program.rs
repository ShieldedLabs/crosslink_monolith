//! The node's side of `crosslink-proofs` (`pq-fat-pointer/engine/src/bin/crosslink-proofs.rs`), a
//! program that makes and checks proofs of certificates. A node runs it when its config names it.
//! A node without it, or whose copy fails, takes certificates with their signatures.
//!
//! Every call blocks until the program answers, and making a proof takes seconds, so calls belong
//! on a thread of their own.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use zcash_primitives::bft::proof_input::STATEMENT_BYTES;

use super::proof_sync::{Statement, MAX_STATEMENTS};

const PROVE: u8 = 1;
const MERGE: u8 = 2;
const VERIFY: u8 = 3;

const DONE: u8 = 0;
const REFUSED: u8 = 1;

/// Larger than any proof the program makes.
const MAX_REPLY: usize = 16 << 20;

#[derive(Debug)]
pub enum Error {
    /// The program answered that it cannot do this: the proof is false, or the input is wrong.
    Refused(String),
    /// The program could not be run, or stopped or misbehaved. It says nothing about the input.
    Program(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Program(error)
    }
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One copy of the program, started at the first call and again after a failure.
pub struct ProofProgram {
    path: PathBuf,
    running: Option<Running>,
}

impl ProofProgram {
    pub fn new(path: PathBuf) -> Self {
        Self { path, running: None }
    }

    /// Proves the certificate in `prover_input`
    /// ([`prover_input`](zcash_primitives::bft::proof_input::prover_input)).
    pub fn prove(&mut self, prover_input: &[u8]) -> Result<(Statement, Vec<u8>), Error> {
        let mut statement = self.call(&[&[PROVE], prover_input])?;
        if statement.len() <= STATEMENT_BYTES {
            return Err(self.misbehaved("a proof reply is too short"));
        }
        let proof = statement.split_off(STATEMENT_BYTES);
        Ok((statement.try_into().unwrap(), proof))
    }

    /// Joins proofs of one certificate each, 2 to [`MAX_STATEMENTS`] of them, into one.
    pub fn merge(&mut self, statements: &[Statement], proofs: &[Vec<u8>]) -> Result<Vec<u8>, Error> {
        assert!((2..=MAX_STATEMENTS).contains(&statements.len()) && statements.len() == proofs.len());
        let mut lengths_and_proofs = Vec::new();
        for proof in proofs {
            lengths_and_proofs.extend_from_slice(&(proof.len() as u32).to_le_bytes());
            lengths_and_proofs.extend_from_slice(proof);
        }
        self.call(&[&[MERGE, statements.len() as u8], &statements.concat(), &lengths_and_proofs])
    }

    /// Checks that `proof` proves all of `statements`.
    pub fn verify(&mut self, statements: &[Statement], proof: &[u8]) -> Result<(), Error> {
        assert!((1..=MAX_STATEMENTS).contains(&statements.len()));
        let body = self.call(&[&[VERIFY, statements.len() as u8], &statements.concat(), proof])?;
        // A verdict must be exactly the reply it is defined to be, since it stands for signatures.
        if !body.is_empty() {
            return Err(self.misbehaved("a verify reply has a body"));
        }
        Ok(())
    }

    fn misbehaved(&mut self, what: &str) -> Error {
        self.running = None;
        Error::Program(io::Error::new(io::ErrorKind::InvalidData, what))
    }

    fn call(&mut self, request: &[&[u8]]) -> Result<Vec<u8>, Error> {
        // Left empty on any failure, so that the next call starts a fresh copy.
        let mut running = match self.running.take() {
            Some(running) => running,
            None => self.start()?,
        };
        let len: usize = request.iter().map(|part| part.len()).sum();
        let len = u32::try_from(len).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the request is too large"))?;
        running.stdin.write_all(&len.to_le_bytes())?;
        for part in request {
            running.stdin.write_all(part)?;
        }
        running.stdin.flush()?;

        let mut head = [0; 5];
        running.stdout.read_exact(&mut head)?;
        let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
        if len == 0 || len > MAX_REPLY {
            return Err(self.misbehaved("a reply has an impossible length"));
        }
        let mut body = vec![0; len - 1];
        running.stdout.read_exact(&mut body)?;
        match head[4] {
            DONE => {
                self.running = Some(running);
                Ok(body)
            }
            REFUSED => {
                self.running = Some(running);
                Err(Error::Refused(String::from_utf8_lossy(&body).into_owned()))
            }
            _ => Err(self.misbehaved("a reply has an unknown status")),
        }
    }

    fn start(&self) -> io::Result<Running> {
        let mut child = Command::new(&self.path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        Ok(Running { child, stdin, stdout })
    }
}
