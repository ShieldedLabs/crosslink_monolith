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
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    enum Event {
        Flush(Descriptor, Option<Vote>),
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
                    d.clone(),
                    self.inner.own(VoteKind::Precommit).cloned(),
                ));
            }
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
            write_descriptor(d:&Descriptor);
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
                    assert_eq!(d.locked_id, Some(h.content.id));
                    assert_eq!(d.locked_round, Some(0));
                    assert_eq!(d.intents[2].unwrap().id, Some(h.content.id));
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
                    assert_eq!(d.locked_id, v.content.id);
                    assert_eq!(signs, 1);
                }
                _ => {}
            }
        }
        assert_eq!((signs, sends), (1, 1));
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
