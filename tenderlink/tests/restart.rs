//! Finalizers that crash, restart, lose packets, split into partitions, fail to
//! write their signing image, change their minds about which values they vote for
//! and wait for proof-of-work blocks, in random combinations.
//!
//! CROSSLINK_FUZZ_SEED replays a run and CROSSLINK_FUZZ_CASES sizes one.
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use rand::{Rng, RngCore, SeedableRng, seq::SliceRandom};
use rand_chacha::ChaCha20Rng;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tenderlink::engine::durable::{DurableStore, Limits, image_size};
use tenderlink::engine::gossip::StatusSnapshot;
use tenderlink::engine::*;

const LIMITS: Limits = Limits {
    max_members: 7,
    max_body: 128,
};
/// Heights every correct finalizer must add once the network is calm.
const CALM_HEIGHTS: usize = 3;
const CALM_TICKS: u64 = 10_000;

#[derive(Default)]
struct DiskState {
    image: Option<Vec<u8>>,
    /// How many more writes succeed before one fails, and whether the failing
    /// write still leaves the new image behind.
    fail: Option<(usize, bool)>,
    failed: Option<bool>,
}
#[derive(Clone, Default)]
struct Disk(Arc<Mutex<DiskState>>);
impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        image_size(LIMITS).unwrap()
    }
    fn load(&mut self, block: &mut [u8]) -> Result<bool> {
        let state = self.0.lock().unwrap();
        if let Some(image) = &state.image {
            block.copy_from_slice(image);
        }
        Ok(state.image.is_some())
    }
    fn replace(&mut self, next: &[u8]) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        let plan = state.fail.take();
        if let Some((0, keeps_new)) = plan {
            if keeps_new {
                state.image = Some(next.to_vec());
            }
            state.failed = Some(keeps_new);
            return Err(Error::Storage);
        }
        state.fail = plan.map(|(left, keeps_new)| (left - 1, keeps_new));
        state.image = Some(next.to_vec());
        Ok(())
    }
}

#[derive(Clone)]
struct Packet {
    target: Target,
    message: Message,
    outer: Option<Vote>,
    proposal: Option<(Header, Vec<u8>)>,
    groups: Vec<(CertKind, Vec<Vote>)>,
}
impl Packet {
    fn new(target: Target, frame: Frame<'_>) -> Self {
        Self {
            target,
            message: frame.message,
            outer: frame.outer.cloned(),
            proposal: frame.proposal.map(|p| (p.header.clone(), p.body.to_vec())),
            groups: frame
                .groups
                .iter()
                .map(|g| (g.kind, g.votes.iter().cloned().collect()))
                .collect(),
        }
    }
}
#[derive(Clone)]
enum Event {
    Frame(Packet),
    Status(StatusSnapshot),
}
struct Delivery {
    due: u64,
    from: usize,
    to: usize,
    event: Event,
}

/// A host whose best chain takes on and leaves snapshots at random: its answer
/// about a value holds for a while, then is drawn again.
struct Mind {
    rng: ChaCha20Rng,
    /// How likely a drawn answer is yes, and an answer is drawn again.
    yes: f64,
    turn: f64,
    answers: BTreeMap<Id, bool>,
}
struct Outbox {
    packets: Vec<Packet>,
    decisions: Vec<(u64, Packet)>,
    /// None votes for every value.
    mind: Option<Mind>,
    /// What the host answered in the current call.
    asked: Vec<(Id, bool)>,
}
impl Sink for Outbox {
    fn send(&mut self, target: Target, frame: Frame<'_>) {
        self.packets.push(Packet::new(target, frame));
    }
    fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, certificate: Group<'_>) {
        let groups = [certificate];
        let frame = Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(proposal),
            groups: &groups,
        };
        self.decisions
            .push((height.0, Packet::new(Target::All, frame)));
    }
    fn votes_for(&mut self, proposal: Proposal<'_>) -> bool {
        let id = proposal.header.content.id;
        let yes = match &mut self.mind {
            None => true,
            Some(mind) => {
                let kept = mind.answers.get(&id).copied();
                let yes = match kept {
                    Some(yes) if !mind.rng.random_bool(mind.turn) => yes,
                    _ => mind.rng.random_bool(mind.yes),
                };
                mind.answers.insert(id, yes);
                yes
            }
        };
        self.asked.push((id, yes));
        yes
    }
}

struct Node {
    key: SigningKey,
    disk: Disk,
    engine: Option<Engine<DurableStore<Disk>>>,
    outbox: Outbox,
    up_at: u64,
    /// The host's decided values by height, each the frame that proves it.
    chain: Vec<Packet>,
    /// May sign anything, and so is held to no rule.
    faulty: bool,
    /// Loses its signing image in every crash.
    forgets: bool,
}

