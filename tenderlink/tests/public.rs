//! Public-API regressions. Owned test packets are not consensus workspace.
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use tenderlink::engine::*;
fn key(i: u8) -> SigningKey {
    SigningKey::from([i.wrapping_add(1); 32])
}
/// The domain of every configuration here. With four equal weights it draws seats 0, 1, 2, 3 for
/// rounds 0 to 3 of height 0, and seat 1 for round 0 of height 1, as the scripted scenes assume.
fn domain() -> Id {
    static DOMAIN: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *DOMAIN.get_or_init(|| {
        (0..=u8::MAX)
            .map(|byte| [byte; 32])
            .find(|&domain| {
                let c = config_in(domain, &[0, 1, 2, 3], &[1; 4]);
                (0..4).all(|round| c.proposer(BftHeight64(0), round) == round as usize)
                    && c.proposer(BftHeight64(1), 0) == 1
            })
            .unwrap()
    })
}
fn config(ids: &[u8], weights: &[u64]) -> Config {
    config_in(domain(), ids, weights)
}
fn config_in(domain: Id, ids: &[u8], weights: &[u64]) -> Config {
    Config::new(
        domain,
        ids.iter()
            .zip(weights)
            .map(|(&i, &weight)| Member::single_ed25519(VerificationKeyBytes::from(&key(i)).into(), weight))
            .collect(),
        1024,
        3,
        Timeouts {
            propose: 30,
            prevote: 15,
            precommit: 25,
            inc_propose: 5,
            inc_prevote: 1,
            inc_precommit: 3,
        },
    )
    .unwrap()
}
fn vote(c: &Config, i: usize, k: u8, h: u64, r: u64, kind: VoteKind, id: Option<Id>) -> Vote {
    Vote::sign(
        c,
        &key(k),
        VoteContent {
            height: BftHeight64(h),
            round: r,
            kind,
            id,
            signer: i as u32,
        },
    )
}
fn header(c: &Config, k: u8, h: u64, r: u64, vr: Option<u64>, body: &[u8]) -> Header {
    Header::sign(
        c,
        &key(k),
        ProposalContent {
            height: BftHeight64(h),
            round: r,
            valid_round: vr,
            id: body_id(body),
            signer: c.proposer(BftHeight64(h), r) as u32,
        },
    )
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
    fn deliver(&self, e: &mut Engine<MemoryStore>, s: &mut impl Sink) -> Result<()> {
        let groups: Vec<_> = self
            .groups
            .iter()
            .map(|(kind, votes)| Group {
                kind: *kind,
                votes: Votes::Dense(votes),
            })
            .collect();
        e.receive(
            Frame {
                message: self.message,
                outer: self.outer.as_ref(),
                proposal: self
                    .proposal
                    .as_ref()
                    .map(|(header, body)| Proposal { header, body }),
                groups: &groups,
            },
            Some(Status::Valid),
            s,
        )
    }
}
#[derive(Default)]
struct Recorder {
    packets: Vec<Packet>,
    decisions: Vec<(u64, Id)>,
}
impl Sink for Recorder {
    fn send(&mut self, target: Target, f: Frame<'_>) {
        self.packets.push(Packet {
            target,
            message: f.message,
            outer: f.outer.cloned(),
            proposal: f.proposal.map(|p| (p.header.clone(), p.body.to_vec())),
            groups: f
                .groups
                .iter()
                .map(|g| (g.kind, g.votes.iter().cloned().collect()))
                .collect(),
        });
    }
    fn decided(&mut self, h: BftHeight64, p: Proposal<'_>, g: Group<'_>) {
        assert_eq!(
            g.kind,
            CertKind::Decision {
                round: p.header.content.round,
                id: p.header.content.id
            }
        );
        self.decisions.push((h.0, p.header.content.id));
    }
}
fn engine(c: &Config, k: u8, tau: u64) -> (Engine<MemoryStore>, Recorder) {
    let mut e = Engine::boot(MemoryStore::default(), key(k), c.clone()).unwrap();
    let mut s = Recorder::default();
    assert!(e.init(c, BftHeight64(0), tau, &mut s).unwrap());
    (e, s)
}
fn ordinary<'a>(
    outer: Option<&'a Vote>,
    proposal: Option<Proposal<'a>>,
    groups: &'a [Group<'a>],
) -> Frame<'a> {
    Frame {
        message: Message::Ordinary,
        outer,
        proposal,
        groups,
    }
}
#[test]
fn strict_thresholds_and_configuration_bound_signatures() {
    let a = config(&[0, 1, 2, 3], &[6, 2, 1, 1]);
    assert!(!a.quorum(6));
    assert!(a.quorum(7));
    assert!(!a.witness(3));
    assert!(a.witness(4));
    let v = vote(&a, 1, 1, 9, 7, VoteKind::Prevote, None);
    assert!(v.verify(&a));
    assert!(!v.verify(&config(&[0, 1, 2, 3], &[5, 3, 1, 1])));
    let mut changed = v.clone();
    changed.content.id = Some([0; 32]);
    assert!(!changed.verify(&a));
    changed = v;
    changed.content.height.0 += 1;
    assert!(!changed.verify(&a));
}
#[test]
fn future_fragments_do_not_accumulate_but_one_package_jumps() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 0, 0);
    let a = vote(&c, 1, 1, 0, 9, VoteKind::Prevote, None);
    let b = vote(&c, 2, 2, 0, 9, VoteKind::Prevote, None);
    for v in [&a, &b] {
        e.receive(ordinary(Some(v), None, &[]), None, &mut s)
            .unwrap();
    }
    assert_eq!(e.view().unwrap().round, 0);
    let votes = [a.clone(), b];
    let groups = [Group {
        kind: CertKind::Row {
            round: 9,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&votes),
    }];
    e.receive(
        ordinary(Some(&a), None, &groups),
        None,
        &mut s,
    )
    .unwrap();
    assert_eq!(e.view().unwrap().round, 9);
    let entry = e.view().unwrap().entry.unwrap();
    assert_eq!(
        e.storage().region_header(entry.index).unwrap().kind,
        CertKind::Jump { round: 9 }
    );
}
#[test]
fn mixed_round_jump_chooses_the_greatest_weighted_cut() {
    let c = config(&[0, 1, 2, 3], &[6, 2, 1, 1]);
    let (mut e, mut s) = engine(&c, 0, 0);
    let votes = [
        vote(&c, 1, 1, 0, 3, VoteKind::Prevote, None),
        vote(&c, 2, 2, 0, 7, VoteKind::Prevote, None),
        vote(&c, 3, 3, 0, 5, VoteKind::Prevote, None),
    ];
    let groups = [Group {
        kind: CertKind::Jump { round: 3 },
        votes: Votes::Dense(&votes),
    }];
    e.receive(
        ordinary(Some(&votes[0]), None, &groups),
        None,
        &mut s,
    )
    .unwrap();
    assert_eq!(e.view().unwrap().round, 3);
    let entry = e.view().unwrap().entry.unwrap();
    assert_eq!(e.storage().region_header(entry.index).unwrap().count, 3);
}
#[test]
fn malformed_group_does_not_discard_valid_outer_vote() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 0, 0);
    let a = vote(&c, 1, 1, 0, 0, VoteKind::Prevote, None);
    let duplicate = [a.clone(), a.clone()];
    let groups = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&duplicate),
    }];
    e.receive(
        ordinary(Some(&a), None, &groups),
        None,
        &mut s,
    )
    .unwrap();
    assert_eq!(e.prevotes()[1], Some(a));
    assert_eq!(e.prevotes().iter().flatten().count(), 1);
}
#[test]
fn complete_quorum_repairs_conflicting_cached_rows() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 99, 0);
    let polluted = vote(&c, 1, 1, 0, 0, VoteKind::Prevote, Some([7; 32]));
    e.receive(
        ordinary(Some(&polluted), None, &[]),
        None,
        &mut s,
    )
    .unwrap();
    let id = body_id(b"repaired");
    let votes: Vec<_> = (1..4)
        .map(|i| vote(&c, i, i as u8, 0, 0, VoteKind::Prevote, Some(id)))
        .collect();
    let groups = [Group {
        kind: CertKind::Polka { round: 0, id },
        votes: Votes::Dense(&votes),
    }];
    e.receive(
        ordinary(Some(&votes[0]), None, &groups),
        None,
        &mut s,
    )
    .unwrap();
    for i in 1..4 {
        assert_eq!(e.prevotes()[i].as_ref().unwrap().content.id, Some(id));
    }
}
#[test]
fn valid_round_proposal_waits_for_exact_form_a() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 2, 0);
    let future = [
        vote(&c, 0, 0, 0, 1, VoteKind::Prevote, None),
        vote(&c, 1, 1, 0, 1, VoteKind::Prevote, None),
    ];
    let jump = [Group {
        kind: CertKind::Row {
            round: 1,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&future),
    }];
    e.receive(
        ordinary(Some(&future[0]), None, &jump),
        None,
        &mut s,
    )
    .unwrap();
    let body = b"authorized";
    let h = header(&c, 1, 0, 1, Some(0), body);
    let p = Proposal { header: &h, body };
    e.receive(ordinary(None, Some(p), &[]), Some(Status::Valid), &mut s)
        .unwrap();
    assert_eq!(e.view().unwrap().step, Step::Propose);
    assert!(e.prevotes()[2].is_none());
    let polka: Vec<_> = [0, 1, 3]
        .into_iter()
        .map(|i| vote(&c, i, i as u8, 0, 0, VoteKind::Prevote, Some(h.content.id)))
        .collect();
    let groups = [Group {
        kind: CertKind::Polka {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&polka),
    }];
    e.receive(ordinary(None, Some(p), &groups), Some(Status::Valid), &mut s)
        .unwrap();
    assert!(e.view().unwrap().justified);
    assert_eq!(e.prevotes()[2].as_ref().unwrap().content.id, Some(h.content.id));
}
#[test]
fn fresh_valid_decision_resolves_exact_unanswered_slot_before_start() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 3, 1000);
    let body = b"pending dependencies";
    let h = header(&c, 0, 0, 0, None, body);
    let p = Proposal { header: &h, body };
    e.receive(ordinary(None, Some(p), &[]), None, &mut s)
        .unwrap();
    let pcs: Vec<_> = (0..3)
        .map(|i| {
            vote(
                &c,
                i,
                i as u8,
                0,
                0,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&pcs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(p),
            groups: &groups,
        },
        Some(Status::Valid),
        &mut s,
    )
    .unwrap();
    assert_eq!(e.view().unwrap().step, Step::Decided);
    assert_eq!(s.decisions, [(0, h.content.id)]);
    assert!(s.packets.is_empty());
}
#[test]
fn roster_removal_disables_signing_but_preserves_decision_adoption() {
    let old = config(&[0, 1, 2, 3], &[1; 4]);
    let new = config(&[1, 2, 3], &[3, 2, 1]);
    let (mut e, mut s) = engine(&old, 0, 0);
    s.packets.clear();
    assert!(e.init(&new, BftHeight64(1), 0, &mut s).unwrap());
    assert_eq!(e.local_index(), None);
    let body = b"new committee";
    let proposer = [1, 2, 3][new.proposer(BftHeight64(1), 0)];
    let h = header(&new, proposer, 1, 0, None, body);
    let pcs: Vec<_> = (0..3)
        .map(|i| {
            vote(
                &new,
                i,
                (i + 1) as u8,
                1,
                0,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&pcs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal { header: &h, body }),
            groups: &groups,
        },
        Some(Status::Valid),
        &mut s,
    )
    .unwrap();
    assert_eq!(s.decisions, [(1, h.content.id)]);
    assert!(s.packets.iter().all(|p| p.outer.is_none()));
    let before = e.storage().writes;
    assert!(!e.init(&old, BftHeight64(0), 0, &mut s).unwrap());
    assert!(!e.init(&old, BftHeight64(1), 0, &mut s).unwrap());
    assert_eq!(e.storage().writes, before);
}
#[test]
fn roster_publication_crash_prefixes_recover_old_or_new_configuration() {
    let old = config(&[0, 1, 2, 3], &[1; 4]);
    let new = config(&[1, 2, 3], &[3, 2, 1]);
    let (e, _) = engine(&old, 3, 1000);
    let original = e.into_storage();
    let mut sink = Recorder::default();
    let mut successful = Engine::recover(original.clone(), key(3), &mut sink).unwrap();
    successful.init(&new, BftHeight64(1), 1000, &mut sink).unwrap();
    let count = successful.storage().writes - original.writes;
    assert!(count >= 5);
    for cut in 0..=count {
        let mut store = original.clone();
        store.fail_at = Some(store.writes + cut);
        let mut sink = Recorder::default();
        let mut interrupted = Engine::recover(store, key(3), &mut sink).unwrap();
        let result = interrupted.init(&new, BftHeight64(1), 1000, &mut sink);
        assert!(result.is_ok() || result == Err(Error::Storage));
        let mut store = interrupted.into_storage();
        store.clear_fault();
        let recovered = Engine::recover(store, key(3), &mut sink).unwrap();
        let d = recovered.view().unwrap();
        assert!(d.height.0 <= 1);
        assert_eq!(
            d.config,
            if d.height.0 == 0 {
                old.hash()
            } else {
                new.hash()
            }
        );
        assert_eq!(recovered.storage().config().unwrap().hash(), d.config);
        assert_eq!(d.step, Step::PreRound);
        assert!(sink.packets.is_empty());
    }
}
#[test]
fn weighted_nodes_decide_with_loss_duplicates_and_reordering() {
    lossy_simulation(config(&[0, 1, 2, 3], &[4, 3, 2, 1]), false);
}
#[test]
fn absent_initial_proposer_is_skipped_and_later_adopts_the_retained_decision() {
    let c = config(&[0, 1, 2, 3], &[1, 4, 3, 2]);
    // The scene holds back seat 0, so seat 0 has to be the first proposer.
    let c = (0..=u8::MAX)
        .map(|byte| Config::new([byte; 32], c.members().to_vec(), c.max_body(), c.rho(), c.timeouts()).unwrap())
        .find(|c| c.proposer(BftHeight64(0), 0) == 0)
        .unwrap();
    lossy_simulation(c, true);
}
fn lossy_simulation(c: Config, delayed_proposer: bool) {
    let mut nodes: Vec<_> = (0..4).map(|i| engine(&c, i, 0)).collect();
    let mut serial = 0usize;
    let mut attempts = [[[0usize; 5]; 4]; 4];
    for tick in 0..300 {
        for (i, (e, s)) in nodes.iter_mut().enumerate() {
            if delayed_proposer && i == 0 && tick < 120 {
                continue;
            }
            if let Some(tag) = e.proposal_tag() {
                e.supply_proposal(tag, b"deterministic proposal", Status::Valid, s)
                    .unwrap();
            }
            e.elapse(1, s).unwrap();
        }
        let mut deliveries = Vec::new();
        for (from, (_, sink)) in nodes.iter_mut().enumerate() {
            for packet in std::mem::take(&mut sink.packets) {
                for to in 0..4 {
                    if from == to
                        || delayed_proposer && tick < 120 && (from == 0 || to == 0)
                        || packet.target != Target::All && packet.target != Target::Peer(to as u32)
                    {
                        continue;
                    }
                    serial += 1;
                    let class = if packet.message == Message::Dec {
                        4
                    } else {
                        match packet.outer.as_ref().map(|v| v.content.kind) {
                            Some(VoteKind::Enter) => 0,
                            Some(VoteKind::Prevote) => 2,
                            Some(VoteKind::Precommit) => 3,
                            None => 1,
                        }
                    };
                    attempts[from][to][class] += 1;
                    if tick < 10 || attempts[from][to][class] % 3 == 1 {
                        continue;
                    }
                    deliveries.push((to, packet.clone()));
                    if serial % 7 == 0 {
                        deliveries.push((to, packet.clone()));
                    }
                }
            }
        }
        deliveries.reverse();
        for (to, packet) in deliveries {
            let (e, s) = &mut nodes[to];
            packet.deliver(e, s).unwrap();
        }
        if delayed_proposer && tick == 119 {
            assert!(
                nodes[1..].iter().all(|(_, s)| !s.decisions.is_empty()),
                "available quorum failed to advance without its initial proposer"
            );
            assert!(nodes[0].1.decisions.is_empty());
            assert!(nodes[1..].iter().all(|(e, _)| e.view().unwrap().round > 0));
        }
        if nodes.iter().all(|(_, s)| !s.decisions.is_empty()) {
            break;
        }
    }
    let id = body_id(b"deterministic proposal");
    for (e, s) in &nodes {
        assert_eq!(e.view().unwrap().step, Step::Decided);
        assert_eq!(s.decisions, [(0, id)]);
    }
}

