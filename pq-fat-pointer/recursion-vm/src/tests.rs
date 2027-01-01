//! Random rosters, votes and chains. `SEED` replays a run, and `ROUNDS` and `LENGTH` set how much is tried.

use super::*;
use pq_blincs::FixtureKey;
use pq_statement::compact::{Batch, Seat};
use pq_statement::{Context as Certificate, PRECOMMIT, Statement, Vote, quorum as is_quorum};
use quorum::{LEAF_SEATS, Tree};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let seed = setting("SEED").unwrap_or_else(|| RandomState::new().hash_one(0));
        eprintln!("SEED={seed}");
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn hash(&mut self) -> Hash {
        std::array::from_fn(|_| self.next() as u8)
    }

    /// A value close to `old`, or a plausible one of another kind.
    fn other(&mut self, old: F192) -> F192 {
        loop {
            let new = match self.below(6) {
                0 => F192::ZERO,
                1 => F192::ONE,
                2 => cells::count(self.below(256)),
                3 => old + F192::new(1 << self.below(64), 0, 0),
                4 => old + F192::new(0, 1 << self.below(64), 0),
                _ => F192::new(self.next(), self.next(), self.next()),
            };
            if new != old {
                return new;
            }
        }
    }
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// Making a key takes a second, so finalizers draw theirs from a few, which the format allows.
fn keys() -> &'static [FixtureKey] {
    static KEYS: OnceLock<Vec<FixtureKey>> = OnceLock::new();
    KEYS.get_or_init(|| {
        (0..16u8)
            .into_par_iter()
            .map(|i| FixtureKey::new([i; 32]))
            .collect()
    })
}

struct Finalizer {
    key: usize,
    stake: u64,
    name: Hash,
}

fn roster(rng: &mut Rng, seats: usize) -> Vec<Finalizer> {
    let scale = rng.below(52);
    (0..seats)
        .map(|_| Finalizer {
            key: rng.below(keys().len()),
            stake: match rng.below(8) {
                0 => MAX_STAKE,
                1 => 1,
                _ => 1 + (rng.next() & ((1 << scale) - 1)),
            },
            name: rng.hash(),
        })
        .collect()
}

fn random_vote(rng: &mut Rng) -> Vote {
    Vote {
        namespace: rng.hash(),
        tfc_hash: rng.hash(),
        height: 1 + rng.next() / 2,
        round: PRECOMMIT | rng.next() as u32,
    }
}

fn certificate(rng: &mut Rng, roster: &[Finalizer], reach: bool) -> Batch {
    let vote = random_vote(rng);
    certificate_of(rng, vote, roster, reach)
}

/// A vote signed by finalizers in a random order, up to the quorum or one signer short of it, or past it.
fn certificate_of(rng: &mut Rng, vote: Vote, roster: &[Finalizer], reach: bool) -> Batch {
    let mut order: Vec<usize> = (0..roster.len()).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, rng.below(i + 1));
    }
    let total = roster.iter().map(|f| f.stake).sum();
    let mut signed = 0;
    let mut bitmap = [0u32; 32];
    let extra = rng.below(3) == 0;
    for i in order {
        let after = signed + roster[i].stake;
        let take = if reach {
            !is_quorum(signed, total) || (extra && rng.below(2) == 0)
        } else {
            !is_quorum(after, total)
        };
        if take {
            signed = after;
            bitmap[i / 32] |= 1 << (i % 32);
        }
    }
    signed_by(vote, roster, bitmap)
}

fn signed_by(vote: Vote, roster: &[Finalizer], bitmap: [u32; 32]) -> Batch {
    let context = Certificate {
        vote,
        seats: roster.len() as u16,
        bitmap,
    };
    let rows = roster
        .par_iter()
        .enumerate()
        .map(|(i, f)| {
            let key = &keys()[f.key];
            let sign = || key.sign(&vote.finalizer_message(&f.name)).to_vec();
            Seat {
                key: key.public().to_vec(),
                stake: f.stake,
                finalizer: f.name,
                signature: context.selected(i as u16).then(sign),
            }
        })
        .collect();
    Batch { context, rows }
}

