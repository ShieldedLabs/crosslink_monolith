//! Generic signer-error contract, including an uncertain result after signing.
//! The standard runtime's signer does not return such a post-sign error.
use super::*;
use std::cell::Cell;
struct Signer {
    kind: VoteKind,
    fail: Cell<bool>,
    after: bool,
    error: Error,
    calls: Cell<usize>,
    completed: Cell<usize>,
    out: Out,
}
impl Signer {
    fn complete<T>(&self, kind: Option<VoteKind>, sign: impl FnOnce() -> Result<T>) -> Result<T> {
        let signed = sign()?;
        if matches!(kind, Some(VoteKind::Prevote | VoteKind::Precommit)) {
            self.completed.set(self.completed.get() + 1);
        }
        Ok(signed)
    }
}
impl Sink for Signer {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if kind != Some(self.kind) {
            return self.complete(kind, sign);
        }
        if self.fail.replace(false) {
            if self.after {
                self.calls.set(self.calls.get() + 1);
                let _signed = self.complete(kind, sign)?;
            }
            return Err(self.error);
        }
        self.calls.set(self.calls.get() + 1);
        self.complete(kind, sign)
    }
    fn send(&mut self, t: Target, f: Frame<'_>) {
        self.out.send(t, f)
    }
    fn decided(&mut self, h: BftHeight64, p: Proposal<'_>, g: Group<'_>) {
        self.out.decided(h, p, g)
    }
}
#[test]
fn signer_error_requires_recovery_before_more_votes() {
    let mut completed = 0;
    for emission in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
        for after in [true, false] {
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
                let mut e =
                    Engine::boot(MemoryStore::default(), keys()[3].clone(), c.clone()).unwrap();
                e.set_emission(emission);
                let mut out = Out::default();
                e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
                let mut sink = Signer {
                    kind: VoteKind::Precommit,
                    fail: Cell::new(true),
                    after,
                    error,
                    calls: Cell::new(0),
                    completed: Cell::new(0),
                    out,
                };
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
                    let v = vote(&c, signer, 0, VoteKind::Prevote, None);
                    e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
                        .unwrap();
                }
                let last = vote(&c, 2, 0, VoteKind::Prevote, None);
                assert_eq!(
                    e.receive(ordinary(Some(&last), None, &[]), None, &mut sink),
                    Err(error)
                );
                assert_eq!(e.d().intents[2].unwrap().id, None);
                assert!(e.own_current(VoteKind::Precommit).is_none());
                let calls = sink.calls.get();
                // Authenticated Byzantine votes may equivocate. The local signer
                // must not choose a second value even against arbitrary peers.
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
                let result = e.receive(ordinary(None, None, &[group]), None, &mut sink);
                eprintln!(
                    "P108 signer error {error:?}, after_sign={after}, follow_up={result:?}, calls={}, intent={:?}",
                    sink.calls.get(),
                    e.d().intents[2].map(|v| v.id)
                );
                assert_eq!(
                    result,
                    Err(Error::Inactive),
                    "an uncertain signer result requires recovery"
                );
                assert_eq!(
                    sink.calls.get(),
                    calls,
                    "no later signer invocation before recovery"
                );
                assert!(!e.is_active());
                let mut recovered = Engine::recover_with_emission(
                    e.into_storage(),
                    keys()[3].clone(),
                    emission,
                    &mut sink,
                )
                .unwrap();
                assert_eq!(
                    recovered
                        .own_current(VoteKind::Precommit)
                        .unwrap()
                        .content
                        .id,
                    None
                );
                recovered
                    .receive(ordinary(None, None, &[group]), None, &mut sink)
                    .unwrap();
                assert_eq!(
                    recovered
                        .own_current(VoteKind::Precommit)
                        .unwrap()
                        .content
                        .id,
                    None
                );
                assert!(
                    sink.out
                        .sent
                        .iter()
                        .filter_map(|(_, v, _, _)| v.as_ref())
                        .filter(|v| v.content.kind == VoteKind::Precommit)
                        .all(|v| v.content.id.is_none())
                );
                completed += sink.completed.get();
            }
        }
    }
    assert_eq!(completed, 105);
    eprintln!("P108 completed signature calls: {completed}");
}

