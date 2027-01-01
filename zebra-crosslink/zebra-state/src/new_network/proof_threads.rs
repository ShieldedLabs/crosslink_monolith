//! The threads that prove and verify certificates for a node, one for each, both with a
//! [`ProofProgram`] of their own. The sync loop passes them what peers send and never waits on
//! them.
//!
//! For each chain a node keeps one proof, of its own first entries ([`ChainState`]), and serves it.
//! The prover makes it longer by one entry at a time. It is saved to a file after each
//! ([`ProofStore`]).
//!
//! The verifier walks this node's own entries, and asks peers for a longer proof while they are ahead
//! or this node cannot prove its next entry ([`Joiner`]). It checks what comes, asks for the lines of
//! the entries this node is about to reach, and puts them where the sync loop looks certificates up
//! that came without their signatures ([`PROVEN`]). Once this node has every entry of the proof, and
//! they are the proof's, that proof becomes the one it keeps. A node that synced by proofs serves them
//! and goes on from them. A peer whose proof was of something else is asked nothing more.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};

use certificate_list::{block_root, List, BLOCK, BLOCK_HEIGHT};
use tenderlink::stp::ConnectionKey;
use zcash_primitives::bft::FatPointerToTFC;
use zebra_chain::block::Height;
use zebra_chain::shutdown::is_shutting_down;

use super::bft::{bft_chain, decided_block, VotingRoster};
use super::proof_program::{Error, ProofProgram};
use super::proof_sync::{
    line_of, lines_packet, proof_packet, prover_input_of, read_proof, request_packet, statement_of, Ask, Chain, Line, ListProof, MAX_PROOF_BYTES,
    PROVEN,
};
use crate::{service::finalized_state::ZebraDb, HashOrHeight};

const CHAINS: [Chain; 2] = [Chain::Tfc, Chain::Pow];

/// How long to leave the program alone after it stops or does not start.
const PROGRAM_RETRY: Duration = Duration::from_secs(60);
/// How long the prover waits for more entries.
const PROVER_IDLE: Duration = Duration::from_secs(1);
/// How often the verifier looks for new entries, and how long it reads them at a time.
const WALK_EVERY: Duration = Duration::from_millis(250);
const WALK_FOR: Duration = Duration::from_millis(100);
/// How long a peer has to answer before another is asked, which is also how often a node asks for a
/// longer proof. A peer that has nothing to send sends nothing.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long an answer is still taken.
const REQUEST_KEPT: Duration = Duration::from_secs(60);
/// How long no peer may have the lines of a proof before it is dropped.
const LINES_WAIT: Duration = Duration::from_secs(60);
/// How long a proof this node has reached the end of says where proofs end.
const COVER_KEPT: Duration = Duration::from_secs(60);
/// How many entries, or final PoW blocks, a peer must be ahead to be asked for a proof, how far
/// this node's own proof may be behind its entries before it asks for a longer one, and how far a
/// peer's proof must go past them for the prover to wait for it.
const LEAD: u32 = 16;
/// Messages queued to the verifier at most. Past it they are dropped.
const VERIFIER_QUEUE: usize = 8;
/// Proofs of single certificates kept. A PoW block carries a certificate some time after the TFC chain.
const QUORUM_PROOFS_KEPT: usize = 128;
/// The last few proofs of each chain stay on disk, and one of every [`PROOF_KEPT_EVERY`] entries.
const PROOFS_KEPT: u32 = 16;
const PROOF_KEPT_EVERY: u32 = 1000;

/// What this node's own entries of a chain add to its list, in order.
#[derive(Default)]
struct Own {
    lines: Vec<Line>,
    /// The BFT height or PoW block height of each.
    heights: Vec<u32>,
    /// The roots of the full blocks.
    blocks: Vec<Line>,
}

impl Own {
    fn len(&self) -> u32 {
        self.lines.len() as u32
    }

    fn push(&mut self, line: Line, height: u32) {
        self.lines.push(line);
        self.heights.push(height);
        if let Some(block) = self.block(self.blocks.len()) {
            self.blocks.push(block_root(block));
        }
    }

    fn block(&self, at: usize) -> Option<&[Line; BLOCK]> {
        self.lines.as_chunks::<BLOCK>().0.get(at)
    }

    /// The list of the first `len` entries.
    fn list_at(&self, len: u32) -> List {
        let blocks = len as usize / BLOCK;
        let mut list = List::default();
        for root in &self.blocks[..blocks] {
            list.push_subtree(BLOCK_HEIGHT, *root).expect("the list ends at a block");
        }
        for line in &self.lines[blocks * BLOCK..len as usize] {
            list.push(*line).expect("the length is a u32");
        }
        list
    }

    /// `proof`, which is of the first `len` entries, with their list.
    fn proof_of(&self, chain: Chain, len: u32, proof: Vec<u8>) -> ListProof {
        let blocks = len as usize / BLOCK;
        ListProof {
            chain,
            len,
            height: self.heights[len as usize - 1],
            blocks: self.blocks[..blocks].to_vec(),
            tail: self.lines[blocks * BLOCK..len as usize].to_vec(),
            proof,
        }
    }

    /// Whether `lines`, from entry `first` on, are this node's own as far as it has them.
    fn agrees_from(&self, first: usize, lines: &[Line]) -> bool {
        self.lines.get(first..).unwrap_or_default().iter().zip(lines).all(|(own, line)| own == line)
    }

    /// Whether `proof` is of this node's own entries, as far as it has them.
    fn agrees(&self, proof: &ListProof) -> bool {
        // The height is the sender's word until this node has the entry.
        let is_height_ours = self.heights.get(proof.len as usize - 1).is_none_or(|own| *own == proof.height);
        is_height_ours && self.blocks.iter().zip(&proof.blocks).all(|(own, root)| own == root) && self.agrees_from(proof.blocks.len() * BLOCK, &proof.tail)
    }
}