fn stream<'a>(hints: &'a mut Hints, name: &str) -> &'a mut Vec<Vec<F192>> {
    let found = hints.streams.iter_mut().find(|(n, _)| n == name);
    &mut found.unwrap().1
}

/// Run the guest alone, on whatever witness and statement it is given.
fn execute(program: &isa::Program, hints: &Hints, public: [F192; 2]) -> Result<()> {
    let trace = lean_vm_core::cpu::execute(program, &hints.streams, public)
        .map_err(|e| anyhow!("refused: {e}"))?;
    ensure!(
        trace.unconstrained_reads.is_empty(),
        "read memory nothing wrote"
    );
    Ok(())
}

impl Job {
    fn execute(&self) -> Result<()> {
        let (hints, defer) = self.witness()?;
        execute(unified_guest(), &hints, self.claim.public(&defer))
    }

    /// The guest refuses the witness with one cell of one of these streams changed.
    fn refuses_changes(&self, rng: &mut Rng, streams: &[&str], rounds: usize) -> Result<()> {
        let (hints, defer) = self.witness()?;
        let public = self.claim.public(&defer);
        execute(unified_guest(), &hints, public)?;
        for _ in 0..rounds {
            let name = streams[rng.below(streams.len())];
            let mut hints = hints.clone();
            let Some((_, entries)) = hints.streams.iter_mut().find(|(n, _)| n == name) else {
                continue;
            };
            let at = rng.below(entries.len());
            let entry = &mut entries[at];
            let cell = rng.below(match name {
                // The opening ends somewhere before the end of the stream. Its first words are always read.
                "packed" => 11904 + 64,
                "stream" => 1000,
                _ => entry.len(),
            });
            let (old, new) = (entry[cell], rng.other(entry[cell]));
            entry[cell] = new;
            ensure!(
                execute(unified_guest(), &hints, public).is_err(),
                "accepted {name}[{at}][{cell}] changed from {old:?} to {new:?}"
            );
        }
        Ok(())
    }
}

/// The program's statement is the one the node computes, and it holds every private value to it.
#[test]
fn random_quorums() -> Result<()> {
    init();
    let mut rng = Rng::new();
    for round in 0..setting("ROUNDS").unwrap_or(12) {
        let most = [8, 40, 200][rng.below(3)];
        let seats = 1 + rng.below(most);
        let finalizers = roster(&mut rng, seats);
        let batch = certificate(&mut rng, &finalizers, true);
        let st = batch.check().map_err(anyhow::Error::msg)?;
        let tree = Tree::new(&batch)?;
        assert_eq!(quorum::root(&st)?.claim, tree.claim(1), "statement");
        eprintln!("round {round}: {seats} seats");

        // Any leaf of the tree, or the whole of a small one.
        let first = tree.seats() / tree.seats().min(1 << rng.below(8));
        let index = first + rng.below(first);
        tree.leaf(index)?.refuses_changes(
            &mut rng,
            &[
                "kdigits",
                "ranks",
                "words",
                "totals",
                "slack",
                "weight",
                "depth",
                "index",
                "width",
                "packed",
                "seat",
                "stake_digits",
                "nibbles",
                "roster_root",
            ],
            16,
        )?;

        // The witness of another roster, vote or set of signers fits no statement but its own.
        let mut changed = batch.clone();
        let at = rng.below(seats);
        match rng.below(3) {
            0 => changed.rows[at].stake ^= 1 << rng.below(20),
            1 => changed.rows[at].finalizer[rng.below(32)] ^= 1,
            _ => changed.rows[at].key[rng.below(24)] ^= 1,
        }
        if (1..=MAX_STAKE).contains(&changed.rows[at].stake) && seats <= LEAF_SEATS {
            changed.context.bitmap[at / 32] &= !(1 << (at % 32));
            changed.rows[at].signature = None;
            let mut job = Tree::new(&changed)?.leaf(1)?;
            job.claim = tree.claim(1);
            assert!(job.execute().is_err(), "accepted another roster's witness");
        }

        // Without a quorum there is no proof of the root, whatever slack is claimed.
        if seats <= LEAF_SEATS {
            let short = certificate(&mut rng, &finalizers, false);
            assert!(prove_quorum(&short).is_err());
            let tree = Tree::new(&short)?;
            let honest = tree.leaf(1)?;
            assert!(honest.execute().is_err(), "accepted a missing quorum");
            // The guest compares powers of an element of order 2^64 - 1.
            let mut job = honest;
            let entry = &mut stream(&mut job.hints, "slack")[0];
            let slack = entry[0].c0.wrapping_sub(1);
            entry[0] = F192::new(slack, 0, 0);
            let digits = slack.to_le_bytes().map(|b| cells::count(b.into()));
            *stream(&mut job.hints, "weight").last_mut().unwrap() = digits.to_vec();
            assert!(job.execute().is_err(), "accepted a wrapped slack");
        }
    }
    Ok(())
}