/// How one node's host answers `Sink::votes_for`.
#[derive(Clone, PartialEq)]
enum Host {
    Yes,
    No,
    /// The answer at each tick, in stretches, and yes from then on: a best chain
    /// that comes and goes before it settles on the proposals' side.
    Wavers(Vec<bool>),
    /// Until the tick, the answer for the step its node was in before the call
    /// (propose, prevote, precommit), and yes from then on. Random answers seldom
    /// change between a node's prevote and its polka, or between its nil
    /// precommit and the end of the round; this host changes there every round.
    ByStep(u64, [bool; 3]),
}
impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Host::Yes => f.write_str("yes"),
            Host::No => f.write_str("no"),
            Host::ByStep(until, answers) => write!(f, "{answers:?} by step until tick {until}"),
            Host::Wavers(answers) => write!(
                f,
                "wavers for {} ticks, {} of them yes",
                answers.len(),
                answers.iter().filter(|yes| **yes).count()
            ),
        }
    }
}
fn wavering(rng: &mut rand_chacha::ChaCha20Rng, ticks: usize) -> Vec<bool> {
    use rand::Rng;
    let odds = rng.random_range(0.0..0.9);
    let mut answers = Vec::with_capacity(ticks + 60);
    while answers.len() < ticks {
        let (yes, stretch) = (rng.random_bool(odds), rng.random_range(1..=60));
        answers.extend(std::iter::repeat_n(yes, stretch));
    }
    answers.truncate(ticks);
    answers
}
struct Voter {
    recorder: Recorder,
    host: Host,
    tick: u64,
    /// The proposals the host said yes to since the last `check`.
    yes: Vec<Id>,
    no: usize,
    ever_yes: bool,
    ever_no: bool,
    /// The step this node was in at its latest no.
    no_step: Option<Step>,
    step: Step,
}
impl Sink for Voter {
    fn send(&mut self, target: Target, f: Frame<'_>) {
        self.recorder.send(target, f);
    }
    fn decided(&mut self, h: BftHeight64, p: Proposal<'_>, g: Group<'_>) {
        self.recorder.decided(h, p, g);
    }
    fn votes_for(&mut self, p: Proposal<'_>) -> bool {
        let yes = match &self.host {
            Host::Yes => true,
            Host::No => false,
            Host::Wavers(answers) => answers.get(self.tick as usize).copied().unwrap_or(true),
            Host::ByStep(until, answers) => {
                self.tick >= *until
                    || match self.step {
                        Step::Propose => answers[0],
                        Step::Prevote => answers[1],
                        Step::Precommit => answers[2],
                        _ => true,
                    }
            }
        };
        if yes {
            self.yes.push(p.header.content.id);
            self.ever_yes = true;
        } else {
            self.no += 1;
            self.ever_no = true;
            self.no_step = Some(self.step);
        }
        yes
    }
}
/// What `votes_for_a_value_only_on_a_yes` saw happen, so it can say every path ran.
#[derive(Default)]
struct VoteRuleCoverage {
    prevote_withheld: usize,
    precommit_withheld: usize,
    value_vote_after_a_no: usize,
    valid_without_precommit: usize,
    decided_without_a_yes: usize,
    stalled: usize,
    decided: usize,
}
/// The engine under a host voting rule (`Sink::votes_for`), on random rosters,
/// networks and hosts.
///
/// Each case draws 4 to 6 weighted members, how each one's host answers (yes
/// every time, no every time, or one that wavers or answers by step for a while
/// and then says yes), and a network that drops, repeats and reorders packets. After every
/// call into an engine the test compares the node's signed intents, lock and
/// valid round with what they were before the call:
///
/// - a new prevote for a value, and a new valid round (with or without the
///   lock and precommit that go with it), each need a yes the host gave for that
///   proposal during that same call, since no answer is kept;
/// - a lock moves only together with a precommit for the value;
/// - no two nodes decide differently.
///
/// When the hosts that never say yes hold a third of the weight or more, nobody
/// can decide, lock or take a valid value, however long it runs. Otherwise every
/// node decides once the wavering hosts have settled, and a node whose host never
/// says yes decides too, on the others' precommits, without being asked.
///
/// Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one).
#[test]
fn votes_for_a_value_only_on_a_yes() {
    use rand::{seq::SliceRandom, Rng, RngCore, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| rand::rng().next_u64());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut seen = VoteRuleCoverage::default();
    let prevote = VoteKind::Prevote as usize;
    let precommit = VoteKind::Precommit as usize;

    for case_i in 0..60 {
        let n = rng.random_range(4..=6usize);
        let ids: Vec<u8> = (0..n as u8).collect();
        let weights: Vec<u64> = (0..n).map(|_| rng.random_range(1..=5)).collect();
        let c = config(&ids, &weights);
        let settle = rng.random_range(0..300usize);
        let hosts: Vec<Host> = (0..n)
            .map(|_| match rng.random_range(0..10) {
                0..=2 => Host::Yes,
                3..=4 => Host::No,
                5..=7 => {
                    let ticks = rng.random_range(0..=settle);
                    Host::Wavers(wavering(&mut rng, ticks))
                }
                _ => Host::ByStep(rng.random_range(0..=settle as u64), std::array::from_fn(|_| rng.random_bool(0.5))),
            })
            .collect();
        let total: u64 = weights.iter().sum();
        let never: u64 = (0..n).filter(|&i| hosts[i] == Host::No).map(|i| weights[i]).sum();
        // A quorum is more than two thirds, so it needs the weight that can say yes to be that.
        let can_decide = 3 * (total - never) > 2 * total;
        let (drop, repeat) = (rng.random_range(0.0..0.4), rng.random_range(0.0..0.3));
        let case = format!("seed {seed}, case {case_i}: weights {weights:?}, hosts {hosts:?}, drop {drop:.2}, repeat {repeat:.2}");

        let mut nodes: Vec<(Engine<MemoryStore>, Voter)> = (0..n)
            .map(|i| {
                let mut e = Engine::boot(MemoryStore::default(), key(i as u8), c.clone()).unwrap();
                let mut s = Voter {
                    recorder: Recorder::default(),
                    host: hosts[i].clone(),
                    tick: 0,
                    yes: Vec::new(),
                    no: 0,
                    ever_yes: false,
                    ever_no: false,
                    no_step: None,
                    step: Step::PreRound,
                };
                assert!(e.init(&c, BftHeight64(0), 0, &mut s).unwrap());
                (e, s)
            })
            .collect();
        let mut before: Vec<Descriptor> = nodes.iter().map(|(e, _)| e.view().unwrap().clone()).collect();
        // Holds a node to the rule after one call into its engine.
        let check = |i: usize, e: &Engine<MemoryStore>, s: &mut Voter, before: &mut Descriptor, seen: &mut VoteRuleCoverage| {
            let d = e.view().unwrap();
            let new_value = |kind: usize| {
                d.intents[kind]
                    .filter(|v| Some(*v) != before.intents[kind])
                    .and_then(|v| v.id)
            };
            let valid_moved = d.valid_round != before.valid_round;
            let lock_moved = (d.locked_round, d.locked_id) != (before.locked_round, before.locked_id);
            let mut yes = s.yes.clone();
            let mut take = |id: Id, what: &str| {
                let at = yes.iter().position(|y| *y == id);
                assert!(at.is_some(), "{case}: node {i} {what} with no yes from its host in that call");
                yes.swap_remove(at.unwrap());
            };
            if let Some(id) = new_value(prevote) {
                take(id, "prevoted for a value");
            }
            if valid_moved {
                let slot = d.vc.expect("a valid round comes with its certificate").proposal;
                take(e.storage().header(slot.index).unwrap().content.id, "took a valid value");
            }
            assert!(
                new_value(precommit).is_none() || valid_moved,
                "{case}: node {i} precommitted for a value outside line 36"
            );
            assert_eq!(
                lock_moved,
                new_value(precommit).is_some(),
                "{case}: node {i} moved its lock without a precommit for the value, or the reverse"
            );
            if (new_value(prevote).is_some() || valid_moved) && s.ever_no {
                seen.value_vote_after_a_no += 1;
            }
            if valid_moved && new_value(precommit).is_none() {
                seen.valid_without_precommit += 1;
            }
            match (s.no, s.no_step) {
                (0, _) => {}
                (_, Some(Step::Propose)) => seen.prevote_withheld += 1,
                _ => seen.precommit_withheld += 1,
            }
            if !can_decide {
                assert!(
                    d.step != Step::Decided && d.locked_round.is_none() && d.valid_round.is_none(),
                    "{case}: node {i} decided, locked or took a valid value with no quorum able to vote"
                );
            }
            s.yes.clear();
            s.no = 0;
            s.step = d.step;
            *before = d.clone();
        };

        let ticks = if can_decide { 4_000 } else { 200 };
        for tick in 0..ticks {
            for (i, (e, s)) in nodes.iter_mut().enumerate() {
                s.tick = tick;
                if let Some(tag) = e.proposal_tag() {
                    let body = format!("proposal of node {i} in round {}", tag.round);
                    e.supply_proposal(tag, body.as_bytes(), Status::Valid, s).unwrap();
                    check(i, e, s, &mut before[i], &mut seen);
                }
                e.elapse(1, s).unwrap();
                check(i, e, s, &mut before[i], &mut seen);
            }
            let mut deliveries = Vec::new();
            for (from, (_, s)) in nodes.iter_mut().enumerate() {
                for packet in std::mem::take(&mut s.recorder.packets) {
                    for to in 0..n {
                        if from == to
                            || packet.target != Target::All && packet.target != Target::Peer(to as u32)
                            || rng.random_bool(drop)
                        {
                            continue;
                        }
                        deliveries.push((to, packet.clone()));
                        if rng.random_bool(repeat) {
                            deliveries.push((to, packet.clone()));
                        }
                    }
                }
            }
            deliveries.shuffle(&mut rng);
            for (to, packet) in deliveries {
                let (e, s) = &mut nodes[to];
                packet.deliver(e, s).unwrap();
                check(to, e, s, &mut before[to], &mut seen);
            }
            if nodes.iter().all(|(_, s)| !s.recorder.decisions.is_empty()) {
                break;
            }
        }

        let decisions: Vec<_> = nodes.iter().flat_map(|(_, s)| s.recorder.decisions.iter().copied()).collect();
        assert!(decisions.windows(2).all(|pair| pair[0] == pair[1]), "{case}: two decisions differ: {decisions:?}");
        if can_decide {
            for (i, (e, s)) in nodes.iter().enumerate() {
                assert_eq!(e.view().unwrap().step, Step::Decided, "{case}: node {i} never decided");
                assert_eq!(s.recorder.decisions.len(), 1, "{case}: node {i} decided other than once");
                if !s.ever_yes {
                    seen.decided_without_a_yes += 1;
                }
            }
            seen.decided += 1;
        } else {
            assert!(decisions.is_empty(), "{case}: a decision with no quorum able to vote");
            seen.stalled += 1;
        }
    }
    eprintln!(
        "decided {}, stalled {}, prevote withheld {}, precommit withheld {}, value vote after a no {}, valid value without a precommit {}, decided without a yes {}",
        seen.decided, seen.stalled, seen.prevote_withheld, seen.precommit_withheld,
        seen.value_vote_after_a_no, seen.valid_without_precommit, seen.decided_without_a_yes,
    );
    assert!(
        seen.decided > 10
            && seen.stalled > 3
            && seen.prevote_withheld > 100
            && seen.precommit_withheld > 20
            && seen.value_vote_after_a_no > 20
            && seen.valid_without_precommit > 0
            && seen.decided_without_a_yes > 3,
        "seed {seed}: too few cases reached every path of the voting rule"
    );
}