#[derive(Default, Debug)]
struct Coverage {
    crashes: usize,
    crashes_of_all: usize,
    resumed_votes: usize,
    replayed_decisions: usize,
    failed_writes_old: usize,
    failed_writes_new: usize,
    cut_by_partition: usize,
    equivocations: usize,
    archive_frames: usize,
    storm_heights: usize,
    late_rounds: usize,
    refusals: usize,
    valid_values_offered_again: usize,
    fresh_values_over_a_valid_one: usize,
    fresh_values_over_a_lock: usize,
    decided_fresh_values_over_a_valid_one: usize,
    disputed_heights: usize,
    disputed_values_offered_again: usize,
    disputed_values_replaced: usize,
    refused_locks: usize,
    waits: usize,
    calm_waits: usize,
}

struct World<'a> {
    rng: &'a mut ChaCha20Rng,
    seen: &'a mut Coverage,
    config: Config,
    nodes: Vec<Node>,
    queue: Vec<Delivery>,
    now: u64,
    storm: bool,
    drop: f64,
    repeat: f64,
    max_delay: u64,
    side: Vec<bool>,
    votes: BTreeMap<(usize, u64, u64, VoteKind), Option<Id>>,
    proposals: BTreeMap<(usize, u64, u64), ProposalContent>,
    decided: BTreeMap<u64, Id>,
    /// Values proposed at any height, for a faulty finalizer to vote for.
    values: Vec<(u64, Id)>,
    /// Values a correct proposer offered in place of a valid value it held.
    fresh: BTreeSet<Id>,
    /// Values some correct hosts vote for in the calm and others do not.
    disputed: BTreeSet<Id>,
    /// Values some correct host does not vote for in the calm.
    refused: BTreeSet<Id>,
    /// The proof-of-work blocks each height's value needs. None: every height has one at once.
    blocks: Option<Blocks>,
}
/// Proof-of-work blocks that arrive at random times, and at each host at its own.
struct Blocks {
    rng: ChaCha20Rng,
    /// The longest usual time between two blocks, and between two hosts' sight of one.
    gap: u64,
    skew: u64,
    last: u64,
    /// When each host holds the block of each height.
    at: Vec<Vec<u64>>,
}
type Check = std::result::Result<(), String>;