/// One proof of a whole certificate refuses a changed witness, and a prover who hashes correctly but
/// not what the certificate says.
#[test]
fn random_circuits() -> Result<()> {
    init();
    let mut rng = Rng::new();
    let mut left = setting("ROUNDS").unwrap_or(6);
    while left > 0 {
        let seats = setting("SEATS").map_or_else(|| 1 + rng.below(LEAF_SEATS), |n| n as usize);
        let finalizers = roster(&mut rng, seats);
        let mut bitmap = [0; 32];
        let share = rng.below(129);
        for seat in (0..seats).filter(|_| rng.below(128) < share) {
            bitmap[seat / 32] |= 1 << (seat % 32);
        }
        if bitmap == [0; 32] {
            continue;
        }
        let batch = signed_by(random_vote(&mut rng), &finalizers, bitmap);
        let signers = batch.rows.iter().filter(|r| r.signature.is_some()).count();
        let tree = Tree::new(&batch)?;
        let circuit = tree.circuit(1)?;
        if !is_quorum(tree.nodes[1].signed, tree.nodes[1].total) {
            assert!(
                circuit.job()?.execute().is_err(),
                "accepted {signers} of {seats}"
            );
            eprintln!("{seats} seats, {signers} signers: refused, short of a quorum");
            continue;
        }
        left -= 1;
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        let now = std::time::Instant::now();
        let job = circuit.job()?;
        let engine = now.elapsed().as_secs_f64();
        assert_eq!(quorum::root(&st)?.claim, job.claim, "statement");
        let (hints, defer) = job.witness()?;
        let public = job.claim.public(&defer);
        let trace = lean_vm_core::cpu::execute(unified_guest(), &hints.streams, public)
            .map_err(|e| anyhow!("refused: {e}"))?;
        eprintln!(
            "{seats} seats, {signers} signers: hashes proven in {engine:.2} s, checked in {} cycles of a program of {} instructions",
            trace.cycles,
            unified_guest().prog.len()
        );
        job.refuses_changes(
            &mut rng,
            &[
                "seat",
                "stake_digits",
                "nibbles",
                "ranks",
                "kdigits",
                "words",
                "roster_root",
                "totals",
                "slack",
                "weight",
                "index",
                "width",
                "depth",
                "packed",
            ],
            24,
        )?;

        for _ in 0..8 {
            let mut circuit = tree.circuit(1)?;
            let row = loop {
                let row = rng.below(circuit.calls.len());
                if circuit.wires[row] != native_blake3::Wires::default() {
                    break row;
                }
            };
            let call = &mut circuit.calls[row];
            let word = rng.below(28);
            call[word] ^= 1 << rng.below(32);
            let answer = native_blake3::compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&answer);
            assert!(
                circuit.job()?.execute().is_err(),
                "accepted row {row} with word {word} changed"
            );
        }
        let mut circuit = tree.circuit(1)?;
        let row = rng.below(circuit.calls.len());
        let cell = rng.below(native_blake3::CELLS);
        let wire = &mut circuit.wires[row][cell];
        *wire = match *wire {
            native_blake3::Wire::Free => native_blake3::Wire::Public,
            _ => native_blake3::Wire::Free,
        };
        assert!(
            circuit.job()?.execute().is_err(),
            "accepted another circuit"
        );
    }
    Ok(())
}

