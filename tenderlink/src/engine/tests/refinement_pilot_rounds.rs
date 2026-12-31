//! Reachable earlier locks, competing values, policy and real online timers.
use super::refinement_pilot::reference::spec as model;
use super::*;
struct Output {
    allowed: bool,
    out: Out,
    validation: Option<(u8, BodyTag)>,
}
#[derive(Clone, Copy, Debug)]
enum Action {
    Proposal {
        value: model::Value,
        prior: Option<u64>,
        status: Option<bool>,
    },
    Prevote(usize, Option<model::Value>),
    Validity(bool),
    PrevoteExpired,
}
impl Sink for Output {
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
fn bytes(value: model::Value) -> &'static [u8] {
    match value {
        1 => b"A",
        2 => b"B",
        _ => panic!("unknown abstract value"),
    }
}
fn id(value: model::Value) -> Id {
    body_id(bytes(value))
}
fn certified(v: model::Certified) -> (u64, Id) {
    (v.round, id(v.value))
}
pub(super) fn compare(e: &Engine<MemoryStore>, m: &model::State, member: bool) {
    let d = e.d();
    assert_eq!(d.round, m.round);
    assert_eq!(
        d.step,
        match m.phase {
            model::Phase::Propose => Step::Propose,
            model::Phase::Prevote => Step::Prevote,
            model::Phase::Precommit => Step::Precommit,
        }
    );
    assert_eq!(d.locked_round.zip(d.locked_id), m.lock.map(certified));
    let valid = d
        .valid_round
        .zip(d.vc.map(|vc| e.proposal(vc.proposal).header.content.id));
    assert_eq!(valid, m.valid.map(certified));
    if let Some(p) = m.proposal {
        let slot = d.slot.expect("reference proposal is held");
        let header = e.proposal(slot).header.content;
        assert_eq!(
            (header.round, header.id, header.valid_round),
            (m.round, id(p.value), p.prior)
        );
        let status = if e.asking[slot.index] {
            None
        } else {
            Some(d.statuses[slot.index] == Status::Valid)
        };
        assert_eq!(status, m.validity, "per-header validity knowledge");
        assert_eq!(d.justified, p.justified, "retained prior-round evidence");
    }
    for (kind, expected) in [
        (VoteKind::Prevote, m.prevote),
        (VoteKind::Precommit, m.precommit),
    ] {
        let expected = if member {
            expected.map(|v| v.map(id))
        } else {
            None
        };
        assert_eq!(
            e.own_current(kind).map(|v| v.content.id),
            expected,
            "own {kind:?}"
        );
    }
}
fn act(
    c: &Config,
    e: &mut Engine<MemoryStore>,
    m: &mut model::State,
    out: &mut Output,
    action: Action,
    me: Option<usize>,
) {
    let weights = std::array::from_fn(|i| c.members[i].weight);
    let before = out.out.sent.len();
    let input = match action {
        Action::Proposal {
            value,
            prior,
            status,
        } => {
            let h = header(c, m.round, prior, bytes(value));
            let proof = prior.map(|prior| {
                let vc = e.d().vc.expect("re-proposal case retained a real polka");
                let group = e.group(vc.certificate);
                assert!(matches!(
                    group.kind,
                    CertKind::Polka { round, id: body } if round == prior && body == id(value)
                ));
                (group.kind, group.votes.iter().cloned().collect::<Vec<_>>())
            });
            let groups: Vec<_> = proof
                .as_ref()
                .map(|(kind, rows)| Group {
                    kind: *kind,
                    votes: Votes::Dense(rows),
                })
                .into_iter()
                .collect();
            e.receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &h,
                        body: bytes(value),
                    }),
                    &groups,
                ),
                status.map(|s| if s { Status::Valid } else { Status::Invalid }),
                out,
            )
            .unwrap();
            let tag = e.body_tag(e.d().slot.expect("scripted proposal is retained"));
            assert_eq!(tag.height, BftHeight64(4));
            assert_eq!(tag.header, h.identity(c));
            // These scripts use one signed header per round, including when a
            // later round reuses the same value.
            let header = u8::try_from(m.round + 1).unwrap();
            out.validation = Some((header, tag));
            model::Input::Proposal(
                model::Proposal {
                    header,
                    generation: tag.generation,
                    value,
                    prior,
                    justified: prior.is_some(),
                },
                status,
            )
        }
        Action::Prevote(signer, value) => {
            let v = vote(c, signer, m.round, VoteKind::Prevote, value.map(id));
            e.receive(ordinary(Some(&v), None, &[]), None, out).unwrap();
            model::Input::Prevote(signer, value)
        }
        Action::Validity(yes) => {
            let (header, tag) = out.validation.expect("proposal acquired before reply");
            e.validity(tag, if yes { Status::Valid } else { Status::Invalid }, out)
                .unwrap();
            model::Input::Validity(header, tag.generation, yes)
        }
        Action::PrevoteExpired => {
            e.elapse(c.timeouts.prevote + m.round * c.timeouts.inc_prevote, out)
                .unwrap();
            model::Input::PrevoteExpired
        }
    };
    let expected = m.step(input, weights, me, out.allowed).unwrap();
    compare(e, m, me.is_some());
    let expected: Vec<_> = expected
        .into_iter()
        .filter_map(|effect| match effect {
            model::Effect::Prevote(v) | model::Effect::ReplayPrevote(v) => {
                Some((VoteKind::Prevote, v.map(id)))
            }
            model::Effect::Precommit(v) => Some((VoteKind::Precommit, v.map(id))),
            _ => None,
        })
        .collect();
    let actual: Vec<_> = out.out.sent[before..]
        .iter()
        .filter_map(|(_, v, _, _)| {
            v.as_ref()
                .filter(|v| {
                    v.content.round == m.round
                        && matches!(v.content.kind, VoteKind::Prevote | VoteKind::Precommit)
                })
                .map(|v| (v.content.kind, v.content.id))
        })
        .collect();
    assert_eq!(actual, expected, "ordered vote effects for {input:?}");
}
#[test]
fn refinement_two_round_locks_and_effects() {
    let weights: Vec<[u64; 4]> = if std::env::var_os("P108_SMALL").is_some() {
        vec![[1; 4], [1, 1, 2, 2], [3, 1, 1, 1]]
    } else {
        super::refinement_pilot_cases::weights()
    };
    let mut observations = 0;
    for weights in weights {
        for observer in [false, true] {
            for next_value in [1, 2] {
                for remote_value in [Some(next_value), None] {
                    for late in [false, true] {
                        let c = config(weights);
                        // The scripts reach round 2, and this finalizer proposes in none of its rounds.
                        let voter = c.proposer(BftHeight64(4), 3);
                        let key = if observer {
                            SigningKey::from([99; 32])
                        } else {
                            keys()[voter].clone()
                        };
                        let me = (!observer).then_some(voter);
                        let mut e =
                            Engine::boot(MemoryStore::default(), key.clone(), c.clone()).unwrap();
                        let mut out = Output {
                            allowed: true,
                            out: Out::default(),
                            validation: None,
                        };
                        e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
                        let mut m = model::State::new(0, None, None);
                        act(
                            &c,
                            &mut e,
                            &mut m,
                            &mut out,
                            Action::Proposal {
                                value: 1,
                                prior: None,
                                status: Some(true),
                            },
                            me,
                        );
                        let (old_header, old_tag) = out.validation.unwrap();
                        for signer in 0..4 {
                            if Some(signer) != me {
                                act(
                                    &c,
                                    &mut e,
                                    &mut m,
                                    &mut out,
                                    Action::Prevote(signer, Some(1)),
                                    me,
                                );
                            }
                        }
                        assert_eq!(m.lock, Some(model::Certified { round: 0, value: 1 }));
                        // A mixed precommit quorum is legitimate round-entry evidence.
                        // The reference assumes entry evidence; the real engine verifies it.
                        for signer in 0..4 {
                            if Some(signer) != me {
                                let v = vote(&c, signer, 0, VoteKind::Precommit, None);
                                e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
                                    .unwrap();
                            }
                        }
                        e.elapse(c.timeouts.precommit, &mut out).unwrap();
                        m.enter_round(1);
                        compare(&e, &m, me.is_some());
                        act(
                            &c,
                            &mut e,
                            &mut m,
                            &mut out,
                            Action::Proposal {
                                value: next_value,
                                prior: None,
                                status: Some(true),
                            },
                            me,
                        );
                        if next_value == 1 {
                            let (current_header, current_tag) = out.validation.unwrap();
                            assert_ne!(old_header, current_header);
                            assert_ne!(old_tag.header, current_tag.header);
                            let before = m.clone();
                            let descriptor_before = e.d().clone();
                            let sent_before = out.out.sent.len();
                            // Equal bodies under different signed headers cannot share
                            // replies. The second input isolates the header check by
                            // holding the current generation fixed.
                            for tag in [
                                old_tag,
                                BodyTag {
                                    generation: current_tag.generation,
                                    ..old_tag
                                },
                            ] {
                                assert_eq!(
                                    m.step(
                                        model::Input::Validity(old_header, tag.generation, true),
                                        weights,
                                        me,
                                        out.allowed
                                    ),
                                    Err("validity for stale acquisition")
                                );
                                assert_eq!(
                                    e.validity(tag, Status::Valid, &mut out),
                                    Err(Error::Stale)
                                );
                                assert_eq!(m, before);
                                assert_eq!(e.d(), &descriptor_before);
                                assert_eq!(out.out.sent.len(), sent_before);
                                compare(&e, &m, me.is_some());
                            }
                        }
                        out.allowed = !late;
                        for signer in 0..4 {
                            if Some(signer) != me {
                                act(
                                    &c,
                                    &mut e,
                                    &mut m,
                                    &mut out,
                                    Action::Prevote(signer, remote_value),
                                    me,
                                );
                            }
                        }
                        act(&c, &mut e, &mut m, &mut out, Action::PrevoteExpired, me);
                        if late {
                            out.allowed = true;
                            act(&c, &mut e, &mut m, &mut out, Action::Validity(true), me);
                        }
                        e = Engine::recover(e.store.clone(), key.clone(), &mut out).unwrap();
                        compare(&e, &m, me.is_some());
                        if late
                            && next_value == 2
                            && remote_value == Some(2)
                            && m.valid == Some(model::Certified { round: 1, value: 2 })
                        {
                            for signer in 0..4 {
                                if Some(signer) != me {
                                    let v = vote(&c, signer, 1, VoteKind::Precommit, None);
                                    e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
                                        .unwrap();
                                }
                            }
                            e.elapse(c.timeouts.precommit + c.timeouts.inc_precommit, &mut out)
                                .unwrap();
                            m.enter_round(2);
                            compare(&e, &m, me.is_some());
                            act(
                                &c,
                                &mut e,
                                &mut m,
                                &mut out,
                                Action::Proposal {
                                    value: 2,
                                    prior: Some(1),
                                    status: Some(true),
                                },
                                me,
                            );
                            for signer in 0..4 {
                                if Some(signer) != me {
                                    act(
                                        &c,
                                        &mut e,
                                        &mut m,
                                        &mut out,
                                        Action::Prevote(signer, Some(2)),
                                        me,
                                    );
                                }
                            }
                            compare(
                                &Engine::recover(e.store.clone(), key, &mut out).unwrap(),
                                &m,
                                me.is_some(),
                            );
                        }
                        observations += 1;
                    }
                }
            }
        }
    }
    eprintln!("P108 multi-round cases: {observations}");
}

