use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
pub(super) mod agreement;
mod guided_repair;
mod proposal_view;
mod retention;
mod rounds;
mod signing;
mod tally_probe;
mod signer_errors;

mod refinement_decision;
mod refinement_pilot;
mod refinement_pilot_buffered;
mod refinement_pilot_callbacks;
mod refinement_pilot_cases;
mod refinement_pilot_models;
#[path = "../../../formal/consensus/p108_pilot/model_tests.rs"]
mod refinement_pilot_reference;
mod refinement_pilot_replay;
mod refinement_pilot_rounds;
mod refinement_prevote_expiry;
mod rotation;

fn keys() -> [SigningKey; 4] {
    std::array::from_fn(|i| SigningKey::from([i as u8 + 1; 32]))
}
/// The domain of every configuration here. With equal weights it draws seats 0, 1, 2, 3 for rounds 0
/// to 3 of height 4, and seat 1 for round 0 of height 5, as the scripted scenes assume.
fn domain() -> Id {
    static DOMAIN: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *DOMAIN.get_or_init(|| {
        (0..=u8::MAX)
            .map(|byte| [byte; 32])
            .find(|&domain| {
                let c = config_in(domain, [1; 4]);
                (0..4).all(|round| c.proposer(BftHeight64(4), round) == round as usize)
                    && c.proposer(BftHeight64(5), 0) == 1
            })
            .unwrap()
    })
}
fn config(weights: [u64; 4]) -> Config {
    config_in(domain(), weights)
}
fn config_in(domain: Id, weights: [u64; 4]) -> Config {
    let k = keys();
    Config::new(
        domain,
        k.iter()
            .enumerate()
            .map(|(i, k)| Member::single_ed25519(VerificationKeyBytes::from(k).into(), weights[i]))
            .collect(),
        1024,
        10,
        Timeouts {
            propose: 30,
            prevote: 5,
            precommit: 10,
            inc_propose: 3,
            inc_prevote: 1,
            inc_precommit: 2,
        },
    )
    .unwrap()
}
#[derive(Default)]
struct Out {
    sent: Vec<(Target, Option<Vote>, Option<Header>, Message)>,
    decisions: Vec<Header>,
    acquire: usize,
    retries: usize,
}
impl Sink for Out {
    fn send(&mut self, t: Target, f: Frame<'_>) {
        self.sent.push((
            t,
            f.outer.cloned(),
            f.proposal.map(|p| p.header.clone()),
            f.message,
        ));
    }
    fn decided(&mut self, _h: BftHeight64, p: Proposal<'_>, _c: Group<'_>) {
        self.decisions.push(p.header.clone());
    }
    fn acquire(&mut self, _: ProposalTag) {
        self.acquire += 1;
    }
    fn retry(&mut self, _: BodyTag, _: Proposal<'_>) {
        self.retries += 1;
    }
}

fn audit_published_proposal<S: Storage>(stage: &str, e: &Engine<S>, out: &Out) {
    let Ok(mode) = std::env::var("CHOICE_PROPOSED_AUDIT") else {
        return;
    };
    assert_eq!(network_trace::choice::enabled(), mode == "on");
    let descriptor = e.d();
    let slot = descriptor.slot.unwrap();
    let proposal = e.proposal(slot);
    let header = proposal.header.content;
    let seat = e.local_index().unwrap();
    let prior = header
        .valid_round
        .map_or_else(|| "-".into(), |r| r.to_string());
    let actual_body = body_id(proposal.body);
    assert!(descriptor.proposal_published);
    assert_eq!(descriptor.proposal_intent.unwrap().slot, slot.index);
    assert_eq!(slot.header, proposal.header.identity(e.c()));
    assert_eq!(header.id, actual_body);
    assert!(out.sent.iter().any(|(_, _, sent, kind)| {
        *kind == Message::Ordinary && sent.as_ref() == Some(proposal.header)
    }));
    println!(
        "CHOICE_PROPOSED {stage} {} {} {seat} {}:{}:{}:{prior}:{} {}",
        descriptor.height,
        descriptor.round,
        header.height,
        header.round,
        header.signer,
        hex::encode(header.id),
        hex::encode(actual_body),
    );
}

fn engine(c: &Config, me: usize, h: u64, tau: u64) -> (Engine<MemoryStore>, Out) {
    let mut o = Out::default();
    let mut e = Engine::boot(MemoryStore::default(), keys()[me].clone(), c.clone()).unwrap();
    e.init(c, BftHeight64(h), tau, &mut o).unwrap();
    (e, o)
}
fn vote(c: &Config, s: usize, r: u64, k: VoteKind, id: Option<Id>) -> Vote {
    Vote::sign(
        c,
        &keys()[s],
        VoteContent {
            height: BftHeight64(4),
            round: r,
            kind: k,
            id,
            signer: s as u32,
        },
    )
}
fn header(c: &Config, r: u64, vr: Option<u64>, body: &[u8]) -> Header {
    let s = c.proposer(BftHeight64(4), r);
    Header::sign(
        c,
        &keys()[s],
        ProposalContent {
            height: BftHeight64(4),
            round: r,
            valid_round: vr,
            id: body_id(body),
            signer: s as u32,
        },
    )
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

/// Signing may block for milliseconds, so on a worker of a multi-thread tokio runtime it hands the
/// worker's other tasks to another thread: here a task on the only worker keeps running while
/// another blocks 300 ms in `blocking_safe`. On a current-thread runtime it runs in place.
#[test]
fn blocking_work_on_a_runtime_worker_lets_the_worker_s_other_tasks_run() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_time().build().unwrap();
    let ticks = std::sync::Arc::new(AtomicU64::new(0));
    let counter = {
        let ticks = ticks.clone();
        rt.spawn(async move {
            loop {
                ticks.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
    };
    let during = rt.block_on(async {
        let ticks = ticks.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            let before = ticks.load(Ordering::Relaxed);
            super::keys::blocking_safe(|| std::thread::sleep(std::time::Duration::from_millis(300)));
            ticks.load(Ordering::Relaxed) - before
        })
        .await
        .unwrap()
    });
    counter.abort();
    assert!(during >= 5, "the worker's other task ran {during} times while one blocked");
    let current = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let keys = HotKeys::from(SigningKey::from([9; 32]));
    let sig = current.block_on(async { keys.sign(0, b"c", b"m") }).unwrap();
    assert!(sig.verify(&keys.public_key(0).unwrap(), b"c", b"m"));
}

/// A vote or header carries its signatures by length, not in buffers as long as the longest
/// signature (4,949 bytes, BLINCS's): an Ed25519 one inline, a longer one shared.
#[test]
fn a_vote_and_a_header_are_small_whatever_the_build_can_verify() {
    assert!(std::mem::size_of::<Vote>() <= 256, "{}", std::mem::size_of::<Vote>());
    assert!(std::mem::size_of::<Header>() <= 256, "{}", std::mem::size_of::<Header>());
    let ed = Sig::ed25519([7; 64]);
    assert_eq!(Sig::from_tagged(ed.as_bytes()), Some(ed.clone()));
    let mut longest = zcash_primitives::bft::scheme::TaggedSignature::longest().as_bytes().to_vec();
    let shared = Sig::from_tagged(&longest).unwrap();
    assert_eq!(shared.len(), longest.len());
    let mut changed = shared.clone();
    changed[0] ^= 1;
    longest[1] ^= 1;
    assert_eq!(changed.as_bytes(), &longest[..], "a change to a copy is the copy's own");
    assert_ne!(changed, shared);
}

mod barrier_errors {
    use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};

    // A public Storage implementation, deliberately without DurableStore's
    // normalization/poisoning. A failed barrier is one-shot: retrying the same
    // speculative image would succeed if Engine did not deactivate itself.
    #[derive(Default)]
    struct BarrierStore {
        inner: MemoryStore,
        failure: Option<(bool, Error)>,
        barriers: [usize; 2],
    }
    impl BarrierStore {
        fn barrier(&mut self, publication: bool) -> Result<()> {
            self.barriers[usize::from(publication)] += 1;
            if self.failure.is_some_and(|(kind, _)| kind == publication) {
                return Err(self.failure.take().unwrap().1);
            }
            Ok(())
        }
    }
    impl Storage for BarrierStore {
        fn flush(&mut self) -> Result<()> {
            self.barrier(false)
        }
        fn flush_publication(&mut self) -> Result<()> {
            self.barrier(true)
        }
        fn config(&self) -> Option<&Config> {
            self.inner.config()
        }
        fn config_bank_hash(&self, bank: usize) -> Option<Id> {
            self.inner.config_bank_hash(bank)
        }
        fn begin_config(&mut self, bank: usize, meta: ConfigMeta) -> Result<()> {
            self.inner.begin_config(bank, meta)
        }
        fn write_config_member(&mut self, bank: usize, row: usize, member: Member) -> Result<()> {
            self.inner.write_config_member(bank, row, member)
        }
        fn seal_config_bank(&mut self, bank: usize, hash: Id) -> Result<()> {
            self.inner.seal_config_bank(bank, hash)
        }
        fn descriptor(&self) -> Option<&Descriptor> {
            self.inner.descriptor()
        }
        fn write_descriptor(&mut self, d: &Descriptor) -> Result<()> {
            self.inner.write_descriptor(d)
        }
        fn body(&self, slot: usize) -> &[u8] {
            self.inner.body(slot)
        }
        fn header(&self, slot: usize) -> Option<&Header> {
            self.inner.header(slot)
        }
        fn write_body(&mut self, slot: usize, body: &[u8]) -> Result<()> {
            self.inner.write_body(slot, body)
        }
        fn copy_body(&mut self, from: usize, to: usize) -> Result<()> {
            self.inner.copy_body(from, to)
        }
        fn write_header(&mut self, slot: usize, header: Header) -> Result<()> {
            self.inner.write_header(slot, header)
        }
        fn publish_proposal(&mut self, d: &Descriptor, header: Header) -> Result<()> {
            self.inner.publish_proposal(d, header)
        }
        fn region_header(&self, region: usize) -> Option<RegionHeader> {
            self.inner.region_header(region)
        }
        fn region_rows(&self, region: usize) -> &[Option<Vote>] {
            self.inner.region_rows(region)
        }
        fn write_region_row(
            &mut self,
            region: usize,
            row: usize,
            vote: Option<Vote>,
        ) -> Result<()> {
            self.inner.write_region_row(region, row, vote)
        }
        fn write_region_header(&mut self, region: usize, header: RegionHeader) -> Result<()> {
            self.inner.write_region_header(region, header)
        }
        fn own(&self, kind: VoteKind) -> Option<&Vote> {
            self.inner.own(kind)
        }
        fn write_own(&mut self, kind: VoteKind, vote: Vote) -> Result<()> {
            self.inner.write_own(kind, vote)
        }
        fn own_header(&self) -> Option<&Header> {
            self.inner.own_header()
        }
        fn write_own_header(&mut self, header: Header) -> Result<()> {
            self.inner.write_own_header(header)
        }
    }
    fn boot(c: &Config, me: Option<usize>) -> Engine<BarrierStore> {
        let key = me.map_or_else(|| SigningKey::from([99; 32]), |i| keys()[i].clone());
        let mut e = Engine::boot(BarrierStore::default(), key, c.clone()).unwrap();
        e.set_emission(Emission::Guided);
        e
    }
    fn no_callbacks(out: &Out) {
        assert!(out.sent.is_empty() && out.decisions.is_empty());
        assert_eq!((out.acquire, out.retries), (0, 0));
    }
    fn stays_inactive(e: &mut Engine<BarrierStore>, c: &Config) {
        assert!(!e.is_active());
        assert!(e.status().is_none() && e.proposal_tag().is_none());
        assert!(
            e.store.failure.is_none(),
            "one-shot fault was not exercised"
        );
        let writes = e.store.inner.writes;
        let barriers = e.store.barriers;
        let mut out = Out::default();
        assert_eq!(e.checkpoint(), Err(Error::Inactive));
        assert_eq!(e.publication_checkpoint(), Err(Error::Inactive));
        assert_eq!(e.init(c, BftHeight64(5), 0, &mut out), Err(Error::Inactive));
        assert_eq!(e.elapse(100, &mut out), Err(Error::Inactive));
        assert_eq!(e.elapse_coalesced(100, &mut out), Err(Error::Inactive));
        assert_eq!(
            e.supply_proposal(
                ProposalTag {
                    height: BftHeight64(4),
                    round: 0
                },
                b"retry",
                Status::Valid,
                &mut out,
            ),
            Err(Error::Inactive)
        );
        assert_eq!(
            e.receive(ordinary(None, None, &[]), Some(Status::Valid), &mut out),
            Err(Error::Inactive)
        );
        assert_eq!(e.store.inner.writes, writes);
        assert_eq!(e.store.barriers, barriers, "retried speculative memory");
        no_callbacks(&out);
    }

    #[test]
    fn checkpoints_normalize_every_error_and_never_retry() {
        let c = config([1; 4]);
        for error in [
            Error::Config,
            Error::Inactive,
            Error::Storage,
            Error::Corrupt,
            Error::Invalid,
            Error::Stale,
            Error::Exhausted,
        ] {
            for publication in [false, true] {
                let mut e = boot(&c, Some(0));
                e.init(&c, BftHeight64(4), 0, &mut Out::default()).unwrap();
                e.store.failure = Some((publication, error));
                let result = if publication {
                    e.publication_checkpoint()
                } else {
                    e.checkpoint()
                };
                assert_eq!(result, Err(Error::Storage), "{publication} {error:?}");
                stays_inactive(&mut e, &c);
            }
        }
    }

    #[test]
    fn init_and_materialize_barriers_stop_signers_and_observers() {
        let c = config([1; 4]);
        // Signer ENTER's pre-sign flush, observer ENTER's publication flush,
        // and delayed INIT's final full flush (with and without a local key).
        for (me, tau, publication) in [
            (Some(0), 0, false),
            (None, 0, true),
            (Some(0), 1, false),
            (None, 1, false),
        ] {
            for error in [Error::Invalid, Error::Config] {
                let mut e = boot(&c, me);
                let mut out = Out::default();
                e.store.failure = Some((publication, error));
                assert_eq!(e.init(&c, BftHeight64(4), tau, &mut out), Err(Error::Storage));
                assert!(e.store.inner.own.iter().all(Option::is_none));
                assert!(e.store.own_header().is_none());
                no_callbacks(&out);
                stays_inactive(&mut e, &c);
            }
        }
    }

    #[test]
    fn proposal_barriers_stop_before_signing_or_publication() {
        let c = config([1; 4]);
        for publication in [false, true] {
            for error in [Error::Invalid, Error::Config] {
                let mut e = boot(&c, Some(c.proposer(BftHeight64(4), 0)));
                e.init(&c, BftHeight64(4), 0, &mut Out::default()).unwrap();
                let tag = e.proposal_tag().unwrap();
                let mut out = Out::default();
                e.store.failure = Some((publication, error));
                assert_eq!(
                    e.supply_proposal(tag, b"proposal", Status::Valid, &mut out),
                    Err(Error::Storage)
                );
                // The full barrier precedes the header signature. Publication
                // failure may retain it, but must not sign the following PV.
                assert_eq!(e.store.own_header().is_some(), publication);
                assert!(e.store.own(VoteKind::Prevote).is_none());
                no_callbacks(&out);
                stays_inactive(&mut e, &c);
            }
        }
    }

    #[test]
    fn received_body_barrier_stops_public_and_checked_ingress() {
        let c = config([1; 4]);
        let bytes = b"retained body";
        let h = header(&c, 0, None, bytes);
        let checked = checked_body::CheckedBody::new(&c, BftHeight64(4), h.content.id, bytes.to_vec()).unwrap();
        for use_checked in [false, true] {
            for error in [Error::Invalid, Error::Config] {
                let mut e = boot(&c, Some(1));
                e.init(&c, BftHeight64(4), 0, &mut Out::default()).unwrap();
                let frame = ordinary(
                    None,
                    Some(Proposal {
                        header: &h,
                        body: bytes,
                    }),
                    &[],
                );
                let mut out = Out::default();
                e.store.failure = Some((true, error));
                let result = if use_checked {
                    e.receive_checked_body(frame, &checked, &mut out)
                } else {
                    e.receive(frame, None, &mut out)
                };
                assert_eq!(result, Err(Error::Storage));
                let slot = e.view().unwrap().slot.unwrap();
                assert_eq!(e.storage().body(slot.index), bytes);
                assert_eq!(
                    e.view().unwrap().statuses[slot.index],
                    Status::Invalid
                );
                assert!(e.store.own(VoteKind::Prevote).is_none());
                no_callbacks(&out);
                stays_inactive(&mut e, &c);
            }
        }
    }
}

