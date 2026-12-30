//! The threads that prove and verify certificates for a node, one for each, both with a
//! [`ProofProgram`] of their own. The sync loop passes them what peers send and never waits on
//! them.
//!
//! The prover walks this node's own entries of both chains ([`OwnEntries`]) and proves each full
//! run of [`MAX_STATEMENTS`] entries. The proofs are files ([`ProofStore`]), which the sync loop
//! serves. A run whose proofs do not merge, since they differ in dimensions, is kept as several
//! shorter proofs.
//!
//! The verifier asks peers for proofs of the entries ahead of this node's own, checks them, and
//! keeps their statements ([`PROVEN`]), by which the sync loop takes certificates that came without
//! their signatures. When this node reaches an entry it checks that the statement it computes itself
//! is among those kept, and asks nothing more of a peer whose proof was of something else. A proof
//! whose every statement is this node's own goes to the same store ([`Keeping`]), so a node that
//! synced by proofs can serve them in turn.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};

use tenderlink::stp::ConnectionKey;
use zcash_primitives::bft::FatPointerToTFC;
use zebra_chain::block::Height;
use zebra_chain::shutdown::is_shutting_down;

use super::bft::{bft_chain, decided_block, VotingRoster};
use super::proof_program::{Error, ProofProgram};
use super::proof_sync::{
    proof_packet, proof_request_packet, prover_input_of, read_proof, statement_of, CertificateProof, Chain, Statement, MAX_PROOF_BYTES,
    MAX_STATEMENTS, PROVEN,
};
use crate::{service::finalized_state::ZebraDb, HashOrHeight};

/// How long to leave the program alone after it stops or does not start.
const PROGRAM_RETRY: Duration = Duration::from_secs(60);
/// How long the prover waits for more entries.
const PROVER_IDLE: Duration = Duration::from_secs(5);
/// How long a peer has to answer. A peer that holds no proof sends nothing.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a peer that did not answer is left alone.
const SILENT_PEER_WAIT: Duration = Duration::from_secs(60);
/// How far past this node's own entries it asks for proofs.
const ASK_AHEAD: u64 = 64;
/// Most verified proofs of one chain held in memory until this node reaches their entries. One past
/// it still vouches for its certificates and is not stored.
const PROOFS_HELD: usize = 16;
/// How many more final PoW blocks than this node a peer must have to be asked about them.
const POW_ASK_LEAD: u32 = 16;
/// Messages queued to the verifier at most. Past it they are dropped.
const VERIFIER_QUEUE: usize = 8;

fn run_end(index: u64) -> u64 {
    (index / MAX_STATEMENTS as u64 + 1) * MAX_STATEMENTS as u64
}

struct Entry {
    pointer: FatPointerToTFC,
    voting: Arc<VotingRoster>,
}

/// This node's own entries of a chain, read in order.
struct OwnEntries {
    chain: Chain,
    db: ZebraDb,
    /// The entry [`Self::next`] returns.
    index: u64,
    /// The next PoW block to look at, and the highest BFT height one has named.
    pow_height: u32,
    pow_named: u64,
}

impl OwnEntries {
    fn new(chain: Chain, db: ZebraDb) -> Self {
        let index = match chain {
            Chain::Tfc => 1,
            Chain::Pow => 0,
        };
        Self { chain, db, index, pow_height: 0, pow_named: 0 }
    }

    /// `None` while this node does not have the entry.
    fn next(&mut self) -> Option<Entry> {
        let entry = match self.chain {
            Chain::Tfc => self.next_tfc()?,
            Chain::Pow => self.next_pow()?,
        };
        self.index += 1;
        Some(entry)
    }

    fn next_tfc(&self) -> Option<Entry> {
        let height = usize::try_from(self.index).ok()?;
        let chain = bft_chain().read().unwrap();
        let pointer = decided_block(&chain, height + 1)?.previous_block_fat_ptr.clone();
        let voting = chain.voting_rosters.get(height)?.clone();
        drop(chain);
        Some(Entry { pointer: self.db.with_stored_signatures(pointer), voting })
    }

    fn next_pow(&mut self) -> Option<Entry> {
        let tip = self.db.finalized_tip_height()?;
        while self.pow_height <= tip.0 {
            let (_, pointer) = self.db.block_prefix(HashOrHeight::Height(Height(self.pow_height)))?;
            let named = pointer.get_vote_template().height.0;
            if named > self.pow_named {
                let named_at = usize::try_from(named).ok()?;
                let voting = bft_chain().read().unwrap().voting_rosters.get(named_at)?.clone();
                self.pow_named = named;
                self.pow_height += 1;
                return Some(Entry { pointer, voting });
            }
            self.pow_height += 1;
        }
        None
    }
}