#[test]
fn duplicate_header_preserves_final_validity() {
    for pending in [false, true] {
        let c = config([1; 4]);
        let (mut e, out) = engine(&c, 3, 4, 0);
        let mut out = Output {
            allowed: true,
            out,
            validation: None,
        };
        let mut m = model::State::new(0, None, None);
        act(
            &c,
            &mut e,
            &mut m,
            &mut out,
            Action::Proposal {
                value: 1,
                prior: None,
                status: (!pending).then_some(true),
            },
            Some(3),
        );
        if pending {
            act(
                &c,
                &mut e,
                &mut m,
                &mut out,
                Action::Validity(true),
                Some(3),
            );
        }
        for status in [Some(false), None, Some(true)] {
            act(
                &c,
                &mut e,
                &mut m,
                &mut out,
                Action::Proposal {
                    value: 1,
                    prior: None,
                    status,
                },
                Some(3),
            );
            assert_eq!(m.validity, Some(true));
        }
        let before = m.clone();
        let (header, tag) = out.validation.expect("proposal acquired before reply");
        assert_eq!(
            m.step(
                model::Input::Validity(header, tag.generation, false),
                [1; 4],
                Some(3),
                true
            ),
            Err("validity downgrade")
        );
        assert_eq!(m, before);
        assert_eq!(
            e.validity(tag, Status::Invalid, &mut out),
            Err(Error::Invalid)
        );
        compare(&e, &m, true);
    }
}