#[test]
fn old_round_fresh_valid_copy_resolves_pending_without_another_dec_packet() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 3, 1000);
    let body = b"old-round decision";
    let h = header(&c, 0, 0, 4, None, body);
    let p = Proposal { header: &h, body };
    let pcs: Vec<_> = (0..3)
        .map(|i| {
            vote(
                &c,
                i,
                i as u8,
                0,
                4,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 4,
            id: h.content.id,
        },
        votes: Votes::Dense(&pcs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(p),
            groups: &groups,
        },
        None,
        &mut s,
    )
    .unwrap();
    assert!(s.decisions.is_empty());
    e.receive(ordinary(None, Some(p), &[]), Some(Status::Valid), &mut s)
        .unwrap();
    assert_eq!(s.decisions, [(0, h.content.id)]);
    assert_eq!(
        e.storage()
            .header(e.view().unwrap().pending.unwrap().proposal.index),
        Some(&h)
    );
}

#[test]
fn review_regression_new_height_honors_smaller_retransmission_period() {
    let template = config(&[0, 1, 2, 3], &[1; 4]);
    let old = Config::new(
        template.domain(),
        template.members().to_vec(),
        template.max_body(),
        1000,
        template.timeouts(),
    )
    .unwrap();
    let new = Config::new(
        template.domain(),
        template.members().to_vec(),
        template.max_body(),
        1,
        template.timeouts(),
    )
    .unwrap();
    let (mut e, mut s) = engine(&old, 99, 1000);
    e.elapse(1, &mut s).unwrap();
    assert!(e.init(&new, BftHeight64(1), 0, &mut s).unwrap());
    let body = b"new-height decision";
    let h = header(&new, 1, 1, 0, None, body);
    let pcs: Vec<_> = (0..3)
        .map(|i| {
            vote(
                &new,
                i,
                i as u8,
                1,
                0,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&pcs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal { header: &h, body }),
            groups: &groups,
        },
        Some(Status::Valid),
        &mut s,
    )
    .unwrap();
    assert_eq!(s.decisions, [(1, h.content.id)]);
    s.packets.clear();
    e.elapse(1, &mut s).unwrap();
    assert!(s.packets.iter().any(|p| p.message == Message::Dec));
}