#[derive(Default)]
struct ChainState {
    own: Own,
    /// Whether the proof on disk has been looked for.
    is_loaded: bool,
    /// The longest proof this node has of its own entries. It serves this one and proves on from it.
    proof: Option<Arc<ListProof>>,
    /// The length of a peer's proof this node goes by and has not reached the end of.
    coming: u32,
    /// The last height that a proof is known to cover, as a peer's proof has it.
    covered: Option<u32>,
    /// The entry after the proof, if this node cannot prove it for want of signatures.
    lacking: Option<u32>,
}

impl ChainState {
    fn proof_len(&self) -> u32 {
        self.proof.as_ref().map_or(0, |proof| proof.len)
    }

    /// Keeps `proof`, which is of this node's own entries, if it is longer than the one it has.
    fn keep(&mut self, proof: Arc<ListProof>) -> bool {
        let is_longer = proof.len > self.proof_len();
        if is_longer {
            self.lacking = None;
            self.proof = Some(proof);
        }
        is_longer
    }
}

struct Shared {
    chains: [Mutex<ChainState>; 2],
    store: ProofStore,
}

impl Shared {
    fn chain(&self, chain: Chain) -> std::sync::MutexGuard<'_, ChainState> {
        self.chains[chain as usize].lock().unwrap()
    }
}

/// Proofs of this node's own entries: a file each, named by chain and length, that holds the message
/// that carries the proof.
struct ProofStore {
    dir: PathBuf,
    /// Held while files change: the prover and the verifier both save proofs.
    writing: Mutex<()>,
}

impl ProofStore {
    fn prefix(chain: Chain) -> &'static str {
        match chain {
            Chain::Tfc => "tfc-",
            Chain::Pow => "pow-",
        }
    }

    fn path(&self, chain: Chain, len: u32) -> PathBuf {
        self.dir.join(format!("{}{len:010}", Self::prefix(chain)))
    }

    /// The lengths of the proofs of `chain`, longest first.
    fn saved(&self, chain: Chain) -> Vec<u32> {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut saved: Vec<u32> =
            files.filter_map(|file| file.file_name().to_str()?.strip_prefix(Self::prefix(chain))?.parse().ok()).collect();
        saved.sort_by_key(|len| Reverse(*len));
        saved
    }

    fn read(&self, chain: Chain, len: u32) -> Option<ListProof> {
        let packet = fs::read(self.path(chain, len)).ok()?;
        read_proof(packet.get(1..)?).filter(|proof| (proof.chain, proof.len) == (chain, len))
    }

    fn remove(&self, chain: Chain, len: u32) {
        let _ = fs::remove_file(self.path(chain, len));
    }

    /// Saves `proof`, and removes those before it that are not to be kept.
    fn save(&self, proof: &ListProof) {
        let _writing = self.writing.lock().unwrap();
        if let Err(error) = self.write(proof) {
            tracing::warn!(name: "proofs.not_saved", ?error, chain = ?proof.chain, entries = proof.len);
            return;
        }
        for len in self.saved(proof.chain) {
            if len.saturating_add(PROOFS_KEPT) <= proof.len && !len.is_multiple_of(PROOF_KEPT_EVERY) {
                self.remove(proof.chain, len);
            }
        }
    }

    fn write(&self, proof: &ListProof) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path(proof.chain, proof.len);
        let partial = path.with_extension("partial");
        fs::write(&partial, proof_packet(proof))?;
        fs::rename(&partial, &path)
    }
}

type Certificate = (FatPointerToTFC, Arc<VotingRoster>);

/// The certificate of BFT height `height`, as the next TFC carries it, and the roster it is of. Its
/// signatures may be missing.
fn tfc_certificate(height: u32) -> Option<Certificate> {
    let chain = bft_chain().read().unwrap();
    let voting = chain.voting_rosters.get(height as usize)?.clone();
    let pointer = decided_block(&chain, height as usize + 1)?.previous_block_fat_ptr.clone();
    Some((pointer, voting))
}

/// The certificate in the final PoW block at `height`, without its signatures, and the roster it is of.
fn pow_certificate(db: &ZebraDb, height: u32) -> Option<Certificate> {
    let (_, pointer) = db.block_prefix_without_signatures(HashOrHeight::Height(Height(height)))?;
    let named = usize::try_from(pointer.get_vote_template().height.0).ok()?;
    let voting = bft_chain().read().unwrap().voting_rosters.get(named)?.clone();
    Some((pointer, voting))
}

/// Reads this node's own entries of a chain in order.
struct Walk {
    chain: Chain,
    /// The next BFT height or PoW block height to look at.
    next: u32,
    /// The highest BFT height a PoW block has named.
    named: u64,
    /// An entry came that no proof can cover, and with it the end of what can be proven.
    is_over: bool,
}

impl Walk {
    fn new(chain: Chain) -> Self {
        let next = match chain {
            Chain::Tfc => 1,
            Chain::Pow => 0,
        };
        Self { chain, next, named: 0, is_over: false }
    }

    /// Adds the entries this node has and has not walked yet. Whether it got to the last by `until`.
    fn walk(&mut self, db: &ZebraDb, state: &Mutex<ChainState>, until: Instant) -> bool {
        while !self.is_over {
            if Instant::now() >= until {
                return false;
            }
            let found = match self.chain {
                Chain::Tfc => tfc_certificate(self.next),
                Chain::Pow => pow_certificate(db, self.next),
            };
            let Some((pointer, voting)) = found else { return true };
            let height = self.next;
            if self.chain == Chain::Pow {
                let named = pointer.get_vote_template().height.0;
                if named <= self.named {
                    self.next += 1;
                    continue;
                }
                self.named = named;
            }
            match line_of(&pointer, &voting) {
                Some(line) => state.lock().unwrap().own.push(line, height),
                None => {
                    self.is_over = true;
                    tracing::error!(name: "proofs.unprovable", chain = ?self.chain, height, "no proof can cover this certificate, nor those after it");
                }
            }
            self.next += 1;
        }
        true
    }
}