/// Whole proofs of rosters too large for one circuit, which join 2, 4 or 8 of them.
#[test]
fn random_joins() -> Result<()> {
    init();
    let mut rng = Rng::new();
    for fan in [2, 4, 8] {
        let seats = LEAF_SEATS * fan / 2 + 1 + rng.below(LEAF_SEATS * fan / 2);
        let finalizers = roster(&mut rng, seats);
        let batch = certificate(&mut rng, &finalizers, true);
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        let proof = prove_quorum(&batch)?;
        verify_quorum(&st, &proof)?;
        eprintln!("{seats} seats, {} bytes", proof.len());
        for _ in 0..20 {
            let (mut st, mut proof) = (st.clone(), proof.clone());
            match rng.below(5) {
                0 => st.roster[rng.below(32)] ^= 1 << rng.below(8),
                1 => st.context.vote.tfc_hash[rng.below(32)] ^= 1 << rng.below(8),
                2 => st.context.bitmap[0] ^= 1 << rng.below(9),
                3 => st.context.seats += 1,
                _ => {
                    let at = rng.below(proof.len());
                    proof[at] ^= 1 << rng.below(8);
                }
            }
            assert!(verify_quorum(&st, &proof).is_err());
        }

        let tree = Tree::new(&batch)?;
        let children = (0..fan)
            .map(|i| tree.claim(fan + i).verify(&tree.prove(fan + i)?))
            .collect::<Result<_>>()?;
        tree.join(1, children)?.refuses_changes(
            &mut rng,
            &[
                "unit",
                "half",
                "roots",
                "bytes",
                "carry",
                "bitmaps",
                "counts",
                "weight",
                "slack",
                "index",
                "width",
                "children",
                "end",
                "child_defer",
                "stream",
                "bc_sumcheck_msgs",
                "bc_star_hint",
                "fiat_shamir_iv",
            ],
            24,
        )?;
    }
    Ok(())
}

/// A list is the full subtrees of its lines, however they were added.
#[test]
fn random_lists() -> Result<()> {
    fn root(lines: &[Hash]) -> Hash {
        if let [line] = lines {
            return *line;
        }
        let (a, b) = lines.split_at(lines.len() / 2);
        keccak256::hash(&[root(a), root(b)].concat())
    }
    let mut rng = Rng::new();
    for _ in 0..200 {
        let lines: Vec<_> = (0..rng.below(3000)).map(|_| rng.hash()).collect();
        let mut list = List::default();
        let mut at = 0;
        while at < lines.len() {
            let height = (0..=rng.below(12)).rev().find(|h| {
                let n = 1 << h;
                at % n == 0 && at + n <= lines.len()
            });
            let height = height.unwrap();
            let next = at + (1 << height);
            list.push_subtree(height as u32, root(&lines[at..next]))?;
            at = next;
        }
        let mut roots = [[0; 32]; 32];
        let mut rest = &lines[..];
        for h in (0..32).rev().filter(|h| lines.len() >> h & 1 == 1) {
            let (full, tail) = rest.split_at(1 << h);
            roots[h] = root(full);
            rest = tail;
        }
        assert_eq!(list, List::from_parts(lines.len() as u32, roots));
        if !lines.len().is_multiple_of(2) {
            assert!(list.push_subtree(1, rng.hash()).is_err());
        }
    }
    Ok(())
}

struct Step {
    batch: Batch,
    st: Statement,
    quorum: Vec<u8>,
    chain: Chain,
}

