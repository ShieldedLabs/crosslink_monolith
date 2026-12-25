//! Differential pilot. The independent reference is kept outside engine sources.
use super::*;
#[path = "refinement_pilot_adapter.rs"]
pub(super) mod reference;
use reference::{Input, State};

fn compare(e: &Engine<MemoryStore>, model: &State, out: &Out) {
    let value = body_id(b"pilot");
    assert_eq!(
        e.own_current(VoteKind::Prevote)
            .map(|v| v.content.id == Some(value)),
        model.prevote
    );
    assert_eq!(
        e.own_current(VoteKind::Precommit)
            .map(|v| v.content.id == Some(value)),
        model.precommit,
        "P108 precommit"
    );
    assert_eq!(e.d().locked_id, model.locked.then_some(value), "P108 lock");
    assert_eq!(e.d().locked_round, model.locked.then_some(0));
    assert_eq!(
        e.d().valid_round,
        model.certified.then_some(0),
        "P108 certificate"
    );
    assert_eq!(e.d().vc.is_some(), model.certified);
    assert_eq!(
        e.d().step,
        if model.precommit.is_some() {
            Step::Precommit
        } else {
            Step::Prevote
        }
    );
    for (_, vote, _, _) in &out.sent {
        if let Some(v) = vote
            .as_ref()
            .filter(|v| v.content.kind == VoteKind::Precommit)
        {
            assert_eq!(v.content.id, model.precommit.unwrap().then_some(value));
            if v.content.id.is_some() {
                assert!(model.locked);
            }
        }
    }
    assert!(out.decisions.is_empty());
}

#[test]
fn executable_precommit_lock_pilot() {
    let mut observations = 0;
    let weight_cases = super::refinement_pilot_cases::weights();
    for weights in weight_cases {
        if std::env::var_os("P108_TRACE_CASE").is_some() && weights != [2, 1, 1, 1] {
            continue;
        }
        eprintln!("P108 weights {weights:?}, completed observations {observations}");
        let c = config(weights);
        for initially_valid in [false, true] {
            for code in 0..27 {
                for order in [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ] {
                    for deadline_first in [false, true] {
                        if std::env::var_os("P108_TRACE_CASE").is_some() {
                            eprintln!(
                                "CASE {weights:?} {initially_valid} {code} {order:?} {deadline_first}"
                            );
                        }
                        let (mut e, mut out) = engine(&c, 3, 4, 0);
                        let mut model = State::default();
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
                            Some(if initially_valid {
                                Status::Valid
                            } else {
                                Status::Invalid
                            }),
                            &mut out,
                        )
                        .unwrap();
                        model.step(Input::Proposal(initially_valid), weights, 3);
                        compare(&e, &model, &out);
                        observations += 1;
                        let mut n = code;
                        let mut inputs = Vec::new();
                        for signer in 0..3 {
                            let trit = n % 3;
                            n /= 3;
                            if trit != 0 {
                                inputs.push(Input::Vote(signer, trit == 2));
                            }
                        }
                        inputs.sort_by_key(|input| match input {
                            Input::Vote(signer, _) => {
                                order.iter().position(|s| s == signer).unwrap()
                            }
                            _ => unreachable!(),
                        });
                        if deadline_first {
                            inputs.insert(0, Input::Deadline);
                        } else {
                            inputs.push(Input::Deadline);
                        }
                        inputs.push(Input::Proposal(true));
                        for input in inputs {
                            if std::env::var_os("P108_TRACE_CASE").is_some() {
                                eprintln!("INPUT {input:?}");
                            }
                            match input {
                                Input::Vote(signer, yes) => {
                                    let v = vote(
                                        &c,
                                        signer,
                                        0,
                                        VoteKind::Prevote,
                                        yes.then_some(h.content.id),
                                    );
                                    e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
                                        .unwrap();
                                }
                                Input::Deadline => {
                                    // Controlled expiration isolates this guard from unrelated periodic timers.
                                    let mut d = e.d().clone();
                                    d.timers[2] = Timer {
                                        active: true,
                                        remaining: 0,
                                        height: BftHeight64(4),
                                        round: 0,
                                    };
                                    e.commit(d).unwrap();
                                    e.drive(&mut out).unwrap();
                                }
                                Input::Proposal(_) => {
                                    let tag = e.body_tag(e.d().slot.unwrap());
                                    e.validity(tag, Status::Valid, &mut out).unwrap();
                                }
                            }
                            model.step(input, weights, 3);
                            compare(&e, &model, &out);
                            observations += 1;
                        }
                        if std::env::var_os("P108_TRACE_CASE").is_some() {
                            eprintln!("RECOVER");
                        }
                        let recovered = Engine::recover(
                            e.store.clone(),
                            keys()[3].clone(),
                            &mut Out::default(),
                        )
                        .unwrap();
                        assert_eq!(recovered.d().locked_id, e.d().locked_id);
                        assert_eq!(recovered.d().locked_round, e.d().locked_round);
                        assert_eq!(recovered.d().valid_round, e.d().valid_round);
                        assert_eq!(
                            recovered.own_current(VoteKind::Precommit),
                            e.own_current(VoteKind::Precommit)
                        );
                    }
                }
            }
        }
    }
    eprintln!("P108 pilot: {observations} successor/effect observations");
}

