//! Four real engines must still decide a height when every host stops voting for a value some of
//! them hold on to: a value whose snapshot every node's best chain abandons. With a lock they
//! deadlock today, so that test fails until the protocol is fixed.
//!
//! # A lock (the pq4 stall, 2026-12-23)
//!
//! Round 0: proposer A proposes V. D never receives it and prevotes nil; C receives it and
//! prevotes V but never sees B's prevote, so it times out and precommits nil; A and B see the
//! polka (A, B, C), lock on V and precommit it. Nothing decides.
//!
//! Once A and B have locked, every host withholds V (`Sink::votes_for`), as each would once a PoW
//! reorg takes V's snapshot off its best chain, though V stays valid. Today A and B, locked,
//! prevote nil on any fresh value, and nobody prevotes V when a locked proposer offers it again:
//! no value gathers a polka and the height is never decided. The control twin keeps voting for V,
//! and V decides.
//!
//! # A valid value without a lock
//!
//! Round 0: proposer A proposes V. D does not receive it in time and prevotes nil; A, B and C
//! prevote V, but until a node has precommitted it sees two of their three prevotes, so all four
//! time out and precommit nil. Then the late prevotes arrive: V becomes every node's valid value,
//! and nobody is locked.
//!
//! Every host then withholds V. A proposer asks its host before offering its valid value again, so
//! the next one offers a fresh value, which nobody's lock forbids, and it decides. The control twin
//! keeps voting for V, and V decides.

use std::{cell::Cell, rc::Rc};

use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use tenderlink::engine::*;

const N: usize = 4;

/// Rounds past round 0 in which the engines must decide the height.
const STALL_ROUNDS: u64 = 12;

/// The most ticks any run takes before it is judged; far past `STALL_ROUNDS` rounds of timeouts.
const MAX_TICKS: u64 = 200_000;

fn key(i: usize) -> SigningKey {
    SigningKey::from([u8::try_from(i + 1).unwrap(); 32])
}

fn config() -> Config {
    Config::new(
        [7; 32],
        (0..N).map(|i| Member::single_ed25519(VerificationKeyBytes::from(&key(i)).into(), 1)).collect(),
        1024,
        3,
        Timeouts { propose: 30, prevote: 15, precommit: 25, inc_propose: 5, inc_prevote: 1, inc_precommit: 3 },
    )
    .unwrap()
}

/// A frame one engine sent, kept to deliver to others.
#[derive(Clone)]
struct Packet {
    target: Target,
    message: Message,
    outer: Option<Vote>,
    proposal: Option<(Header, Vec<u8>)>,
    groups: Vec<(CertKind, Vec<Vote>)>,
}

/// One node's host: what it sends, what it decided, and the value it withholds (shared by all
/// hosts: the reorg moves every node's best chain off V's snapshot at once).
struct Host {
    sent: Vec<Packet>,
    decided: Vec<(u64, Id)>,
    withheld: Rc<Cell<Option<Id>>>,
    /// How often this host refused its node's vote.
    refusals: u64,
}

/// How round 0 goes, as the module comment tells it.
#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Lock,
    ValidWithoutLock,
}

impl Sink for Host {
    fn send(&mut self, target: Target, f: Frame<'_>) {
        self.sent.push(Packet {
            target,
            message: f.message,
            outer: f.outer.cloned(),
            proposal: f.proposal.map(|p| (p.header.clone(), p.body.to_vec())),
            groups: f.groups.iter().map(|g| (g.kind, g.votes.iter().cloned().collect())).collect(),
        });
    }
    fn decided(&mut self, height: BftHeight64, p: Proposal<'_>, _: Group<'_>) {
        self.decided.push((height.0, p.header.content.id));
    }
    fn votes_for(&mut self, p: Proposal<'_>) -> bool {
        let votes = self.withheld.get() != Some(p.header.content.id);
        self.refusals += u64::from(!votes);
        votes
    }
}

/// What the run came to.
struct Outcome {
    /// Whether the scene was set in round 0 without a decision there: A and B locked on V, or V
    /// every node's valid value and nobody locked. The reorg (every host withholding V) follows at
    /// once where the run withholds.
    set: bool,
    a: usize,
    b: usize,
    decisions: Vec<(usize, u64, Id)>,
    locks: Vec<Option<Id>>,
    /// The round each node's valid value is from.
    valid_rounds: Vec<Option<u64>>,
    refusals: Vec<u64>,
    rounds: Vec<u64>,
    /// Every prevote sent after round 0: (round, signer, value).
    prevotes: Vec<(u64, usize, Option<Id>)>,
    /// Rounds after round 0 in which V was proposed again, with the round it was valid in.
    reproposals: Vec<(u64, Option<u64>)>,
    v: Id,
}