#[test]
fn checked_receive_uses_only_token_bytes_and_leaves_validity_unanswered() {
    let c = config([1; 4]);
    let bytes = b"checked immutable body";
    let h = header(&c, 0, None, bytes);
    let checked = checked_body::CheckedBody::new(&c, BftHeight64(4), h.content.id, bytes.to_vec()).unwrap();
    let (mut cached, mut out) = engine(&c, 1, 4, 0);
    let (mut ordinary_engine, mut ordinary_out) = engine(&c, 1, 4, 0);
    let incoming = ordinary(
        None,
        Some(Proposal {
            header: &h,
            body: b"unrelated slice",
        }),
        &[],
    );
    cached
        .receive_checked_body(incoming, &checked, &mut out)
        .unwrap();
    ordinary_engine
        .receive(
            ordinary(
                None,
                Some(Proposal {
                    header: &h,
                    body: bytes,
                }),
                &[],
            ),
            None,
            &mut ordinary_out,
        )
        .unwrap();
    assert_eq!(cached.view(), ordinary_engine.view());
    let slot = cached.view().unwrap().slot.unwrap();
    assert_eq!(cached.storage().body(slot.index), bytes);
    assert_eq!(
        cached.view().unwrap().statuses[slot.index],
        Status::Invalid
    );
    assert!(cached.storage().own(VoteKind::Prevote).is_none());
    // Public receive still hashes the actual borrowed bytes, not a prior token.
    assert_eq!(
        cached.receive(incoming, Some(Status::Valid), &mut out),
        Err(Error::Invalid)
    );
}

#[test]
fn checked_receive_rechecks_scope_header_and_required_proposal() {
    let c = config([1; 4]);
    let bytes = b"checked immutable body";
    let h = header(&c, 0, None, bytes);
    let other = Config::new([43; 32], c.members().to_vec(), 1024, 10, c.timeouts()).unwrap();
    let wrong = [
        checked_body::CheckedBody::new(&c, BftHeight64(5), h.content.id, bytes.to_vec()).unwrap(),
        checked_body::CheckedBody::new(&other, BftHeight64(4), h.content.id, bytes.to_vec()).unwrap(),
        checked_body::CheckedBody::new(&c, BftHeight64(4), body_id(b"other"), b"other".to_vec()).unwrap(),
    ];
    let (mut e, mut out) = engine(&c, 1, 4, 0);
    let before = e.view().unwrap().clone();
    for checked in wrong {
        assert_eq!(
            e.receive_checked_body(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &h,
                        body: bytes
                    }),
                    &[]
                ),
                &checked,
                &mut out
            ),
            Err(Error::Invalid)
        );
        assert_eq!(e.view(), Some(&before));
        assert!(e.rx_positions.is_empty());
    }
    let checked = checked_body::CheckedBody::new(&c, BftHeight64(4), h.content.id, bytes.to_vec()).unwrap();
    let mut bad_header = h;
    bad_header.signature[0] ^= 1;
    assert_eq!(
        e.receive_checked_body(
            ordinary(
                None,
                Some(Proposal {
                    header: &bad_header,
                    body: bytes
                }),
                &[]
            ),
            &checked,
            &mut out
        ),
        Err(Error::Invalid)
    );
    assert_eq!(
        e.receive_checked_body(ordinary(None, None, &[]), &checked, &mut out),
        Err(Error::Invalid)
    );
    assert_eq!(e.view(), Some(&before));
    e.active = false;
    assert_eq!(e.status(), None);
    assert_eq!(e.view(), Some(&before));
    assert_eq!(e.checkpoint(), Err(Error::Inactive));
    assert_eq!(e.publication_checkpoint(), Err(Error::Inactive));
    assert_eq!(
        e.receive_checked_body(ordinary(None, None, &[]), &checked, &mut out),
        Err(Error::Inactive)
    );
}