enum Attempt {
    Longer,
    /// This node is without the signatures of the next entry.
    Lacking,
    Refused(String),
}

/// Proofs of single certificates by their line, oldest first.
#[derive(Default)]
struct QuorumProofs(VecDeque<(Line, Vec<u8>)>);

impl QuorumProofs {
    fn get(&self, line: &Line) -> Option<&Vec<u8>> {
        self.0.iter().find(|(at, _)| at == line).map(|(_, proof)| proof)
    }

    fn insert(&mut self, line: Line, proof: Vec<u8>) {
        if self.0.len() == QUORUM_PROOFS_KEPT {
            self.0.pop_front();
        }
        self.0.push_back((line, proof));
    }
}

/// Makes the proof of `chain` longer by the entry after it. An error is the program's.
fn prove_next(program: &mut ProofProgram, shared: &Shared, chain: Chain, db: &ZebraDb, quorums: &mut QuorumProofs) -> Result<Attempt, Error> {
    let started = Instant::now();
    let (before, list, line, height) = {
        let state = shared.chain(chain);
        let len = state.proof_len();
        // The verifier may have kept a peer's proof of every entry since the caller looked.
        if len >= state.own.len() {
            return Ok(Attempt::Longer);
        }
        (state.proof.clone(),state.own.list_at(len), state.own.lines[len as usize], state.own.heights[len as usize])
    };
    let certificate = match chain {
        Chain::Tfc => tfc_certificate(height),
        Chain::Pow => pow_certificate(db, height),
    };
    let (pointer, voting) = certificate.expect("this node has walked past this entry");
    let statement = statement_of(&pointer, &voting).expect("this entry has a line");
    if quorums.get(&line).is_none() {
        let pointer = db.with_stored_signatures(pointer);
        if !pointer.certificate.holds_signatures() {
            return Ok(Attempt::Lacking);
        }
        let Some(input) = prover_input_of(&pointer, &voting) else { return Ok(Attempt::Refused("it has no prover input".to_owned())) };
        match program.prove(&input) {
            Ok((proven, proof)) if proven == statement => quorums.insert(line, proof),
            Ok(_) => return Ok(Attempt::Refused("the proof is of another certificate".to_owned())),
            Err(Error::Refused(why)) => return Ok(Attempt::Refused(why)),
            Err(error) => return Err(error),
        }
    }
    let quorum = quorums.get(&line).expect("it was just added");
    let proof = match program.extend(&list, before.as_ref().map_or(&[][..], |before| &before.proof[..]), &statement, quorum) {
        Ok(proof) if proof.len() <= MAX_PROOF_BYTES => proof,
        Ok(_) => return Ok(Attempt::Refused("the proof is too large to send".to_owned())),
        Err(Error::Refused(why)) => return Ok(Attempt::Refused(why)),
        Err(error) => return Err(error),
    };
    let (proof, is_kept) = {
        let mut state = shared.chain(chain);
        let proof = Arc::new(state.own.proof_of(chain, list.len() + 1, proof));
        (proof.clone(), state.keep(proof))
    };
    tracing::info!(name: "proofs.extended", ?chain, entries = proof.len, bytes = proof.proof.len(), seconds = started.elapsed().as_secs_f64(), peak_mib = program.peak_mib());
    if is_kept {
        shared.store.save(&proof);
    }
    Ok(Attempt::Longer)
}

