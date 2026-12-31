//! Buffered backend and actual Sink observations checked by a separate automaton.
use super::*;
use durable::{DurableStore, Limits};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
#[path = "../../../../formal/consensus/p108_pilot/effects.rs"]
pub(super) mod reference;
use reference::{Certificate, Choice, Event, Image, Machine, Phase};
const LIMITS: Limits = Limits {
    max_members: 4,
    max_body: 1024,
};
fn choice(v: VoteContent) -> Choice {
    Choice {
        height: v.height.0,
        round: v.round,
        value: v.id,
    }
}
fn installed_precommit(s: &impl Storage) -> Option<&Vote> {
    let d = s.descriptor()?;
    s.own(VoteKind::Precommit)
        .filter(|v| (v.content.height, v.content.round) == (d.height, d.round))
}

fn image(s: &impl Storage) -> Option<Image> {
    let d = s.descriptor()?;
    Some(Image {
        height: d.height.0,
        round: d.round,
        lock: d.locked_round.zip(d.locked_id),
        valid: d.valid_round,
        phase: match d.step {
            Step::PreRound => Phase::PreRound,
            Step::Propose => Phase::Propose,
            Step::Prevote => Phase::Prevote,
            Step::Precommit => Phase::Precommit,
            Step::Decided => Phase::Decided,
        },
        certificate: d.vc.map(|vc| {
            let header = s
                .region_header(vc.certificate.index)
                .expect("retained certificate header");
            assert_eq!(header.digest, vc.certificate.digest);
            let CertKind::Polka { round, id } = header.kind else {
                panic!("valid value must retain a polka")
            };
            let proposal = s
                .header(vc.proposal.index)
                .expect("certificate's exact proposal header");
            assert_eq!(proposal.content.id, id);
            let rows: Vec<_> = s
                .region_rows(vc.certificate.index)
                .iter()
                .flatten()
                .collect();
            assert_eq!(rows.len(), header.count);
            let signers = rows
                .iter()
                .map(|v| {
                    assert!(v.verify(s.config().unwrap()));
                    assert_eq!(
                        (
                            v.content.height,
                            v.content.round,
                            v.content.kind,
                            v.content.id
                        ),
                        (d.height, round, VoteKind::Prevote, Some(id))
                    );
                    usize::try_from(v.content.signer).unwrap()
                })
                .collect();
            Certificate {
                round,
                value: id,
                signers,
            }
        }),
        body: d.vc.map(|vc| {
            s.config()
                .expect("configured retained body")
                .body_id(s.body(vc.proposal.index))
        }),
        intent: d.intents[2].map(choice),
        own: installed_precommit(s).map(|v| choice(v.content)),
    })
}
#[derive(Default)]
struct Observation {
    machine: Machine,
    legal: Option<Choice>,
    events: Vec<Event>,
    installed_vote: Option<Vote>,
    failed_write: Option<FailedWrite>,
}
struct FailedWrite {
    prior: Option<Vec<u8>>,
    replacement: Vec<u8>,
}
impl Observation {
    fn event(&mut self, event: Event) {
        self.machine
            .advance(&event, self.legal)
            .unwrap_or_else(|why| {
                panic!(
                    "pending-effect violation: {why}; event={event:?}; prior={:?}",
                    self.events
                )
            });
        self.events.push(event);
    }
}
type Shared = Rc<RefCell<Observation>>;
struct Backend {
    bytes: Option<Vec<u8>>,
    attempts: usize,
    fail: Option<(usize, bool)>,
    observe: Option<Shared>,
}
impl AtomicBlockStore for Backend {
    fn block_size(&self) -> usize {
        durable::image_size(LIMITS).unwrap()
    }
    fn load(&mut self, target: &mut [u8]) -> Result<bool> {
        if let Some(bytes) = &self.bytes {
            target.copy_from_slice(bytes);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn replace(&mut self, next: &[u8]) -> Result<()> {
        let failed = self.fail.is_some_and(|(at, _)| at == self.attempts);
        let lands = !failed || self.fail.unwrap().1;
        self.attempts += 1;
        if failed && let Some(observe) = &self.observe {
            observe.borrow_mut().failed_write = Some(FailedWrite {
                prior: self.bytes.clone(),
                replacement: next.to_vec(),
            });
        }
        if lands {
            // Decode real backend bytes, not the engine's staged descriptor.
            let reader = Backend {
                bytes: Some(next.to_vec()),
                attempts: 0,
                fail: None,
                observe: None,
            };
            let decoded = DurableStore::open_buffered(reader, LIMITS)?;
            if let (Some(observe), Some(image)) = (&self.observe, image(&decoded)) {
                let mut observe = observe.borrow_mut();
                observe.event(Event::Installed(image));
                observe.installed_vote = installed_precommit(&decoded).cloned();
            }
            self.bytes = Some(next.to_vec());
        }
        if failed {
            self.fail = None;
            if let Some(observe) = &self.observe {
                observe.borrow_mut().event(Event::Failed);
            }
            return Err(Error::Storage);
        }
        Ok(())
    }
}
struct Effects {
    failure: Cell<Option<(bool, Error)>>,
    observe: Shared,
    config: Config,
}
impl Sink for Effects {
    fn with_signing_permit<T>(
        &self,
        k: Option<VoteKind>,
        f: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if k != Some(VoteKind::Precommit) {
            return f();
        }
        if let Some((after, error)) = self.failure.take() {
            if after {
                self.observe.borrow_mut().event(Event::Sign);
                let _signed = f()?;
            }
            self.observe.borrow_mut().event(Event::Failed);
            return Err(error);
        }
        self.observe.borrow_mut().event(Event::Sign);
        f()
    }
    fn send(&mut self, _: Target, f: Frame<'_>) {
        if let Some(v) = f.outer.filter(|v| v.content.kind == VoteKind::Precommit) {
            assert!(
                v.verify(&self.config),
                "published precommit signature must verify"
            );
            let mut observe = self.observe.borrow_mut();
            assert_eq!(observe.installed_vote.as_ref(), Some(v));
            assert_eq!(observe.installed_vote.as_ref().unwrap().cosig, v.cosig);
            observe.event(Event::Sent(choice(v.content)));
        }
    }
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
        panic!("no remote precommits delivered");
    }
}
#[test]
fn buffered_pending_effects_and_uncertain_writes() {
    let mut failures = 0;
    let mut successes = 0;
    let mut signed_image_cuts = [[false; 2]; 2];
    let mut composed = [false; 2];
    for value in [false, true] {
        for lands in [false, true] {
            for cut in 0..5 {
                let c = config([1; 4]);
                let observation = Shared::default();
                let backend = Backend {
                    bytes: None,
                    attempts: 0,
                    fail: None,
                    observe: Some(observation.clone()),
                };
                let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
                let mut e = Engine::boot(store, keys()[3].clone(), c.clone()).unwrap();
                let mut sink = Effects {
                    failure: Cell::new(None),
                    observe: observation.clone(),
                    config: c.clone(),
                };
                e.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
                let h = header(&c, 0, None, b"pilot");
                let status = if value {
                    Status::Valid
                } else {
                    Status::Invalid
                };
                let mut voting = super::refinement_pilot::reference::State::default();
                voting.step(
                    super::refinement_pilot::reference::Input::Proposal(value),
                    [1; 4],
                    3,
                );
                e.receive(
                    ordinary(
                        None,
                        Some(Proposal {
                            header: &h,
                            body: b"pilot",
                        }),
                        &[],
                    ),
                    Some(status),
                    &mut sink,
                )
                .unwrap();
                let first = vote(&c, 0, 0, VoteKind::Prevote, value.then_some(h.content.id));
                voting.step(
                    super::refinement_pilot::reference::Input::Vote(0, value),
                    [1; 4],
                    3,
                );
                e.receive(ordinary(Some(&first), None, &[]), None, &mut sink)
                    .unwrap();
                // Transfer only the backend fault schedule; no staged copy is resumed.
                e.checkpoint().unwrap();
                let mut backend = e.store.into_backend();
                backend.fail = Some((backend.attempts + cut, lands));
                // Preserve the engine's volatile rows while replacing its clean store.
                e.store = DurableStore::open_buffered(backend, LIMITS).unwrap();
                let last = vote(&c, 1, 0, VoteKind::Prevote, value.then_some(h.content.id));
                voting.step(
                    super::refinement_pilot::reference::Input::Vote(1, value),
                    [1; 4],
                    3,
                );
                observation.borrow_mut().legal = voting.precommit.map(|yes| Choice {
                    height: 4,
                    round: 0,
                    value: yes.then_some(h.content.id),
                });
                let result = e.receive(ordinary(Some(&last), None, &[]), None, &mut sink);
                if result == Err(Error::Storage) {
                    failures += 1;
                    assert!(!e.is_active());
                    assert_eq!(e.checkpoint(), Err(Error::Inactive));
                } else {
                    result.unwrap();
                    successes += 1;
                }
                let mut backend = e.into_storage().into_backend();
                backend.fail = None;
                let failed_write = observation.borrow_mut().failed_write.take();
                let mut signed_image_cut = false;
                if let Some(failed) = failed_write {
                    let expected = if lands {
                        Some(&failed.replacement)
                    } else {
                        failed.prior.as_ref()
                    };
                    assert!(
                        backend.bytes.as_ref() == expected,
                        "wrong image survived a failed replacement"
                    );
                    let decode = |bytes| {
                        DurableStore::open_buffered(
                            Backend {
                                bytes,
                                attempts: 0,
                                fail: None,
                                observe: None,
                            },
                            LIMITS,
                        )
                        .unwrap()
                    };
                    let prior = decode(failed.prior);
                    let attempted = decode(Some(failed.replacement));
                    if installed_precommit(&prior).is_none()
                        && installed_precommit(&attempted).is_some()
                    {
                        assert!(prior.descriptor().unwrap().intents[2].is_some());
                        assert_eq!(observation.borrow().machine.signs, 1);
                        assert_eq!(observation.borrow().machine.sends, 0);
                        signed_image_cut = true;
                        signed_image_cuts[usize::from(value)][usize::from(lands)] = true;
                    }
                }
                let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
                let durable_vote = installed_precommit(&store).cloned();
                let signs_before = observation.borrow().machine.signs;
                assert_eq!(observation.borrow().installed_vote, durable_vote);
                observation
                    .borrow_mut()
                    .event(Event::Restart(image(&store)));
                let mut recovered = Engine::recover(store, keys()[3].clone(), &mut sink).unwrap();
                // A crash before authorization can lose volatile prevotes. Replay them.
                for v in [&first, &last] {
                    recovered
                        .receive(ordinary(Some(v), None, &[]), None, &mut sink)
                        .unwrap();
                }
                assert_eq!(
                    recovered
                        .own_current(VoteKind::Precommit)
                        .map(|v| choice(v.content)),
                    observation.borrow().legal
                );
                assert!(observation.borrow().machine.signs >= 1);
                assert!(observation.borrow().machine.sends >= 1);
                assert_eq!(
                    observation.borrow().machine.signs - signs_before,
                    usize::from(durable_vote.is_none())
                );
                if let Some(vote) = durable_vote {
                    let recovered_vote = recovered.own_current(VoteKind::Precommit).unwrap();
                    assert_eq!(recovered_vote, &vote);
                    assert_eq!(recovered_vote.cosig, vote.cosig);
                }
                if value && signed_image_cut {
                    compose_recovered_precommit_with_decision(&mut recovered, &mut sink, &c);
                    composed[usize::from(lands)] = true;
                }
            }
        }
    }
    assert!(failures > 0 && successes > 0);
    assert_eq!(signed_image_cuts, [[true; 2]; 2]);
    assert_eq!(composed, [true; 2]);
    eprintln!(
        "P108 buffered effects: {failures} uncertain/retained failures, {successes} complete transitions, two composed decision schedules"
    );
}

fn compose_recovered_precommit_with_decision(
    engine: &mut Engine<DurableStore<Backend>>,
    voting_sink: &mut Effects,
    c: &Config,
) {
    use super::refinement_decision::{Decision, decision_frame, prediction};
    use crate::engine::runtime::p108_validation_effects as validation;

    struct Decisions<'a> {
        voting: &'a mut Effects,
        delivered: Vec<Decision>,
    }
    impl Sink for Decisions<'_> {
        fn with_signing_permit<T>(
            &self,
            _: Option<VoteKind>,
            _: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            panic!("decision admission must not sign");
        }
        fn send(&mut self, target: Target, frame: Frame<'_>) {
            assert!(frame.outer.is_none(), "decision admission must not publish a vote");
            self.voting.send(target, frame);
        }
        fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, group: Group<'_>) {
            self.delivered
                .push(Decision::observed(height, proposal, group));
        }
    }

    let observe = voting_sink.observe.clone();
    let mut sink = Decisions {
        voting: voting_sink,
        delivered: Vec::new(),
    };
    let authorized = engine.own_current(VoteKind::Precommit).unwrap().clone();
    let signs = observe.borrow().machine.signs;
    let sends = observe.borrow().machine.sends;
    let lock = (engine.d().locked_round, engine.d().locked_id);
    let slot = engine.d().slot.unwrap();
    let current = engine.body_tag(slot);
    let request = |tag: BodyTag| validation::RequestId {
        height: tag.height.0,
        header: tag.header,
        generation: tag.generation,
    };
    let mut replies = validation::Machine::default();
    replies.set_live(validation::Live {
        current: Some(request(current)),
        pending: None,
    });
    replies.submit(request(current)).unwrap();

    // The same body arrives under a freshly signed header and an independent
    // later-round certificate. The already validated round-zero slot cannot
    // stand in for the acquisition that the new certificate names.
    let bytes = b"pilot";
    let h = header(c, 1, None, bytes);
    assert_eq!(authorized.content.id, Some(h.content.id));
    let proposal = Proposal {
        header: &h,
        body: bytes,
    };
    let votes = [2, 0, 1].map(|i| vote(c, i, 1, VoteKind::Precommit, Some(h.content.id)));
    let groups = [Group {
        kind: CertKind::Decision {
            round: 1,
            id: h.content.id,
        },
        votes: Votes::Dense(&votes),
    }];
    let expected = prediction(c, engine.d().height, Some(proposal), groups[0], None).unwrap();
    assert!(!expected.ready);
    let frame = decision_frame(Some(proposal), &groups);
    engine.receive(frame, None, &mut sink).unwrap();
    let pending = engine.body_tag(engine.d().pending.unwrap().proposal);
    assert_eq!(pending.header, expected.signed_header);
    assert_ne!(pending.header, current.header);
    assert_ne!(pending.generation, current.generation);
    let deferred = engine.d().clone();
    engine.receive(frame, None, &mut sink).unwrap();
    assert_eq!(engine.d(), &deferred);
    assert!(sink.delivered.is_empty());
    replies.set_live(validation::Live {
        current: Some(request(current)),
        pending: Some(request(pending)),
    });
    assert_eq!(
        replies.complete(request(current)),
        Ok(validation::Completion::Validated(request(current)))
    );
    engine.validity(current, Status::Valid, &mut sink).unwrap();
    assert_eq!(engine.d(), &deferred);
    assert!(sink.delivered.is_empty());

    replies.submit(request(pending)).unwrap();
    let mismatched = BodyTag {
        generation: current.generation,
        ..pending
    };
    assert!(replies.complete(request(mismatched)).is_err());
    assert_eq!(
        engine.validity(mismatched, Status::Valid, &mut sink),
        Err(Error::Stale)
    );
    assert_eq!(engine.d(), &deferred);
    assert!(sink.delivered.is_empty());
    assert_eq!(
        replies.complete(request(pending)),
        Ok(validation::Completion::Decided(request(pending)))
    );
    engine.validity(pending, Status::Valid, &mut sink).unwrap();
    let expected_delivery = Decision::expected(c, &expected, proposal, &votes);
    assert_eq!(
        sink.delivered.as_slice(),
        std::slice::from_ref(&expected_delivery)
    );
    let decided = engine.d().clone();
    engine
        .receive(frame, Some(Status::Valid), &mut sink)
        .unwrap();
    assert_eq!(sink.delivered, [expected_delivery]);
    assert_eq!(engine.d(), &decided);
    assert_eq!(engine.d().step, Step::Decided);
    assert_eq!((engine.d().locked_round, engine.d().locked_id), lock);
    assert_eq!(engine.own_current(VoteKind::Precommit), Some(&authorized));
    assert_eq!(
        (
            observe.borrow().machine.signs,
            observe.borrow().machine.sends
        ),
        (signs, sends)
    );
}