#[test]
fn strict_weight_boundaries() {
    let c = config([1, 1, 1, 3]);
    assert!(!c.quorum(4));
    assert!(c.quorum(5));
    assert!(!c.witness(2));
    assert!(c.witness(3));
}
#[test]
fn signed_header_binds_every_field() {
    let c = config([1; 4]);
    let h = header(&c, 3, Some(1), b"body");
    assert!(h.verify(&c));
    for changed in 0..5 {
        let mut x = h.clone();
        match changed {
            0 => x.content.id[31] ^= 1,
            1 => x.content.height.0 += 1,
            2 => x.content.round += 4,
            3 => x.content.valid_round = Some(0),
            _ => x.content.signer = 0,
        };
        assert!(!x.verify(&c));
    }
    let other = Config::new([43; 32], c.members().to_vec(), 1024, 10, c.timeouts()).unwrap();
    assert!(!h.verify(&other));
    assert!(!header(&c, 2, Some(2), b"body").verify(&c));
}
#[test]
fn packaged_jump_weighted_max_and_self_exclusion() {
    let c = config([6, 2, 1, 1]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let pv = [vote(&c, 1, 3, VoteKind::Prevote, None)];
    let pc = [vote(&c, 2, 7, VoteKind::Precommit, None)];
    let outer = vote(&c, 3, 5, VoteKind::Enter, None);
    let g = [
        Group {
            kind: CertKind::Row {
                round: 3,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(&pv),
        },
        Group {
            kind: CertKind::Row {
                round: 7,
                kind: VoteKind::Precommit,
            },
            votes: Votes::Dense(&pc),
        },
    ];
    tally_probe::receive(
        &mut e,
        ordinary(Some(&outer), None, &g),
        &[&outer, &pv[0], &pc[0]],
        &mut o,
    );
    assert_eq!(e.d().round, 3);
    assert_eq!(e.group(e.d().entry.unwrap()).votes.len(), 3);
    let own = vote(&c, 0, 99, VoteKind::Enter, None);
    tally_probe::receive(
        &mut e,
        ordinary(Some(&own), None, &[]),
        &[&own],
        &mut o,
    );
    assert_eq!(e.d().round, 3);
}
#[test]
fn separate_frames_do_not_accumulate_future() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    for s in 1..4 {
        let v = vote(&c, s, 20, VoteKind::Enter, None);
        e.receive(ordinary(Some(&v), None, &[]), None, &mut o)
            .unwrap();
        assert_eq!(e.d().round, 0);
    }
    assert!(e.d().entry.is_none());
}
#[test]
fn heavy_future_and_same_frame_rows() {
    let c = config([1, 1, 1, 7]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let v = vote(&c, 3, 17, VoteKind::Prevote, None);
    let g = [Group {
        kind: CertKind::Row {
            round: 17,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(std::slice::from_ref(&v)),
    }];
    e.receive(ordinary(Some(&v), None, &g), None, &mut o)
        .unwrap();
    assert_eq!(e.d().round, 17);
    assert_eq!(e.pv[3], Some(v));
}
#[test]
fn lone_heavy_self_insertion_decides() {
    let c = config([7, 1, 1, 1]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    assert_eq!(o.acquire, 1);
    e.supply_proposal(e.proposal_tag().unwrap(), b"chosen", Status::Valid, &mut o)
        .unwrap();
    assert_eq!(e.d().step, Step::Decided);
    assert_eq!(o.decisions.len(), 1);
    audit_published_proposal("fresh", &e, &o);
    let before = o.sent.len();
    e.elapse(10, &mut o).unwrap();
    assert_eq!(o.sent.len(), before + 1);
    assert_eq!(o.sent.last().unwrap().3, Message::Dec);
}
#[test]
fn any_round_dec_pending_exact_header_and_local_event() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 1, 4, 100);
    let h = header(&c, 12, Some(3), b"pending");
    let vs = (0..3)
        .map(|s| vote(&c, s, 12, VoteKind::Precommit, Some(h.content.id)))
        .collect::<Vec<_>>();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 12,
            id: h.content.id,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal {
                header: &h,
                body: b"pending",
            }),
            groups: &groups,
        },
        None,
        &mut o,
    )
    .unwrap();
    assert_eq!(e.d().step, Step::PreRound);
    assert!(o.sent.is_empty());
    let p = e.d().pending.unwrap();
    assert_eq!(*e.proposal(p.proposal).header, h);
    e.validity(e.body_tag(p.proposal), Status::Valid, &mut o)
        .unwrap();
    assert_eq!(o.decisions, vec![h]);
}
#[test]
fn preround_raw_zero_decides_without_signing() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 100);
    let h = header(&c, 0, None, b"zero");
    let vs = (0..3)
        .map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(h.content.id)))
        .collect::<Vec<_>>();
    let groups = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Precommit,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &h,
                body: b"zero",
            }),
            &groups,
        ),
        Some(Status::Valid),
        &mut o,
    )
    .unwrap();
    assert_eq!(e.d().step, Step::Decided);
    assert!(o.sent.is_empty());
    assert!(e.d().intents.iter().all(Option::is_none));
}
#[test]
fn malformed_group_does_not_poison_outer() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let v = vote(&c, 1, 0, VoteKind::Prevote, None);
    let bad = [v.clone(), v.clone()];
    let g = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&bad),
    }];
    e.receive(ordinary(Some(&v), None, &g), None, &mut o)
        .unwrap();
    assert_eq!(e.pv[1], Some(v));
}
#[test]
fn propose_quorum_fallback_and_ordinary_resend() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 0);
    let vs = (0..3)
        .map(|s| vote(&c, s, 0, VoteKind::Prevote, None))
        .collect::<Vec<_>>();
    let g = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(ordinary(None, None, &g), None, &mut o)
        .unwrap();
    assert!(e.d().timers[1].active);
    e.elapse(5, &mut o).unwrap();
    assert_eq!(e.d().step, Step::Precommit);
    assert!(e.own_current(VoteKind::Prevote).is_some());
}
#[test]
fn sticky_expired_pc_requires_actual_evidence_after_recovery() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let vs = (1..4)
        .map(|s| vote(&c, s, 0, VoteKind::Precommit, None))
        .collect::<Vec<_>>();
    let g = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Precommit,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(ordinary(None, None, &g), None, &mut o)
        .unwrap();
    let mut st = e.into_storage();
    st.descriptor.as_mut().unwrap().timers[3].remaining = 0;
    let mut e = Engine::recover(st, keys()[0].clone(), &mut o).unwrap();
    assert_eq!(e.d().round, 0);
    assert_eq!(e.d().timers[3].remaining, 0);
    e.receive(ordinary(None, None, &g), None, &mut o)
        .unwrap();
    assert_eq!(e.d().round, 1);
    assert_eq!(
        e.group(e.d().entry.unwrap()).kind,
        CertKind::Timeout { round: 0 }
    );
}
#[test]
fn config_rotation_retires_authority_and_preserves_grid() {
    fn witness(stage: &str, e: &Engine<MemoryStore>) {
        let Ok(mode) = std::env::var("ROUND_AUDIT") else {
            return;
        };
        assert_eq!(network_trace::rounds::enabled(), mode == "on");
        let weights = e
            .c()
            .members()
            .iter()
            .map(|m| m.weight.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let seat = e.local_index().map_or_else(|| "-".into(), |i| i.to_string());
        println!(
            "ROUND_HEIGHT_AUDIT {stage} {} {seat} {weights} {} {}",
            e.d().height,
            hex::encode(e.c().hash()),
            hex::encode(e.d().config)
        );
    }
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    witness("first", &e);
    e.elapse(3, &mut o).unwrap();
    let mut roster = c.members().to_vec();
    roster.remove(0);
    let next = Config::new([99; 32], roster, 512, 10, c.timeouts()).unwrap();
    assert!(e.init(&next, BftHeight64(5), 0, &mut o).unwrap());
    assert_eq!(e.local_index(), None);
    assert_eq!(e.d().grid_remaining, 7);
    witness("next", &e);
    let before = o.sent.len();
    e.elapse(30, &mut o).unwrap();
    assert_eq!(o.sent.len(), before);
    assert!(!e.init(&c, BftHeight64(5), 0, &mut o).unwrap());
    let e = Engine::recover(e.into_storage(), keys()[0].clone(), &mut o).unwrap();
    assert_eq!(e.local_index(), None);
    assert_eq!(e.c().hash(), next.hash());
    witness("restored", &e);
}

#[test]
fn crash_cut_every_proposal_lock_and_decision_write() {
    let c = config([7, 1, 1, 1]);
    let (base, _) = engine(&c, 0, 4, 0);
    let base = base.into_storage();
    for cut in 0..45 {
        let mut o = Out::default();
        let mut e = Engine::recover(base.clone(), keys()[0].clone(), &mut o).unwrap();
        o.sent.clear();
        e.store.fail_at = Some(e.store.writes + cut);
        let result = e.supply_proposal(e.proposal_tag().unwrap(), b"first", Status::Valid, &mut o);
        if result.is_err() {
            assert!(!e.is_active());
            let sent = o.sent.len();
            assert_eq!(e.elapse(1, &mut o), Err(Error::Inactive));
            assert_eq!(sent, o.sent.len());
        }
        let committed = e.d().proposal_intent.map(|i| i.content.id);
        // Every signed output is licensed by the still-persisted exact intent.
        for (_, vote, header, _) in &o.sent {
            if let Some(v) = vote {
                assert_eq!(e.d().intents[v.content.kind.index()], Some(v.content));
            }
            if let Some(h) = header {
                assert_eq!(e.d().proposal_intent.unwrap().content, h.content);
            }
        }
        let mut store = e.into_storage();
        store.clear_fault();
        let mut e = Engine::recover(store, keys()[0].clone(), &mut o).unwrap();
        if let Some(tag) = e.proposal_tag() {
            e.supply_proposal(tag, b"second", Status::Valid, &mut o)
                .unwrap();
        }
        assert_eq!(e.d().step, Step::Decided, "cut={cut}");
        assert_eq!(
            e.proposal(e.d().pending.unwrap().proposal)
                .header
                .content
                .id,
            committed.unwrap_or(body_id(b"second")),
            "cut={cut}"
        );
    }
}
#[test]
fn crash_cut_height_entry_never_loses_enter_intent() {
    let c = config([1; 4]);
    let (base, _) = engine(&c, 0, 4, 1);
    let base = base.into_storage();
    for cut in 0..12 {
        let mut o = Out::default();
        let mut e = Engine::recover(base.clone(), keys()[0].clone(), &mut o).unwrap();
        e.store.fail_at = Some(e.store.writes + cut);
        let _ = e.elapse(1, &mut o);
        let mut s = e.into_storage();
        s.clear_fault();
        let mut e = Engine::recover(s, keys()[0].clone(), &mut o).unwrap();
        if e.d().step == Step::PreRound {
            e.elapse(1, &mut o).unwrap();
        }
        assert!(e.own_current(VoteKind::Enter).is_some(), "cut={cut}");
    }
}
#[test]
fn crash_cut_roster_staging_keeps_old_or_new_whole_authority() {
    let c = config([7, 1, 1, 1]);
    let (mut base, mut out) = engine(&c, 0, 4, 0);
    base.supply_proposal(
        base.proposal_tag().unwrap(),
        b"old",
        Status::Valid,
        &mut out,
    )
    .unwrap();
    let base = base.into_storage();
    let next = config([1, 7, 1, 1]);
    for cut in 0..15 {
        let mut o = Out::default();
        let mut e = Engine::recover(base.clone(), keys()[0].clone(), &mut o).unwrap();
        e.store.fail_at = Some(e.store.writes + cut);
        let _ = e.init(&next, BftHeight64(5), 5, &mut o);
        let mut s = e.into_storage();
        s.clear_fault();
        let e = Engine::recover(s, keys()[0].clone(), &mut o).unwrap();
        match e.d().height.0 {
            4 => {
                assert_eq!(e.c().hash(), c.hash());
                assert_eq!(e.d().step, Step::Decided);
                assert_eq!(e.proposal(e.d().pending.unwrap().proposal).body, b"old");
            }
            5 => {
                assert_eq!(e.c().hash(), next.hash());
                assert!(e.d().pending.is_none());
                assert!(e.own_current(VoteKind::Precommit).is_none());
            }
            _ => panic!("mixed authority"),
        }
    }
}
#[test]
fn corrupted_published_intent_fails_closed_without_output() {
    let c = config([1; 4]);
    let (e, _) = engine(&c, 0, 4, 0);
    let mut store = e.into_storage();
    store.descriptor.as_mut().unwrap().intents[0]
        .as_mut()
        .unwrap()
        .signer = 1;
    let mut out = Out::default();
    assert!(matches!(
        Engine::recover(store, keys()[0].clone(), &mut out),
        Err(Error::Corrupt)
    ));
    assert!(out.sent.is_empty());
    assert!(out.decisions.is_empty());
}
#[test]
fn same_id_different_header_pending_never_aliases() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 100);
    let first = header(&c, 0, None, b"same");
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &first,
                body: b"same",
            }),
            &[],
        ),
        None,
        &mut o,
    )
    .unwrap();
    let second = header(&c, 8, Some(0), b"same");
    let vs = (0..3)
        .map(|s| vote(&c, s, 8, VoteKind::Precommit, Some(second.content.id)))
        .collect::<Vec<_>>();
    let g = [Group {
        kind: CertKind::Decision {
            round: 8,
            id: second.content.id,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal {
                header: &second,
                body: b"same",
            }),
            groups: &g,
        },
        None,
        &mut o,
    )
    .unwrap();
    let d = e.d();
    assert_ne!(d.slot.unwrap().index, d.pending.unwrap().proposal.index);
    assert_eq!(e.proposal(d.pending.unwrap().proposal).header, &second);
}
fn audit_late_approval(e: &Engine<MemoryStore>, approved: bool, boundary: &str) {
    let d = e.d();
    let value = |id: Option<Id>| id.map_or_else(|| "-".into(), hex::encode);
    let round = |r: Option<u64>| r.map_or_else(|| "-".into(), |r| r.to_string());
    let proposal = |slot: SlotRef| {
        let actual = e.proposal(slot);
        let header = actual.header.content;
        assert_eq!(slot.header, actual.header.identity(e.c()));
        format!(
            "{}:{}:{}:{}:{}:{}:{:?}",
            header.height,
            header.round,
            header.signer,
            round(header.valid_round),
            hex::encode(header.id),
            hex::encode(body_id(actual.body)),
            d.statuses[slot.index],
        )
    };
    let valid = d.vc.map_or_else(
        || "-".into(),
        |vc| {
            let CertKind::Polka { round, id } = e.group(vc.certificate).kind else {
                panic!("retained valid proposal must have a polka");
            };
            format!("{}/V:{round}:{}", proposal(vc.proposal), hex::encode(id))
        },
    );
    let pc = e.own_current(VoteKind::Precommit).unwrap().content;
    assert_eq!(d.intents[2], Some(pc));
    assert_eq!(pc.id, None);
    let case = if approved { "approval" } else { "veto" };
    println!(
        "CHOICE_CHANGE {case} {boundary} {} {} {} {:?} {} {}:{} {} {valid} {}:{}:C:{}:-",
        d.height,
        d.round,
        e.local_index().unwrap(),
        d.step,
        proposal(d.slot.unwrap()),
        round(d.locked_round),
        value(d.locked_id),
        round(d.valid_round),
        pc.height,
        pc.round,
        pc.signer,
    );
}

