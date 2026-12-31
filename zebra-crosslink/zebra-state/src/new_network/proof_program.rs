//! Making and checking proofs of certificates in a process of its own, so that whatever a proof does
//! to it, running out of memory included, costs that process and never the node.
//!
//! The process is the node's own program, started with [`SUBCOMMAND`]. It answers requests on stdin,
//! in order, with one reply each on stdout, until stdin closes ([`serve`]). The node's end is
//! [`ProofProgram`]. What makes the proofs is a [`ProofEngine`], which only the program knows.
//!
//! A request is a u32 LE length, then that many bytes: an operation (u8) and its body.
//! - 1, prove: a certificate as [`prover_input`](zcash_primitives::bft::proof_input::prover_input)
//!   writes it. The reply's body is the certificate's statement, then the proof.
//! - 2, merge: `n` (u8, 2 to [`MAX_STATEMENTS`]), `n` statements, then `n` proofs of one certificate
//!   each, every one a u32 LE length and its bytes. The reply's body is one proof of all `n`.
//! - 3, verify: `n` (u8, 1 to [`MAX_STATEMENTS`]), `n` statements, then one proof of all of them. The
//!   reply's body is empty.
//!
//! A reply is a u32 LE length, then a status (u8, 0 for done and 1 for refused) and its body, which
//! for a refusal is the reason as text.
//!
//! Every call blocks until the program answers, and making a proof takes seconds, so calls belong
//! on a thread of their own.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use zcash_primitives::bft::proof_input::STATEMENT_BYTES;

use super::proof_sync::{Statement, MAX_STATEMENTS};

/// The one argument with which the node's program answers requests instead of running a node.
pub const SUBCOMMAND: &str = "certificate-proofs";

const PROVE: u8 = 1;
const MERGE: u8 = 2;
const VERIFY: u8 = 3;

const DONE: u8 = 0;
const REFUSED: u8 = 1;

/// Larger than any request or reply.
const MAX_MESSAGE: usize = 32 << 20;

/// Makes and checks proofs of certificates. An error is the reason for a refusal.
pub trait ProofEngine {
    /// Proves the certificate in `prover_input`, and says what the proof is of.
    fn prove(&mut self, prover_input: &[u8]) -> Result<(Statement, Vec<u8>), String>;
    /// Joins proofs of one certificate each, at least two, into one of all of `statements`.
    fn merge(&mut self, statements: &[Statement], proofs: &[&[u8]]) -> Result<Vec<u8>, String>;
    /// Checks that `proof` proves all of `statements`, of which there is at least one.
    fn verify(&mut self, statements: &[Statement], proof: &[u8]) -> Result<(), String>;
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], String> {
    let (head, rest) = data.split_at_checked(len).ok_or("the request is cut short")?;
    *data = rest;
    Ok(head)
}

fn take_statements(data: &mut &[u8], least: usize) -> Result<Vec<Statement>, String> {
    let count = usize::from(take(data, 1)?[0]);
    if !(least..=MAX_STATEMENTS).contains(&count) {
        return Err(format!("{count} statements, where {least} to {MAX_STATEMENTS} are taken"));
    }
    let mut statements = vec![[0; STATEMENT_BYTES]; count];
    for statement in &mut statements {
        statement.copy_from_slice(take(data, STATEMENT_BYTES)?);
    }
    Ok(statements)
}

fn answer(mut request: &[u8], engine: &mut impl ProofEngine) -> Result<Vec<u8>, String> {
    let data = &mut request;
    match take(data, 1)?[0] {
        PROVE => {
            let (statement, proof) = engine.prove(data)?;
            Ok([&statement[..], &proof].concat())
        }
        MERGE => {
            let statements = take_statements(data, 2)?;
            let mut proofs = Vec::with_capacity(statements.len());
            for _ in &statements {
                let len = u32::from_le_bytes(take(data, 4)?.try_into().unwrap()) as usize;
                proofs.push(take(data, len)?);
            }
            if !data.is_empty() {
                return Err("the request has trailing bytes".to_owned());
            }
            engine.merge(&statements, &proofs)
        }
        VERIFY => {
            let statements = take_statements(data, 1)?;
            engine.verify(&statements, data)?;
            Ok(Vec::new())
        }
        operation => Err(format!("unknown operation {operation}")),
    }
}