#[test]
fn buffered_signer_errors_preserve_authorized_choice() {
    let mut cases = 0;
    for deadline in [false, true] {
        for after in [false, true] {
            for error in [
                Error::Inactive,
                Error::Config,
                Error::Stale,
                Error::Invalid,
                Error::Storage,
                Error::Corrupt,
                Error::Exhausted,
            ] {
                let c = config([1; 4]);
                let observation = Shared::default();
                let backend = Backend {
                    bytes: None,
                    attempts: 0,
                    fail: None,
                    observe: Some(observation.clone()),
                };
                let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
                let mut e = Engine::boot(store, keys()[3].clone(), c.clone()).unwrap();
                let mut sink = Effects {
                    failure: Cell::new(None),
                    observe: observation.clone(),
                    config: c.clone(),
                };
                e.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
                let h = header(&c, 0, None, b"pilot");
                e.receive(
                    ordinary(
                        None,
                        Some(Proposal {
                            header: &h,
                            body: b"pilot",
                        }),
                        &[],
                    ),
                    Some(Status::Valid),
                    &mut sink,
                )
                .unwrap();
                let mut voting = super::refinement_pilot::reference::State::default();
                voting.step(
                    super::refinement_pilot::reference::Input::Proposal(true),
                    [1; 4],
                    3,
                );
                for signer in [0, 1] {
                    voting.step(
                        super::refinement_pilot::reference::Input::Vote(
                            signer,
                            deadline && signer == 0,
                        ),
                        [1; 4],
                        3,
                    );
                    let v = vote(
                        &c,
                        signer,
                        0,
                        VoteKind::Prevote,
                        (deadline && signer == 0).then_some(h.content.id),
                    );
                    e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                        .unwrap();
                }
                voting.step(
                    if deadline {
                        super::refinement_pilot::reference::Input::Deadline
                    } else {
                        super::refinement_pilot::reference::Input::Vote(2, false)
                    },
                    [1; 4],
                    3,
                );
                observation.borrow_mut().legal = voting.precommit.map(|yes| Choice {
                    height: 4,
                    round: 0,
                    value: yes.then_some(h.content.id),
                });
                assert_eq!(observation.borrow().legal.unwrap().value, None);
                sink.failure.set(Some((after, error)));
                let v = vote(&c, 2, 0, VoteKind::Prevote, None);
                let result = if deadline {
                    e.elapse(c.timeouts.prevote, &mut sink)
                } else {
                    e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                };
                assert_eq!(result, Err(error));
                assert!(!e.is_active());
                assert!(observation.borrow().machine.halted);
                let conflicting: Vec<_> = (0..3)
                    .map(|i| vote(&c, i, 0, VoteKind::Prevote, Some(h.content.id)))
                    .collect();
                let group = Group {
                    kind: CertKind::Polka {
                        round: 0,
                        id: h.content.id,
                    },
                    votes: Votes::Dense(&conflicting),
                };
                let count = observation.borrow().events.len();
                let late = vote(&c, 2, 0, VoteKind::Prevote, Some(h.content.id));
                let result = if deadline {
                    e.receive(ordinary(Some(&late), None, &[]), None, &mut sink)
                } else {
                    e.receive(ordinary(None, None, &[group]), None, &mut sink)
                };
                assert_eq!(result, Err(Error::Inactive));
                assert_eq!(observation.borrow().events.len(), count);
                let store =
                    DurableStore::open_buffered(e.into_storage().into_backend(), LIMITS).unwrap();
                observation
                    .borrow_mut()
                    .event(Event::Restart(image(&store)));
                let mut recovered = Engine::recover(store, keys()[3].clone(), &mut sink).unwrap();
                if deadline {
                    // Replay only the original choices: the late quorum needs no equivocation.
                    for (signer, value) in
                        [(0, Some(h.content.id)), (1, None), (2, Some(h.content.id))]
                    {
                        let v = vote(&c, signer, 0, VoteKind::Prevote, value);
                        recovered
                            .receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                            .unwrap();
                    }
                    assert_eq!(recovered.d().valid_round, Some(0));
                    assert_eq!(recovered.d().locked_id, None);
                } else {
                    recovered
                        .receive(ordinary(None, None, &[group]), None, &mut sink)
                        .unwrap();
                }
                assert_eq!(
                    recovered
                        .own_current(VoteKind::Precommit)
                        .unwrap()
                        .content
                        .id,
                    None
                );
                assert!(observation.borrow().machine.signs >= 1);
                assert!(observation.borrow().machine.sends >= 1);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 28);
    eprintln!("P108 buffered signer-error/restart cases: {cases}");
}

#[test]
fn buffered_late_certificate_retains_earlier_lock_across_failed_writes() {
    use super::refinement_pilot::reference::spec as model;
    let mut failures = 0;
    let mut complete = 0;
    for lands in [false, true] {
        for cut in 0..4 {
            let c = config([1; 4]);
            let backend = Backend {
                bytes: None,
                attempts: 0,
                fail: None,
                observe: None,
            };
            let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
            let mut e = Engine::boot(store, keys()[3].clone(), c.clone()).unwrap();
            let mut warmup = Out::default();
            e.init(&c, BftHeight64(4), 0, &mut warmup).unwrap();
            let a = header(&c, 0, None, b"A");
            e.receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &a,
                        body: b"A",
                    }),
                    &[],
                ),
                Some(Status::Valid),
                &mut warmup,
            )
            .unwrap();
            for signer in [0, 1] {
                let v = vote(&c, signer, 0, VoteKind::Prevote, Some(a.content.id));
                e.receive(ordinary(Some(&v), None, &[]), None, &mut warmup)
                    .unwrap();
            }
            assert_eq!(e.d().locked_round, Some(0));
            for signer in [0, 1] {
                let v = vote(&c, signer, 0, VoteKind::Precommit, None);
                e.receive(ordinary(Some(&v), None, &[]), None, &mut warmup)
                    .unwrap();
            }
            e.elapse(c.timeouts.precommit, &mut warmup).unwrap();
            assert_eq!(e.d().round, 1);
            e.checkpoint().unwrap();
            let observation = Shared::default();
            observation
                .borrow_mut()
                .event(Event::Installed(image(&e.store).unwrap()));
            let mut backend = e.store.into_backend();
            backend.observe = Some(observation.clone());
            e.store = DurableStore::open_buffered(backend, LIMITS).unwrap();
            let mut sink = Effects {
                failure: Cell::new(None),
                observe: observation.clone(),
                config: c.clone(),
            };
            let old = model::Certified { round: 0, value: 1 };
            let mut voting = model::State::new(1, Some(old), Some(old));
            voting
                .step(
                    model::Input::Proposal(
                        model::Proposal {
                            header: 2,
                            generation: 0,
                            value: 2,
                            prior: None,
                            justified: false,
                        },
                        Some(true),
                    ),
                    [1; 4],
                    Some(3),
                    true,
                )
                .unwrap();
            let b = header(&c, 1, None, b"B");
            e.receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &b,
                        body: b"B",
                    }),
                    &[],
                ),
                Some(Status::Valid),
                &mut sink,
            )
            .unwrap();
            for signer in [0, 1] {
                voting
                    .step(
                        model::Input::Prevote(signer, Some(2)),
                        [1; 4],
                        Some(3),
                        true,
                    )
                    .unwrap();
                let v = vote(&c, signer, 1, VoteKind::Prevote, Some(b.content.id));
                e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                    .unwrap();
            }
            voting
                .step(model::Input::PrevoteExpired, [1; 4], Some(3), true)
                .unwrap();
            observation.borrow_mut().legal = voting.precommit.map(|v| Choice {
                height: 4,
                round: 1,
                value: v.map(|value| {
                    if value == 1 {
                        a.content.id
                    } else {
                        b.content.id
                    }
                }),
            });
            assert_eq!(observation.borrow().legal.unwrap().value, None);
            e.elapse(c.timeouts.prevote + c.timeouts.inc_prevote, &mut sink)
                .unwrap();
            assert_eq!(e.d().step, Step::Precommit);
            e.checkpoint().unwrap();
            let mut backend = e.store.into_backend();
            backend.fail = Some((backend.attempts + cut, lands));
            e.store = DurableStore::open_buffered(backend, LIMITS).unwrap();
            voting
                .step(model::Input::Prevote(2, Some(2)), [1; 4], Some(3), true)
                .unwrap();
            assert_eq!(voting.valid, Some(model::Certified { round: 1, value: 2 }));
            assert_eq!(voting.lock, Some(old));
            let last = vote(&c, 2, 1, VoteKind::Prevote, Some(b.content.id));
            let result = e
                .receive(ordinary(Some(&last), None, &[]), None, &mut sink)
                .and_then(|_| e.checkpoint());
            match result {
                Err(Error::Storage) => {
                    failures += 1;
                    assert!(!e.is_active());
                }
                Ok(()) => {
                    complete += 1;
                }
                other => panic!("unexpected transition result: {other:?}"),
            }
            let mut backend = e.into_storage().into_backend();
            backend.fail = None;
            let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
            observation
                .borrow_mut()
                .event(Event::Restart(image(&store)));
            let mut recovered = Engine::recover(store, keys()[3].clone(), &mut sink).unwrap();
            for signer in [0, 1, 2] {
                let v = vote(&c, signer, 1, VoteKind::Prevote, Some(b.content.id));
                recovered
                    .receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                    .unwrap();
            }
            recovered.checkpoint().unwrap();
            let d = recovered.d();
            assert_eq!(d.locked_round.zip(d.locked_id), Some((0, a.content.id)));
            assert_eq!(d.valid_round, Some(1));
            assert_eq!(
                recovered.proposal(d.vc.unwrap().proposal).header.content.id,
                b.content.id
            );
            assert_eq!(
                recovered
                    .own_current(VoteKind::Precommit)
                    .unwrap()
                    .content
                    .id,
                None
            );
            assert_eq!(
                observation.borrow().machine.signs,
                1,
                "late polka must not sign another precommit"
            );
        }
    }
    assert!(failures > 0 && complete > 0);
    eprintln!(
        "P108 buffered earlier-lock/late-valid: {failures} failures, {complete} complete transitions"
    );
}