/// Host eligibility is rechecked for each block vote. A later yes can
/// authorize adoption after a nil precommit. A decision never needs a yes.
#[test]
fn host_veto_and_late_approval_have_distinct_effects() {
    #[derive(Default)]
    struct Policy {
        yes: bool,
        decisions: Vec<Id>,
    }
    impl Sink for Policy {
        fn send(&mut self, _: Target, _: Frame<'_>) {}
        fn votes_for(&mut self, _: Proposal<'_>) -> bool {
            self.yes
        }
        fn decided(&mut self, _: BftHeight64, p: Proposal<'_>, _: Group<'_>) {
            self.decisions.push(p.header.content.id);
        }
    }
    let c = config([1; 4]);
    let body = b"proposal";
    let h = header(&c, 0, None, body);
    let id = h.content.id;
    let audit = std::env::var("CHOICE_CHANGE_AUDIT").ok();
    if let Some(mode) = &audit {
        assert_eq!(network_trace::choice::enabled(), mode == "on");
    }
    for approve_late in [false, true] {
        let (mut e, _) = engine(&c, 1, 4, 0);
        let mut policy = Policy::default();
        let p = Proposal { header: &h, body };
        e.receive(ordinary(None, Some(p), &[]), Some(Status::Valid), &mut policy)
            .unwrap();
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.elapse(c.timeouts.propose, &mut policy).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
        let others = |kind, value| [0, 2, 3].map(|i| vote(&c, i, 0, kind, value));
        let prevotes = others(VoteKind::Prevote, Some(id));
        let polka = [Group {
            kind: CertKind::Polka { round: 0, id },
            votes: Votes::Dense(&prevotes),
        }];
        e.receive(ordinary(None, None, &polka), None, &mut policy).unwrap();
        assert!(e.own_current(VoteKind::Precommit).is_none());
        e.elapse(c.timeouts.prevote, &mut policy).unwrap();
        assert_eq!(e.own_current(VoteKind::Precommit).unwrap().content.id, None);
        assert!(e.d().vc.is_none());

        if audit.is_some() {
            audit_late_approval(&e, approve_late, "before");
        }
        policy.yes = approve_late;
        e.elapse(1, &mut policy).unwrap();
        assert_eq!(e.d().valid_round, approve_late.then_some(0));
        assert!(e.d().locked_id.is_none());
        if audit.is_some() {
            audit_late_approval(&e, approve_late, "after");
            // Close the audit at this pass. The ordinary test continues
            // through the subsequent decision or next-round proposal.
            continue;
        }
        let pcs = others(VoteKind::Precommit, (!approve_late).then_some(id));
        let row = [Group {
            kind: CertKind::Row { round: 0, kind: VoteKind::Precommit },
            votes: Votes::Dense(&pcs),
        }];
        e.receive(ordinary(None, None, &row), None, &mut policy).unwrap();
        if approve_late {
            e.elapse(c.timeouts.precommit, &mut policy).unwrap();
            let proposed = e.d().proposal_intent.unwrap().content;
            assert_eq!((proposed.id, proposed.valid_round), (id, Some(0)));
        } else {
            assert_eq!(policy.decisions, vec![id]);
        }
    }
}

/// Exercise the local lock comparison even on combinations of certificates
/// that cannot coexist under the honest-quorum assumption.
#[test]
fn reproposal_checks_prior_round_against_the_lock() {
    let c = config([1; 4]);
    for (body, prior, certified, status, expected) in [
        (b"A", 0, true, Status::Valid, false),
        (b"A", 1, true, Status::Valid, true),
        (b"A", 2, true, Status::Valid, true),
        (b"B", 0, true, Status::Valid, true),
        (b"A", 2, false, Status::Valid, false),
        (b"A", 2, false, Status::Invalid, false),
    ] {
        let (mut e, mut out) = engine(&c, 0, 4, 0);
        let polka = |r, id| [1, 2, 3].map(|i| vote(&c, i, r, VoteKind::Prevote, Some(id)));
        let b = header(&c, 1, None, b"B");
        let id = b.content.id;
        let votes = polka(1, id);
        let group = [Group {
            kind: CertKind::Polka { round: 1, id },
            votes: Votes::Dense(&votes),
        }];
        let proposal = Proposal { header: &b, body: b"B" };
        e.receive(ordinary(None, Some(proposal), &group), Some(Status::Valid), &mut out)
            .unwrap();
        assert_eq!((e.d().locked_id, e.d().locked_round), (Some(id), Some(1)));

        let entries = [1, 2].map(|i| vote(&c, i, 3, VoteKind::Enter, None));
        let jump = [Group {
            kind: CertKind::Jump { round: 3 },
            votes: Votes::Dense(&entries),
        }];
        e.receive(ordinary(None, None, &jump), None, &mut out).unwrap();
        let h = header(&c, 3, Some(prior), body);
        let proof = polka(prior, h.content.id);
        let groups = [Group {
            kind: CertKind::Polka { round: prior, id: h.content.id },
            votes: Votes::Dense(&proof),
        }];
        let p = Proposal { header: &h, body };
        e.receive(
            ordinary(None, Some(p), if certified { &groups } else { &[] }),
            Some(status),
            &mut out,
        )
        .unwrap();
        if !certified && status == Status::Valid {
            assert_eq!(e.d().step, Step::Propose);
            assert!(e.own_current(VoteKind::Prevote).is_none());
            e.elapse(c.timeouts.at(0, 3).unwrap(), &mut out).unwrap();
        }
        let pv = e.own_current(VoteKind::Prevote).unwrap();
        assert_eq!(pv.content.id, expected.then_some(h.content.id));
        assert_eq!((e.d().locked_id, e.d().locked_round), (Some(id), Some(1)));
    }
}

#[test]
fn reproposal_proof_groups_and_actual_justification() {
    // Two verified groups can share a frame only if their allocated rows
    // fit its n+1 bound. These two-seat quorums have weight seven of ten.
    let c = config([1, 6, 2, 1]);
    let (mut e, mut out) = engine(&c, 0, 4, 0);
    let audit = std::env::var("CHOICE_PROOF_AUDIT").ok();
    if let Some(mode) = &audit {
        assert_eq!(network_trace::choice::enabled(), mode == "on");
    }
    let enters = [1, 3].map(|seat| vote(&c, seat, 2, VoteKind::Enter, None));
    let jump = [Group {
        kind: CertKind::Jump { round: 2 },
        votes: Votes::Dense(&enters),
    }];
    e.receive(ordinary(None, None, &jump), None, &mut out)
        .unwrap();
    assert_eq!((e.d().round, e.d().step), (2, Step::Propose));

    let h = header(&c, 2, Some(0), b"body");
    let stale = header(&c, 1, Some(0), b"body");
    let other = body_id(b"unrelated");
    let polka = |id| [1, 3].map(|seat| vote(&c, seat, 0, VoteKind::Prevote, Some(id)));
    let matching = polka(h.content.id);
    let unrelated = polka(other);
    let group = |id, votes| Group {
        kind: CertKind::Polka { round: 0, id },
        votes: Votes::Dense(votes),
    };
    let unrelated_only = [group(other, &unrelated)];
    let short = [group(h.content.id, &matching[..1])];
    let both = [group(other, &unrelated), group(h.content.id, &matching)];
    let matching_only = [group(h.content.id, &matching)];

    for (stage, proposed, groups, observed, justified) in [
        ("unrelated", &h, unrelated_only.as_slice(), &[0][..], false),
        ("below_quorum", &h, short.as_slice(), &[][..], false),
        ("matching", &h, both.as_slice(), &[0, 1][..], true),
        ("repeat", &h, matching_only.as_slice(), &[0][..], true),
        (
            "wrong_round",
            &stale,
            matching_only.as_slice(),
            &[][..],
            true,
        ),
    ] {
        if audit.is_some() {
            let prior = proposed.content.valid_round.unwrap();
            for &index in observed {
                let group = groups[index];
                let CertKind::Polka { round, id } = group.kind else {
                    panic!("fixture uses prior-round prevote groups");
                };
                let ballots = group
                    .votes
                    .iter()
                    .map(|vote| {
                        let v = vote.content;
                        assert_eq!(v.kind, VoteKind::Prevote);
                        format!(
                            "{}:{}:V:{}:{}",
                            v.height,
                            v.round,
                            v.signer,
                            hex::encode(v.id.unwrap())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                println!(
                    "CHOICE_PROOF_INPUT {stage} Proof {} {} {} {:?} {}:{}:{}:{prior}:{} V:{round}:{}/{ballots} 1,6,2,1 {ballots} true",
                    e.d().height,
                    e.d().round,
                    e.local_index().unwrap(),
                    e.d().step,
                    proposed.content.height,
                    proposed.content.round,
                    proposed.content.signer,
                    hex::encode(proposed.content.id),
                    hex::encode(id),
                );
            }
        }
        let proposal = Proposal {
            header: proposed,
            body: b"body",
        };
        e.receive(
            ordinary(None, Some(proposal), groups),
            Some(Status::Valid),
            &mut out,
        )
        .unwrap();
        let slot = e.d().slot.unwrap();
        let installed = e.proposal(slot);
        assert_eq!(installed.header, &h);
        assert_eq!(installed.body, b"body");
        assert_eq!(e.d().justified, justified);
        let choice = e.own_current(VoteKind::Prevote).map(|v| v.content.id);
        assert_eq!(choice, justified.then_some(Some(h.content.id)));
        if audit.is_some() {
            let own = choice.flatten().map_or_else(|| "-".into(), hex::encode);
            println!(
                "CHOICE_PROOF_OUTCOME {stage} {} {} {}",
                e.d().justified,
                hex::encode(body_id(installed.body)),
                own,
            );
        }
    }
}

#[test]
fn prior_round_proof_distinguishes_locally_refused_votes() {
    use zcash_primitives::bft::scheme::Scheme;
    let key = |seat: u8| HotKeys::derived([40 + seat; 32], Scheme::Ed25519, [50 + seat; 32], 0);
    let keys = [0, 1, 2, 3].map(key);
    let c = Config::new(
        [17; 32],
        keys.iter()
            .zip([1, 6, 2, 1])
            .map(|(key, weight)| Member {
                identity: key.identity(),
                hot_key: key.public_key(0).unwrap(),
                key_version: 0,
                weight,
            })
            .collect(),
        1024,
        10,
        config([1; 4]).timeouts(),
    )
    .unwrap();
    let rotated = key(1);
    let new_key = rotated.public_key(1).unwrap();
    assert_eq!(rotated.follow_published(Some((1, &new_key))), Some(0));
    let height = BftHeight64(4);
    let body = b"rotation-proof";
    let id = c.body_id(body);
    let h = Header::try_sign(
        &c,
        &keys[2],
        ProposalContent {
            height,
            round: 2,
            valid_round: Some(0),
            id,
            signer: 2,
        },
    )
    .unwrap();
    let ballot = |signer, key: &HotKeys| {
        Vote::try_sign(
            &c,
            key,
            VoteContent {
                height,
                round: 0,
                kind: VoteKind::Prevote,
                id: Some(id),
                signer,
            },
        )
        .unwrap()
    };
    let loses = [ballot(1, &keys[1]), ballot(3, &keys[3])];
    let repairs = [ballot(1, &rotated), ballot(2, &keys[2])];
    let survives = [
        ballot(1, &keys[1]),
        ballot(2, &keys[2]),
        ballot(3, &keys[3]),
    ];
    assert!(loses[0].cosig.is_none() && repairs[0].cosig.is_some());
    let stages: [(&str, u8, &[(&[Vote], &[usize])], bool); 3] = [
        ("lost", 1, &[(&loses, &[1])], false),
        ("competing", 1, &[(&loses, &[1]), (&repairs, &[0, 1])], true),
        ("survives", 3, &[(&survives, &[0, 1])], true),
    ];
    let audit = std::env::var("CHOICE_REFUSAL_AUDIT").ok();
    if let Some(mode) = &audit {
        assert_eq!(network_trace::choice::enabled(), mode == "on");
    }
    for (stage, refused, declared, justified) in stages {
        let mine = key(0);
        let watch = mine.watch();
        let refused_key = &keys[usize::from(refused)];
        watch.set_published_hot_keys(
            height,
            [(
                refused_key.identity(),
                1,
                refused_key.public_key(1).unwrap(),
            )],
        );
        let mut e = Engine::boot(MemoryStore::default(), mine.clone(), c.clone()).unwrap();
        let mut out = Out::default();
        e.init(&c, height, 0, &mut out).unwrap();
        let enter = Vote::try_sign(
            &c,
            &keys[1],
            VoteContent {
                height,
                round: 2,
                kind: VoteKind::Enter,
                id: None,
                signer: 1,
            },
        )
        .unwrap()
        .with_verified_cosig(&c, watch);
        // This jump is unrelated to the prior-round group. Send it under
        // the current key when that member is the one with a rotation.
        let enter = if refused == 1 {
            Vote::try_sign(&c, &rotated, enter.content)
                .unwrap()
                .with_verified_cosig(&c, watch)
        } else {
            enter
        };
        e.receive(ordinary(Some(&enter), None, &[]), None, &mut out)
            .unwrap();
        assert_eq!((e.d().round, e.d().step), (2, Step::Propose));

        let verified: Vec<Vec<_>> = declared
            .iter()
            .map(|(votes, _)| {
                votes
                    .iter()
                    .map(|vote| vote.with_verified_cosig(&c, watch))
                    .collect()
            })
            .collect();
        let groups: Vec<_> = verified
            .iter()
            .map(|votes| Group {
                kind: CertKind::Polka { round: 0, id },
                votes: Votes::Dense(votes),
            })
            .collect();
        if audit.is_some() {
            let token = |v: &Vote| format!("{height}:0:V:{}:{}", v.content.signer, hex::encode(id));
            for (votes, (_, survivors)) in verified.iter().zip(declared) {
                assert!(votes.iter().all(|vote| vote.verify(&c)));
                let raw = votes.iter().map(token).collect::<Vec<_>>().join(",");
                let local = survivors
                    .iter()
                    .map(|&i| token(&votes[i]))
                    .collect::<Vec<_>>()
                    .join(",");
                let weight: u64 = survivors
                    .iter()
                    .map(|&i| c.members()[votes[i].content.signer as usize].weight)
                    .sum();
                println!(
                    "CHOICE_REFUSAL {stage} Proof {height} 2 0 Propose {height}:2:2:0:{value} V:0:{value}/{raw} 1,6,2,1 {local} {}",
                    3 * weight > 20,
                    value = hex::encode(id),
                );
            }
        }
        e.receive(
            ordinary(None, Some(Proposal { header: &h, body }), &groups),
            Some(Status::Valid),
            &mut out,
        )
        .unwrap();
        let proposal = e.proposal(e.d().slot.unwrap());
        assert_eq!((proposal.header, proposal.body), (&h, body.as_slice()));
        assert_eq!(watch.votes_refused(), 1);
        assert_eq!(e.d().justified, justified);
        if !justified {
            assert!(e.own_current(VoteKind::Prevote).is_none());
            e.elapse(c.timeouts().at(0, 2).unwrap(), &mut out).unwrap();
        }
        let vote = e.own_current(VoteKind::Prevote).unwrap();
        assert_eq!(vote.content.id, justified.then_some(id));
        if audit.is_some() {
            let chosen = vote.content.id.map_or_else(|| "-".into(), hex::encode);
            println!(
                "CHOICE_REFUSAL_OUTCOME {stage} {justified} {} {chosen}",
                watch.votes_refused()
            );
        }
    }
}

#[test]
fn form_b_waits_then_late_polka_updates_valid_without_second_precommit() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 0);
    let enter = vote(&c, 1, 2, VoteKind::Enter, None);
    let other = [vote(&c, 2, 2, VoteKind::Enter, None)];
    let jump = [Group {
        kind: CertKind::Jump { round: 2 },
        votes: Votes::Dense(&other),
    }]; // Package two valid votes using outer + ROW carrier instead.
    let _ = jump;
    let pv = [vote(&c, 2, 2, VoteKind::Prevote, None)];
    let g = [Group {
        kind: CertKind::Row {
            round: 2,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&pv),
    }];
    e.receive(
        ordinary(Some(&enter), None, &g),
        None,
        &mut o,
    )
    .unwrap();
    assert_eq!(e.d().round, 2);
    let h = header(&c, 2, Some(0), b"form-b");
    let vs = (0..3)
        .map(|s| vote(&c, s, 2, VoteKind::Prevote, Some(h.content.id)))
        .collect::<Vec<_>>();
    let g = [Group {
        kind: CertKind::Polka {
            round: 2,
            id: h.content.id,
        },
        votes: Votes::Dense(&vs),
    }];
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &h,
                body: b"form-b",
            }),
            &g,
        ),
        Some(Status::Valid),
        &mut o,
    )
    .unwrap();
    assert_eq!(e.d().step, Step::Propose);
    assert!(!e.d().justified);
    e.elapse(7, &mut o).unwrap();
    assert_eq!(e.d().valid_round, Some(2));
    assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
    assert_eq!(
        e.own_current(VoteKind::Precommit).unwrap().content.id,
        Some(h.content.id)
    );
}