/// The proofs this node made, and those it verified and found to be of its own entries: a file each,
/// named by chain and first entry.
struct ProofStore {
    dir: PathBuf,
    /// Held while a file is written: the prover and the verifier can have a proof of the same entries.
    writing: Mutex<()>,
    /// The proofs whose statements this node has compared with its own since it started: their
    /// lengths, by chain and first entry. Only these are served.
    served: Mutex<BTreeMap<(Chain, u64), u64>>,
}

impl ProofStore {
    fn path(&self, chain: Chain, first: u64) -> PathBuf {
        let chain = match chain {
            Chain::Tfc => "tfc",
            Chain::Pow => "pow",
        };
        self.dir.join(format!("{chain}-{first:012}"))
    }

    fn read(&self, chain: Chain, first: u64) -> Option<CertificateProof> {
        let packet = fs::read(self.path(chain, first)).ok()?;
        read_proof(packet.get(1..)?).filter(|proof| (proof.chain, proof.first) == (chain, first))
    }

    fn write(&self, proof: &CertificateProof) -> io::Result<()> {
        let _writing = self.writing.lock().unwrap();
        fs::create_dir_all(&self.dir)?;
        let path = self.path(proof.chain, proof.first);
        let partial = path.with_extension("partial");
        fs::write(&partial, proof_packet(0, proof))?;
        fs::rename(&partial, &path)
    }

    fn serve(&self, proof: &CertificateProof) {
        self.served.lock().unwrap().insert((proof.chain, proof.first), proof.statements.len() as u64);
    }

    /// The message that carries the proof of entry `index`, if this node has one.
    fn packet(&self, packet_type: u8, chain: Chain, index: u64) -> Option<Vec<u8>> {
        let first = {
            let served = self.served.lock().unwrap();
            let (&(at_chain, first), &len) = served.range(..=(chain, index)).next_back()?;
            (at_chain == chain && index - first < len).then_some(first)?
        };
        let mut packet = fs::read(self.path(chain, first)).ok()?;
        *packet.first_mut()? = packet_type;
        Some(packet)
    }
}

struct Run {
    own: OwnEntries,
    first: u64,
    entries: Vec<Entry>,
}

impl Run {
    fn new(own: OwnEntries) -> Self {
        Self { first: own.index, own, entries: Vec::new() }
    }

    /// Reads what this node has of the run. Whether that is all of it.
    fn fill(&mut self) -> bool {
        while self.own.index < run_end(self.first) {
            match self.own.next() {
                Some(entry) => self.entries.push(entry),
                None => return false,
            }
        }
        true
    }

    /// Makes and stores the proofs that are not stored yet. An error is the program's or the
    /// disk's, and what was stored before it is kept.
    fn prove(&self, program: &mut ProofProgram, store: &ProofStore) -> Result<(), Error> {
        let statements: Vec<Option<Statement>> = self.entries.iter().map(|entry| statement_of(&entry.pointer, &entry.voting)).collect();
        let mut at = 0;
        while at < statements.len() {
            let provable: Vec<Statement> = statements[at..].iter().map_while(|statement| *statement).collect();
            let first = self.first + at as u64;
            if let Some(stored) = store.read(self.own.chain, first).filter(|stored| provable.starts_with(&stored.statements)) {
                store.serve(&stored);
                at += stored.statements.len();
                continue;
            }
            let mut proofs = Vec::new();
            let signed = self.entries[at..].iter().take_while(|entry| entry.pointer.certificate.holds_signatures());
            for (entry, statement) in signed.zip(&provable) {
                match prove_entry(program, entry, statement)? {
                    Some(proof) => proofs.push(proof),
                    None => {
                        tracing::error!(name: "proofs.unprovable", chain = ?self.own.chain, entry = first + proofs.len() as u64, "a valid certificate could not be proven");
                        break;
                    }
                }
            }
            if proofs.is_empty() {
                at += 1;
            } else {
                store_joined(program, store, self.own.chain, first, &provable[..proofs.len()], &proofs)?;
                at += proofs.len();
            }
        }
        Ok(())
    }
}