/// Grow a chain whose roster keeps changing, and try to add to it what was never certified.
#[test]
fn random_chain() -> Result<()> {
    init();
    let mut rng = Rng::new();
    let length = setting("LENGTH").unwrap_or_else(|| 1 + rng.next() % 40);
    let foreign = Foreign::new();
    let mut finalizers = roster(&mut rng, 3);
    let mut steps: Vec<Step> = vec![];
    for i in 0..length as usize {
        match rng.below(4) {
            0 => {
                let most = [12, LEAF_SEATS][rng.below(2)];
                let seats = 1 + rng.below(most);
                finalizers = roster(&mut rng, seats);
            }
            1 => finalizers.rotate_left(1),
            2 => finalizers[0].key = rng.below(keys().len()),
            _ => {}
        }
        let batch = certificate(&mut rng, &finalizers, true);
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        let quorum = prove_quorum(&batch)?;
        let before = steps.last().map(|s| &s.chain);
        let chain = Chain::extend(before, &st, &quorum)?;

        // A joining node's own list, from the certificates alone.
        let mut list = List::default();
        for step in &steps {
            list.push(line(&step.st)?)?;
        }
        list.push(line(&st)?)?;
        assert_eq!(list, chain.list);
        verify_chain(list.commitment(), &chain.proof)?;
        let seats = finalizers.len();
        eprintln!("{}: {seats} seats, {} bytes", i + 1, chain.proof.len());
        steps.push(Step {
            batch,
            st,
            quorum,
            chain,
        });
        if i < 3 || rng.below(4) == 0 {
            attack(&mut rng, &foreign, &steps)?;
        }
    }
    Ok(())
}

/// A ledger's two chains: the certificate each TFC carries for its parent, and those that PoW blocks
/// cite, which skip TFCs and may name other signers. Each proof is good for its own chain's list alone.
#[test]
fn random_ledgers() -> Result<()> {
    init();
    let mut rng = Rng::new();
    for _ in 0..setting("LEDGERS").unwrap_or(4) {
        let (mut tfc, mut pow): (Vec<Chain>, Vec<Chain>) = (vec![], vec![]);
        let mut shared = 0;
        let length = setting("LENGTH").unwrap_or_else(|| 2 + rng.next() % 7);
        for height in 1..=length {
            let seats = 1 + rng.below(LEAF_SEATS);
            let finalizers = roster(&mut rng, seats);
            let vote = Vote {
                height,
                ..random_vote(&mut rng)
            };
            let carried = certificate_of(&mut rng, vote, &finalizers, true);
            let st = carried.statement().map_err(anyhow::Error::msg)?;
            let quorum = prove_quorum(&carried)?;
            tfc.push(Chain::extend(tfc.last(), &st, &quorum)?);
            if rng.below(3) == 0 {
                continue;
            }
            let cited = match rng.below(2) {
                0 => carried,
                _ => certificate_of(&mut rng, vote, &finalizers, true),
            };
            let cited_st = cited.statement().map_err(anyhow::Error::msg)?;
            // Equal lines need one proof of the quorum.
            let same = line(&cited_st)? == line(&st)?;
            assert_eq!(same, cited_st == st);
            shared += usize::from(same);
            let quorum = if same { quorum } else { prove_quorum(&cited)? };
            pow.push(Chain::extend(pow.last(), &cited_st, &quorum)?);
        }
        eprintln!("{length} TFCs, {} cited, {shared} proofs shared", pow.len());
        for a in tfc.iter().chain(&pow) {
            for b in tfc.iter().chain(&pow) {
                let accepted = verify_chain(a.list.commitment(), &b.proof).is_ok();
                assert_eq!(accepted, a.list == b.list, "a proof of another list");
            }
        }
    }
    Ok(())
}