#[test]
fn complete_group_repairs_conflict_but_never_own_row() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 0);
    let stale = vote(&c, 0, 0, VoteKind::Prevote, None);
    tally_probe::receive(
        &mut e,
        ordinary(Some(&stale), None, &[]),
        &[&stale],
        &mut o,
    );
    e.elapse(30, &mut o).unwrap();
    let own = e.own_current(VoteKind::Prevote).cloned().unwrap();
    let id = [9; 32];
    let votes = (0..4)
        .map(|s| vote(&c, s, 0, VoteKind::Prevote, Some(id)))
        .collect::<Vec<_>>();
    let groups = [Group {
        kind: CertKind::Polka { round: 0, id },
        votes: Votes::Dense(&votes),
    }];
    let admitted: Vec<_> = votes.iter().collect();
    tally_probe::receive(&mut e, ordinary(None, None, &groups), &admitted, &mut o);
    assert_eq!(e.pv[0].as_ref().unwrap().content.id, Some(id));
    assert_eq!(e.pv[3], Some(own.clone()));
    assert_eq!(e.own_current(VoteKind::Prevote), Some(&own));
}
#[test]
fn jump_deterministic_phase_then_nil_first_ties() {
    let c = config([1, 1, 1, 7]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let high = vote(&c, 3, 5, VoteKind::Prevote, Some([8; 32]));
    let low = vote(&c, 3, 5, VoteKind::Prevote, None);
    let groups = [
        Group {
            kind: CertKind::Row {
                round: 5,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(std::slice::from_ref(&high)),
        },
        Group {
            kind: CertKind::Row {
                round: 5,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(std::slice::from_ref(&low)),
        },
    ];
    e.receive(ordinary(None, None, &groups), None, &mut o)
        .unwrap();
    let entry = e.group(e.d().entry.unwrap());
    assert_eq!(entry.votes.len(), 1);
    assert_eq!(entry.votes.iter().next().unwrap(), &low);
    let high_phase = vote(&c, 3, 7, VoteKind::Precommit, Some([9; 32]));
    let low_phase = vote(&c, 3, 7, VoteKind::Prevote, None);
    let groups = [Group {
        kind: CertKind::Row {
            round: 7,
            kind: VoteKind::Precommit,
        },
        votes: Votes::Dense(std::slice::from_ref(&high_phase)),
    }];
    e.receive(
        ordinary(Some(&low_phase), None, &groups),
        None,
        &mut o,
    )
    .unwrap();
    assert_eq!(
        e.group(e.d().entry.unwrap()).votes.iter().next().unwrap(),
        &high_phase
    );
}
#[test]
fn stale_validity_event_cannot_resolve_reacquired_copy() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 100);
    let h = header(&c, 0, None, b"copy");
    let f = ordinary(
        None,
        Some(Proposal {
            header: &h,
            body: b"copy",
        }),
        &[],
    );
    e.receive(f, None, &mut o).unwrap();
    let old = e.body_tag(e.d().slot.unwrap());
    let mut d = e.d().clone();
    d.slot = None;
    e.commit(d).unwrap();
    e.receive(f, None, &mut o).unwrap();
    let new = e.body_tag(e.d().slot.unwrap());
    assert_ne!(old, new);
    assert_eq!(old.header, new.header);
    assert_ne!(old.generation, new.generation);
    // Project this exact-header, new-generation reacquisition onto the
    // executable candidate. Both boundaries must reject the old answer.
    use refinement_pilot::reference::spec as model;
    let mut candidate = model::State::new(0, None, None);
    let proposal = model::Proposal {
        header: 1,
        generation: old.generation,
        value: 1,
        prior: None,
        justified: false,
    };
    candidate
        .step(model::Input::Proposal(proposal, None), [1; 4], None, true)
        .unwrap();
    candidate
        .step(
            model::Input::Proposal(model::Proposal { generation: new.generation, ..proposal }, None),
            [1; 4],
            None,
            true,
        )
        .unwrap();
    assert_eq!(
        candidate.step(model::Input::Validity(1, old.generation, true), [1; 4], None, true),
        Err("validity for stale acquisition")
    );
    assert_eq!(e.validity(old, Status::Valid, &mut o), Err(Error::Stale));
    assert_eq!(
        e.d().statuses[e.d().slot.unwrap().index],
        Status::Invalid
    );
}
#[test]
fn exact_alias_fresh_valid_dec_resolves_retained_bottom() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 3, 4, 100);
    let h = header(&c, 0, None, b"alias");
    let p = Proposal {
        header: &h,
        body: b"alias",
    };
    e.receive(ordinary(None, Some(p), &[]), None, &mut o)
        .unwrap();
    let slot = e.d().slot.unwrap();
    let votes = (0..3)
        .map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(h.content.id)))
        .collect::<Vec<_>>();
    let groups = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&votes),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(p),
            groups: &groups,
        },
        Some(Status::Valid),
        &mut o,
    )
    .unwrap();
    assert_eq!(e.d().step, Step::Decided);
    assert_eq!(e.d().pending.unwrap().proposal, slot);
}
#[test]
fn oversized_sparse_rows_rejected_before_scan() {
    let c = config([1; 4]);
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let sparse: [Option<Vote>; 100] = std::array::from_fn(|_| None);
    let groups = [Group {
        kind: CertKind::Row {
            round: 0,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Rows(&sparse),
    }];
    assert_eq!(
        e.receive(ordinary(None, None, &groups), None, &mut o),
        Err(Error::Invalid)
    );
}
#[test]
fn round_time_arithmetic_exhaustion_fails_closed() {
    let c = config([1; 4]);
    let timeouts = Timeouts { inc_propose: u64::MAX, ..c.timeouts };
    let c = Config::new(c.domain, c.members.clone(), c.max_body, c.rho, timeouts).unwrap();
    assert_eq!(c.timeouts().at(0, u64::MAX), Err(Error::Exhausted));
    let (mut e, mut o) = engine(&c, 0, 4, 0);
    let future = [
        vote(&c, 1, u64::MAX, VoteKind::Prevote, None),
        vote(&c, 2, u64::MAX, VoteKind::Prevote, None),
    ];
    let groups = [Group {
        kind: CertKind::Row {
            round: u64::MAX,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&future),
    }];
    assert_eq!(
        e.receive(ordinary(None, None, &groups), None, &mut o),
        Err(Error::Exhausted)
    );
    assert!(!e.is_active());
}

// Original receive scans retained as a deliberately slow, independent oracle.
// In particular, a whole malformed group vanishes, while duplicate signers in
// DIFFERENT valid groups are legal and count once for each matching tuple.
fn slow_group_valid(e: &Engine<MemoryStore>, g: Group<'_>) -> bool {
    if g.votes.is_empty() || g.votes.len() > e.c().members.len() {
        return false;
    }
    let mut weight = 0;
    for (i, v) in g.votes.iter().enumerate() {
        let c = v.content;
        if c.height != e.d().height
            || !v.verify(e.c())
            || g.votes.iter().take(i).any(|v| v.content.signer == c.signer)
        {
            return false;
        }
        if !match g.kind {
            CertKind::Polka { round, id } => {
                c.kind == VoteKind::Prevote && c.round == round && c.id == Some(id)
            }
            CertKind::Decision { round, id } => {
                c.kind == VoteKind::Precommit && c.round == round && c.id == Some(id)
            }
            CertKind::Timeout { round } => c.kind == VoteKind::Precommit && c.round == round,
            CertKind::Jump { round } => c.round >= round,
            CertKind::Row { round, kind } => {
                kind != VoteKind::Enter && c.kind == kind && c.round == round
            }
        } {
            return false;
        }
        weight += e.c().members[c.signer as usize].weight;
    }
    match g.kind {
        CertKind::Polka { .. } | CertKind::Decision { .. } | CertKind::Timeout { .. } => {
            e.c().quorum(weight)
        }
        CertKind::Jump { .. } => e.c().witness(weight),
        CertKind::Row { .. } => true,
    }
}
fn slow_accepted<'a>(e: &Engine<MemoryStore>, f: Frame<'a>, position: usize) -> Option<&'a Vote> {
    if let Some(v) = f.outer {
        if position == 0 {
            return (v.content.height == e.d().height && v.verify(e.c())).then_some(v);
        }
    }
    let mut i = usize::from(f.outer.is_some());
    for g in f.groups {
        let valid = slow_group_valid(e, *g);
        for v in g.votes.iter() {
            if position == i {
                return valid.then_some(v);
            }
            i += 1;
        }
    }
    None
}
fn slow_weight(e: &Engine<MemoryStore>, accepted: &[Option<Vote>], c: VoteContent) -> u64 {
    (0..e.c().members.len())
        .filter(|s| {
            accepted.iter().flatten().any(|v| {
                let x = v.content;
                x.signer as usize == *s && (x.round, x.kind, x.id) == (c.round, c.kind, c.id)
            })
        })
        .map(|s| e.c().members[s].weight)
        .sum()
}
#[test]
fn indexed_receive_matches_slow_scans_and_row_order() {
    let c = config([4, 2, 1, 3]);
    let mut seed = 0x28_u64;
    for case in 0..128 {
        let (mut e, mut out) = engine(&c, 3, 4, 100);
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed >> 32
        };
        // Every frame is admitted: <=5 occupied positions and <=4 physical
        // rows per group. Physical row order intentionally differs from signer.
        let mut votes = (0..5)
            .map(|_| {
                let signer = next() as usize % 4;
                let round = next() % 3;
                let kind =
                    [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit][next() as usize % 3];
                let id = if kind == VoteKind::Enter || next() % 2 == 0 {
                    None
                } else {
                    Some([next() as u8 % 3; 32])
                };
                vote(&c, signer, round, kind, id)
            })
            .collect::<Vec<_>>();
        // Deliberate legal across-group duplicates, illegal within-group
        // duplicates, malformed signatures/heights, and valid matching rows.
        if case % 3 == 0 {
            votes[1] = votes[0].clone();
        }
        if case % 4 == 0 {
            votes[2] = votes[1].clone();
        }
        if case % 7 == 0 {
            votes[3].signature[0] ^= 1;
        }
        if case % 11 == 0 {
            votes[4].content.height.0 += 1;
        }
        let sparse = [Some(votes[3].clone()), None, None, Some(votes[4].clone())];
        let row_kind = |v: Vote| CertKind::Row {
            round: v.content.round,
            kind: v.content.kind,
        };
        let groups = [
            Group {
                kind: row_kind(votes[1].clone()),
                votes: Votes::Dense(&votes[1..3]),
            },
            Group {
                kind: if case % 2 == 0 {
                    CertKind::Jump { round: 0 }
                } else {
                    row_kind(votes[3].clone())
                },
                votes: Votes::Rows(&sparse),
            },
        ];
        let f = ordinary(Some(&votes[0]), None, &groups);
        let accepted = (0..5)
            .map(|i| slow_accepted(&e, f, i).cloned())
            .collect::<Vec<_>>();
        e.index_frame(f);
        assert_eq!(e.rx_positions.len(), 5);
        for (position, expected) in accepted.iter().enumerate() {
            assert_eq!(
                e.accepted_vote(f, position).cloned(),
                *expected,
                "case={case} pos={position}"
            );
            if let Some(v) = expected {
                assert_eq!(
                    e.rx_weight(f, position),
                    slow_weight(&e, &accepted, v.content),
                    "case={case} pos={position}"
                );
            }
        }
        assert!(e.accepted_vote(f, 5).is_none());
        // Retained rows take precedence over the FIRST matching RX PC, even
        // when different valid groups contain conflicting ids for one signer.
        e.pc[0] = Some(vote(&c, 0, 0, VoteKind::Precommit, Some([8; 32])));
        e.index_timeout(f);
        for signer in 0..4 {
            let expected = e.pc[signer].clone().or_else(|| {
                accepted
                    .iter()
                    .flatten()
                    .find(|v| {
                        v.content.signer as usize == signer
                            && v.content.round == 0
                            && v.content.kind == VoteKind::Precommit
                    })
                    .cloned()
            });
            assert_eq!(
                e.timeout_vote(f, signer),
                expected,
                "case={case} signer={signer}"
            );
        }
        // Compare the entire repair pass, including its sequential overwrites,
        // against the old algorithm; pre-round prevents subsequent signing.
        for signer in 0..4 {
            e.pv[signer] = Some(vote(&c, signer, 0, VoteKind::Prevote, Some([9; 32])));
            e.pc[signer] = Some(vote(&c, signer, 0, VoteKind::Precommit, Some([9; 32])));
        }
        let mut pv = e.pv.clone();
        let mut pc = e.pc.clone();
        for v in accepted
            .iter()
            .flatten()
            .filter(|v| v.content.round == 0 && v.content.kind != VoteKind::Enter)
        {
            let row = if v.content.kind == VoteKind::Prevote {
                &mut pv
            } else {
                &mut pc
            };
            let signer = v.content.signer as usize;
            if row[signer].as_ref().is_none_or(|old| old.content == v.content)
                || c.quorum(slow_weight(&e, &accepted, v.content))
            {
                row[signer] = Some(v.clone());
            }
        }
        e.receive(f, None, &mut out).unwrap();
        assert_eq!(e.pv, pv, "case={case}");
        assert_eq!(e.pc, pc, "case={case}");
        assert!(e.rx_positions.is_empty());
        assert!(e.rx_weights.is_empty());
        assert!(e.selected.iter().all(Option::is_none));
    }
}
#[test]
fn rx_quorum_deduplicates_across_groups_and_excludes_whole_malformed_group() {
    let c = config([4, 2, 1, 3]);
    let (mut e, mut out) = engine(&c, 3, 4, 100);
    let id = Some([7; 32]);
    let old = vote(&c, 1, 0, VoteKind::Prevote, None);
    e.pv[1] = Some(old.clone());
    let outer = vote(&c, 0, 0, VoteKind::Prevote, id);
    let repeated = [outer.clone(), vote(&c, 1, 0, VoteKind::Prevote, id)];
    let malformed = [
        vote(&c, 2, 0, VoteKind::Prevote, id),
        vote(&c, 3, 1, VoteKind::Prevote, id),
    ];
    let groups = [
        Group {
            kind: CertKind::Row {
                round: 0,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(&repeated),
        },
        Group {
            kind: CertKind::Row {
                round: 0,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(&malformed),
        },
    ];
    tally_probe::receive(
        &mut e,
        ordinary(Some(&outer), None, &groups),
        &[&outer, &repeated[0], &repeated[1]],
        &mut out,
    );
    // Only weights 4+2 count, not repeated 4 and not the otherwise-valid vote
    // of signer 2 in the malformed group: six is not a quorum of ten.
    assert_eq!(e.pv[1], Some(old.clone()));
    assert!(e.pv[2].is_none());
    let extra = [None, None, Some(malformed[0].clone()), None];
    let groups = [
        groups[0],
        Group {
            kind: groups[1].kind,
            votes: Votes::Rows(&extra),
        },
    ];
    tally_probe::receive(
        &mut e,
        ordinary(Some(&outer), None, &groups),
        &[&outer, &repeated[0], &repeated[1], extra[2].as_ref().unwrap()],
        &mut out,
    );
    assert_eq!(e.pv[1], Some(repeated[1].clone())); // 4+2+1 is a strict quorum.
    // A later frame must not inherit that cached seven-weight tuple.
    e.pv[1] = Some(old.clone());
    tally_probe::receive(
        &mut e,
        ordinary(Some(&repeated[1]), None, &[]),
        &[&repeated[1]],
        &mut out,
    );
    assert_eq!(e.pv[1], Some(old));
}
#[test]
fn same_frame_jump_preserves_sparse_positions_and_sequential_conflict_choices() {
    let c = config([1, 1, 1, 7]);
    let (mut e, mut out) = engine(&c, 0, 4, 0);
    let first = vote(&c, 3, 5, VoteKind::Prevote, Some([8; 32]));
    let second = vote(&c, 3, 5, VoteKind::Prevote, Some([9; 32]));
    let last = vote(&c, 3, 5, VoteKind::Prevote, None);
    let pc = vote(&c, 3, 5, VoteKind::Precommit, Some([6; 32]));
    let sparse = [None, None, Some(second), None];
    let groups = [
        Group {
            kind: CertKind::Row {
                round: 5,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Rows(&sparse),
        },
        Group {
            kind: CertKind::Row {
                round: 5,
                kind: VoteKind::Precommit,
            },
            votes: Votes::Dense(std::slice::from_ref(&pc)),
        },
        Group {
            kind: CertKind::Row {
                round: 5,
                kind: VoteKind::Prevote,
            },
            votes: Votes::Dense(std::slice::from_ref(&last)),
        },
    ];
    tally_probe::receive(
        &mut e,
        ordinary(Some(&first), None, &groups),
        &[&first, sparse[2].as_ref().unwrap(), &pc, &last],
        &mut out,
    );
    assert_eq!(e.d().round, 5);
    // Jump picks greatest kind, independent of row repair's later frame order.
    assert_eq!(
        e.group(e.d().entry.unwrap())
            .votes
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        vec![pc.clone()]
    );
    assert_eq!(e.pv[3], Some(last));
    assert_eq!(e.pc[3], Some(pc));
    assert!(e.rx_positions.is_empty());
    assert!(e.rx_weights.is_empty());
}
#[test]
fn indexed_jump_matches_original_max_cut_and_ties() {
    let c = config([2, 3, 1, 4]);
    let mut seed = 0x412_u64;
    for case in 0..64 {
        let (mut e, mut out) = engine(&c, 0, 4, 0);
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed >> 32
        };
        let mut votes = (0..5)
            .map(|_| {
                let signer = next() as usize % 4;
                let round = 1 + next() % 8;
                let kind =
                    [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit][next() as usize % 3];
                let id = if kind == VoteKind::Enter || next() % 2 == 0 {
                    None
                } else {
                    Some([next() as u8 % 3; 32])
                };
                vote(&c, signer, round, kind, id)
            })
            .collect::<Vec<_>>();
        if case % 3 == 0 {
            votes[2] = votes[0].clone();
        }
        if case % 7 == 0 {
            votes[3].signature[0] ^= 1;
        }
        let sparse = [None, Some(votes[1].clone()), None, None];
        let groups = (1..5)
            .map(|i| Group {
                kind: if votes[i].content.kind == VoteKind::Enter {
                    CertKind::Jump { round: 0 }
                } else {
                    CertKind::Row {
                        round: votes[i].content.round,
                        kind: votes[i].content.kind,
                    }
                },
                votes: if i == 1 {
                    Votes::Rows(&sparse)
                } else {
                    Votes::Dense(&votes[i..i + 1])
                },
            })
            .collect::<Vec<_>>();
        let f = ordinary(Some(&votes[0]), None, &groups);
        let accepted = (0..5)
            .filter_map(|i| slow_accepted(&e, f, i).cloned())
            .collect::<Vec<_>>();
        let mut selected: [Option<Vote>; 4] = std::array::from_fn(|_| None);
        for v in accepted {
            let x = v.content;
            let signer = x.signer as usize;
            if signer == e.me || x.round <= e.d().round {
                continue;
            }
            if selected[signer].as_ref().is_none_or(|v| {
                let old = v.content;
                (x.round, x.kind) > (old.round, old.kind)
                    || ((x.round, x.kind) == (old.round, old.kind) && x.id < old.id)
            }) {
                selected[signer] = Some(v);
            }
        }
        let target = selected
            .iter()
            .flatten()
            .map(|v| v.content.round)
            .filter(|round| {
                let weight = selected
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.as_ref().is_some_and(|v| v.content.round >= *round))
                    .map(|(s, _)| c.members[s].weight)
                    .sum();
                c.witness(weight)
            })
            .max();
        e.receive(f, None, &mut out).unwrap();
        assert_eq!(e.d().round, target.unwrap_or(0), "case={case}");
        if let Some(round) = target {
            let expected = selected
                .into_iter()
                .flatten()
                .filter(|v| v.content.round >= round)
                .collect::<Vec<_>>();
            let entry = e.group(e.d().entry.unwrap());
            assert_eq!(entry.kind, CertKind::Jump { round });
            assert_eq!(
                entry.votes.iter().cloned().collect::<Vec<_>>(),
                expected,
                "case={case}"
            );
        } else {
            assert!(e.d().entry.is_none());
        }
    }
}
#[test]
fn timeout_index_keeps_first_matching_vote_and_rx_scratch_is_not_evidence() {
    let c = config([1; 4]);
    let (mut e, mut out) = engine(&c, 0, 4, 100);
    let first = vote(&c, 1, 0, VoteKind::Precommit, Some([1; 32]));
    let second = vote(&c, 1, 0, VoteKind::Precommit, None);
    let future = vote(&c, 2, 1, VoteKind::Precommit, None);
    let sparse = [None, None, Some(second.clone()), None];
    let groups = [
        Group {
            kind: CertKind::Row {
                round: 0,
                kind: VoteKind::Precommit,
            },
            votes: Votes::Rows(&sparse),
        },
        Group {
            kind: CertKind::Row {
                round: 1,
                kind: VoteKind::Precommit,
            },
            votes: Votes::Dense(std::slice::from_ref(&future)),
        },
    ];
    let f = ordinary(Some(&first), None, &groups);
    e.index_frame(f);
    e.index_timeout(f);
    assert_eq!(e.timeout_vote(f, 1), Some(first.clone()));
    assert_eq!(e.timeout_vote(f, 2), None);
    e.pc[1] = Some(second.clone());
    assert_eq!(e.timeout_vote(f, 1), Some(second));
    let oversized: [Option<Vote>; 5] = std::array::from_fn(|_| None);
    let bad = [Group {
        kind: groups[0].kind,
        votes: Votes::Rows(&oversized),
    }];
    assert_eq!(
        e.receive(ordinary(None, None, &bad), None, &mut out),
        Err(Error::Invalid)
    );
    assert!(e.rx_positions.is_empty());
    assert!(e.rx_weights.is_empty());
    assert!(!e.outer_ok);
    assert!(!e.group_ok.iter().any(|x| *x));
    e.index_frame(f);
    e.rx_weight(f, 0);
    let next = Config::new([99; 32], c.members()[..3].to_vec(), 512, 10, c.timeouts()).unwrap();
    e.init(&next, BftHeight64(5), 100, &mut out).unwrap();
    assert!(e.rx_positions.is_empty());
    assert!(e.rx_weights.is_empty());
    assert_eq!(e.group_ok.len(), 4);
    assert_eq!(e.selected.len(), 3);
    let recovered = Engine::recover(e.into_storage(), keys()[0].clone(), &mut out).unwrap();
    assert!(recovered.rx_positions.is_empty());
    assert!(recovered.rx_weights.is_empty());
    assert!(recovered.selected.iter().all(Option::is_none));
}

#[test]
fn verified_outer_reuse_requires_exact_bytes_and_all_group_guards() {
    let c = config([1; 4]);
    let (mut e, _) = engine(&c, 0, 4, 100);
    let valid = vote(&c, 1, 0, VoteKind::Prevote, Some([1; 32]));
    let other = vote(&c, 2, 0, VoteKind::Prevote, Some([1; 32]));
    let mut bad_signature = valid.clone();
    bad_signature.signature[0] ^= 1;
    let mut bad_content = valid.clone();
    bad_content.content.id = Some([2; 32]);
    let mut wrong_height = valid.clone();
    wrong_height.content.height.0 += 1;
    let variants = [valid, bad_signature, bad_content, wrong_height];
    for outer in &variants {
        for inner in &variants {
            let votes = [inner.clone(), other.clone()];
            let duplicate = [inner.clone(), inner.clone()];
            for kind in [
                CertKind::Row {
                    round: 0,
                    kind: VoteKind::Prevote,
                },
                CertKind::Row {
                    round: 1,
                    kind: VoteKind::Prevote,
                },
                CertKind::Polka {
                    round: 0,
                    id: [1; 32],
                },
            ] {
                for rows in [&votes[..], &duplicate[..]] {
                    let groups = [Group {
                        kind,
                        votes: Votes::Dense(rows),
                    }];
                    let frame = ordinary(Some(outer), None, &groups);
                    let expected = (0..3)
                        .map(|i| slow_accepted(&e, frame, i).cloned())
                        .collect::<Vec<_>>();
                    e.index_frame(frame);
                    assert_eq!(e.group_ok[0], slow_group_valid(&e, groups[0]));
                    for (position, expected) in expected.iter().enumerate() {
                        assert_eq!(e.accepted_vote(frame, position).cloned(), *expected);
                    }
                }
            }
        }
    }
}

mod coalesced {
    use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};

    // The runtime's bounded Events reduction, including retry insertion order.
    // Consensus callbacks are not coalesced and must match exactly.
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Events {
        votes: [Option<Vote>; 3],
        retries: [Option<BodyTag>; 2],
        decisions: Vec<Header>,
        acquisitions: Vec<ProposalTag>,
    }
    impl Sink for Events {
        fn send(&mut self, target: Target, frame: Frame<'_>) {
            assert_eq!(target, Target::All);
            assert!(frame.proposal.is_none() && frame.groups.is_empty());
            if let Some(vote) = frame.outer {
                self.votes[vote.content.kind.index()] = Some(vote.clone());
            }
        }
        fn decided(&mut self, _: BftHeight64, proposal: Proposal<'_>, _: Group<'_>) {
            self.decisions.push(proposal.header.clone());
        }
        fn acquire(&mut self, tag: ProposalTag) {
            self.acquisitions.push(tag);
        }
        fn retry(&mut self, tag: BodyTag, _: Proposal<'_>) {
            if !self.retries.contains(&Some(tag)) {
                if let Some(slot) = self.retries.iter_mut().find(|slot| slot.is_none()) {
                    *slot = Some(tag);
                }
            }
        }
    }

    fn clone_engine(e: &Engine<MemoryStore>) -> Engine<MemoryStore> {
        Engine {
            emission: Emission::Guided,
            store: e.store.clone(),
            key: e.key.clone(),
            me: e.me,
            active: e.active,
            pv: e.pv.clone(),
            pc: e.pc.clone(),
            replied: e.replied.clone(),
            selected: e.selected.clone(),
            group_ok: e.group_ok.clone(),
            outer_ok: e.outer_ok,
            rx_positions: e.rx_positions.clone(),
            rx_refused: e.rx_refused.clone(),
            rx_weights: e.rx_weights.clone(),
            acquiring: e.acquiring,
            asking: e.asking,
        }
    }
    fn assert_same(a: &Engine<MemoryStore>, b: &Engine<MemoryStore>) {
        assert_eq!(a.d(), b.d(), "descriptor");
        assert_eq!(a.store.own, b.store.own, "signed OWN rows");
        assert_eq!(a.store.own_header, b.store.own_header);
        assert_eq!(a.store.headers, b.store.headers);
        assert_eq!(a.store.bodies, b.store.bodies);
        assert_eq!(a.store.region_headers, b.store.region_headers);
        assert_eq!(a.store.regions, b.store.regions);
        assert_eq!(a.store.configs, b.store.configs);
        assert_eq!(a.store.sealed, b.store.sealed);
        assert_eq!(a.pv, b.pv);
        assert_eq!(a.pc, b.pc);
        assert_eq!(a.replied, b.replied);
        assert_eq!(a.acquiring, b.acquiring);
        assert_eq!(a.asking, b.asking);
        assert_eq!(a.active, b.active);
    }
    fn compare_elapsed(base: &Engine<MemoryStore>, online: u64) {
        let mut reference = clone_engine(base);
        let mut coalesced = clone_engine(base);
        let mut expected = Events::default();
        let mut actual = Events::default();
        reference.elapse(online, &mut expected).unwrap();
        coalesced.elapse_coalesced(online, &mut actual).unwrap();
        assert_same(&reference, &coalesced);
        assert_eq!(expected, actual, "effective guided events");
        let mut expected = Events::default();
        let mut actual = Events::default();
        let reference = Engine::recover_with_emission(
            reference.store,
            base.key.clone(),
            Emission::Guided,
            &mut expected,
        )
        .unwrap();
        let coalesced = Engine::recover_with_emission(
            coalesced.store,
            base.key.clone(),
            Emission::Guided,
            &mut actual,
        )
        .unwrap();
        assert_same(&reference, &coalesced);
        assert_eq!(expected, actual, "recovery events");
    }
    fn rows(e: &mut Engine<MemoryStore>, kind: VoteKind, id: Option<Id>) {
        let votes = (0..3)
            .map(|s| vote(e.c(), s, 0, kind, id))
            .collect::<Vec<_>>();
        let groups = [Group {
            kind: CertKind::Row { round: 0, kind },
            votes: Votes::Dense(&votes),
        }];
        e.receive(
            ordinary(None, None, &groups),
            None,
            &mut Out::default(),
        )
        .unwrap();
    }
    fn snapshots(c: &Config) -> Vec<Engine<MemoryStore>> {
        let (pre, _) = engine(c, 1, 4, 37);
        let (propose, _) = engine(c, 3, 4, 0);
        let mut prevote = clone_engine(&propose);
        prevote.elapse(30, &mut Events::default()).unwrap();
        assert_eq!(prevote.d().step, Step::Prevote);
        let mut fallback = clone_engine(&propose);
        rows(&mut fallback, VoteKind::Prevote, Some([7; 32]));
        rows(&mut fallback, VoteKind::Precommit, None);
        assert!(fallback.d().timers[1].active && fallback.d().timers[3].active);
        let mut precommit = clone_engine(&propose);
        rows(&mut precommit, VoteKind::Prevote, None);
        precommit.elapse(5, &mut Events::default()).unwrap();
        assert_eq!(precommit.d().step, Step::Precommit);

        let mut retry = clone_engine(&propose);
        let h = header(c, 0, None, b"retry-slot");
        retry
            .receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &h,
                        body: b"retry-slot",
                    }),
                    &[],
                ),
                None,
                &mut Events::default(),
            )
            .unwrap();
        let h = header(c, 7, None, b"retry-pending");
        let votes = (0..3)
            .map(|s| vote(c, s, 7, VoteKind::Precommit, Some(h.content.id)))
            .collect::<Vec<_>>();
        let groups = [Group {
            kind: CertKind::Decision {
                round: 7,
                id: h.content.id,
            },
            votes: Votes::Dense(&votes),
        }];
        let pending = Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal {
                header: &h,
                body: b"retry-pending",
            }),
            groups: &groups,
        };
        retry
            .receive(pending, None, &mut Events::default())
            .unwrap();
        let mut pre_retry = clone_engine(&pre);
        pre_retry
            .receive(pending, None, &mut Events::default())
            .unwrap();

        // Carry a locked body into the next round, where this node is proposer:
        // timeout-driven start must retain every intent/header/body/cert write.
        let (mut locked, _) = engine(c, 1, 4, 0);
        locked.set_emission(Emission::Guided);
        let h = header(c, 0, None, b"locked");
        locked
            .receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &h,
                        body: b"locked",
                    }),
                    &[],
                ),
                Some(Status::Valid),
                &mut Events::default(),
            )
            .unwrap();
        rows(&mut locked, VoteKind::Prevote, Some(h.content.id));
        rows(&mut locked, VoteKind::Precommit, None);
        assert_eq!(locked.d().step, Step::Precommit);
        assert!(locked.d().vc.is_some() && locked.d().timers[3].active);
        let mut decided = clone_engine(&locked);
        rows(&mut decided, VoteKind::Precommit, Some(h.content.id));
        assert_eq!(decided.d().step, Step::Decided);
        vec![
            pre, propose, prevote, fallback, precommit, retry, pre_retry, locked, decided,
        ]
    }

    #[test]
    fn differential_all_steps_grid_phases_expiries_and_recovery() {
        for rho in [3, 10, 17] {
            let c = config([1; 4]);
            let c = Config::new(
                c.domain(),
                c.members().to_vec(),
                c.max_body(),
                rho,
                c.timeouts(),
            )
            .unwrap();
            for (scenario, base) in snapshots(&c).iter().enumerate() {
                for grid in [0, 1, rho - 1, rho] {
                    let mut base = clone_engine(base);
                    base.store.descriptor.as_mut().unwrap().grid_remaining = grid;
                    // Zero is the legitimate crash cut between a reference tick's
                    // decrement publication and its grid-reset publication.
                    if grid == 0 {
                        base = Engine::recover_with_emission(
                            base.store,
                            base.key,
                            Emission::Guided,
                            &mut Events::default(),
                        )
                        .unwrap();
                    }
                    for online in [0, 1, 5, 9, 10, 11, 29, 30, 31, 37, 101] {
                        let result = std::panic::catch_unwind(|| compare_elapsed(&base, online));
                        assert!(
                            result.is_ok(),
                            "rho={rho} scenario={scenario} grid={grid} online={online}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn differential_multiple_rounds_heights_and_configurations() {
        let c = config([1, 7, 1, 1]);
        let (base, _) = engine(&c, 1, 4, 7);
        compare_elapsed(&base, 1_001); // Heavy own nil quorums advance many rounds.
        let mut base = clone_engine(&base);
        base.elapse_coalesced(3, &mut Events::default()).unwrap();
        let next = Config::new([99; 32], c.members()[2..].to_vec(), 512, 7, c.timeouts()).unwrap();
        base.init(&next, BftHeight64(5), 11, &mut Events::default()).unwrap();
        assert_eq!(base.local_index(), None);
        assert_eq!(base.d().grid_remaining, 7);
        compare_elapsed(&base, 113);
        let next =
            Config::crosslink([100; 32], c.members().to_vec(), 1024, 13, c.timeouts()).unwrap();
        base.init(&next, BftHeight64(8), 0, &mut Events::default()).unwrap();
        assert_eq!(base.local_index(), Some(1));
        compare_elapsed(&base, 1_003);
    }

    #[test]
    fn full_elapsed_and_write_bound_independent_of_missed_grid_ticks() {
        let c = config([1; 4]);
        let c = Config::new(
            c.domain(),
            c.members().to_vec(),
            c.max_body(),
            1,
            c.timeouts(),
        )
        .unwrap();
        let states = snapshots(&c);
        for index in [2, 8] {
            // Stable Prevote and Decided have no future deadline.
            for online in [1, 10_003, u64::MAX] {
                let mut e = clone_engine(&states[index]);
                let before = e.store.writes;
                e.elapse_coalesced(online, &mut Events::default()).unwrap();
                assert_eq!(e.store.writes - before, 1);
                assert_eq!(e.d(), states[index].d());
            }
        }
        let mut costs = Vec::new();
        for online in [31, 10_003, u64::MAX] {
            let mut e = clone_engine(&states[1]);
            let before = e.store.writes;
            e.elapse_coalesced(online, &mut Events::default()).unwrap();
            assert_eq!(e.d().step, Step::Prevote);
            assert_eq!(e.d().timers[0].remaining, 0);
            assert_eq!(e.d().grid_remaining, 1);
            costs.push(e.store.writes - before);
        }
        assert!(costs[0] <= 6);
        assert_eq!(costs, vec![costs[0]; 3]);
        let (mut pre, _) = engine(&c, 0, 4, u64::MAX);
        pre.set_emission(Emission::Guided);
        let before = pre.store.writes;
        pre.elapse_coalesced(u64::MAX - 1, &mut Events::default())
            .unwrap();
        assert_eq!(pre.store.writes - before, 1);
        assert_eq!(pre.d().height_remaining, 1);
        pre.elapse_coalesced(1, &mut Events::default()).unwrap();
        assert_eq!(pre.d().step, Step::Propose);
        assert_eq!(pre.d().timers[0].remaining, 30);
    }

    #[test]
    fn guarded_policy_and_extreme_grid_arithmetic() {
        let c = config([1; 4]);
        let (mut e, _) = engine(&c, 0, 4, 0);
        let before = e.store.writes;
        for emission in [Emission::Reference, Emission::CompactLive] {
            e.set_emission(emission);
            let mut out = Out::default();
            assert_eq!(e.elapse_coalesced(100, &mut out), Err(Error::Invalid));
            assert_eq!(e.store.writes, before);
            assert!(e.is_active() && out.sent.is_empty() && out.acquire == 0);
        }
        let c = Config::new(
            c.domain(),
            c.members().to_vec(),
            c.max_body(),
            u64::MAX,
            c.timeouts(),
        )
        .unwrap();
        let (base, _) = engine(&c, 0, 4, 37);
        compare_elapsed(&base, u64::MAX);
    }

    use super::super::durable::{DurableStore, Limits, image_size};
    use std::{cell::RefCell, rc::Rc};
    pub(super) const LIMITS: Limits = Limits {
        max_members: 4,
        max_body: 1024,
    };

    // Atomic old-or-new fault model; not a claim of physical fsync durability.
    #[derive(Clone, Default)]
    pub(super) struct Disk(Rc<RefCell<DiskState>>);
    #[derive(Default)]
    struct DiskState {
        block: Option<Vec<u8>>,
        writes: usize,
        fail: Option<(usize, bool)>,
        failed: bool,
    }
    impl Disk {
        pub(super) fn write_count(&self) -> usize {
            self.0.borrow().writes
        }
    }
    impl AtomicBlockStore for Disk {
        fn block_size(&self) -> usize {
            image_size(LIMITS).unwrap()
        }
        fn load(&mut self, block: &mut [u8]) -> Result<bool> {
            assert_eq!(block.len(), self.block_size());
            let state = self.0.borrow();
            if let Some(saved) = &state.block {
                block.copy_from_slice(saved);
                Ok(true)
            } else {
                Ok(false)
            }
        }
        fn replace(&mut self, block: &[u8]) -> Result<()> {
            assert_eq!(block.len(), self.block_size());
            let mut state = self.0.borrow_mut();
            let fail = state.fail.filter(|(at, _)| *at == state.writes);
            state.writes += 1;
            if fail.is_none_or(|(_, commit_new)| commit_new) {
                state.block = Some(block.to_vec());
            }
            state.failed = fail.is_some();
            if fail.is_some() {
                Err(Error::Storage)
            } else {
                Ok(())
            }
        }
    }
    struct Published {
        disk: Disk,
        calls: usize,
        votes: Vec<Vote>,
    }
    impl Published {
        fn load(&mut self) -> DurableStore<Disk> {
            assert!(
                !self.disk.0.borrow().failed,
                "callback after failed replacement"
            );
            self.calls += 1;
            DurableStore::open(self.disk.clone(), LIMITS).unwrap()
        }
    }
    impl Sink for Published {
        fn send(&mut self, _: Target, frame: Frame<'_>) {
            assert!(frame.proposal.is_none() && frame.groups.is_empty());
            let store = self.load();
            let d = store.descriptor().unwrap();
            assert!(
                d.grid_remaining > 0,
                "replay before normalized grid publication"
            );
            let vote = frame.outer.unwrap();
            assert_eq!(d.intents[vote.content.kind.index()], Some(vote.content));
            assert_eq!(store.own(vote.content.kind), Some(vote));
            if d.proposal_published {
                let intent = d.proposal_intent.unwrap();
                let header = store.own_header().unwrap();
                assert_eq!(header.content, intent.content);
                assert_eq!(store.header(intent.slot), Some(header));
                assert_eq!(
                    store.config().unwrap().body_id(store.body(intent.slot)),
                    header.content.id
                );
            }
            for region in [d.entry, d.vc.map(|p| p.certificate)].into_iter().flatten() {
                let header = store.region_header(region.index).unwrap();
                assert_eq!(header.digest, region.digest);
                assert_eq!(
                    store.region_rows(region.index).iter().flatten().count(),
                    header.count
                );
            }
            self.votes.push(vote.clone());
        }
        fn decided(&mut self, _: BftHeight64, proposal: Proposal<'_>, _: Group<'_>) {
            let store = self.load();
            let d = store.descriptor().unwrap();
            assert_eq!(d.step, Step::Decided);
            let slot = d.pending.unwrap().proposal.index;
            assert_eq!(store.header(slot), Some(proposal.header));
            assert_eq!(store.body(slot), proposal.body);
        }
        fn acquire(&mut self, tag: ProposalTag) {
            let store = self.load();
            let d = store.descriptor().unwrap();
            assert_eq!((d.height, d.round), (tag.height, tag.round));
        }
        fn retry(&mut self, tag: BodyTag, _: Proposal<'_>) {
            let store = self.load();
            let d = store.descriptor().unwrap();
            assert!(
                [d.slot, d.pending.map(|p| p.proposal)]
                    .into_iter()
                    .flatten()
                    .any(
                        |s| s.header == tag.header && d.body_generations[s.index] == tag.generation
                    )
            );
        }
    }
    fn durable_locked() -> (Engine<DurableStore<Disk>>, Published) {
        let c = config([1; 4]);
        let c = Config::new(
            c.domain(),
            c.members().to_vec(),
            c.max_body(),
            3,
            c.timeouts(),
        )
        .unwrap();
        let disk = Disk::default();
        let store = DurableStore::open(disk.clone(), LIMITS).unwrap();
        let mut e = Engine::boot(store, keys()[1].clone(), c.clone()).unwrap();
        e.set_emission(Emission::Guided);
        let mut out = Published {
            disk,
            calls: 0,
            votes: Vec::new(),
        };
        e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
        let h = header(&c, 0, None, b"durable-lock");
        e.receive(
            ordinary(
                None,
                Some(Proposal {
                    header: &h,
                    body: b"durable-lock",
                }),
                &[],
            ),
            Some(Status::Valid),
            &mut out,
        )
        .unwrap();
        for (kind, id) in [
            (VoteKind::Prevote, Some(h.content.id)),
            (VoteKind::Precommit, None),
        ] {
            let votes = (0..3).map(|s| vote(&c, s, 0, kind, id)).collect::<Vec<_>>();
            let groups = [Group {
                kind: CertKind::Row { round: 0, kind },
                votes: Votes::Dense(&votes),
            }];
            e.receive(
                ordinary(None, None, &groups),
                None,
                &mut out,
            )
            .unwrap();
        }
        assert_eq!(e.d().step, Step::Precommit);
        assert!(e.d().vc.is_some() && e.d().timers[3].active);
        out.calls = 0;
        out.votes.clear();
        (e, out)
    }

    #[test]
    fn durable_every_elapsed_cut_keeps_publication_and_fails_closed() {
        let (mut baseline, mut out) = durable_locked();
        let before = out.disk.0.borrow().writes;
        baseline.elapse_coalesced(37, &mut out).unwrap();
        let writes = out.disk.0.borrow().writes - before;
        assert!(writes > 10); // Timeout certificate, new ENTER, copied proposal/PV.
        assert_eq!(baseline.d().round, 1);
        assert!(baseline.d().proposal_published);
        for commit_new in [false, true] {
            for cut in 0..writes {
                let (mut e, mut out) = durable_locked();
                let before = out.disk.0.borrow().writes;
                out.disk.0.borrow_mut().fail = Some((before + cut, commit_new));
                assert_eq!(
                    e.elapse_coalesced(37, &mut out),
                    Err(Error::Storage),
                    "cut={cut}"
                );
                assert!(!e.is_active() && e.storage().is_poisoned());
                if cut == 0 {
                    assert_eq!(out.calls, 0);
                }
                let calls = out.calls;
                assert_eq!(e.elapse_coalesced(1, &mut out), Err(Error::Inactive));
                assert_eq!(out.calls, calls);
                out.disk.0.borrow_mut().fail = None;
                out.disk.0.borrow_mut().failed = false;
                let store = DurableStore::open(e.into_storage().into_backend(), LIMITS).unwrap();
                let mut e = Engine::recover_with_emission(
                    store,
                    keys()[1].clone(),
                    Emission::Guided,
                    &mut out,
                )
                .unwrap();
                e.elapse_coalesced(37, &mut out).unwrap();
                for v in &out.votes {
                    for after in &out.votes {
                        if (v.content.height, v.content.round, v.content.kind)
                            == (
                                after.content.height,
                                after.content.round,
                                after.content.kind,
                            )
                        {
                            assert_eq!(v, after, "double sign at cut={cut} new={commit_new}");
                        }
                    }
                }
            }
        }
        baseline.elapse_coalesced(6, &mut out).unwrap(); // Last positive timer.
        for online in [1, 10_003, u64::MAX] {
            let before = out.disk.0.borrow().writes;
            baseline.elapse_coalesced(online, &mut out).unwrap();
            assert_eq!(out.disk.0.borrow().writes - before, 1);
        }
    }
}

// Folded validity (issue #521): two host answers. `Invalid` ("no") prevotes nil
// at once but is not final and is asked again; only `Valid` is final.
mod folded_validity {
    use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};

    fn proposal_frame<'a>(h: &'a Header, body: &'a [u8]) -> Frame<'a> {
        ordinary(None, Some(Proposal { header: h, body }), &[])
    }
    fn group(kind: CertKind, votes: &[Vote]) -> Group<'_> {
        Group {
            kind,
            votes: Votes::Dense(votes),
        }
    }

    /// `config` with a propose timeout shorter than one rho period.
    fn short_propose_config() -> Config {
        let k = keys();
        Config::new(
            domain(),
            k.iter()
                .map(|k| Member::single_ed25519(VerificationKeyBytes::from(k).into(), 1))
                .collect(),
            1024,
            10,
            Timeouts {
                propose: 3,
                prevote: 5,
                precommit: 10,
                inc_propose: 3,
                inc_prevote: 1,
                inc_precommit: 2,
            },
        )
        .unwrap()
    }

    #[test]
    fn valid_answer_prevotes_the_value_at_once() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"yes");
        e.receive(proposal_frame(&h, b"yes"), None, &mut o).unwrap();
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.validity(e.body_tag(e.d().slot.unwrap()), Status::Valid, &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, Some(h.content.id));
    }

    #[test]
    fn propose_timeout_prevotes_nil_before_the_first_answer() {
        let c = short_propose_config();
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"slow");
        e.elapse(1, &mut o).unwrap();
        e.receive(proposal_frame(&h, b"slow"), None, &mut o).unwrap();
        e.elapse(1, &mut o).unwrap();
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.elapse(1, &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
        e.validity(e.body_tag(e.d().slot.unwrap()), Status::Valid, &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
    }

    #[test]
    fn an_unanswered_check_waits_past_two_ticks_until_rule_6() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"lost");
        e.elapse(1, &mut o).unwrap();
        e.receive(proposal_frame(&h, b"lost"), None, &mut o).unwrap();
        e.elapse(9, &mut o).unwrap(); // first tick
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.elapse(10, &mut o).unwrap(); // second tick leaves the check pending
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.validity(e.body_tag(e.d().slot.unwrap()), Status::Valid, &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, Some(h.content.id));
        assert_eq!(e.d().statuses[e.d().slot.unwrap().index], Status::Valid);
    }

    #[test]
    fn a_restart_does_not_restore_the_in_flight_check() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"restart");
        e.receive(proposal_frame(&h, b"restart"), None, &mut o).unwrap();
        assert!(e.own_current(VoteKind::Prevote).is_none());
        let e = Engine::recover(e.into_storage(), keys()[1].clone(), &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
    }

    #[test]
    fn unanswered_waits_and_no_prevotes_nil_at_once() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"body");
        e.receive(proposal_frame(&h, b"body"), None, &mut o).unwrap();
        assert_eq!(e.d().step, Step::Propose);
        assert!(e.own_current(VoteKind::Prevote).is_none(), "no answer yet: wait");
        let tag = e.body_tag(e.d().slot.unwrap());
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        assert_eq!(e.d().step, Step::Prevote);
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
        assert_eq!(e.d().statuses[e.d().slot.unwrap().index], Status::Invalid);
    }

    #[test]
    fn no_is_asked_again_on_the_grid() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"again");
        e.receive(proposal_frame(&h, b"again"), None, &mut o).unwrap();
        let slot = e.d().slot.unwrap();
        e.validity(e.body_tag(slot), Status::Invalid, &mut o).unwrap();
        // One ask per retained body per periodic tick, not a hot loop.
        let before = o.retries;
        e.elapse(c.rho, &mut o).unwrap();
        assert_eq!(o.retries, before + 1, "an Invalid body is asked again");
        e.elapse(c.rho, &mut o).unwrap();
        assert_eq!(o.retries, before + 2);
        // A Valid body is final and no longer asked.
        e.validity(e.body_tag(slot), Status::Valid, &mut o).unwrap();
        let before = o.retries;
        e.elapse(c.rho, &mut o).unwrap();
        assert_eq!(o.retries, before);
    }

    #[test]
    fn no_is_reasked_then_valid_locks_and_decides() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"late");
        let id = h.content.id;
        e.receive(proposal_frame(&h, b"late"), None, &mut o).unwrap();
        let tag = e.body_tag(e.d().slot.unwrap());
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);

        // A value polka arrives while this node still says "no": line 36 must
        // not lock on it.
        let pv = [0, 2, 3].map(|s| vote(&c, s, 0, VoteKind::Prevote, Some(id)));
        let g = [group(CertKind::Polka { round: 0, id }, &pv)];
        e.receive(ordinary(None, None, &g), None, &mut o).unwrap();
        assert_eq!(e.d().locked_id, None);
        assert!(e.own_current(VoteKind::Precommit).is_none());

        // The re-asked answer (see `no_is_asked_again_on_the_grid`) is Valid,
        // still within the prevote step: lock and precommit (line 36), then
        // decide on 2f+1 precommits (line 49).
        e.validity(tag, Status::Valid, &mut o).unwrap();
        assert_eq!(e.d().locked_id, Some(id));
        assert_eq!(e.own_current(VoteKind::Precommit).unwrap().content.id, Some(id));
        let pc = [0, 2, 3].map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(id)));
        let g = [group(CertKind::Decision { round: 0, id }, &pc)];
        e.receive(ordinary(None, None, &g), None, &mut o).unwrap();
        assert_eq!(e.d().step, Step::Decided);
        assert_eq!(o.decisions, vec![h]);
    }

    #[test]
    fn earlier_no_does_not_block_a_pending_decision() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 100);
        let h = header(&c, 12, Some(3), b"pending");
        let vs = (0..3)
            .map(|s| vote(&c, s, 12, VoteKind::Precommit, Some(h.content.id)))
            .collect::<Vec<_>>();
        let groups = [group(CertKind::Decision { round: 12, id: h.content.id }, &vs)];
        e.receive(
            Frame {
                message: Message::Dec,
                outer: None,
                proposal: Some(Proposal { header: &h, body: b"pending" }),
                groups: &groups,
            },
            None,
            &mut o,
        )
        .unwrap();
        let tag = e.body_tag(e.d().pending.unwrap().proposal);
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        assert!(o.decisions.is_empty());
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        e.validity(tag, Status::Valid, &mut o).unwrap();
        assert_eq!(o.decisions, vec![h]);
    }

    #[test]
    fn valid_is_final() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"final");
        e.receive(proposal_frame(&h, b"final"), None, &mut o).unwrap();
        let tag = e.body_tag(e.d().slot.unwrap());
        e.validity(tag, Status::Valid, &mut o).unwrap();
        e.validity(tag, Status::Valid, &mut o).unwrap();
        assert_eq!(e.validity(tag, Status::Invalid, &mut o), Err(Error::Invalid));
    }

    #[test]
    fn repeated_no_is_not_rewritten() {
        let c = config([1; 4]);
        let (mut e, mut o) = engine(&c, 1, 4, 0);
        let h = header(&c, 0, None, b"quiet");
        e.receive(proposal_frame(&h, b"quiet"), None, &mut o).unwrap();
        let tag = e.body_tag(e.d().slot.unwrap());
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        let writes = e.storage().writes;
        e.validity(tag, Status::Invalid, &mut o).unwrap();
        assert_eq!(e.storage().writes, writes, "an unchanged answer costs no write");
    }
}