#[test]
fn review_regression_no_proposal_reply_after_decision() {
    let c = config(&[0, 1, 2, 3], &[1; 4]);
    let (mut e, mut s) = engine(&c, 0, 0);
    let body = b"proposer body";
    let tag = e.proposal_tag().unwrap();
    e.supply_proposal(tag, body, Status::Valid, &mut s).unwrap();
    let h = s
        .packets
        .iter()
        .find_map(|p| p.proposal.as_ref().map(|(h, _)| h.clone()))
        .unwrap();
    s.packets.clear();
    let pcs: Vec<_> = (1..4)
        .map(|i| {
            vote(
                &c,
                i,
                i as u8,
                0,
                0,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect();
    let groups = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Precommit,
        },
        votes: Votes::Dense(&pcs),
    }];
    let enter = vote(&c, 1, 1, 0, 0, VoteKind::Enter, None);
    e.receive(
        ordinary(Some(&enter), Some(Proposal { header: &h, body }), &groups),
        Some(Status::Valid),
        &mut s,
    )
    .unwrap();
    assert_eq!(e.view().unwrap().step, Step::Decided);
    assert_eq!(s.decisions, [(0, h.content.id)]);
    assert!(
        s.packets.is_empty(),
        "ordinary proposal reply escaped after DECIDED"
    );
}