/// `scene` at `height`, whose round-0 proposer is A; `withhold` false is the control, whose hosts
/// keep voting for V.
fn run(height: u64, scene: Scene, withhold: bool) -> Outcome {
    let c = config();
    let a = c.proposer(BftHeight64(height), 0);
    let (b, cc, d) = ((a + 1) % N, (a + 2) % N, (a + 3) % N);
    let v_body = b"V: the value whose snapshot every best chain leaves".to_vec();
    let v = c.body_id(&v_body);

    let withheld = Rc::new(Cell::new(None));
    let mut engines: Vec<Engine<MemoryStore>> = Vec::new();
    let mut hosts: Vec<Host> = Vec::new();
    for i in 0..N {
        let mut e = Engine::boot(MemoryStore::default(), key(i), c.clone()).unwrap();
        let mut h = Host { sent: Vec::new(), decided: Vec::new(), withheld: withheld.clone(), refusals: 0 };
        assert!(e.init(&c, BftHeight64(height), 0, &mut h).unwrap());
        engines.push(e);
        hosts.push(h);
    }

    let round = |e: &Engine<MemoryStore>| e.view().map_or(0, |d| d.round);
    let mut round_0 = true;
    let (mut prevotes, mut reproposals) = (Vec::new(), Vec::new());
    let (mut set, mut decided_in_round_0) = (false, false);
    for _ in 0..MAX_TICKS {
        // Proposers: V in round 0, a fresh value in every later round (a proposer whose host votes
        // for its valid value re-proposes that whatever it is offered).
        for i in 0..N {
            if let Some(tag) = engines[i].proposal_tag() {
                let body = if tag.round == 0 { v_body.clone() } else { format!("W {} {} {i}", tag.height.0, tag.round).into_bytes() };
                let _ = engines[i].supply_proposal(tag, &body, Status::Valid, &mut hosts[i]);
            }
        }
        // Deliver everything sent, to every other node it was meant for.
        for from in 0..N {
            let sent = std::mem::take(&mut hosts[from].sent);
            for packet in sent {
                for vote in packet.outer.iter().chain(packet.groups.iter().flat_map(|(_, votes)| votes)) {
                    let content = vote.content;
                    if content.kind == VoteKind::Prevote && content.round >= 1 {
                        prevotes.push((content.round, content.signer as usize, content.id));
                    }
                }
                if let Some((header, _)) = &packet.proposal {
                    if header.content.round >= 1 && header.content.id == v {
                        reproposals.push((header.content.round, header.content.valid_round));
                    }
                }
                for to in (0..N).filter(|&to| to != from) {
                    if let Target::Peer(peer) = packet.target {
                        if peer as usize != to {
                            continue;
                        }
                    }
                    let mut packet = packet.clone();
                    let undecided = round(&engines[to]) == 0 && engines[to].view().is_some_and(|view| !matches!(view.step, Step::Precommit | Step::Decided));
                    // The node whose round-0 prevote `to` does not see, which keeps the polka
                    // from it. D does not receive V meanwhile either.
                    let unseen = match scene {
                        // C and D never see it.
                        Scene::Lock => (round_0 && (to == cc || to == d)).then_some(b),
                        // Each node sees it once it has precommitted nil.
                        Scene::ValidWithoutLock => undecided.then_some(if to == a { cc } else if to == b { a } else if to == cc { b } else { cc }),
                    };
                    if let Some(unseen) = unseen {
                        let blocked = |vote: &Vote| vote.content.signer as usize == unseen && vote.content.kind == VoteKind::Prevote && vote.content.round == 0;
                        if packet.outer.as_ref().is_some_and(blocked) {
                            packet.outer = None;
                        }
                        packet.groups.retain(|(_, votes)| !votes.iter().any(blocked));
                        if to == d {
                            packet.proposal = None;
                        }
                    }
                    let groups: Vec<_> = packet.groups.iter().map(|(kind, votes)| Group { kind: *kind, votes: Votes::Dense(votes) }).collect();
                    let frame = Frame {
                        message: packet.message,
                        outer: packet.outer.as_ref(),
                        proposal: packet.proposal.as_ref().map(|(header, body)| Proposal { header, body }),
                        groups: &groups,
                    };
                    let _ = engines[to].receive(frame, Some(Status::Valid), &mut hosts[to]);
                }
            }
        }
        // The reorg, once the scene is set and before any clock moves on: every host stops voting
        // for V. Round 0's delivery holds until every node has left it.
        // The control twin checks the same scene was set, without the reorg.
        let locked = |i: usize| engines[i].view().and_then(|d| d.locked_id) == Some(v);
        let ready = match scene {
            Scene::Lock => locked(a) && locked(b),
            Scene::ValidWithoutLock => engines.iter().all(|e| e.view().is_some_and(|d| d.valid_round == Some(0) && d.locked_id.is_none())),
        };
        if !set && ready {
            assert!(engines.iter().all(|e| round(e) == 0), "the scene was set in round 0");
            set = hosts.iter().all(|h| h.decided.is_empty());
            if withhold {
                withheld.set(Some(v));
            }
        }
        for i in 0..N {
            let _ = engines[i].elapse(1, &mut hosts[i]);
        }
        if round_0 && engines.iter().all(|e| round(e) >= 1) {
            round_0 = false;
        }
        if round_0 && hosts.iter().any(|h| !h.decided.is_empty()) {
            decided_in_round_0 = true;
        }
        let decided = hosts.iter().any(|h| !h.decided.is_empty());
        if decided || engines.iter().all(|e| round(e) > STALL_ROUNDS) {
            break;
        }
    }
    prevotes.sort_unstable();
    prevotes.dedup();
    reproposals.sort_unstable();
    reproposals.dedup();
    Outcome {
        set: set && !decided_in_round_0,
        a,
        b,
        prevotes,
        reproposals,
        decisions: hosts.iter().enumerate().flat_map(|(i, h)| h.decided.iter().map(move |&(height, id)| (i, height, id))).collect(),
        locks: engines.iter().map(|e| e.view().and_then(|d| d.locked_id)).collect(),
        valid_rounds: engines.iter().map(|e| e.view().and_then(|d| d.valid_round)).collect(),
        refusals: hosts.iter().map(|h| h.refusals).collect(),
        rounds: engines.iter().map(round).collect(),
        v,
    }
}