/// Evidence: an identity signing many values at a height is one bundle, logged once; across
/// heights each bundle is logged, and memory keeps only the identity's newest few, counting the
/// rest as dropped.
#[test]
fn evidence_is_one_bundle_per_identity_and_height_all_logged_newest_kept() {
    let c = config([1; 4]);
    let member = c.members()[1].clone();
    let at = |height: BftHeight64, id: u8| {
        Vote::sign(&c, &keys()[1], VoteContent { height, round: 0, kind: VoteKind::Prevote, id: Some([id; 32]), signer: 1 })
    };
    let log = std::env::temp_dir().join(format!("tenderlink-evidence-test-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let store = evidence::Store::default();
    store.log_to(Some(log.clone()));
    for id in 1..=5 {
        store.observe(&c, &member, &at(BftHeight64(10), id));
    }
    assert_eq!(store.len(), 1, "five values at one height are one bundle");
    let heights = 20u64;
    for height in 11..11 + heights {
        store.observe(&c, &member, &at(BftHeight64(height), 1));
        store.observe(&c, &member, &at(BftHeight64(height), 2));
    }
    let logged = std::fs::read_to_string(&log).unwrap().lines().count();
    let _ = std::fs::remove_file(&log);
    assert_eq!(logged as u64, 1 + heights, "every bundle recorded is logged");
    let kept = store.bundles();
    assert_eq!(kept.len(), 4, "an identity's newest four are kept");
    assert_eq!(kept.iter().map(|bundle| bundle.height.0).collect::<Vec<_>>(), (27..31).collect::<Vec<_>>());
    assert_eq!(store.dropped(), 1 + heights - 4);
}