fn prove_entry(program: &mut ProofProgram, entry: &Entry, statement: &Statement) -> Result<Option<Vec<u8>>, Error> {
    let Some(input) = prover_input_of(&entry.pointer, &entry.voting) else { return Ok(None) };
    match program.prove(&input) {
        Ok((proven, proof)) => Ok((proven == *statement).then_some(proof)),
        Err(Error::Refused(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Stores one proof of all of `statements`, or of each half where they do not merge.
fn store_joined(program: &mut ProofProgram, store: &ProofStore, chain: Chain, first: u64, statements: &[Statement], proofs: &[Vec<u8>]) -> Result<(), Error> {
    let joined = match proofs {
        [proof] => Some(proof.clone()),
        _ => match program.merge(statements, proofs) {
            Ok(proof) => Some(proof),
            Err(Error::Refused(_)) => None,
            Err(error) => return Err(error),
        },
    };
    match joined.filter(|proof| proof.len() <= MAX_PROOF_BYTES) {
        Some(proof) => {
            let proof = CertificateProof { chain, first, statements: statements.to_vec(), proof };
            store.write(&proof)?;
            store.serve(&proof);
            tracing::info!(name: "proofs.proven", ?chain, first, entries = statements.len(), bytes = proof.proof.len());
        }
        None if statements.len() == 1 => {
            tracing::error!(name: "proofs.too_large", ?chain, first, "a proof of one certificate is too large to send");
        }
        None => {
            let half = statements.len() / 2;
            store_joined(program, store, chain, first, &statements[..half], &proofs[..half])?;
            store_joined(program, store, chain, first + half as u64, &statements[half..], &proofs[half..])?;
        }
    }
    Ok(())
}

fn prove_all(program: PathBuf, store: &ProofStore, db: ZebraDb) {
    let mut program = ProofProgram::new(program);
    let mut runs = [Chain::Tfc, Chain::Pow].map(|chain| Run::new(OwnEntries::new(chain, db.clone())));
    while !is_shutting_down() {
        let mut wait = Some(PROVER_IDLE);
        for run in &mut runs {
            if !run.fill() {
                continue;
            }
            match run.prove(&mut program, store) {
                Ok(()) => {
                    run.first = run.own.index;
                    run.entries.clear();
                    wait = None;
                }
                Err(error) => {
                    tracing::warn!(name: "proofs.prover_failed", ?error, "proving stopped for a minute");
                    wait = Some(PROGRAM_RETRY);
                    break;
                }
            }
        }
        if let Some(wait) = wait {
            std::thread::sleep(wait);
        }
    }
}

/// A peer that answers proof requests: how many heights it has decided, and its final PoW height.
#[derive(Clone, Copy)]
pub(super) struct ProofPeer {
    pub key: ConnectionKey,
    pub decided_len: u64,
    pub pow_final: u32,
}

enum ToVerifier {
    Peers(Vec<ProofPeer>),
    Proof { from: ConnectionKey, proof: CertificateProof },
}

/// What this node asks its peers to prove of one chain, one request at a time.
struct Asking {
    chain: Chain,
    /// The entry asked for, of whom and when.
    asked: Option<(ConnectionKey, u64, Instant)>,
    /// The verified proofs that reach past this node's own entries, oldest first: the entries, from
    /// and to, and who sent it.
    ahead: Vec<(u64, u64, ConnectionKey)>,
    /// Peers that did not answer, and when to ask them again.
    silent: HashMap<ConnectionKey, Instant>,
}

impl Asking {
    fn new(chain: Chain) -> Self {
        Self { chain, asked: None, ahead: Vec::new(), silent: HashMap::new() }
    }

    /// The first entry no proof held covers, `own` being this node's next.
    fn wanted(&self, own: u64) -> u64 {
        self.ahead.last().map_or(own, |&(_, end, _)| end.max(own))
    }

    /// Whom to ask now and for which entry. `peers` are those that may have a proof of it.
    fn ask(&mut self, own: u64, peers: impl IntoIterator<Item = ConnectionKey>, now: Instant) -> Option<(ConnectionKey, u64)> {
        if let Some((peer, _, asked_at)) = self.asked {
            if now < asked_at + ANSWER_WAIT {
                return None;
            }
            self.asked = None;
            self.silent.insert(peer, now + SILENT_PEER_WAIT);
        }
        self.silent.retain(|_, until| now < *until);
        let wanted = self.wanted(own);
        if wanted >= own + ASK_AHEAD {
            return None;
        }
        let peer = peers.into_iter().find(|peer| !self.silent.contains_key(peer))?;
        self.asked = Some((peer, wanted, now));
        Some((peer, wanted))
    }

    /// Whether `proof` from `from` is what this node is waiting for. It stops waiting if so.
    fn is_answer(&mut self, from: ConnectionKey, proof: &CertificateProof) -> bool {
        let covers = |index: u64| proof.first <= index && index - proof.first < proof.statements.len() as u64;
        let answers = proof.chain == self.chain && self.asked.is_some_and(|(peer, index, _)| peer == from && covers(index));
        if answers {
            self.asked = None;
        }
        answers
    }

    fn on_verified(&mut self, from: ConnectionKey, proof: &CertificateProof) {
        self.ahead.push((proof.first, proof.first + proof.statements.len() as u64, from));
    }

    /// This node reached entry `index`. The peer whose proof was said to cover it, if one was.
    fn on_own_entry(&mut self, index: u64) -> Option<ConnectionKey> {
        self.ahead.retain(|&(_, end, _)| index < end);
        self.ahead.iter().find(|&&(first, _, _)| first <= index).map(|&(_, _, from)| from)
    }

    /// Drops what `peer` claimed, and what was asked for on the strength of it.
    fn forget(&mut self, peer: ConnectionKey) {
        if let Some(at) = self.ahead.iter().position(|&(_, _, from)| from == peer) {
            self.ahead.truncate(at);
            self.asked = None;
        }
    }
}

/// Verified proofs on their way to the store, each with how many of its statements this node has
/// found to be its own, from the first on.
#[derive(Default)]
struct Keeping {
    held: Vec<(CertificateProof, usize)>,
}

impl Keeping {
    fn on_verified(&mut self, proof: CertificateProof) {
        if self.held.len() < PROOFS_HELD {
            self.held.push((proof, 0));
        }
    }

    /// This node reached entry `index`, and `statement` is its own for it. The proofs it has now
    /// found to be of its own entries throughout. A proof with any other statement, or that starts
    /// before an entry seen here, is dropped.
    fn on_own_entry(&mut self, index: u64, statement: Option<&Statement>) -> Vec<CertificateProof> {
        let mut own = Vec::new();
        for (proof, mut matched) in std::mem::take(&mut self.held) {
            if index >= proof.first {
                if index != proof.first + matched as u64 || statement != Some(&proof.statements[matched]) {
                    continue;
                }
                matched += 1;
            }
            if matched == proof.statements.len() {
                own.push(proof);
            } else {
                self.held.push((proof, matched));
            }
        }
        own
    }
}

fn verify_all(
    program: PathBuf,
    store: &ProofStore,
    inbox: &Receiver<ToVerifier>,
    requests: &Sender<(ConnectionKey, Chain, u64)>,
    db: &ZebraDb,
) {
    let mut program = ProofProgram::new(program);
    let mut chains =
        [Chain::Tfc, Chain::Pow].map(|chain| (OwnEntries::new(chain, db.clone()), Asking::new(chain), Keeping::default()));
    let mut peers: Vec<ProofPeer> = Vec::new();
    // Peers that sent a false proof, or a true one of something other than the certificates of the
    // chain this node came to hold.
    let mut distrusted: HashSet<ConnectionKey> = HashSet::new();
    let mut retry_at = Instant::now();

    while !is_shutting_down() {
        match inbox.recv_timeout(Duration::from_secs(1)) {
            Ok(ToVerifier::Peers(now)) => {
                distrusted.retain(|key| now.iter().any(|peer| peer.key == *key));
                peers = now;
            }
            Ok(ToVerifier::Proof { from, proof }) => {
                if let Some((_, asking, keeping)) = chains.iter_mut().find(|(_, asking, _)| asking.chain == proof.chain) {
                    if asking.is_answer(from, &proof) {
                        match program.verify(&proof.statements, &proof.proof) {
                            Ok(()) => {
                                tracing::info!(name: "proofs.verified", peer = ?from, chain = ?proof.chain, first = proof.first, entries = proof.statements.len(), bytes = proof.proof.len());
                                asking.on_verified(from, &proof);
                                {
                                    let mut proven = PROVEN.lock().unwrap();
                                    proof.statements.iter().for_each(|statement| proven.insert(*statement));
                                }
                                keeping.on_verified(proof);
                                super::wake_sync_thread();
                            }
                            Err(Error::Refused(why)) => {
                                tracing::warn!(name: "proofs.false_proof", peer = ?from, chain = ?proof.chain, first = proof.first, why);
                                distrusted.insert(from);
                            }
                            Err(error) => {
                                tracing::warn!(name: "proofs.verifier_failed", ?error, peer = ?from, "asking for proofs stopped for a minute");
                                retry_at = Instant::now() + PROGRAM_RETRY;
                                // A proof that stops the verifier would stop it at every try.
                                if matches!(error, Error::Stopped(_)) {
                                    distrusted.insert(from);
                                }
                            }
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        for (own, asking, keeping) in &mut chains {
            loop {
                let index = own.index;
                let Some(entry) = own.next() else { break };
                let statement = statement_of(&entry.pointer, &entry.voting);
                // One stored before this node restarted.
                if let Some(stored) = store.read(asking.chain, index) {
                    keeping.on_verified(stored);
                }
                for proof in keeping.on_own_entry(index, statement.as_ref()) {
                    let is_stored = store.read(proof.chain, proof.first).as_ref() == Some(&proof);
                    match if is_stored { Ok(()) } else { store.write(&proof) } {
                        Ok(()) => store.serve(&proof),
                        Err(error) => tracing::warn!(name: "proofs.not_stored", ?error, chain = ?proof.chain, first = proof.first),
                    }
                }
                let Some(from) = asking.on_own_entry(index) else { continue };
                if statement.is_some_and(|statement| PROVEN.lock().unwrap().contains(&statement)) {
                    tracing::info!(name: "proofs.covered", chain = ?asking.chain, entry = index);
                } else {
                    tracing::warn!(name: "proofs.other_certificate", peer = ?from, chain = ?asking.chain, entry = index, "a peer proved another certificate than the chain holds");
                    distrusted.insert(from);
                    asking.forget(from);
                }
            }
            let now = Instant::now();
            if now < retry_at {
                continue;
            }
            // A prover proves whole runs, and a TFC's entry comes with the TFC after it.
            let end = run_end(asking.wanted(own.index));
            let pow_final = db.finalized_tip_height().map_or(0, |height| height.0);
            let chain = asking.chain;
            let may_have_it = peers.iter().filter(|peer| {
                !distrusted.contains(&peer.key)
                    && match chain {
                        Chain::Tfc => peer.decided_len > end,
                        Chain::Pow => peer.pow_final > pow_final.saturating_add(POW_ASK_LEAD),
                    }
            });
            if let Some((peer, index)) = asking.ask(own.index, may_have_it.map(|peer| peer.key), now) {
                if requests.send((peer, chain, index)).is_err() {
                    return;
                }
            }
        }
    }
}

struct Verifier {
    to: SyncSender<ToVerifier>,
    requests: Receiver<(ConnectionKey, Chain, u64)>,
    peers_told_at: Option<Instant>,
}

/// The sync loop's end of the threads. Without a program it does nothing.
pub(super) struct ProofThreads {
    store: Arc<ProofStore>,
    verifier: Option<Verifier>,
}

pub(super) fn start(config: &crate::config::Config, db: &ZebraDb) -> ProofThreads {
    let store = Arc::new(ProofStore {
        dir: config.cache_dir.join("certificate_proofs"),
        writing: Mutex::default(),
        served: Mutex::default(),
    });
    if let Some(program) = config.proof_program.clone() {
        let (store, db) = (store.clone(), db.clone());
        std::thread::Builder::new()
            .name("certificate prover".to_owned())
            .spawn(move || prove_all(program, &store, db))
            .expect("a thread starts");
    }
    let verifier = config.proof_program.clone().map(|program| {
        let (to, inbox) = std::sync::mpsc::sync_channel(VERIFIER_QUEUE);
        let (requests_to, requests) = std::sync::mpsc::channel();
        let (store, db) = (store.clone(), db.clone());
        std::thread::Builder::new()
            .name("proof verifier".to_owned())
            .spawn(move || verify_all(program, &store, &inbox, &requests_to, &db))
            .expect("a thread starts");
        Verifier { to, requests, peers_told_at: None }
    });
    ProofThreads { store, verifier }
}

impl ProofThreads {
    /// The message that answers a request for the proof of entry `index`, if this node has one.
    pub fn packet(&self, packet_type: u8, chain: Chain, index: u64) -> Option<Vec<u8>> {
        self.store.packet(packet_type, chain, index)
    }

    /// Whether this node asks for proofs and checks them.
    pub fn verifies(&self) -> bool {
        self.verifier.is_some()
    }

    /// Hands the verifier a proof a peer sent.
    pub fn on_proof(&self, from: ConnectionKey, proof: CertificateProof) {
        if let Some(verifier) = &self.verifier {
            // A proof dropped by a full queue is asked for again.
            let _ = verifier.to.try_send(ToVerifier::Proof { from, proof });
        }
    }

    /// Tells the verifier, once a second, who answers proof requests, and takes the requests to
    /// send.
    pub fn poll(&mut self, request_type: u8, peers: impl FnOnce() -> Vec<ProofPeer>) -> Vec<(ConnectionKey, Vec<u8>)> {
        let Some(verifier) = &mut self.verifier else { return Vec::new() };
        let now = Instant::now();
        if verifier.peers_told_at.is_none_or(|told_at| now - told_at >= Duration::from_secs(1)) {
            verifier.peers_told_at = Some(now);
            let _ = verifier.to.try_send(ToVerifier::Peers(peers()));
        }
        verifier.requests.try_iter().map(|(peer, chain, index)| (peer, proof_request_packet(request_type, chain, index))).collect()
    }
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, seq::{IndexedRandom, SliceRandom}, RngExt, SeedableRng};
    use zcash_primitives::bft::proof_input::STATEMENT_BYTES;

    use super::*;

    fn seeded() -> StdRng {
        let seed = std::env::var("PROOF_THREADS_SEED").ok().map_or_else(rand::random, |seed| seed.parse().unwrap());
        eprintln!("PROOF_THREADS_SEED={seed}");
        StdRng::seed_from_u64(seed)
    }

    /// Entries `first..end` of `chain`, all at once. Their statements hold only what the message's
    /// form asks of them.
    fn proof_of(chain: Chain, first: u64, end: u64) -> CertificateProof {
        let statements = (first..end)
            .map(|index| {
                let mut statement = [0; STATEMENT_BYTES];
                statement[64..72].copy_from_slice(&index.to_le_bytes());
                statement
            })
            .collect();
        CertificateProof { chain, first, statements, proof: vec![1; 9] }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Honest,
        Silent,
        /// Proves certificates that are not the chain's.
        Liar,
    }

    /// A proof goes to the store once this node has passed every entry of it, and only if each
    /// statement is its own: over random proofs that overlap, arrive early or late, and lie.
    #[test]
    fn only_proofs_of_this_nodes_own_entries_are_kept() {
        let mut rng = seeded();
        let (mut kept, mut lies) = (0, 0);
        for _ in 0..2_000 {
            let len = rng.random_range(1..80u64);
            let truth = proof_of(Chain::Tfc, 0, len).statements;
            let mut keeping = Keeping::default();
            // The proofs that must be kept, by their last entry.
            let mut due: Vec<(u64, CertificateProof)> = Vec::new();
            for index in 0..len {
                while rng.random_bool(0.3) && keeping.held.len() < PROOFS_HELD {
                    let first = rng.random_range(index.saturating_sub(4)..index + 12);
                    let end = first + rng.random_range(1..=MAX_STATEMENTS as u64);
                    let mut proof = proof_of(Chain::Tfc, first, end);
                    let lie = rng.random_ratio(1, 3);
                    if lie {
                        let at = rng.random_range(0..proof.statements.len());
                        proof.statements[at][rng.random_range(0..STATEMENT_BYTES)] ^= 1 << rng.random_range(0..8);
                        lies += 1;
                    }
                    if !lie && first >= index {
                        due.push((end - 1, proof.clone()));
                    }
                    keeping.on_verified(proof);
                }
                let mut stored = keeping.on_own_entry(index, Some(&truth[index as usize]));
                let mut expected: Vec<_> = due.iter().filter(|(last, _)| *last == index).map(|(_, proof)| proof.clone()).collect();
                stored.sort_by_key(|proof| proof.first);
                expected.sort_by_key(|proof| proof.first);
                assert_eq!(stored, expected);
                kept += stored.len();
            }
        }
        assert!(kept > 1_000 && lies > 1_000, "kept {kept}, lies {lies}");
    }

    /// A node that syncs past random peers over random splits of the runs: it has one request out
    /// at a time, never blames an honest peer, asks a liar nothing once it is caught, and while an
    /// honest peer answers in time it comes to hold a proof of most entries.
    #[test]
    fn asking_finds_the_honest_peers_and_blames_only_liars() {
        let mut rng = seeded();
        let (mut covered, mut caught, mut silences) = (0u64, 0, 0);
        for _ in 0..300 {
            let chain = if rng.random() { Chain::Tfc } else { Chain::Pow };
            let kinds: Vec<(ConnectionKey, Kind)> = (0..rng.random_range(1..8))
                .map(|port| {
                    let key = ConnectionKey { ip: std::net::Ipv6Addr::LOCALHOST, port, key_15_bits: 0 };
                    (key, *[Kind::Honest, Kind::Silent, Kind::Liar].choose(&mut rng).unwrap())
                })
                .collect();
            let kind_of = |peer: ConnectionKey| kinds.iter().find(|(key, _)| *key == peer).unwrap().1;
            // Where each proof starts: every run, and some places within runs.
            let len = rng.random_range(100..600u64);
            let starts: Vec<u64> = (1..=len).filter(|index| *index == 1 || index % 8 == 0 || rng.random_ratio(1, 6)).collect();
            let reply = |index: u64| {
                let at = starts.partition_point(|start| *start <= index);
                (starts[at - 1], starts.get(at).copied().unwrap_or(len + 1))
            };

            let mut asking = Asking::new(chain);
            let mut distrusted: HashSet<ConnectionKey> = HashSet::new();
            let mut now = Instant::now();
            let (mut own, mut proven_by, mut out) = (1u64, BTreeMap::<u64, Kind>::new(), None::<(ConnectionKey, u64)>);
            let (mut missed, mut silenced) = (0u64, false);
            while own <= len {
                now += Duration::from_millis(rng.random_range(1..3000));
                let mut peers: Vec<ConnectionKey> = kinds.iter().map(|(key, _)| *key).filter(|key| !distrusted.contains(key)).collect();
                peers.shuffle(&mut rng);
                if asking.wanted(own) <= len {
                    let was_out = asking.asked;
                    if let Some((peer, index)) = asking.ask(own, peers, now) {
                        if let Some((silent, _, asked_at)) = was_out {
                            assert!(now >= asked_at + ANSWER_WAIT, "two requests at once");
                            assert_ne!(silent, peer);
                            silences += 1;
                        }
                        assert!(!distrusted.contains(&peer));
                        assert!((own..own + ASK_AHEAD).contains(&index));
                        out = Some((peer, index));
                    }
                }
                silenced |= !asking.silent.is_empty();
                if let Some((peer, index)) = out.filter(|_| rng.random_bool(0.8)) {
                    out = None;
                    let kind = kind_of(peer);
                    if kind != Kind::Silent {
                        let (first, end) = reply(index);
                        let proof = proof_of(chain, first, end);
                        // Another peer, or a proof of other entries, answers nothing.
                        let stranger = ConnectionKey { port: 999, ..peer };
                        assert!(!asking.is_answer(stranger, &proof));
                        assert!(!asking.is_answer(peer, &proof_of(chain, end, end + 1)));
                        if asking.is_answer(peer, &proof) {
                            assert!(!asking.is_answer(peer, &proof), "a proof answers once");
                            asking.on_verified(peer, &proof);
                            (first..end).for_each(|entry| {
                                proven_by.insert(entry, kind);
                            });
                        }
                    }
                }
                if rng.random_bool(0.5) {
                    for _ in 0..rng.random_range(1..6u64).min(len + 1 - own) {
                        match asking.on_own_entry(own) {
                            Some(from) if proven_by[&own] == Kind::Honest => {
                                assert!(kind_of(from) == Kind::Honest);
                                covered += 1;
                            }
                            Some(from) => {
                                assert!(kind_of(from) == Kind::Liar);
                                assert!(distrusted.insert(from), "a liar was asked again");
                                asking.forget(from);
                                caught += 1;
                            }
                            None => missed += 1,
                        }
                        own += 1;
                    }
                }
            }
            if !silenced && kinds.iter().all(|(_, kind)| *kind == Kind::Honest) {
                assert!(missed < len / 2, "missed {missed} of {len}");
            }
        }
        assert!(covered > 10_000 && caught > 100 && silences > 100, "covered {covered}, caught {caught}, silences {silences}");
    }
}