/// A compatibility trace, not a Byzantine-fault model: signing fixtures may
/// equivocate arbitrarily. Its digest records baseline state AND effects across
/// dense/sparse frames, malformed groups, round changes, recovery and roster resize.
#[test]
fn deterministic_mixed_evidence_trace() {
    fn next(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }
    let mut c = config(&[0, 1, 2, 3], &[4, 3, 2, 1]);
    let (mut e, mut s) = engine(&c, 3, 0);
    let mut seed = 904158912550_u64;
    let mut digest = blake3::Hasher::new();
    let body = b"trace-value";
    for step in 0..128 {
        if step > 0 && step % 32 == 0 {
            c = match step {
                32 => config(&[0, 1, 2], &[4, 3, 2]),
                64 => config(&[0, 1, 2, 3, 4], &[4, 3, 2, 1, 1]),
                _ => config(&[0, 1, 2, 3], &[4, 3, 2, 1]),
            };
            e.init(&c, BftHeight64((step / 32) as u64), 0, &mut s).unwrap();
        }
        if step % 17 == 0 {
            e = Engine::recover(e.into_storage(), key(3), &mut s).unwrap();
        }
        if let Some(tag) = e.proposal_tag() {
            e.supply_proposal(tag, body, Status::Valid, &mut s).unwrap();
        }
        let n = c.members().len();
        let height = e.view().unwrap().height.0;
        let current = e.view().unwrap().round;
        let r = current + next(&mut seed) % 4;
        let kind = if next(&mut seed) & 1 == 0 {
            VoteKind::Prevote
        } else {
            VoteKind::Precommit
        };
        let mut signers = [0usize; 3];
        for signer in &mut signers {
            *signer = (next(&mut seed) as usize) % n;
            if *signer == 3 {
                *signer = 0;
            }
        }
        if step % 7 == 0 {
            signers[1] = signers[0];
        }
        let mut votes: Vec<_> = signers
            .iter()
            .enumerate()
            .map(|(i, &signer)| {
                let id = (next(&mut seed) % 3 != 0).then_some(body_id(body));
                vote(
                    &c,
                    signer,
                    signer as u8,
                    height,
                    if i == 2 { current } else { r },
                    kind,
                    id,
                )
            })
            .collect();
        if step % 5 == 0 {
            votes[1].content.id = Some([9; 32]);
        }
        let mut sparse = vec![None; n];
        sparse[n - 1] = Some(votes[2].clone());
        let groups = [
            Group {
                kind: CertKind::Row { round: r, kind },
                votes: Votes::Dense(&votes[..2]),
            },
            Group {
                kind: CertKind::Row {
                    round: current,
                    kind,
                },
                votes: Votes::Rows(&sparse),
            },
        ];
        let enter = vote(
            &c,
            signers[2],
            signers[2] as u8,
            height,
            r,
            VoteKind::Enter,
            None,
        );
        let proposer = c.proposer(BftHeight64(height), current);
        let h = header(&c, proposer as u8, height, current, None, body);
        let status = if step % 3 == 0 {
            None
        } else {
            Some(Status::Valid)
        };
        let result = e.receive(
            ordinary(
                Some(&enter),
                (step % 4 == 0).then_some(Proposal { header: &h, body }),
                &groups,
            ),
            status,
            &mut s,
        );
        digest.update(format!("{result:?}").as_bytes());
        e.elapse(next(&mut seed) % 7, &mut s).unwrap();
        digest.update(
            format!(
                "{:?}{:?}{:?}{:?}",
                e.view(),
                e.prevotes(),
                e.precommits(),
                s.decisions
            )
            .as_bytes(),
        );
        for packet in std::mem::take(&mut s.packets) {
            digest.update(
                format!(
                    "{:?}{:?}{:?}{:?}{:?}",
                    packet.target, packet.message, packet.outer, packet.proposal, packet.groups
                )
                .as_bytes(),
            );
        }
    }
    assert!(e.is_active());
    // Every third step withholds the host answer. Only the Rule 6 deadlines
    // can time it out. All 128 state/effect digests match the e47278a4 core
    // with just the two-tick expiry disabled. Re-captured when each member's
    // identity became its key's hash, which changes every signed vote's bytes,
    // again when that hash became BLAKE3's, and again when the single-key
    // identity took a context of its own (`single_key_identity`), and again
    // when the Rule 6 deadlines met those changes, and again when the signing
    // strings took the prefix BFT/, and again when `Config::proposer` became a
    // weighted draw, which changes who proposes in this trace, and `domain`
    // changed with it.
    assert_eq!(
        digest.finalize().to_hex().as_str(),
        "d6233142aa01dd365d48c6ce29117bab8ba4bd1018507fa8d0819d2c7e413135"
    );
}