impl World<'_> {
    /// Whether node `i`'s host holds the block height `height` decides on.
    fn holds_block(&mut self, i: usize, height: u64) -> bool {
        let Some(blocks) = &mut self.blocks else {
            return true;
        };
        while blocks.at.len() as u64 <= height {
            // Proof of work sometimes stalls for far longer than it usually takes.
            let gap = if blocks.rng.random_bool(0.05) { 2_000 } else { blocks.gap };
            blocks.last += blocks.rng.random_range(0..=gap);
            let seen = (0..self.nodes.len())
                .map(|_| blocks.last + blocks.rng.random_range(0..=blocks.skew))
                .collect();
            blocks.at.push(seen);
        }
        blocks.at[height as usize][i] <= self.now
    }

    fn post(&mut self, from: usize, to: usize, event: Event) {
        let copies = if self.storm && self.rng.random_bool(self.drop) {
            0
        } else {
            1 + usize::from(self.storm && self.rng.random_bool(self.repeat))
        };
        for _ in 0..copies {
            let delay = if self.storm {
                self.rng.random_range(1..=self.max_delay)
            } else {
                1
            };
            self.queue.push(Delivery {
                due: self.now + delay,
                from,
                to,
                event: event.clone(),
            });
        }
    }

    fn crash(&mut self, i: usize, down: u64) {
        let node = &mut self.nodes[i];
        if let Some(engine) = node.engine.take() {
            self.seen.crashes += 1;
            // The host may die after the engine decided and before it saved the
            // decision, which the engine then has to announce again.
            let unsaved = engine.view().is_some_and(|d| {
                d.step == Step::Decided && d.height.0 + 1 == node.chain.len() as u64
            });
            if unsaved && !node.forgets && self.rng.random_bool(0.5) {
                node.chain.pop();
                self.seen.replayed_decisions += 1;
            }
        }
        if node.forgets {
            node.disk.0.lock().unwrap().image = None;
        }
        node.up_at = self.now + down;
    }

    /// Checks and posts what a call into node `i` put out, then handles its result.
    fn finish(&mut self, i: usize, result: Result<()>) -> Check {
        let outbox = &mut self.nodes[i].outbox;
        let packets = std::mem::take(&mut outbox.packets);
        let decisions = std::mem::take(&mut outbox.decisions);
        let refused = outbox.asked.drain(..).filter(|asked| !asked.1).count();
        self.seen.refusals += refused;
        let honest = !self.nodes[i].faulty;
        for packet in packets {
            if let Some(vote) = &packet.outer {
                let v = vote.content;
                if honest && v.signer as usize == i {
                    if !self.holds_block(i, v.height.0) {
                        return Err(format!("finalizer {i} signed with nothing to decide: {v:?}"));
                    }
                    let slot = (i, v.height.0, v.round, v.kind);
                    let first = *self.votes.entry(slot).or_insert(v.id);
                    if first != v.id {
                        return Err(format!(
                            "finalizer {i} signed two votes: {first:?} and {v:?}"
                        ));
                    }
                }
            }
            if let Some((header, _)) = &packet.proposal {
                let p = header.content;
                self.values.push((p.height.0, p.id));
                if honest && p.signer as usize == i {
                    self.signed(i, p)?;
                }
            }
            for to in 0..self.nodes.len() {
                let meant = match packet.target {
                    Target::All => to != i,
                    Target::Peer(peer) => to == peer as usize,
                };
                if meant {
                    self.post(i, to, Event::Frame(packet.clone()));
                }
            }
        }
        for (height, proof) in decisions {
            let id = proof.proposal.as_ref().unwrap().0.content.id;
            let first = *self.decided.entry(height).or_insert(id);
            if first != id {
                return Err(format!(
                    "height {height} was decided as {first:?} and as {id:?}"
                ));
            }
            self.seen.decided_fresh_values_over_a_valid_one +=
                usize::from(self.fresh.remove(&id));
            let chain = &mut self.nodes[i].chain;
            match (height as usize).cmp(&chain.len()) {
                Ordering::Less => {}
                Ordering::Equal => chain.push(proof),
                Ordering::Greater => {
                    return Err(format!("finalizer {i} skipped to height {height}"));
                }
            }
        }
        if let Err(error) = result {
            let failed = self.nodes[i].disk.0.lock().unwrap().failed.take();
            match failed {
                Some(true) => self.seen.failed_writes_new += 1,
                Some(false) => self.seen.failed_writes_old += 1,
                None => {
                    return Err(format!(
                        "finalizer {i} failed at tick {}: {error:?}",
                        self.now
                    ));
                }
            }
            let down = self.rng.random_range(1..=30);
            self.crash(i, down);
        }
        Ok(())
    }

    /// Finalizer `i` signed `p`, sent or not: it may sign nothing else for that round.
    fn signed(&mut self, i: usize, p: ProposalContent) -> Check {
        let first = *self
            .proposals
            .entry((i, p.height.0, p.round))
            .or_insert(p);
        if first != p {
            return Err(format!(
                "finalizer {i} signed two proposals: {first:?} and {p:?}"
            ));
        }
        Ok(())
    }

    /// A proposer offers its valid value again only on a yes its host gave in this
    /// call, and a fresh value in its place only on a no.
    fn check_offer(&mut self, i: usize, before: &Descriptor) -> Check {
        let node = &self.nodes[i];
        let after = node.engine.as_ref().unwrap().view().unwrap();
        let Some(intent) = after.proposal_intent else {
            return Ok(());
        };
        if after.proposal_intent == before.proposal_intent {
            return Ok(());
        }
        let p = intent.content;
        let asked = &node.outbox.asked;
        if p.valid_round.is_some() {
            self.seen.valid_values_offered_again += 1;
            self.seen.disputed_values_offered_again += usize::from(self.disputed.contains(&p.id));
            if !asked.contains(&(p.id, true)) {
                return Err(format!("finalizer {i} offered its valid value unasked: {p:?}"));
            }
        } else if before.vc.is_some() && before.height == after.height {
            self.seen.fresh_values_over_a_valid_one += 1;
            self.seen.fresh_values_over_a_lock += usize::from(before.locked_id.is_some());
            if asked.iter().all(|asked| asked.1) {
                return Err(format!("finalizer {i} dropped its valid value: {p:?}"));
            }
            self.fresh.insert(p.id);
            let disputed = asked.iter().any(|asked| self.disputed.contains(&asked.0));
            self.seen.disputed_values_replaced += usize::from(disputed);
        }
        Ok(())
    }

    /// The hosts stop changing their minds: each settles at random whether it votes
    /// for each value proposed so far, and votes for every later one.
    fn settle(&mut self) {
        let ids: BTreeSet<Id> = self
            .values
            .iter()
            .map(|v| v.1)
            .chain(self.proposals.values().map(|p| p.id))
            .collect();
        let mut minds: Vec<BTreeMap<Id, bool>> = vec![BTreeMap::new(); self.nodes.len()];
        for id in ids {
            let mut told = [false; 2];
            for (node, answers) in self.nodes.iter().zip(&mut minds) {
                let yes = self.rng.random_bool(0.5);
                answers.insert(id, yes);
                told[usize::from(yes)] |= !node.faulty;
            }
            if told[0] {
                self.refused.insert(id);
                if told[1] {
                    self.disputed.insert(id);
                }
            }
        }
        for (node, answers) in self.nodes.iter_mut().zip(minds) {
            node.outbox.mind = Some(Mind {
                rng: ChaCha20Rng::seed_from_u64(0),
                yes: 1.0,
                turn: 0.0,
                answers,
            });
        }
    }

    /// The height, valid value and lock of each correct finalizer that has yet to
    /// decide, by seat.
    fn undecided(&self) -> Vec<(usize, u64, Option<Id>, Option<Id>)> {
        let correct = self.nodes.iter().enumerate().filter(|(_, node)| !node.faulty);
        correct
            .filter_map(|(i, node)| {
                let engine = node.engine.as_ref()?;
                let d = engine.view().filter(|d| d.step != Step::Decided)?;
                let valid = d.vc.and_then(|c| engine.storage().header(c.proposal.index));
                Some((i, d.height.0, valid.map(|h| h.content.id), d.locked_id))
            })
            .collect()
    }

    /// Whether the correct finalizers whose lock passes `counts` leave the others
    /// too little weight to decide another value.
    fn locks_block(&self, counts: impl Fn(&Id) -> bool) -> bool {
        let weight = |i: usize| self.config.members()[i].weight;
        let correct = (0..self.nodes.len()).filter(|&i| !self.nodes[i].faulty);
        let locked = self.undecided().into_iter().filter(|u| u.3.as_ref().is_some_and(&counts));
        let free = correct.map(weight).sum::<u64>() - locked.map(|u| weight(u.0)).sum::<u64>();
        !self.config.quorum(free)
    }

    /// Runs until every correct finalizer has `target` heights, or time runs out.
    fn calm(&mut self, target: usize) -> std::result::Result<bool, String> {
        let mut heights = BTreeSet::new();
        for _ in 0..CALM_TICKS {
            let mut correct = self.nodes.iter().filter(|node| !node.faulty);
            if correct.all(|node| node.chain.len() >= target) {
                self.seen.disputed_heights += heights.len();
                return Ok(true);
            }
            self.tick()?;
            heights.extend(self.undecided().into_iter().filter_map(|(_, height, valid, _)| {
                valid.filter(|id| self.disputed.contains(id)).map(|_| height)
            }));
        }
        Ok(false)
    }

    fn call(
        &mut self,
        i: usize,
        f: impl FnOnce(&mut Engine<DurableStore<Disk>>, &mut Outbox) -> Result<()>,
    ) -> Check {
        let node = &mut self.nodes[i];
        let Some(engine) = &mut node.engine else {
            return Ok(());
        };
        let before = engine.view().unwrap().clone();
        let result = f(engine, &mut node.outbox);
        // A header signed just before a failed write counts as signed.
        let own = engine.storage().own_header().map(|h| h.content);
        if let (false, Some(p)) = (node.faulty, own) {
            self.signed(i, p)?;
        }
        if result.is_ok() {
            self.check_offer(i, &before)?;
        }
        self.finish(i, result)
    }

    fn start(&mut self, i: usize) -> Check {
        let tau = self.rng.random_range(0..10);
        let config = self.config.clone();
        let wait = self.blocks.as_ref().map(|_| UNTIL_BEGUN);
        let node = &mut self.nodes[i];
        let key = node.key.clone();
        let store = DurableStore::open_buffered(node.disk.clone(), LIMITS)
            .map_err(|e| format!("finalizer {i} cannot open its image: {e:?}"))?;
        let resumed = store
            .descriptor()
            .map(|d| d.intents.iter().skip(1).any(Option::is_some));
        let started = if let Some(voted) = resumed {
            self.seen.resumed_votes += usize::from(voted);
            Engine::recover_with_emission(store, key, Emission::Guided, &mut node.outbox)
        } else {
            let height = node.chain.len() as u64;
            Engine::boot(store, key, config.clone()).and_then(|mut engine| {
                engine.set_emission(Emission::Guided);
                engine.init(&config, BftHeight64(height), wait.unwrap_or(tau), &mut node.outbox)?;
                Ok(engine)
            })
        };
        let result = started.map(|engine| node.engine = Some(engine));
        self.finish(i, result)
    }

    fn step(&mut self, i: usize) -> Check {
        let Some(engine) = &self.nodes[i].engine else {
            return if self.now >= self.nodes[i].up_at {
                self.start(i)
            } else {
                Ok(())
            };
        };
        let d = engine.view().unwrap();
        let (height, step) = (d.height.0, d.step);
        self.seen.late_rounds += usize::from(d.round >= 3);
        let next = self.nodes[i].chain.len() as u64;
        if step == Step::Decided && next > height && self.rng.random_bool(0.2) {
            let config = self.config.clone();
            let tau = self.rng.random_range(0..10);
            let tau = self.blocks.as_ref().map_or(tau, |_| UNTIL_BEGUN);
            self.call(i, |e, out| e.init(&config, BftHeight64(next), tau, out).map(|_| ()))?;
        }
        let waiting = |node: &Node| {
            let d = node.engine.as_ref().and_then(|e| e.view());
            d.filter(|d| d.step == Step::PreRound && d.height_remaining > 10).map(|d| d.height.0)
        };
        if let Some(height) = waiting(&self.nodes[i]) {
            if self.holds_block(i, height) {
                self.call(i, |e, out| e.begin(out))?;
            } else {
                self.seen.waits += 1;
                self.seen.calm_waits += usize::from(!self.storm);
            }
        }
        // Each attempt offers a new body, as a host does whose chain has moved on.
        let mut body = vec![0u8; self.rng.random_range(1..=LIMITS.max_body)];
        self.rng.fill_bytes(&mut body);
        let holds = match self.nodes[i].engine.as_ref().and_then(|e| e.view()) {
            Some(d) => {
                let height = d.height.0;
                self.holds_block(i, height)
            }
            None => false,
        };
        let ready = holds && self.rng.random_bool(0.4);
        self.call(i, |e, out| match e.proposal_tag() {
            Some(tag) if ready => e.supply_proposal(tag, &body, Status::Valid, out),
            _ => Ok(()),
        })?;
        let ticks = if self.storm {
            self.rng.random_range(0..=2)
        } else {
            1
        };
        self.call(i, |e, out| e.elapse(ticks, out))?;
        if holds && self.rng.random_bool(0.5) {
            self.answer(i)?;
        }
        if self.rng.random_bool(0.05) {
            self.call(i, |e, _| e.checkpoint())?;
        }
        if self.rng.random_bool(0.125) {
            let mut status = None;
            self.call(i, |e, _| {
                e.publication_checkpoint()?;
                status = e.status();
                Ok(())
            })?;
            if let Some(status) = status {
                for to in (0..self.nodes.len()).filter(|to| *to != i) {
                    self.post(i, to, Event::Status(status));
                }
            }
        }
        Ok(())
    }

    /// The host's validity answers for the bodies that still wait for one.
    fn answer(&mut self, i: usize) -> Check {
        for pending in [false, true] {
            self.call(i, |e, out| {
                let d = e.view().unwrap();
                let slot = if pending {
                    d.pending.map(|p| p.proposal)
                } else {
                    d.slot
                };
                let Some(slot) = slot else {
                    return Ok(());
                };
                if d.statuses[slot.index] == Status::Valid {
                    return Ok(());
                }
                let tag = e.body_tag(slot);
                e.validity(tag, Status::Valid, out)
            })?;
        }
        Ok(())
    }

    fn deliver(&mut self, from: usize, to: usize, event: Event) -> Check {
        if self.nodes[to].engine.is_none() {
            return Ok(());
        }
        match event {
            Event::Status(status) => {
                let proof = self.nodes[to].chain.get(status.height.0 as usize).cloned();
                if let Some(proof) = proof {
                    if status.step != Step::Decided {
                        self.seen.archive_frames += 1;
                        self.post(to, from, Event::Frame(proof));
                    }
                    return Ok(());
                }
                self.call(to, |e, out| e.serve(from as u32, &status, out).map(|_| ()))
            }
            Event::Frame(packet) => {
                let height = self.nodes[to].engine.as_ref().and_then(|e| e.view()).unwrap().height.0;
                let holds = self.holds_block(to, height);
                let status = (holds && self.rng.random_bool(0.7)).then_some(Status::Valid);
                self.call(to, |e, out| {
                    let groups: Vec<_> = packet
                        .groups
                        .iter()
                        .map(|(kind, votes)| Group {
                            kind: *kind,
                            votes: Votes::Dense(votes),
                        })
                        .collect();
                    let frame = Frame {
                        message: packet.message,
                        outer: packet.outer.as_ref(),
                        proposal: packet
                            .proposal
                            .as_ref()
                            .map(|(header, body)| Proposal { header, body }),
                        groups: &groups,
                    };
                    match e.receive(frame, status, out) {
                        // A late frame of another height is refused, which changes nothing.
                        Err(Error::Invalid | Error::Stale) => Ok(()),
                        result => result,
                    }
                })
            }
        }
    }

    /// A faulty finalizer tells each of the others something else.
    fn equivocate(&mut self, i: usize) {
        let Some(d) = self.nodes[i].engine.as_ref().and_then(|e| e.view()) else {
            return;
        };
        let (height, round) = (d.height, d.round);
        self.seen.equivocations += 1;
        let key = self.nodes[i].key.clone();
        let empty = Packet {
            target: Target::All,
            message: Message::Ordinary,
            outer: None,
            proposal: None,
            groups: Vec::new(),
        };
        let others: Vec<usize> = (0..self.nodes.len()).filter(|to| *to != i).collect();
        if self.config.proposer(height, round) == i && self.rng.random_bool(0.5) {
            let bodies: [[u8; 32]; 2] = [self.rng.random(), self.rng.random()];
            for to in others {
                let body = bodies[self.rng.random_range(0..2)];
                let content = ProposalContent {
                    height,
                    round,
                    valid_round: None,
                    id: self.config.body_id(&body),
                    signer: i as u32,
                };
                self.values.push((height.0, content.id));
                let header = Header::sign(&self.config, &key, content);
                let packet = Packet {
                    proposal: Some((header, body.to_vec())),
                    ..empty.clone()
                };
                self.post(i, to, Event::Frame(packet));
            }
            return;
        }
        let kinds = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit];
        let kind = kinds[self.rng.random_range(0..3)];
        let round = round + self.rng.random_range(0..2);
        let mut ids: Vec<Option<Id>> = vec![None];
        if kind != VoteKind::Enter {
            let known = self.values.iter().rev().filter(|v| v.0 == height.0);
            ids.extend(known.take(8).map(|v| Some(v.1)));
        }
        for to in others {
            let content = VoteContent {
                height,
                round,
                kind,
                id: ids[self.rng.random_range(0..ids.len())],
                signer: i as u32,
            };
            let packet = Packet {
                outer: Some(Vote::sign(&self.config, &key, content)),
                ..empty.clone()
            };
            self.post(i, to, Event::Frame(packet));
        }
    }

    /// One tick's worth of crashes, partitions, disk failures and lies.
    fn disturb(&mut self, crash: f64, split: f64, fail: f64) {
        let n = self.nodes.len();
        if self.rng.random_bool(crash) {
            let scope = self.rng.random_range(0..4);
            let one = self.rng.random_range(0..n);
            self.seen.crashes_of_all += usize::from(scope == 3);
            for i in 0..n {
                let hit = match scope {
                    3 => true,
                    2 => self.rng.random_bool(0.6),
                    _ => i == one,
                };
                if hit {
                    let down = self.rng.random_range(1..=60);
                    self.crash(i, down);
                }
            }
        }
        if self.rng.random_bool(split) {
            let heal = self.rng.random_bool(0.4);
            for i in 0..n {
                self.side[i] = !heal && self.rng.random_bool(0.5);
            }
        }
        for i in 0..n {
            if self.rng.random_bool(fail) {
                let plan = (self.rng.random_range(0..5), self.rng.random_bool(0.5));
                self.nodes[i].disk.0.lock().unwrap().fail = Some(plan);
            }
            if self.nodes[i].faulty && self.rng.random_bool(0.2) {
                self.equivocate(i);
            }
        }
    }

    fn tick(&mut self) -> Check {
        self.now += 1;
        for i in 0..self.nodes.len() {
            self.step(i)?;
        }
        let now = self.now;
        let (mut due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|d| d.due <= now);
        self.queue = later;
        due.shuffle(&mut *self.rng);
        for Delivery {
            from, to, event, ..
        } in due
        {
            if self.side[from] != self.side[to] {
                self.seen.cut_by_partition += 1;
                continue;
            }
            self.deliver(from, to, event)?;
        }
        Ok(())
    }
}