/// Answers requests from `input` until it closes between two of them.
pub fn serve(mut input: impl Read, mut output: impl Write, engine: &mut impl ProofEngine) -> io::Result<()> {
    loop {
        let mut len = [0; 4];
        if input.read(&mut len[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut len[1..])?;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_MESSAGE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a request of {len} bytes is too large")));
        }
        let mut request = vec![0; len];
        input.read_exact(&mut request)?;

        let (status, body) = match answer(&request, engine) {
            Ok(body) => (DONE, body),
            Err(why) => (REFUSED, why.into_bytes()),
        };
        output.write_all(&(1 + body.len() as u32).to_le_bytes())?;
        output.write_all(&[status])?;
        output.write_all(&body)?;
        output.flush()?;
    }
}

#[derive(Debug)]
pub enum Error {
    /// The program answered that it cannot do this: the proof is false, or the input is wrong.
    Refused(String),
    /// The program was running when it got the request and stopped, or answered with nonsense. The
    /// request may be what did it.
    Stopped(io::Error),
    /// The program could not be started, or its proof could not be stored. It says nothing about the
    /// request.
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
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

impl Running {
    /// Sends one request and reads its reply: the status and the body.
    fn exchange(&mut self, request: &[&[u8]]) -> io::Result<(u8, Vec<u8>)> {
        let len: usize = request.iter().map(|part| part.len()).sum();
        if len > MAX_MESSAGE {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the request is too large"));
        }
        self.stdin.write_all(&(len as u32).to_le_bytes())?;
        for part in request {
            self.stdin.write_all(part)?;
        }
        self.stdin.flush()?;

        let mut head = [0; 5];
        self.stdout.read_exact(&mut head)?;
        let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
        if len == 0 || len > MAX_MESSAGE || !matches!(head[4], DONE | REFUSED) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a reply is malformed"));
        }
        let mut body = vec![0; len - 1];
        self.stdout.read_exact(&mut body)?;
        Ok((head[4], body))
    }
}