#[test]
fn precommit_lock_write_cuts() {
    let c = config([1; 4]);
    let id = body_id(b"pilot");
    let mut failed = 0;
    let mut succeeded = 0;
    for offset in 0..20 {
        let (mut e, mut out) = engine(&c, 3, 4, 0);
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
            &mut out,
        )
        .unwrap();
        let first = vote(&c, 0, 0, VoteKind::Prevote, Some(id));
        e.receive(ordinary(Some(&first), None, &[]), None, &mut out)
            .unwrap();
        assert!(e.own_current(VoteKind::Precommit).is_none());
        out.sent.clear();
        e.store.fail_at = Some(e.store.writes + offset);
        let last = vote(&c, 1, 0, VoteKind::Prevote, Some(id));
        let result = e.receive(ordinary(Some(&last), None, &[]), None, &mut out);
        match result {
            Err(Error::Storage) => {
                failed += 1;
                assert!(!e.active);
                let sent = out.sent.len();
                assert!(matches!(
                    e.receive(ordinary(Some(&last), None, &[]), None, &mut out),
                    Err(Error::Inactive)
                ));
                assert_eq!(out.sent.len(), sent, "no output after failed storage");
            }
            Ok(()) => succeeded += 1,
            other => panic!("unexpected write-cut outcome {other:?}"),
        }
        let d = e.store.descriptor().unwrap().clone();
        if d.locked_id.is_some() {
            assert_eq!(
                (d.locked_id, d.locked_round, d.valid_round),
                (Some(id), Some(0), Some(0))
            );
            assert_eq!(d.intents[2].unwrap().id, Some(id));
        }
        for (_, v, _, _) in &out.sent {
            if v.as_ref()
                .is_some_and(|v| v.content.kind == VoteKind::Precommit)
            {
                assert_eq!(
                    e.store.own(VoteKind::Precommit).unwrap().content.id,
                    Some(id)
                );
                assert_eq!(d.locked_id, Some(id));
            }
        }
        e.store.clear_fault();
        let saved = e.store.clone();
        let mut recovered_out = Out::default();
        let recovered = Engine::recover(saved, keys()[3].clone(), &mut recovered_out).unwrap();
        assert_eq!(recovered.d().locked_id, d.locked_id);
        assert_eq!(recovered.d().locked_round, d.locked_round);
        if let Some(v) = recovered.own_current(VoteKind::Precommit) {
            assert_eq!(v.content.id, Some(id));
            assert_eq!(recovered.d().locked_id, Some(id));
        }
    }
    assert!(failed > 0 && succeeded > 0);
    eprintln!("P108 write cuts: {failed} failures, {succeeded} complete transitions");
}

fn certified_case() -> (Engine<MemoryStore>, State, Out) {
    let weights = [1; 4];
    let c = config(weights);
    let (mut e, mut out) = engine(&c, 3, 4, 0);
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
        &mut out,
    )
    .unwrap();
    let mut model = State::default();
    model.step(Input::Proposal(true), weights, 3);
    for signer in [0, 1] {
        let v = vote(&c, signer, 0, VoteKind::Prevote, Some(h.content.id));
        e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
            .unwrap();
        model.step(Input::Vote(signer, true), weights, 3);
    }
    compare(&e, &model, &out);
    (e, model, out)
}