/// Runs one random network. `forget` makes every finalizer lose its signing image
/// in a crash, which no rule of the protocol survives.
fn run(rng: &mut ChaCha20Rng, seen: &mut Coverage, forget: bool) -> Check {
    let n = rng.random_range(4..=LIMITS.max_members);
    let heaviest = [1, 9, 1 << rng.random_range(4..=56)][rng.random_range(0..3)];
    let weights: Vec<u64> = (0..n).map(|_| rng.random_range(1..=heaviest)).collect();
    let keys: Vec<SigningKey> = (0..n)
        .map(|i| SigningKey::from([i as u8 + 1; 32]))
        .collect();
    let members = keys
        .iter()
        .zip(&weights)
        .map(|(key, &weight)| {
            Member::single_ed25519(VerificationKeyBytes::from(key).into(), weight)
        })
        .collect();
    let timeouts = Timeouts {
        propose: 30,
        prevote: 15,
        precommit: 15,
        inc_propose: 5,
        inc_prevote: 2,
        inc_precommit: 3,
    };
    let config = if rng.random_bool(0.5) {
        Config::crosslink([42; 32], members, LIMITS.max_body, 10, timeouts)
    } else {
        Config::new([42; 32], members, LIMITS.max_body, 10, timeouts)
    }
    .unwrap();

    let total: u64 = weights.iter().sum();
    // The host checks a certificate against `decision_threshold` and the engine
    // decides by `quorum`: a gap between them decides what no other node accepts.
    let least = tenderlink::decision_threshold(total);
    assert!(
        config.quorum(least) && !config.quorum(least - 1),
        "weights {weights:?}: the host takes {least} as the least quorum"
    );
    let mut faulty = vec![false; n];
    let mut faulty_weight = 0;
    let mut order: Vec<usize> = (0..n).collect();
    order.shuffle(rng);
    for i in order {
        if !forget && 3 * (faulty_weight + weights[i]) < total && rng.random_bool(0.6) {
            faulty[i] = true;
            faulty_weight += weights[i];
        }
    }
    let blocks = rng.random_bool(0.6).then(|| Blocks {
        rng: ChaCha20Rng::seed_from_u64(rng.next_u64()),
        gap: rng.random_range(1..=300),
        skew: rng.random_range(0..=60),
        last: 0,
        at: Vec::new(),
    });
    let fickle = rng.random_bool(0.7);
    let nodes = keys
        .into_iter()
        .zip(&faulty)
        .map(|(key, &faulty)| Node {
            key,
            disk: Disk::default(),
            engine: None,
            outbox: Outbox {
                packets: Vec::new(),
                decisions: Vec::new(),
                mind: fickle.then(|| Mind {
                    rng: ChaCha20Rng::seed_from_u64(rng.next_u64()),
                    yes: rng.random_range(0.0..1.0),
                    turn: rng.random_range(0.0..0.3),
                    answers: BTreeMap::new(),
                }),
                asked: Vec::new(),
            },
            up_at: 0,
            chain: Vec::new(),
            faulty,
            forgets: faulty || forget,
        })
        .collect();

    let crash = rng.random_range(0.0..0.03);
    let split = rng.random_range(0.0..0.02);
    let fail = rng.random_range(0.0..0.01);
    let storm_ticks = rng.random_range(200..600);
    let (drop, repeat) = (rng.random_range(0.0..0.4), rng.random_range(0.0..0.3));
    let max_delay = rng.random_range(1..=12);
    let mut world = World {
        rng,
        seen,
        config,
        nodes,
        queue: Vec::new(),
        now: 0,
        storm: true,
        drop,
        repeat,
        max_delay,
        side: vec![false; n],
        votes: BTreeMap::new(),
        proposals: BTreeMap::new(),
        decided: BTreeMap::new(),
        values: Vec::new(),
        fresh: BTreeSet::new(),
        disputed: BTreeSet::new(),
        refused: BTreeSet::new(),
        blocks,
    };
    for _ in 0..storm_ticks {
        world.disturb(crash, split, fail);
        world.tick()?;
    }
    let disputes = world.rng.random_bool(0.5);
    // Few storms end just as someone holds a valid value that no lock protects.
    for _ in 0..400 {
        let valued = world.undecided().iter().any(|u| u.2.is_some());
        if !disputes || valued && !world.locks_block(|_| true) {
            break;
        }
        world.disturb(crash, split, fail);
        world.tick()?;
    }

    world.storm = false;
    world.side.fill(false);
    for i in 0..n {
        world.nodes[i].disk.0.lock().unwrap().fail = None;
        world.nodes[i].outbox.mind = None;
        world.nodes[i].up_at = world.now;
        if faulty[i] && world.rng.random_bool(0.5) {
            world.nodes[i].engine = None;
            world.nodes[i].up_at = u64::MAX;
        }
    }
    let reached = world.nodes.iter().map(|node| node.chain.len()).max().unwrap();
    world.seen.storm_heights += reached;
    let target = reached + CALM_HEIGHTS;
    if disputes {
        world.settle();
    }
    if world.calm(target)? {
        return Ok(());
    }
    // Finalizers locked on values that too few hosts vote for can hold a height open
    // until the hosts agree, if the others cannot decide without them. Nothing else may.
    if world.locks_block(|id| world.refused.contains(id)) {
        world.seen.refused_locks += 1;
        for node in &mut world.nodes {
            node.outbox.mind = None;
        }
        world.disputed.clear();
        world.refused.clear();
        if world.calm(target)? {
            return Ok(());
        }
    }
    let states: Vec<String> = world
        .nodes
        .iter()
        .map(|node| {
            let state = node.engine.as_ref().and_then(|e| e.view()).map(|d| {
                let refuses = d.locked_id.map(|id| world.refused.contains(&id));
                format!(
                    "height {} round {} {:?}, locked in {:?} (refused: {refuses:?}), valid in {:?}",
                    d.height.0, d.round, d.step, d.locked_round, d.valid_round
                )
            });
            format!("\n  chain {}, faulty {}: {state:?}", node.chain.len(), node.faulty)
        })
        .collect();
    Err(format!(
        "weights {weights:?}: height {target} not reached in {CALM_TICKS} calm ticks{}",
        states.concat()
    ))
}