/// Finite executable prefix of the loss counterexample in PROOF.md.
/// Every link repeatedly delivers genuine control traffic, but selectively
/// dropping bodies prevents decisions. This is not an infinite-run proof.
#[test]
fn continuing_control_delivery_does_not_replace_proposal_service() {
    let c = Config::new(
        domain(),
        (0..4)
            .map(|i| Member::single_ed25519(VerificationKeyBytes::from(&key(i)).into(), 1))
            .collect(),
        1024,
        3,
        Timeouts {
            propose: 4,
            prevote: 2,
            precommit: 4,
            inc_propose: 5,
            inc_prevote: 1,
            inc_precommit: 3,
        },
    )
    .unwrap();
    let mut nodes: Vec<_> = (0..4).map(|i| engine(&c, i, 0)).collect();
    let mut delivered = [[0usize; 4]; 4];
    let mut discarded_bodies = 0;
    for _ in 0..80 {
        for (e, s) in &mut nodes {
            if let Some(tag) = e.proposal_tag() {
                e.supply_proposal(tag, b"selectively withheld body", Status::Valid, s)
                    .unwrap();
            }
            e.elapse(1, s).unwrap();
        }
        let mut deliveries = Vec::new();
        for (from, (_, sink)) in nodes.iter_mut().enumerate() {
            for packet in std::mem::take(&mut sink.packets) {
                for (to, count) in delivered[from].iter_mut().enumerate() {
                    if from == to
                        || packet.target != Target::All && packet.target != Target::Peer(to as u32)
                    {
                        continue;
                    }
                    if packet.proposal.is_some() {
                        discarded_bodies += 1;
                        continue;
                    }
                    *count += 1;
                    deliveries.push((to, packet.clone()));
                }
            }
        }
        deliveries.reverse();
        for (to, packet) in deliveries {
            let (e, s) = &mut nodes[to];
            packet.deliver(e, s).unwrap();
        }
    }
    assert!(discarded_bodies > 100);
    for (from, row) in delivered.iter().enumerate() {
        for (to, count) in row.iter().enumerate() {
            if from != to {
                assert!(*count > 20, "link {from}->{to} stopped delivering");
            }
        }
    }
    for (e, s) in &nodes {
        assert!(e.is_active());
        assert!(e.view().unwrap().round >= 3);
        assert!(s.decisions.is_empty());
    }
}