/// Every node in turn is A: heights 0 to 3 give each its round-0 proposal.
const HEIGHTS: std::ops::Range<u64> = 0..N as u64;

fn decides_though_every_host_withholds_v(scene: Scene) {
    for height in HEIGHTS {
        let o = run(height, scene, true);
        let at = format!("height {height}, A {} B {}", o.a, o.b);
        assert!(o.set, "{at}: the scene was not set in round 0 without a decision");
        // What the engines did instead, for the failure message: who stayed locked, and each
        // round's prevotes after round 0, with V's re-proposals.
        let locked: Vec<usize> = (0..N).filter(|&i| o.locks[i] == Some(o.v)).collect();
        let name = |id: Option<Id>| match id {
            None => "nil".to_string(),
            Some(id) if id == o.v => "V".to_string(),
            Some(id) => format!("{:02x}{:02x}", id[0], id[1]),
        };
        let rounds: Vec<String> = (1..=STALL_ROUNDS.min(4))
            .map(|round| {
                let votes: Vec<String> = o.prevotes.iter().filter(|p| p.0 == round).map(|&(_, signer, id)| format!("{signer}:{}", name(id))).collect();
                format!("round {round} [{}]", votes.join(" "))
            })
            .collect();
        assert!(
            !o.decisions.is_empty(),
            "{at}: no decision by rounds {:?}: deadlocked. Locked on V: {locked:?}; valid value's round: {:?}; votes each host refused: {:?}; prevotes {}; V proposed again (round, valid round): {:?}",
            o.rounds,
            o.valid_rounds,
            o.refusals,
            rounds.join(", "),
            o.reproposals,
        );
        assert!(o.decisions.iter().all(|&(_, h, _)| h == height), "{at}: decided {:?}", o.decisions);
        let first = o.decisions[0].2;
        assert!(o.decisions.iter().all(|&(_, _, id)| id == first), "{at}: two values decided: {:?}", o.decisions);
    }
}

fn decides_v_while_every_host_votes_for_it(scene: Scene) {
    for height in HEIGHTS {
        let o = run(height, scene, false);
        let at = format!("height {height}, A {} B {}", o.a, o.b);
        assert!(o.set, "{at}: the scene was not set in round 0 without a decision");
        assert!(!o.decisions.is_empty(), "{at}: nothing decided by rounds {:?}; locks {:?}", o.rounds, o.locks);
        assert!(o.decisions.iter().all(|&(_, h, id)| h == height && id == o.v), "{at}: decided {:?}", o.decisions);
    }
}

#[test]
fn a_lock_on_a_value_every_host_withholds_still_decides_the_height() {
    decides_though_every_host_withholds_v(Scene::Lock);
}

#[test]
fn a_lock_on_a_value_every_host_withholds_still_decides_the_height_control() {
    decides_v_while_every_host_votes_for_it(Scene::Lock);
}

#[test]
fn a_valid_value_every_host_withholds_without_a_lock_still_decides_the_height() {
    decides_though_every_host_withholds_v(Scene::ValidWithoutLock);
}

#[test]
fn a_valid_value_every_host_withholds_without_a_lock_still_decides_the_height_control() {
    decides_v_while_every_host_votes_for_it(Scene::ValidWithoutLock);
}