/// `proof` with a few random changes, some of them parts of `other`.
fn changed(rng: &mut Rng, proof: &[u8], other: &[u8]) -> Vec<u8> {
    let sizes_at = (bytecode_vars() + 1) * 24;
    let mut proof = proof.to_vec();
    for _ in 0..1 + rng.below(3) {
        let at = rng.below(proof.len() + 1);
        let bits = rng.below(12);
        let len = 1 + rng.below(1 << bits);
        let end = (at + len).min(proof.len());
        match rng.below(10) {
            0 | 1 if at < proof.len() => proof[at] ^= 1 << rng.below(8),
            // The sizes the proof announces: of the memory, of each table, and the code's rate.
            2 | 3 => {
                let at = sizes_at + 24 * rng.below(2 + verifier::layout::N_TABLES);
                let size = match rng.below(4) {
                    0 => rng.below(40) as u64,
                    1 => 1 << rng.below(64),
                    2 => (1 << rng.below(64)) - 1,
                    _ => rng.next(),
                };
                if let Some(limb) = proof.get_mut(at..at + 8) {
                    limb.copy_from_slice(&size.to_le_bytes());
                }
            }
            4 => proof.truncate(at),
            // The openings are read from the end.
            5 => proof.truncate(proof.len().saturating_sub(len)),
            6 => drop(proof.drain(at..end)),
            7 => {
                let new: Vec<u8> = match rng.below(3) {
                    0 => proof[at..end].to_vec(),
                    1 => vec![[0, 1, 255][rng.below(3)]; len],
                    _ => (0..len).map(|_| rng.next() as u8).collect(),
                };
                proof.splice(at..at, new);
            }
            8 => {
                let end = end.min(other.len());
                if at < end {
                    proof[at..end].copy_from_slice(&other[at..end]);
                }
            }
            _ => proof[at..end].fill([0, 255, rng.next() as u8][rng.below(3)]),
        }
    }
    proof
}