fn prove_all(program: PathBuf, shared: &Shared, db: &ZebraDb) {
    let mut program = ProofProgram::new(program);
    let mut quorums = QuorumProofs::default();
    // The length of each chain's proof when the program refused to make it longer.
    let mut refused = [None; 2];
    while !is_shutting_down() {
        let mut ready: Vec<(u32, u32, Chain)> = Vec::new();
        for chain in CHAINS {
            let state = shared.chain(chain);
            let len = state.proof_len();
            // A proof far ahead will save this node the work once it has those entries. One a little
            // ahead may be of entries that never come.
            let is_covered_soon = state.coming > state.own.len().saturating_add(LEAD);
            if state.is_loaded && !is_covered_soon && state.own.len() > len && refused[chain as usize] != Some(len) {
                ready.push((state.own.len() - len, len, chain));
            }
        }
        // The chain that is further behind first.
        ready.sort_by_key(|&(behind, ..)| Reverse(behind));
        let mut wait = Some(PROVER_IDLE);
        for (_, len, chain) in ready {
            match prove_next(&mut program, shared, chain, db, &mut quorums) {
                Ok(Attempt::Longer) => {
                    wait = None;
                    break;
                }
                Ok(Attempt::Lacking) => shared.chain(chain).lacking = Some(len),
                Ok(Attempt::Refused(why)) => {
                    refused[chain as usize] = Some(len);
                    tracing::error!(name: "proofs.unprovable", ?chain, entry = len, why, "a valid certificate could not be proven; this node goes on once a peer sends a longer proof");
                    shared.chain(chain).lacking = Some(len);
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

/// What peers send for the verifier.
pub(super) enum Sent {
    Proof(ListProof),
    Lines { chain: Chain, block: u32, lines: Vec<Line> },
}

enum ToVerifier {
    Peers(Vec<ProofPeer>),
    Sent(ConnectionKey, Sent),
}

/// Requests that may still be answered: of whom, for what and when.
#[derive(Default)]
struct Requests(Vec<(ConnectionKey, Ask, Instant)>);

impl Requests {
    /// Asks the first of `peers` with the fewest unanswered requests, unless an answer may still come.
    fn send(&mut self, ask: Ask, peers: impl Iterator<Item = ConnectionKey>, now: Instant) -> Option<(ConnectionKey, Ask)> {
        self.0.retain(|&(_, _, at)| now < at + REQUEST_KEPT);
        if self.0.iter().any(|&(_, _, at)| now < at + ANSWER_WAIT) {
            return None;
        }
        let peer = peers.min_by_key(|peer| self.0.iter().filter(|(asked, ..)| asked == peer).count())?;
        self.0.push((peer, ask, now));
        Some((peer, ask))
    }

    /// Whether `from` was asked for this. An answer is taken once.
    fn answer(&mut self, from: ConnectionKey, is_answer: impl Fn(Ask) -> bool) -> bool {
        let at = self.0.iter().position(|&(peer, ask, _)| peer == from && is_answer(ask));
        at.map(|at| self.0.swap_remove(at)).is_some()
    }
}

/// A peer's proof this node goes by.
struct Held {
    from: ConnectionKey,
    proof: Arc<ListProof>,
    at: Instant,
    /// The lines of its full blocks near this node's entries, as far as they have come.
    lines: BTreeMap<u32, Vec<Line>>,
    lacking_since: Option<Instant>,
}

/// The full blocks whose lines a node with `own_len` entries needs: those of its next [`BLOCK`]
/// entries, by which it judges what it has yet to reach.
fn blocks_near(own_len: u32) -> std::ops::RangeInclusive<u32> {
    let block = own_len / BLOCK as u32;
    block..=block + 1
}

impl Held {
    fn agrees(&self, own: &Own) -> bool {
        own.agrees(&self.proof) && self.lines.iter().all(|(block, lines)| own.agrees_from(*block as usize * BLOCK, lines))
    }
}

/// How a node comes to hold a peer's proof of one chain and the lines it needs of it.
#[derive(Default)]
struct Joiner {
    proofs: Requests,
    lines: Requests,
    held: Option<Held>,
    next_proof_at: Option<Instant>,
}

impl Joiner {
    fn held_len(&self) -> u32 {
        self.held.as_ref().map_or(0, |held| held.proof.len)
    }

    /// What to ask of whom. `longer`: the length a proof must be past, and the peers that may have one, if
    /// this node needs one.
    fn requests(&mut self, own_len: u32, longer: Option<(u32, &[ConnectionKey])>, peers: &[ConnectionKey], now: Instant) -> Vec<(ConnectionKey, Ask)> {
        let mut requests = Vec::new();
        if let Some(held) = &mut self.held {
            let near = blocks_near(own_len);
            held.lines.retain(|block, _| near.contains(block));
            let lacking = near.into_iter().find(|block| (*block as usize) < held.proof.blocks.len() && !held.lines.contains_key(block));
            match lacking {
                None => held.lacking_since = None,
                Some(block) => {
                    held.lacking_since.get_or_insert(now);
                    let sender = peers.iter().filter(|peer| **peer == held.from);
                    requests.extend(self.lines.send(Ask::Lines { block }, sender.chain(peers).copied(), now));
                }
            }
        }
        if let Some((have, holders)) = longer.filter(|_| self.next_proof_at.is_none_or(|at| now >= at)) {
            if let Some(request) = self.proofs.send(Ask::Proof { have }, holders.iter().copied(), now) {
                self.next_proof_at = Some(now + ANSWER_WAIT);
                requests.push(request);
            }
        }
        requests
    }

    /// Whether `proof` is to be checked and held, and if not, whether it is of another chain than this
    /// node's: `None` if it was not asked for or is of no use.
    fn on_proof(&mut self, from: ConnectionKey, proof: &ListProof, own: &Own, proof_len: u32) -> Option<bool> {
        let is_answer = self.proofs.answer(from, |ask| matches!(ask, Ask::Proof { have } if proof.len > have));
        (is_answer && proof.len > proof_len.max(self.held_len())).then(|| own.agrees(proof))
    }

    /// Goes by `proof`, which is valid.
    fn hold(&mut self, from: ConnectionKey, proof: Arc<ListProof>, now: Instant) {
        let mut lines = BTreeMap::new();
        if let Some(before) = self.held.take() {
            lines = before.lines;
            lines.retain(|block, _| proof.blocks.get(*block as usize) == Some(&before.proof.blocks[*block as usize]));
        }
        self.held = Some(Held { from, proof, at: now, lines, lacking_since: None });
    }

    /// Whether `lines` are of use. An error is the peer whose own proof they do not fit.
    fn on_lines(&mut self, from: ConnectionKey, block: u32, lines: Vec<Line>) -> Result<bool, ConnectionKey> {
        if !self.lines.answer(from, |ask| ask == Ask::Lines { block }) {
            return Ok(false);
        }
        let Some(held) = &mut self.held else { return Ok(false) };
        let (Some(root), Ok(full)) = (held.proof.blocks.get(block as usize), <&[Line; BLOCK]>::try_from(&lines[..])) else {
            return Ok(false);
        };
        if block_root(full) != *root {
            // Either of the two may have lied if the proof is another peer's.
            if held.from != from {
                return Ok(false);
            }
            self.held = None;
            return Err(from);
        }
        held.lines.insert(block, lines);
        held.lacking_since = None;
        Ok(true)
    }

    /// Drops the proof held if it is of other entries than this node's own, or its lines do not come. The
    /// error is who sent it.
    fn check(&mut self, own: &Own, now: Instant) -> Result<(), ConnectionKey> {
        let bad = self.held.take_if(|held| !held.agrees(own) || held.lacking_since.is_some_and(|since| now >= since + LINES_WAIT));
        bad.map_or(Ok(()), |held| Err(held.from))
    }

    /// The lines by which certificates pass without signatures.
    fn vouched(&self, own_len: u32) -> HashSet<Line> {
        let Some(held) = &self.held else { return HashSet::new() };
        let mut lines: HashSet<Line> = held.lines.values().flatten().copied().collect();
        if blocks_near(own_len).contains(&(held.proof.blocks.len() as u32)) {
            lines.extend(&held.proof.tail);
        }
        lines
    }

    fn covered(&self, own_len: u32, now: Instant) -> Option<u32> {
        let held = self.held.as_ref()?;
        (held.proof.len > own_len || now < held.at + COVER_KEPT).then_some(held.proof.height)
    }
}

/// The verifier's work on one chain.
struct ChainWork {
    chain: Chain,
    walk: Walk,
    joiner: Joiner,
    /// The number of this node's entries at the last look, if nothing else has changed since.
    seen: Option<u32>,
}

impl ChainWork {
    /// Finds the longest proof on disk that is of this node's own entries.
    fn load(&self, program: &mut ProofProgram, shared: &Shared) -> Result<(), Error> {
        let chain = self.chain;
        for len in shared.store.saved(chain) {
            let proof = shared.store.read(chain, len);
            {
                let state = shared.chain(chain);
                // One of entries that this node lost and will have again.
                if len > state.own.len() {
                    continue;
                }
                if !proof.as_ref().is_some_and(|proof| state.own.agrees(proof)) {
                    drop(state);
                    shared.store.remove(chain, len);
                    continue;
                }
            }
            let proof = proof.expect("it was read");
            match program.verify(&proof.list().commitment(), &proof.proof) {
                Ok(()) => {
                    tracing::info!(name: "proofs.loaded", ?chain, entries = len);
                    shared.chain(chain).keep(Arc::new(proof));
                    break;
                }
                Err(Error::Refused(why)) => {
                    tracing::warn!(name: "proofs.saved_proof_refused", ?chain, entries = len, why, "a saved proof of this node's own certificates does not verify, as after a change of the proof program; removing it");
                    shared.store.remove(chain, len);
                }
                // A file that stops the program would stop it at every try.
                Err(Error::Stopped(_)) => {}
                Err(error) => return Err(error),
            }
        }
        shared.chain(chain).is_loaded = true;
        Ok(())
    }

    /// Brings what this node goes by up to its own entries. An error is a peer that lied.
    fn update(&mut self, shared: &Shared, now: Instant) -> Result<(), ConnectionKey> {
        let mut state = shared.chain(self.chain);
        let own_len = state.own.len();
        let checked = self.joiner.check(&state.own, now);
        let reached = match &self.joiner.held {
            Some(held) if held.proof.len <= own_len => Some(held.proof.clone()),
            _ => None,
        };
        state.coming = if reached.is_none() { self.joiner.held_len() } else { 0 };
        let covered = self.joiner.covered(own_len, now);
        let mut has_news = covered != state.covered;
        state.covered = covered;
        let to_save = reached.filter(|proof| state.keep(proof.clone()));
        drop(state);

        if checked.is_err() || self.seen.is_none_or(|seen| seen / BLOCK as u32 != own_len / BLOCK as u32) {
            PROVEN.lock().unwrap().set(self.chain, self.joiner.vouched(own_len));
            has_news = true;
        }
        self.seen = Some(own_len);
        if has_news {
            super::wake_sync_thread();
        }
        if let Some(proof) = to_save {
            tracing::info!(name: "proofs.covered", chain = ?self.chain, entry = proof.len - 1);
            shared.store.save(&proof);
        }
        checked
    }

    fn requests(&mut self, shared: &Shared, db: &ZebraDb, peers: &[ProofPeer], now: Instant) -> Vec<(ConnectionKey, Ask)> {
        let (own_len, proof_len, lacking) = {
            let state = shared.chain(self.chain);
            if !state.is_loaded {
                return Vec::new();
            }
            (state.own.len(), state.proof_len(), state.lacking)
        };
        let have = proof_len.max(self.joiner.held_len());
        let pow_final = db.finalized_tip_height().map_or(0, |height| height.0);
        let is_ahead = |peer: &&ProofPeer| match self.chain {
            Chain::Tfc => peer.decided_len > u64::from(own_len) + 2 + u64::from(LEAD),
            Chain::Pow => peer.pow_final > pow_final.saturating_add(LEAD),
        };
        let keys: Vec<ConnectionKey> = peers.iter().map(|peer| peer.key).collect();
        let ahead: Vec<ConnectionKey> = peers.iter().filter(is_ahead).map(|peer| peer.key).collect();
        // Every peer may have a proof of the entries this node has, whether it says it is ahead or not.
        let longer = if lacking.is_some_and(|entry| have <= entry) || own_len > have.saturating_add(LEAD) {
            Some((have, &keys[..]))
        } else if !ahead.is_empty() {
            Some((have, &ahead[..]))
        } else {
            None
        };
        self.joiner.requests(own_len, longer, &keys, now)
    }
}

fn verify_all(program: PathBuf, shared: &Shared, inbox: &Receiver<ToVerifier>, requests: &Sender<(ConnectionKey, Vec<u8>)>, db: &ZebraDb) {
    let mut program = ProofProgram::new(program);
    let mut works = CHAINS.map(|chain| ChainWork { chain, walk: Walk::new(chain), joiner: Joiner::default(), seen: None });
    let mut peers: Vec<ProofPeer> = Vec::new();
    // Peers that sent a false proof, or a true one of something other than the certificates of the
    // chain this node came to hold.
    let mut distrusted: HashSet<ConnectionKey> = HashSet::new();
    let mut retry_at = Instant::now();
    let mut wait = Duration::ZERO;

    while !is_shutting_down() {
        match inbox.recv_timeout(wait) {
            Ok(ToVerifier::Peers(now)) => {
                distrusted.retain(|key| now.iter().any(|peer| peer.key == *key));
                peers = now;
                peers.retain(|peer| !distrusted.contains(&peer.key));
            }
            Ok(ToVerifier::Sent(from, _)) if distrusted.contains(&from) => {}
            Ok(ToVerifier::Sent(from, Sent::Lines { chain, block, lines })) => {
                let work = &mut works[chain as usize];
                match work.joiner.on_lines(from, block, lines) {
                    Ok(true) => work.seen = None,
                    Ok(false) => {}
                    Err(liar) => {
                        tracing::warn!(name: "proofs.other_lines", peer = ?liar, ?chain, block, "a peer's lines are not those of its proof");
                        work.seen = None;
                        distrusted.insert(liar);
                    }
                }
            }
            Ok(ToVerifier::Sent(from, Sent::Proof(proof))) => {
                let (chain, entries) = (proof.chain, proof.len);
                let work = &mut works[chain as usize];
                let is_ours = {
                    let state = shared.chain(chain);
                    work.joiner.on_proof(from, &proof, &state.own, state.proof_len())
                };
                match is_ours.map(|is_ours| is_ours.then(|| program.verify(&proof.list().commitment(), &proof.proof))) {
                    None => {}
                    Some(None) => {
                        tracing::warn!(name: "proofs.other_certificate", peer = ?from, ?chain, entries, "a peer proved other certificates than the chain holds");
                        distrusted.insert(from);
                    }
                    Some(Some(Ok(()))) => {
                        tracing::info!(name: "proofs.verified", ?chain, entries, peer = ?from, height = proof.height, bytes = proof.proof.len());
                        work.joiner.hold(from, Arc::new(proof), Instant::now());
                        work.seen = None;
                    }
                    Some(Some(Err(Error::Refused(why)))) => {
                        tracing::warn!(name: "proofs.false_proof", peer = ?from, ?chain, entries, why);
                        distrusted.insert(from);
                    }
                    Some(Some(Err(error))) => {
                        tracing::warn!(name: "proofs.verifier_failed", ?error, peer = ?from);
                        // A proof that stops the verifier would stop it at every try, and another peer's may
                        // not. Without a program no proof can be checked.
                        if matches!(error, Error::Stopped(_)) {
                            distrusted.insert(from);
                        } else {
                            retry_at = Instant::now() + PROGRAM_RETRY;
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        wait = WALK_EVERY;
        for work in &mut works {
            let chain = work.chain;
            let is_at_the_end = work.walk.walk(db, &shared.chains[chain as usize], Instant::now() + WALK_FOR);
            if !is_at_the_end {
                wait = Duration::ZERO;
            }
            let now = Instant::now();
            if is_at_the_end && now >= retry_at && !shared.chain(chain).is_loaded {
                if let Err(error) = work.load(&mut program, shared) {
                    tracing::warn!(name: "proofs.verifier_failed", ?error, "reading proofs back stopped for a minute");
                    retry_at = now + PROGRAM_RETRY;
                }
            }
            if let Err(from) = work.update(shared, now) {
                tracing::warn!(name: "proofs.other_certificate", peer = ?from, ?chain, "a peer proved other certificates than the chain holds, or sent no lines for its proof");
                distrusted.insert(from);
            }
            peers.retain(|peer| !distrusted.contains(&peer.key));
            if now < retry_at {
                continue;
            }
            for (peer, ask) in work.requests(shared, db, &peers, now) {
                if requests.send((peer, request_packet(chain, ask))).is_err() {
                    return;
                }
                super::wake_sync_thread();
            }
        }
    }
}

struct Verifier {
    to: SyncSender<ToVerifier>,
    requests: Receiver<(ConnectionKey, Vec<u8>)>,
    peers_told_at: Option<Instant>,
}

/// The sync loop's end of the threads. Without a program it does nothing.
pub(super) struct ProofThreads {
    shared: Arc<Shared>,
    verifier: Option<Verifier>,
    keep_all_signatures: bool,
}

pub(super) fn start(config: &crate::config::Config, db: &ZebraDb) -> ProofThreads {
    let store = ProofStore { dir: config.cache_dir.join("certificate_proofs"), writing: Mutex::default() };
    let shared = Arc::new(Shared { chains: Default::default(), store });
    if config.keep_all_signatures {
        tracing::info!(name: "proofs.keeping_all_signatures", "state.keep_all_signatures is on: every TFC and PoW block is fetched with its signatures");
    }
    if let Some(program) = config.proof_program.clone().filter(|_| config.prove_certificates) {
        let (shared, db) = (shared.clone(), db.clone());
        std::thread::Builder::new()
            .name("certificate prover".to_owned())
            .spawn(move || prove_all(program, &shared, &db))
            .expect("a thread starts");
    }
    let verifier = config.proof_program.clone().map(|program| {
        let (to, inbox) = std::sync::mpsc::sync_channel(VERIFIER_QUEUE);
        let (requests_to, requests) = std::sync::mpsc::channel();
        let (shared, db) = (shared.clone(), db.clone());
        std::thread::Builder::new()
            .name("proof verifier".to_owned())
            .spawn(move || verify_all(program, &shared, &inbox, &requests_to, &db))
            .expect("a thread starts");
        Verifier { to, requests, peers_told_at: None }
    });
    ProofThreads { shared, verifier, keep_all_signatures: config.keep_all_signatures }
}

impl ProofThreads {
    /// The message that answers a request, if this node can.
    pub fn packet(&self, chain: Chain, ask: Ask) -> Option<Vec<u8>> {
        match ask {
            Ask::Proof { have } => {
                let proof = self.shared.chain(chain).proof.clone().filter(|proof| proof.len > have)?;
                Some(proof_packet(&proof))
            }
            Ask::Lines { block } => {
                let state = self.shared.chain(chain);
                Some(lines_packet(chain, block, state.own.block(usize::try_from(block).ok()?)?))
            }
        }
    }

    /// Whether this node may fetch certificates without their signatures, to go by proofs.
    pub fn stand_for_signatures(&self) -> bool {
        self.verifier.is_some() && !self.keep_all_signatures
    }

    /// The BFT height or PoW block height that a peer's proof reaches, by which this node may go.
    pub fn covered(&self, chain: Chain) -> Option<u32> {
        self.shared.chain(chain).covered
    }

    /// Hands the verifier what a peer sent.
    pub fn on_sent(&self, from: ConnectionKey, sent: Sent) {
        if let Some(verifier) = &self.verifier {
            // What a full queue drops is asked for again.
            let _ = verifier.to.try_send(ToVerifier::Sent(from, sent));
        }
    }

    /// Tells the verifier, once a second, who answers proof requests, and takes the requests to
    /// send.
    pub fn poll(&mut self, peers: impl FnOnce() -> Vec<ProofPeer>) -> Vec<(ConnectionKey, Vec<u8>)> {
        let Some(verifier) = &mut self.verifier else { return Vec::new() };
        let now = Instant::now();
        if verifier.peers_told_at.is_none_or(|told_at| now - told_at >= Duration::from_secs(1)) {
            verifier.peers_told_at = Some(now);
            let _ = verifier.to.try_send(ToVerifier::Peers(peers()));
        }
        verifier.requests.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, seq::{IndexedRandom, SliceRandom}, RngExt, SeedableRng};

    use super::*;

    fn seeded() -> StdRng {
        let seed = std::env::var("PROOF_THREADS_SEED").ok().map_or_else(rand::random, |seed| seed.parse().unwrap());
        eprintln!("PROOF_THREADS_SEED={seed}");
        StdRng::seed_from_u64(seed)
    }

    /// Often near a block's edge.
    fn any_len(rng: &mut StdRng, least: u32, most: u32) -> u32 {
        let len = rng.random_range(least..=most);
        if rng.random() {
            return len;
        }
        let edge = (len + BLOCK as u32 / 2) / BLOCK as u32 * BLOCK as u32;
        (edge + rng.random_range(0..5)).saturating_sub(2).clamp(least, most)
    }

    fn own_of(lines: &[Line]) -> Own {
        let mut own = Own::default();
        lines.iter().zip(1..).for_each(|(line, height)| own.push(*line, height));
        own
    }

    /// The list at every length is the one that adding its lines one by one makes, and a proof message
    /// carries the same list. Lines that differ anywhere this node can see are told apart.
    #[test]
    fn the_list_at_any_length_is_that_of_its_lines() {
        let mut rng = seeded();
        let mut told_apart = 0;
        for _ in 0..40 {
            let mut lines: Vec<Line> = (0..any_len(&mut rng, 1, 4200)).map(|_| rng.random()).collect();
            let own = own_of(&lines);
            for _ in 0..10 {
                let len = any_len(&mut rng, 1, own.len());
                let mut list = List::default();
                lines[..len as usize].iter().for_each(|line| list.push(*line).unwrap());
                assert_eq!(own.list_at(len), list);
                let proof = own.proof_of(Chain::Tfc, len, vec![1]);
                assert_eq!((proof.list(), proof.height), (list, len));
                assert_eq!(read_proof(&proof_packet(&proof)[1..]).as_ref(), Some(&proof));

                // One line changed: seen once this node has the whole block it is in, or at once in the tail.
                let at = rng.random_range(0..len as usize);
                let was = std::mem::replace(&mut lines[at], rng.random());
                let other = own_of(&lines[..len as usize]).proof_of(Chain::Tfc, len, vec![1]);
                lines[at] = was;
                let some = own_of(&lines[..any_len(&mut rng, 1, own.len()) as usize]);
                assert!(some.agrees(&proof));
                let other_height = ListProof { height: len ^ 1 << rng.random_range(0..32), ..proof.clone() };
                assert_eq!(some.agrees(&other_height), some.len() < len);
                let in_tail = at >= other.blocks.len() * BLOCK;
                let is_seen = if in_tail { at < some.lines.len() } else { at / BLOCK < some.blocks.len() };
                assert_eq!(some.agrees(&other), !is_seen);
                told_apart += u32::from(is_seen);
            }
        }
        assert!(told_apart > 50, "told apart {told_apart}");
    }

    /// Files that proofs of random lengths leave: the last few, and one of each thousand.
    #[test]
    fn the_last_proofs_stay_on_disk() {
        let mut rng = seeded();
        let own = own_of(&(0..5000).map(|_| rng.random()).collect::<Vec<Line>>());
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let store = ProofStore { dir: dir.path().join("proofs"), writing: Mutex::default() };
            let (mut len, mut saved) = (rng.random_range(1..4000), Vec::new());
            for _ in 0..40 {
                store.save(&own.proof_of(Chain::Pow, len, vec![7; 9]));
                saved.push(len);
                len += if rng.random_ratio(1, 10) { rng.random_range(1..30) } else { 1 };
                if rng.random_ratio(1, 20) {
                    len = len.next_multiple_of(1000);
                }
                if len > own.len() {
                    break;
                }
            }
            let last = *saved.last().unwrap();
            let mut expected: Vec<u32> = saved.into_iter().filter(|len| len + PROOFS_KEPT > last || len % PROOF_KEPT_EVERY == 0).collect();
            expected.reverse();
            assert_eq!(store.saved(Chain::Pow), expected);
            assert!(store.saved(Chain::Tfc).is_empty());
            assert_eq!(store.read(Chain::Pow, last), Some(own.proof_of(Chain::Pow, last, vec![7; 9])));
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Honest,
        Silent,
        /// Proves a list that leaves the chain's at some entry.
        Liar,
        /// Proves the chain's own list and says it ends at another height.
        WrongHeight,
    }

    /// A node that joins among random peers. It never blames an honest peer, blames a liar once its own
    /// entries reach the lie, comes to keep only proofs of its own entries, and with honest peers takes most
    /// entries by their lines.
    #[test]
    fn a_joining_node_goes_by_honest_proofs_and_blames_only_liars() {
        let mut rng = seeded();
        let (mut passed, mut caught, mut adopted, mut silences) = (0u32, 0, 0, 0);
        for _ in 0..150 {
            let truth: Vec<Line> = (0..any_len(&mut rng, 40, 3500)).map(|_| rng.random()).collect();
            let true_own = own_of(&truth);
            // A liar's list from its lie on.
            let lie_at = rng.random_range(0..truth.len());
            let mut lie = truth.clone();
            lie[lie_at..].iter_mut().for_each(|line| *line = rng.random());
            let lie_own = own_of(&lie);
            let all_honest = rng.random_ratio(1, 3);
            let kinds: Vec<(ConnectionKey, Kind)> = (0..rng.random_range(1..6))
                .map(|port| {
                    let key = ConnectionKey { ip: std::net::Ipv6Addr::LOCALHOST, port, key_15_bits: 0 };
                    (key, if all_honest { Kind::Honest } else { *[Kind::Honest, Kind::Silent, Kind::Liar, Kind::WrongHeight].choose(&mut rng).unwrap() })
                })
                .collect();
            let kind_of = |peer: ConnectionKey| kinds.iter().find(|(key, _)| *key == peer).unwrap().1;

            let mut joiner = Joiner::default();
            let mut own = Own::default();
            let mut kept: Option<Arc<ListProof>> = None;
            let blame = |blamed: &mut Vec<ConnectionKey>, peer: ConnectionKey| {
                assert!(matches!(kind_of(peer), Kind::Liar | Kind::WrongHeight), "an honest peer was blamed");
                assert!(!blamed.contains(&peer), "a liar was heard again");
                blamed.push(peer);
            };
            let mut now = Instant::now();
            let mut out: Vec<(ConnectionKey, Ask, Instant)> = Vec::new();
            // How far the peers have proven, and how many entries passed by their lines.
            let mut proven = any_len(&mut rng, 1, true_own.len());
            let is_mostly_proven = proven > true_own.len() / 2;
            let mut by_lines = 0;
            let mut blamed: Vec<ConnectionKey> = Vec::new();
            while own.len() < true_own.len() {
                now += Duration::from_millis(rng.random_range(1..1500));
                proven = (proven + rng.random_range(0..3)).min(true_own.len());
                let mut peers: Vec<ConnectionKey> = kinds.iter().map(|(key, _)| *key).filter(|key| !blamed.contains(key)).collect();
                peers.shuffle(&mut rng);
                let have = kept.as_ref().map_or(0, |proof| proof.len).max(joiner.held_len());
                for (peer, ask) in joiner.requests(own.len(), Some((have, &peers)), &peers, now) {
                    assert!(peers.contains(&peer));
                    if let Ask::Lines { block } = ask {
                        assert!(blocks_near(own.len()).contains(&block));
                    }
                    out.push((peer, ask, now + Duration::from_millis(rng.random_range(1..9000))));
                }
                out.retain(|&(from, ask, due)| {
                    if now < due {
                        return true;
                    }
                    let theirs = match kind_of(from) {
                        Kind::Honest | Kind::WrongHeight => &true_own,
                        Kind::Liar => &lie_own,
                        Kind::Silent => {
                            silences += 1;
                            return false;
                        }
                    };
                    if blamed.contains(&from) {
                        return false;
                    }
                    match ask {
                        Ask::Proof { have } => {
                            if proven > have {
                                let mut proof = theirs.proof_of(Chain::Tfc, proven, vec![1]);
                                if kind_of(from) == Kind::WrongHeight {
                                    proof.height ^= 1 << rng.random_range(0..32);
                                }
                                let stranger = ConnectionKey { port: 999, ..from };
                                let kept_len = kept.as_ref().map_or(0, |proof| proof.len);
                                assert_eq!(joiner.on_proof(stranger, &proof, &own, kept_len), None);
                                match joiner.on_proof(from, &proof, &own, kept_len) {
                                    Some(true) => joiner.hold(from, Arc::new(proof), now),
                                    Some(false) => blame(&mut blamed, from),
                                    None => {}
                                }
                            }
                        }
                        Ask::Lines { block } => {
                            if let Some(lines) = theirs.block(block as usize) {
                                if let Err(liar) = joiner.on_lines(from, block, lines.to_vec()) {
                                    blame(&mut blamed, liar);
                                }
                            }
                        }
                    }
                    false
                });

                // This node takes entries that lines vouch for at once, and others by their signatures, slowly.
                let vouched = joiner.vouched(own.len());
                let block = own.len() / BLOCK as u32;
                for _ in 0..rng.random_range(1..400) {
                    let Some(line) = truth.get(own.lines.len()).filter(|_| own.len() / BLOCK as u32 == block) else { break };
                    if vouched.contains(line) {
                        by_lines += 1;
                    } else if rng.random_bool(0.3) {
                        break;
                    }
                    own.push(*line, own.len() + 1);
                }
                if let Err(liar) = joiner.check(&own, now) {
                    blame(&mut blamed, liar);
                    caught += 1;
                }
                if let Some(held) = &joiner.held {
                    if held.proof.len <= own.len() && held.proof.len > kept.as_ref().map_or(0, |proof| proof.len) {
                        assert_eq!(*held.proof, true_own.proof_of(Chain::Tfc, held.proof.len, vec![1]), "a proof of other entries was kept");
                        kept = Some(held.proof.clone());
                        adopted += 1;
                    }
                }
            }
            if all_honest && is_mostly_proven && own.len() > 1500 {
                assert!(by_lines > own.len() / 4, "{by_lines} of {} by lines", own.len());
            }
            passed += by_lines;
        }
        assert!(passed > 20_000 && caught > 10 && adopted > 100 && silences > 50, "passed {passed}, caught {caught}, adopted {adopted}, silences {silences}");
    }
}