/// One copy of the program, started at the first call and again after it stops.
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
        Error::Stopped(io::Error::new(io::ErrorKind::InvalidData, what))
    }

    fn call(&mut self, request: &[&[u8]]) -> Result<Vec<u8>, Error> {
        // One that stopped while idle, as the system may stop it for memory, is no fault of this
        // request.
        let idle = self.running.take().and_then(|mut running| matches!(running.child.try_wait(), Ok(None)).then_some(running));
        let mut running = match idle {
            Some(running) => running,
            None => self.start()?,
        };
        // Dropped on an error, so that the next call starts a fresh copy.
        let (status, body) = running.exchange(request).map_err(Error::Stopped)?;
        self.running = Some(running);
        match status {
            DONE => Ok(body),
            _ => Err(Error::Refused(String::from_utf8_lossy(&body).into_owned())),
        }
    }

    fn start(&self) -> io::Result<Running> {
        let mut command = Command::new(&self.path);
        // Stderr is the node's, so that a panic's message is seen.
        command.arg(SUBCOMMAND).stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        Ok(Running { child, stdin, stdout })
    }
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, RngExt, SeedableRng};

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    enum Asked {
        Prove(Vec<u8>),
        Merge(Vec<Statement>, Vec<Vec<u8>>),
        Verify(Vec<Statement>, Vec<u8>),
    }

    /// Writes down what it is asked, and answers at random.
    struct Recorder {
        rng: StdRng,
        asked: Vec<Asked>,
        replies: Vec<(u8, Vec<u8>)>,
    }

    fn bytes(rng: &mut StdRng, most: usize) -> Vec<u8> {
        (0..rng.random_range(0..=most)).map(|_| rng.random::<u8>()).collect()
    }

    fn statement(rng: &mut StdRng) -> Statement {
        std::array::from_fn(|_| rng.random())
    }

    impl Recorder {
        fn reply(&mut self, asked: Asked, body: Vec<u8>) -> Result<Vec<u8>, String> {
            self.asked.push(asked);
            if self.rng.random_ratio(1, 4) {
                let why = format!("no {}", self.rng.random::<u32>());
                self.replies.push((REFUSED, why.clone().into_bytes()));
                return Err(why);
            }
            self.replies.push((DONE, body.clone()));
            Ok(body)
        }
    }

    impl ProofEngine for Recorder {
        fn prove(&mut self, prover_input: &[u8]) -> Result<(Statement, Vec<u8>), String> {
            let (statement, proof) = (statement(&mut self.rng), bytes(&mut self.rng, 300));
            self.reply(Asked::Prove(prover_input.to_vec()), [&statement[..], &proof].concat())?;
            Ok((statement, proof))
        }

        fn merge(&mut self, statements: &[Statement], proofs: &[&[u8]]) -> Result<Vec<u8>, String> {
            let body = bytes(&mut self.rng, 300);
            self.reply(Asked::Merge(statements.to_vec(), proofs.iter().map(|proof| proof.to_vec()).collect()), body)
        }

        fn verify(&mut self, statements: &[Statement], proof: &[u8]) -> Result<(), String> {
            self.reply(Asked::Verify(statements.to_vec(), proof.to_vec()), Vec::new()).map(|_| ())
        }
    }

    fn encode(asked: &Asked) -> Vec<u8> {
        match asked {
            Asked::Prove(input) => [&[PROVE][..], input].concat(),
            Asked::Merge(statements, proofs) => {
                let mut out = [&[MERGE, statements.len() as u8][..], &statements.concat()].concat();
                for proof in proofs {
                    out.extend_from_slice(&(proof.len() as u32).to_le_bytes());
                    out.extend_from_slice(proof);
                }
                out
            }
            Asked::Verify(statements, proof) => [&[VERIFY, statements.len() as u8][..], &statements.concat(), proof].concat(),
        }
    }

    /// Over random streams of whole, cut and altered requests, each gets exactly one reply, in
    /// order. A whole one reaches the engine as it was sent, an altered one reaches it as what its
    /// bytes say or is refused, and a stream that ends inside a request is an error.
    #[test]
    fn every_request_gets_one_reply() {
        let seed = std::env::var("PROOF_PROGRAM_SEED").ok().map_or_else(rand::random, |seed| seed.parse().unwrap());
        eprintln!("PROOF_PROGRAM_SEED={seed}");
        let mut rng = StdRng::seed_from_u64(seed);
        let (mut answered, mut refused) = (0, 0);
        for _ in 0..3_000 {
            let mut stream = Vec::new();
            let mut requests: Vec<(Vec<u8>, bool)> = Vec::new();
            for _ in 0..rng.random_range(0..12) {
                let statements = |rng: &mut StdRng, least| (0..rng.random_range(least..=MAX_STATEMENTS)).map(|_| statement(rng)).collect::<Vec<_>>();
                let asked = match rng.random_range(0..3) {
                    0 => Asked::Prove(bytes(&mut rng, 600)),
                    1 => {
                        let statements = statements(&mut rng, 2);
                        let proofs = statements.iter().map(|_| bytes(&mut rng, 200)).collect();
                        Asked::Merge(statements, proofs)
                    }
                    _ => Asked::Verify(statements(&mut rng, 1), bytes(&mut rng, 600)),
                };
                let mut request = encode(&asked);
                let whole = rng.random_bool(0.6);
                if !whole {
                    for _ in 0..rng.random_range(1..4) {
                        let at = rng.random_range(0..=request.len());
                        match rng.random_range(0..4) {
                            0 => request.truncate(at),
                            1 => request.extend(bytes(&mut rng, 9)),
                            // The operation, the count and the first bytes after them.
                            2 if !request.is_empty() => {
                                let at = rng.random_range(0..request.len().min(3));
                                request[at] = rng.random_range(0..12);
                            }
                            _ => request.iter_mut().skip(at).take(1).for_each(|byte| *byte = rng.random()),
                        }
                    }
                }
                stream.extend_from_slice(&(request.len() as u32).to_le_bytes());
                stream.extend_from_slice(&request);
                requests.push((request, whole));
            }
            let cut = !stream.is_empty() && rng.random_ratio(1, 4);
            if cut {
                // Within the last request, its length included.
                let last = 4 + requests.pop().unwrap().0.len();
                stream.truncate(stream.len() - rng.random_range(1..last));
            }

            let mut engine = Recorder { rng: StdRng::seed_from_u64(rng.random()), asked: Vec::new(), replies: Vec::new() };
            let mut output = Vec::new();
            assert_eq!(serve(&stream[..], &mut output, &mut engine).is_err(), cut);

            let (mut output, mut calls) = (&output[..], engine.asked.iter().zip(&engine.replies).peekable());
            for (request, whole) in &requests {
                let len = u32::from_le_bytes(take(&mut output, 4).unwrap().try_into().unwrap()) as usize;
                let (status, body) = take(&mut output, len).unwrap().split_first().unwrap();
                match calls.next_if(|(asked, _)| encode(asked) == *request) {
                    Some((_, reply)) => {
                        assert_eq!((*status, body), (reply.0, &reply.1[..]));
                        answered += 1;
                    }
                    None => {
                        assert!(!whole, "a whole request did not reach the engine");
                        assert_eq!(*status, REFUSED);
                        refused += 1;
                    }
                }
            }
            assert!(output.is_empty() && calls.next().is_none());
        }
        assert!(answered > 5_000 && refused > 500, "answered {answered}, refused {refused}");
    }
}