fn seed() -> u64 {
    let seed = std::env::var("CROSSLINK_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| rand::rng().next_u64());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    seed
}

/// Whether the cases reached every path the checks are about.
fn covered(seen: &Coverage) -> bool {
    seen.crashes > 50
        && seen.crashes_of_all > 5
        && seen.resumed_votes > 20
        && seen.replayed_decisions > 0
        && seen.failed_writes_old > 3
        && seen.failed_writes_new > 3
        && seen.cut_by_partition > 100
        && seen.equivocations > 50
        && seen.archive_frames > 20
        && seen.storm_heights > 20
        && seen.late_rounds > 0
        && seen.refusals > 100
        && seen.valid_values_offered_again > 5
        && seen.fresh_values_over_a_valid_one > 5
        && seen.fresh_values_over_a_lock > 0
        && seen.decided_fresh_values_over_a_valid_one > 0
        && seen.disputed_heights > 0
        && seen.disputed_values_offered_again > 0
        && seen.disputed_values_replaced > 0
        && seen.waits > 1_000
        && seen.calm_waits > 100
}

/// Correct finalizers holding more than two thirds of the weight never sign two
/// different votes of one kind, or two proposals, in one round; no height is
/// decided as two values, whatever its hosts vote for; a proposer offers its valid
/// value again only when its host votes for it, and a fresh one otherwise; and once
/// the crashes and losses stop and each host's answers hold still, every correct
/// finalizer keeps deciding, though the hosts disagree about a valid value, unless
/// so many are locked on such values that the rest cannot decide without them.
/// Where heights wait for proof-of-work blocks, no correct finalizer signs a vote at
/// a height before its host holds the block, and all keep deciding however late the
/// blocks come and however unevenly.
#[test]
fn finalizers_survive_crashes_restarts_and_partitions() {
    let seed = seed();
    let cases = std::env::var("CROSSLINK_FUZZ_CASES")
        .ok()
        .and_then(|s| s.parse::<usize>().ok());
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut seen = Coverage::default();
    // One case fixes how often its hosts refuse, so the rare paths come in clusters: a run
    // without a size goes on until it has seen them all.
    let mut case = 0;
    while case < cases.unwrap_or(24) || cases.is_none() && case < 240 && !covered(&seen) {
        if let Err(what) = run(&mut rng, &mut seen, false) {
            panic!("seed {seed}, case {case}: {what}");
        }
        case += 1;
    }
    eprintln!("{case} cases: {seen:?}");
    assert!(
        cases.is_some() || covered(&seen),
        "seed {seed}: {case} cases missed a path: {seen:?}"
    );
}

/// The checks above see a finalizer that signs twice after losing its image.
#[test]
fn a_forgotten_signing_image_is_caught() {
    let seed = seed();
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut seen = Coverage::default();
    let caught = (0..20).any(|_| {
        run(&mut rng, &mut seen, true).is_err_and(|what| what.contains("signed two"))
    });
    assert!(
        caught,
        "seed {seed}: no double signature in 20 cases: {seen:?}"
    );
}