/// A changed proof is refused, without a panic and about as fast as a true one is checked. The walk that
/// leaves the checks out ends too, and gets further into what a changed proof says.
#[test]
fn random_changed_proofs() -> Result<()> {
    init();
    let mut rng = Rng::new();
    let (mut proofs, mut chain): (Vec<(Claim, Vec<u8>)>, Option<Chain>) = (vec![], None);
    for _ in 0..3 {
        let seats = 1 + rng.below(LEAF_SEATS);
        let finalizers = roster(&mut rng, seats);
        let batch = certificate(&mut rng, &finalizers, true);
        let st = batch.statement().map_err(anyhow::Error::msg)?;
        let quorum = prove_quorum(&batch)?;
        let next = Chain::extend(chain.as_ref(), &st, &quorum)?;
        proofs.push((quorum::root(&st)?.claim, quorum));
        proofs.push((chain::claim(next.list.commitment()), next.proof.clone()));
        chain = Some(next);
    }
    let mut slowest = Duration::ZERO;
    for (claim, proof) in &proofs {
        let now = Instant::now();
        claim.verify(proof)?;
        slowest = slowest.max(now.elapsed());
    }
    let limit = slowest * 20 + Duration::from_secs(10);

    let rounds = setting("ROUNDS").unwrap_or(3000);
    // The proof being checked, kept in a file if the check goes wrong: proving is not the same each time.
    let trying = Arc::new(std::sync::Mutex::new(vec![]));
    let (tried, results) = channel();
    let worker = std::thread::Builder::new().stack_size(8 << 20).spawn({
        let trying = trying.clone();
        move || {
            for _ in 0..rounds {
                let (claim, proof) = &proofs[rng.below(proofs.len())];
                let other = &proofs[rng.below(proofs.len())].1;
                let changed = changed(&mut rng, proof, other);
                if changed == *proof {
                    continue;
                }
                trying.lock().unwrap().clone_from(&changed);
                let refusal = claim.verify(&changed).err().map(|e| format!("{e:#}"));
                if let Some((carried, rest)) = proof::decode(&changed, bytecode_vars()) {
                    let public = public_input_bytes(&claim.public(&carried));
                    let _ = verifier::replay_unchecked(unified_guest().bytecode(), &public, rest);
                }
                if tried.send(refusal).is_err() {
                    return;
                }
            }
        }
    })?;
    let failed = |what: &str| {
        let path = std::env::temp_dir().join("changed_proof.bin");
        let proof = trying.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let saved = std::fs::write(&path, proof);
        panic!("{what}; the proof is in {}: {saved:?}", path.display());
    };
    let mut refusals: BTreeMap<String, usize> = BTreeMap::new();
    loop {
        match results.recv_timeout(limit) {
            Ok(Some(why)) => *refusals.entry(why).or_default() += 1,
            Ok(None) => failed("accepted a changed proof"),
            Err(RecvTimeoutError::Timeout) => failed("a check did not end"),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if worker.join().is_err() {
        failed("a check panicked");
    }
    eprintln!("a true proof is checked in {slowest:?} at most; refusals: {refusals:#?}");
    assert!(refusals.len() >= 5, "too few kinds of refusal");
    Ok(())
}

fn quorum_child(step: &Step) -> Result<Child> {
    quorum::root(&step.st)?.claim.verify(&step.quorum)
}

fn chain_child(chain: &Chain) -> Result<Child> {
    chain::claim(chain.list.commitment()).verify(&chain.proof)
}

fn attack(rng: &mut Rng, foreign: &Foreign, steps: &[Step]) -> Result<()> {
    let (last, before) = steps.split_last().unwrap();
    let old = before
        .last()
        .map_or_else(List::default, |s| s.chain.list.clone());
    let children = |q: Child| -> Result<Vec<Child>> {
        let mut children = vec![q];
        if let Some(step) = before.last() {
            children.push(chain_child(&step.chain)?);
        }
        Ok(children)
    };
    let new = &last.chain.list;
    let honest = || chain::step(&old, &last.st, new, children(quorum_child(last)?)?);
    honest()?.refuses_changes(
        rng,
        &[
            "line_vote",
            "line_roster",
            "line_bitmap",
            "line_width",
            "line_end",
            "list",
            "list_bits",
            "children",
            "kind",
            "identity",
            "end",
            "child_defer",
            "stream",
            "bc_sumcheck_msgs",
            "bc_star_hint",
            "fiat_shamir_iv",
        ],
        16,
    )?;

    let refused = |what: &str, job: Job| -> Result<()> {
        ensure!(job.execute().is_err(), "accepted {what}");
        Ok(())
    };
    // One proof of a quorum adds one line, once.
    let mut twice = new.clone();
    twice.push(line(&last.st)?)?;
    let mut job = honest()?;
    job.claim = chain::claim(twice.commitment());
    refused("the same quorum twice", job)?;
    let mut job = honest()?;
    job.claim = chain::claim(old.commitment());
    refused("a list without the new line", job)?;

    // The line is of the certificate that was proven.
    let mut st = last.st.clone();
    match rng.below(4) {
        0 => st.context.vote.height += 1,
        1 => st.context.vote.tfc_hash = rng.hash(),
        2 => st.roster = rng.hash(),
        _ => st.context.bitmap[0] ^= 1,
    }
    let mut list = old.clone();
    list.push(line(&st)?)?;
    let kids = children(quorum_child(last)?)?;
    refused(
        "another certificate's line",
        chain::step(&old, &st, &list, kids)?,
    )?;

    if let Some(step) = before.last() {
        // The list grows from the one that was proven: with none left out, repeated or put elsewhere.
        let other = &steps[rng.below(steps.len())];
        if other.chain.list != old {
            let kids = vec![quorum_child(last)?, chain_child(&other.chain)?];
            refused(
                "another chain's proof",
                chain::step(&old, &last.st, new, kids)?,
            )?;
        }
        let kids = vec![quorum_child(last)?];
        refused(
            "a list with no proof",
            chain::step(&old, &last.st, new, kids)?,
        )?;
        let kids = vec![quorum_child(step)?, chain_child(&step.chain)?];
        refused(
            "another quorum's proof",
            chain::step(&old, &last.st, new, kids)?,
        )?;
        let kids = vec![chain_child(&step.chain)?, quorum_child(last)?];
        refused(
            "children in the wrong order",
            chain::step(&old, &last.st, new, kids)?,
        )?;
        let kids = vec![quorum_child(last)?, quorum_child(step)?];
        refused(
            "a quorum as the chain",
            chain::step(&old, &last.st, new, kids)?,
        )?;
    }

    // Part of a roster is no certificate, even with a line that says what the part holds.
    let seats = last.batch.rows.len();
    if (2..=LEAF_SEATS).contains(&seats) {
        let tree = Tree::new(&last.batch)?;
        let part = tree.claim(2);
        let kids = children(part.verify(&tree.leaf(2)?.prove()?)?)?;
        let (node, width) = (&tree.nodes[2], cells::count(tree.width(2)));
        let mut data = [part.vote, node.root, node.bitmap].concat();
        data.extend(cells::cell_bytes([width, cells::count(part.end)]));
        let mut list = old.clone();
        list.push(keccak256::hash(&data))?;
        let mut job = chain::step(&old, &last.st, &list, kids)?;
        stream(&mut job.hints, "line_roster")[0] = hash_to_scalars(&node.root).to_vec();
        stream(&mut job.hints, "line_bitmap")[0] = hash_to_scalars(&node.bitmap).to_vec();
        stream(&mut job.hints, "line_width")[0] = vec![width];
        refused("part of a roster", job)?;
    }

    // Another program's proof: one that leaves the quorum check out.
    let size = 1 + rng.below(8);
    let finalizers = roster(rng, size);
    let short = certificate(rng, &finalizers, false);
    let (st, child) = foreign.quorum(&short)?;
    let mut list = old.clone();
    list.push(line(&st)?)?;
    let job = chain::step(&old, &st, &list, children(child)?)?;
    let (mut hints, defer) = job.witness()?;
    for iv in [fiat_shamir_iv_scalars(), foreign.iv()] {
        stream(&mut hints, "fiat_shamir_iv")[0] = iv.to_vec();
        ensure!(
            execute(unified_guest(), &hints, job.claim.public(&defer)).is_err(),
            "accepted another program's proof"
        );
    }
    Ok(())
}

/// The guest without its quorum check.
struct Foreign(isa::Program);

impl Foreign {
    fn new() -> Self {
        let source = guest::source();
        let check = "assert s * s * s == t * t * GEN * roster_weight(lut, slack)";
        assert_eq!(source.matches(check).count(), 1);
        let program = guest::compile_guest(&source.replace(check, "assert s == s"));
        assert_eq!(program.prog.len(), unified_guest().prog.len());
        Foreign(program)
    }

    fn iv(&self) -> [F192; 2] {
        hash_to_scalars(&self.0.bytecode().fiat_shamir_iv())
    }

    /// A proof that the other program accepts, for a certificate without a quorum.
    fn quorum(&self, batch: &Batch) -> Result<(Statement, Child)> {
        let members: Vec<_> = (batch.rows.iter())
            .map(|r| r.member())
            .collect::<std::result::Result<_, _>>()
            .map_err(anyhow::Error::msg)?;
        let st = Statement {
            context: batch.context.clone(),
            roster: pq_statement::compact::roster_digest(&members).map_err(anyhow::Error::msg)?,
        };
        let job = Tree::new(batch)?.leaf(1)?;
        let (mut hints, carried) = job.witness()?;
        stream(&mut hints, "fiat_shamir_iv")[0] = self.iv().to_vec();
        let public = job.claim.public_of(self.iv(), &carried);
        execute(&self.0, &hints, public)?;
        let input = public.map(|x| to_scalar(&x));
        let rate = placeholders::LOG_INV_RATE;
        let (raw, _) = TieredProver::prove(&self.0, &hints.witness(), input, rate)
            .map_err(anyhow::Error::msg)?;
        let bytes = public_input_bytes(&public);
        let summary = verifier::verify_execution(self.0.bytecode(), &bytes, &raw)
            .map_err(|e| anyhow!("foreign proof: {e:?}"))?;
        assert!(job.claim.verify(&proof::encode(&carried, &raw)).is_err());
        Ok((
            st,
            Child {
                claim: job.claim,
                carried,
                summary,
            },
        ))
    }
}