#[test]
fn entry_and_prevote_signer_errors_are_terminal_until_recovery() {
    let mut cases = 0;
    for emission in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
        for kind in [VoteKind::Enter, VoteKind::Prevote] {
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
                    let mut e =
                        Engine::boot(MemoryStore::default(), keys()[3].clone(), c.clone()).unwrap();
                    e.set_emission(emission);
                    let mut sink = Signer {
                        kind,
                        fail: Cell::new(true),
                        after,
                        error,
                        calls: Cell::new(0),
                        completed: Cell::new(0),
                        out: Out::default(),
                    };
                    let result = if kind == VoteKind::Enter {
                        e.init(&c, BftHeight64(4), 0, &mut sink).map(|_| ())
                    } else {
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
                    };
                    assert_eq!(result, Err(error));
                    assert!(!e.is_active());
                    let intent = e.d().intents[kind.index()].unwrap();
                    assert_eq!(intent.kind, kind);
                    assert!(e.store.own(kind).is_none());
                    let calls = sink.calls.get();
                    assert_eq!(e.elapse(1, &mut sink), Err(Error::Inactive));
                    assert_eq!(sink.calls.get(), calls);
                    let recovered = Engine::recover_with_emission(
                        e.into_storage(),
                        keys()[3].clone(),
                        emission,
                        &mut sink,
                    )
                    .unwrap();
                    let signed = recovered.store.own(kind).unwrap();
                    assert_eq!(signed.content, intent);
                    assert!(signed.verify(&c));
                    assert_eq!(sink.calls.get(), calls + 1);
                    assert!(recovered.is_active());
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 84);
    eprintln!("P108 entry/prevote signer-error cases: {cases}");
}

#[test]
fn honest_late_quorum_after_uncertain_nil_signing_requires_recovery() {
    let c = config([1; 4]);
    let (mut e, out) = engine(&c, 3, 4, 0);
    let mut sink = Signer {
        kind: VoteKind::Precommit,
        fail: Cell::new(true),
        after: true,
        error: Error::Inactive,
        calls: Cell::new(0),
        completed: Cell::new(0),
        out,
    };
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
    // All peers vote only once. One honest peer timed out without the body.
    for (signer, value) in [(0, Some(h.content.id)), (1, None)] {
        let v = vote(&c, signer, 0, VoteKind::Prevote, value);
        e.receive(ordinary(Some(&v), None, &[]), None, &mut sink)
            .unwrap();
    }
    assert_eq!(e.d().step, Step::Prevote);
    assert_eq!(
        e.elapse(c.timeouts.prevote, &mut sink),
        Err(Error::Inactive)
    );
    assert_eq!(e.d().intents[2].unwrap().id, None);
    let late = vote(&c, 2, 0, VoteKind::Prevote, Some(h.content.id));
    let result = e.receive(ordinary(Some(&late), None, &[]), None, &mut sink);
    eprintln!(
        "P108 honest late quorum before recovery: {result:?}; completed signatures {}",
        sink.completed.get()
    );
    assert_eq!(
        result,
        Err(Error::Inactive),
        "uncertain nil signature must prevent a later value signature"
    );
    let mut recovered = Engine::recover(e.into_storage(), keys()[3].clone(), &mut sink).unwrap();
    // Recovery discards volatile remote votes, so replay exactly the same choices.
    for (signer, value) in [(0, Some(h.content.id)), (1, None), (2, Some(h.content.id))] {
        let v = vote(&c, signer, 0, VoteKind::Prevote, value);
        recovered
            .receive(ordinary(Some(&v), None, &[]), None, &mut sink)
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
    assert_eq!(recovered.d().valid_round, Some(0));
    assert_eq!(recovered.d().locked_id, None);
    assert_eq!(sink.completed.get(), 3);
    eprintln!(
        "P108 honest late quorum completed signatures: {}",
        sink.completed.get()
    );
}