#[test]
#[should_panic(expected = "P108 lock")]
fn negative_missing_lock() {
    let (e, mut model, out) = certified_case();
    model.locked = false;
    compare(&e, &model, &out);
}

#[test]
#[should_panic(expected = "P108 precommit")]
fn negative_wrong_precommit() {
    let (e, mut model, out) = certified_case();
    model.precommit = Some(false);
    compare(&e, &model, &out);
}

#[test]
#[should_panic(expected = "P108 certificate")]
fn negative_missing_certificate() {
    let (e, mut model, out) = certified_case();
    model.certified = false;
    compare(&e, &model, &out);
}

mod boundaries {
    use super::reference::spec;
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    enum Event {
        Stage(VotingState),
        Flush(VotingState, Option<Vote>),
        Sign(VoteKind),
        Sent(Vote),
    }
    type Log = Rc<RefCell<Vec<Event>>>;
    struct Store {
        inner: MemoryStore,
        log: Log,
    }
    macro_rules! forward {
        ($($name:ident($($arg:ident:$ty:ty),*) );* $(;)?) => {$ (
            fn $name(&mut self,$($arg:$ty),*) -> Result<()> { self.inner.$name($($arg),*) }
        )*};
    }
    impl Storage for Store {
        fn flush(&mut self) -> Result<()> {
            self.inner.flush()?;
            if let Some(d) = self.inner.descriptor() {
                self.log.borrow_mut().push(Event::Flush(
                    VotingState::observed(d, &self.inner),
                    self.inner.own(VoteKind::Precommit).cloned(),
                ));
            }
            Ok(())
        }
        fn write_descriptor(&mut self, d: &Descriptor) -> Result<()> {
            self.inner.write_descriptor(d)?;
            self.log
                .borrow_mut()
                .push(Event::Stage(VotingState::observed(d, &self.inner)));
            Ok(())
        }
        fn config(&self) -> Option<&Config> {
            self.inner.config()
        }
        fn config_bank_hash(&self, i: usize) -> Option<Id> {
            self.inner.config_bank_hash(i)
        }
        fn descriptor(&self) -> Option<&Descriptor> {
            self.inner.descriptor()
        }
        fn body(&self, i: usize) -> &[u8] {
            self.inner.body(i)
        }
        fn header(&self, i: usize) -> Option<&Header> {
            self.inner.header(i)
        }
        fn region_header(&self, i: usize) -> Option<RegionHeader> {
            self.inner.region_header(i)
        }
        fn region_rows(&self, i: usize) -> &[Option<Vote>] {
            self.inner.region_rows(i)
        }
        fn own(&self, k: VoteKind) -> Option<&Vote> {
            self.inner.own(k)
        }
        fn own_header(&self) -> Option<&Header> {
            self.inner.own_header()
        }
        forward! {
            begin_config(i:usize,m:ConfigMeta);
            write_config_member(i:usize,r:usize,m:Member);
            seal_config_bank(i:usize,h:Id);
            write_body(i:usize,b:&[u8]);
            copy_body(a:usize,b:usize);
            write_header(i:usize,h:Header);
            publish_proposal(d:&Descriptor,h:Header);
            write_region_row(i:usize,r:usize,v:Option<Vote>);
            write_region_header(i:usize,h:RegionHeader);
            write_own(k:VoteKind,v:Vote);
            write_own_header(h:Header);
        }
    }
    struct Effects(Log);
    impl Sink for Effects {
        fn with_signing_permit<T>(
            &self,
            k: Option<VoteKind>,
            f: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            if k == Some(VoteKind::Precommit) {
                self.0.borrow_mut().push(Event::Sign(k.unwrap()));
            }
            f()
        }
        fn send(&mut self, _: Target, f: Frame<'_>) {
            if let Some(v) = f.outer.filter(|v| v.content.kind == VoteKind::Precommit) {
                self.0.borrow_mut().push(Event::Sent(v.clone()));
            }
        }
        fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
            panic!("no precommit quorum is delivered");
        }
    }
    #[test]
    fn precommit_lock_precedes_sign_and_send() {
        let c = config([1; 4]);
        let log = Log::default();
        let mut sink = Effects(log.clone());
        let mut e = Engine::boot(
            Store {
                inner: MemoryStore::default(),
                log: log.clone(),
            },
            keys()[3].clone(),
            c.clone(),
        )
        .unwrap();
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
        for signer in [0, 1] {
            let v = vote(&c, signer, 0, VoteKind::Prevote, Some(h.content.id));
            e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                .unwrap();
        }
        let events = log.borrow();
        let mut signs = 0;
        let mut sends = 0;
        for (i, event) in events.iter().enumerate() {
            match event {
                Event::Sign(VoteKind::Precommit) => {
                    signs += 1;
                    let (d, _) = events[..i]
                        .iter()
                        .rev()
                        .find_map(|e| {
                            if let Event::Flush(d, v) = e {
                                Some((d, v))
                            } else {
                                None
                            }
                        })
                        .expect("durability barrier before signing");
                    assert_eq!(d.lock, Some((0, h.content.id)));
                    assert_eq!(d.intent, Some(Some(h.content.id)));
                }
                Event::Sent(v) => {
                    sends += 1;
                    let (d, own) = events[..i]
                        .iter()
                        .rev()
                        .find_map(|e| {
                            if let Event::Flush(d, v) = e {
                                Some((d, v))
                            } else {
                                None
                            }
                        })
                        .expect("publication barrier before send");
                    assert_eq!(own.as_ref(), Some(v));
                    assert_eq!(d.lock.map(|(_, id)| id), v.content.id);
                    assert_eq!(signs, 1);
                }
                _ => {}
            }
        }
        assert_eq!((signs, sends), (1, 1));
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct VotingState {
        step: Step,
        lock: Option<(Round, Id)>,
        valid: Option<(Round, Id)>,
        intent: Option<Option<Id>>,
    }

    impl VotingState {
        fn observed(d: &Descriptor, store: &MemoryStore) -> Self {
            assert_eq!(d.locked_round.is_some(), d.locked_id.is_some());
            assert_eq!(d.valid_round.is_some(), d.vc.is_some());
            let valid = d.valid_round.zip(d.vc).map(|(round, vc)| {
                let value = store
                    .header(vc.proposal.index)
                    .expect("staged certified header")
                    .content
                    .id;
                assert_eq!(
                    store.region_header(vc.certificate.index).unwrap().kind,
                    CertKind::Polka { round, id: value }
                );
                let config = store.config().unwrap();
                let mut seen = [false; 4];
                let mut weight = 0u128;
                for vote in store.region_rows(vc.certificate.index).iter().flatten() {
                    let ballot = &vote.content;
                    let signer = ballot.signer as usize;
                    assert_eq!(
                        (ballot.height, ballot.round, ballot.kind, ballot.id),
                        (d.height, round, VoteKind::Prevote, Some(value))
                    );
                    assert!(!seen[signer], "duplicate signer in staged certificate");
                    seen[signer] = true;
                    weight += u128::from(config.members[signer].weight);
                }
                let total: u128 = config.members.iter().map(|m| u128::from(m.weight)).sum();
                assert!(3 * weight > 2 * total, "staged certificate lacks quorum");
                (round, value)
            });
            Self {
                step: d.step,
                lock: d.locked_round.zip(d.locked_id),
                valid,
                intent: d.intents[2].map(|intent| {
                    assert_eq!(
                        (intent.height, intent.round, intent.kind),
                        (d.height, d.round, VoteKind::Precommit)
                    );
                    intent.id
                }),
            }
        }

        fn reference(model: &spec::State) -> Self {
            let certified = |c: spec::Certified| (c.round, value_id(c.value));
            Self {
                step: match model.phase {
                    spec::Phase::Propose => Step::Propose,
                    spec::Phase::Prevote => Step::Prevote,
                    spec::Phase::Precommit => Step::Precommit,
                },
                lock: model.lock.map(certified),
                valid: model.valid.map(certified),
                intent: model.precommit.map(|v| v.map(value_id)),
            }
        }
    }

    fn value_id(value: spec::Value) -> Id {
        body_id(match value {
            1 => b"A",
            2 => b"B",
            _ => panic!("unknown fixture value"),
        })
    }

    fn compare_boundaries(
        events: &[Event],
        start: VotingState,
        end: VotingState,
        choice: Option<Option<Id>>,
    ) -> std::result::Result<(), &'static str> {
        let mut previous = start;
        let mut observed = Vec::new();
        let mut durable = None;
        let (mut signed, mut sent) = (false, false);
        for event in events {
            match event {
                Event::Stage(state) if *state != previous => {
                    previous = *state;
                    observed.push(*state);
                }
                Event::Flush(state, own) => {
                    if *state != previous {
                        return Err("flush did not install the staged voting state");
                    }
                    durable = Some((*state, own.as_ref()));
                }
                Event::Sign(VoteKind::Precommit) => {
                    let state = durable.ok_or("precommit signed before a flush")?.0;
                    if signed
                        || choice.is_none()
                        || state.intent != choice
                        || state.lock != end.lock
                        || state.valid != end.valid
                    {
                        return Err("precommit signed without the reference lock and intent");
                    }
                    signed = true;
                }
                Event::Sent(vote) => {
                    if sent
                        || !signed
                        || choice != Some(vote.content.id)
                        || durable != Some((end, Some(vote)))
                    {
                        return Err("precommit sent before the signed state was installed");
                    }
                    sent = true;
                }
                _ => {}
            }
        }
        let mut expected = Vec::new();
        if choice == Some(None) {
            // The nil choice is durably reserved while the Rust step is still
            // prevote. Materialization and phase promotion follow the reservation.
            expected.push(VotingState {
                intent: Some(None),
                ..start
            });
        }
        if end != start {
            expected.push(end);
        }
        if observed != expected || (signed, sent) != (choice.is_some(), choice.is_some()) {
            return Err("staged transitions or emitted effects differ from the reference");
        }
        Ok(())
    }

    fn compare_reaction(
        engine: &mut Engine<Store>,
        model: &mut spec::State,
        sink: &mut Effects,
        input: spec::Input,
        action: impl FnOnce(&mut Engine<Store>, &mut Effects) -> Result<()>,
    ) -> Vec<Event> {
        let start = VotingState::reference(model);
        assert_eq!(
            VotingState::observed(engine.d(), &engine.store.inner),
            start
        );
        let effects = model.step(input, [1; 4], Some(3), true).unwrap();
        let choice = effects.iter().find_map(|effect| match effect {
            spec::Effect::Precommit(value) => Some(value.map(value_id)),
            _ => None,
        });
        let end = VotingState::reference(model);
        sink.0.borrow_mut().clear();
        action(engine, sink).unwrap();
        let events = sink.0.borrow().clone();
        compare_boundaries(&events, start, end, choice).unwrap();
        assert_eq!(VotingState::observed(engine.d(), &engine.store.inner), end);
        events
    }

    #[test]
    fn precommit_working_states_refine_value_nil_and_late_quorum() {
        for nil_first in [false, true] {
            let c = config([1; 4]);
            let log = Log::default();
            let mut sink = Effects(log.clone());
            let store = Store {
                inner: MemoryStore::default(),
                log,
            };
            let mut engine = Engine::boot(store, keys()[3].clone(), c.clone()).unwrap();
            engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
            let mut model = spec::State::new(0, None, None);
            let proposal = |engine: &mut Engine<Store>,
                            model: &mut spec::State,
                            sink: &mut Effects,
                            value,
                            bytes| {
                let signed = header(&c, model.round, None, bytes);
                engine
                    .receive(
                        ordinary(
                            None,
                            Some(Proposal {
                                header: &signed,
                                body: bytes,
                            }),
                            &[],
                        ),
                        Some(Status::Valid),
                        sink,
                    )
                    .unwrap();
                let tag = engine.body_tag(engine.d().slot.unwrap());
                assert_eq!(tag.header, signed.identity(&c));
                model
                    .step(
                        spec::Input::Proposal(
                            spec::Proposal {
                                header: value,
                                generation: tag.generation,
                                value,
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
            };
            proposal(&mut engine, &mut model, &mut sink, 1, b"A");
            let prevote = |engine: &mut Engine<Store>,
                           model: &mut spec::State,
                           sink: &mut Effects,
                           signer,
                           value| {
                let ballot = vote(
                    &c,
                    signer,
                    model.round,
                    VoteKind::Prevote,
                    Some(value_id(value)),
                );
                compare_reaction(
                    engine,
                    model,
                    sink,
                    spec::Input::Prevote(signer, Some(value)),
                    |engine, sink| engine.receive(ordinary(Some(&ballot), None, &[]), None, sink),
                )
            };
            prevote(&mut engine, &mut model, &mut sink, 0, 1);
            prevote(&mut engine, &mut model, &mut sink, 1, 1);
            for signer in [0, 1] {
                let ballot = vote(&c, signer, 0, VoteKind::Precommit, None);
                engine
                    .receive(ordinary(Some(&ballot), None, &[]), None, &mut sink)
                    .unwrap();
            }
            engine.elapse(c.timeouts.precommit, &mut sink).unwrap();
            model.enter_round(1);
            proposal(&mut engine, &mut model, &mut sink, 2, b"B");
            for signer in [0, 1] {
                prevote(&mut engine, &mut model, &mut sink, signer, 2);
            }
            let earlier_lock = model.lock;
            if nil_first {
                let start = VotingState::reference(&model);
                let mut events = compare_reaction(
                    &mut engine,
                    &mut model,
                    &mut sink,
                    spec::Input::PrevoteExpired,
                    |engine, sink| engine.elapse(c.timeouts.prevote + c.timeouts.inc_prevote, sink),
                );
                assert_eq!(model.precommit, Some(None));
                assert_eq!(model.lock, earlier_lock);
                let premature = events
                    .iter()
                    .position(|e| matches!(e, Event::Sign(_)))
                    .unwrap();
                events.swap(0, premature);
                assert!(
                    compare_boundaries(&events, start, VotingState::reference(&model), Some(None))
                        .is_err()
                );
            }
            let start = VotingState::reference(&model);
            let mut events = prevote(&mut engine, &mut model, &mut sink, 2, 2);
            let end = VotingState::reference(&model);
            assert_eq!(model.valid, Some(spec::Certified { round: 1, value: 2 }));
            let choice = if nil_first {
                assert_eq!(model.precommit, Some(None));
                assert_eq!(model.lock, earlier_lock);
                None
            } else {
                assert_eq!(model.precommit, Some(Some(2)));
                assert_eq!(model.lock, model.valid);
                Some(Some(value_id(2)))
            };
            let stage = events
                .iter_mut()
                .find_map(|e| match e {
                    Event::Stage(state) if *state == end => Some(state),
                    _ => None,
                })
                .expect("the certified value is staged");
            stage.lock = if nil_first { end.valid } else { start.lock };
            assert!(compare_boundaries(&events, start, end, choice).is_err());
        }
    }
}

#[test]
fn precommit_lock_respects_current_host_participation() {
    struct Gate {
        allowed: bool,
        out: Out,
    }
    impl Sink for Gate {
        fn send(&mut self, t: Target, f: Frame<'_>) {
            self.out.send(t, f)
        }
        fn decided(&mut self, h: BftHeight64, p: Proposal<'_>, g: Group<'_>) {
            self.out.decided(h, p, g)
        }
        fn votes_for(&mut self, _: Proposal<'_>) -> bool {
            self.allowed
        }
    }
    for deadline in [false, true] {
        let weights = [1; 4];
        let c = config(weights);
        let (mut e, out) = engine(&c, 3, 4, 0);
        let mut gate = Gate { allowed: true, out };
        let mut model = State::default();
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
            &mut gate,
        )
        .unwrap();
        model.step(Input::Proposal(true), weights, 3);
        gate.allowed = false;
        for signer in [0, 1] {
            let v = vote(&c, signer, 0, VoteKind::Prevote, Some(h.content.id));
            e.receive(ordinary(Some(&v), None, &[]), None, &mut gate)
                .unwrap();
            model.step_with_policy(Input::Vote(signer, true), weights, 3, false);
            compare(&e, &model, &gate.out);
        }
        if deadline {
            let mut d = e.d().clone();
            d.timers[2] = Timer {
                active: true,
                remaining: 0,
                height: BftHeight64(4),
                round: 0,
            };
            e.commit(d).unwrap();
            e.drive(&mut gate).unwrap();
            model.step_with_policy(Input::Deadline, weights, 3, false);
            compare(&e, &model, &gate.out);
        }
        gate.allowed = true;
        let tag = e.body_tag(e.d().slot.unwrap());
        e.validity(tag, Status::Valid, &mut gate).unwrap();
        model.step_with_policy(Input::Proposal(true), weights, 3, true);
        compare(&e, &model, &gate.out);
    }
}
