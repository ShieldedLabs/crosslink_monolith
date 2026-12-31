//! Bounded, two-value exploration of the canonical rule interpreter itself.
//! Endpoint correspondence with Rust is a separate test, not implied by this one.
#[path = "spec.rs"]
mod spec;
use self::spec::{Certified, Effect, Input, Phase, Proposal, State};
use std::collections::{HashSet, VecDeque};
#[test]
fn canonical_two_value_reference_safety() {
    let mut max_depth = 0;
    let mut states = 0;
    let mut transitions = 0;
    let mut invalid = 0;
    let a0 = Some(Certified { round: 0, value: 1 });
    let b0 = Some(Certified { round: 0, value: 2 });
    let a1 = Some(Certified { round: 1, value: 1 });
    let b1 = Some(Certified { round: 1, value: 2 });
    let starts = [
        (0, None, None),
        (1, None, a0),
        (1, None, b0),
        (1, a0, a0),
        (1, b0, b0),
        (2, a0, b1),
        (2, b0, a1),
        (2, a1, a1),
        (2, b1, b1),
    ];
    for weights in [
        [1; 4],
        [2, 1, 1, 1],
        [1, 1, 1, 3],
        [u64::MAX / 3 - 3, 1, 1, 1],
        [1, 1, 1, u64::MAX / 3 - 3],
    ] {
        for member in [None, Some(3)] {
            for (round, lock, valid) in starts {
                let initial = State::new(round, lock, valid);
                let mut queue = VecDeque::from([(initial.clone(), 0)]);
                let mut seen = HashSet::from([initial]);
                let mut inputs = vec![
                    Input::ProposeExpired,
                    Input::PrevoteExpired,
                    Input::Poll,
                    Input::Validity(1, 0, false),
                    Input::Validity(1, 0, true),
                    Input::Validity(2, 0, false),
                    Input::Validity(2, 0, true),
                ];
                for value in [1, 2] {
                    for validity in [None, Some(false), Some(true)] {
                        inputs.push(Input::Proposal(
                            Proposal {
                                header: value,
                                generation: 0,
                                value,
                                prior: None,
                                justified: false,
                            },
                            validity,
                        ));
                    }
                    for prior in 0..round {
                        for justified in [false, true] {
                            inputs.push(Input::Proposal(
                                Proposal {
                                    header: value,
                                    generation: 0,
                                    value,
                                    prior: Some(prior),
                                    justified,
                                },
                                Some(true),
                            ));
                        }
                    }
                }
                // Local authenticated votes come only from the interpreter.
                for signer in 0..3 {
                    for value in [None, Some(1), Some(2)] {
                        inputs.push(Input::Prevote(signer, value));
                    }
                }
                while let Some((before, depth)) = queue.pop_front() {
                    max_depth = max_depth.max(depth);
                    for input in &inputs {
                        for allowed in [false, true] {
                            transitions += 1;
                            let mut after = before.clone();
                            let effects = match after.step(*input, weights, member, allowed) {
                                Ok(effects) => effects,
                                Err(_) => {
                                    invalid += 1;
                                    assert_eq!(
                                        after, before,
                                        "rejected reference input changed state"
                                    );
                                    continue;
                                }
                            };
                            if before.precommit.is_some() {
                                assert_eq!(
                                    after.precommit, before.precommit,
                                    "changed same-round vote"
                                );
                            }
                            if after.lock != before.lock {
                                // One input can first leave propose, then adopt an already observed polka.
                                assert!(
                                    matches!(before.phase, Phase::Propose | Phase::Prevote),
                                    "lock changed after precommit"
                                );
                                assert!(before.precommit.is_none());
                                let locked =
                                    after.lock.expect("a lock is never cleared in this scope");
                                assert_eq!(locked.round, round);
                                assert_eq!(after.valid, Some(locked));
                                assert_eq!(after.phase, Phase::Precommit);
                                if member.is_some() {
                                    assert_eq!(after.precommit, Some(Some(locked.value)));
                                }
                                let lock_at = effects
                                    .iter()
                                    .position(|e| *e == Effect::Lock(locked))
                                    .unwrap();
                                if member.is_some() {
                                    let vote_at = effects
                                        .iter()
                                        .position(|e| *e == Effect::Precommit(Some(locked.value)))
                                        .unwrap();
                                    assert!(lock_at < vote_at);
                                }
                            }
                            if let Some(valid) = after.valid.filter(|v| v.round == round) {
                                let yes: u128 = weights
                                    .iter()
                                    .zip(after.votes)
                                    .filter(|(_, v)| *v == Some(Some(valid.value)))
                                    .map(|(&w, _)| u128::from(w))
                                    .sum();
                                let total: u128 = weights.iter().map(|&w| u128::from(w)).sum();
                                assert!(3 * yes > 2 * total, "certification without quorum");
                            }
                            if member.is_none() {
                                assert_eq!((after.prevote, after.precommit), (None, None));
                                assert!(!effects.iter().any(|e| matches!(
                                    e,
                                    Effect::Approval(_)
                                        | Effect::Prevote(_)
                                        | Effect::Precommit(_)
                                        | Effect::ReplayPrevote(_)
                                )));
                            }
                            if seen.insert(after.clone()) {
                                queue.push_back((after, depth + 1));
                            }
                        }
                    }
                }
                assert!(
                    seen.len() < 200_000,
                    "review exploration size before broadening the bound"
                );
                states += seen.len();
            }
        }
    }
    assert!(invalid > 0);
    eprintln!(
        "P108 canonical two-value reference: {states} states, {transitions} transitions, {invalid} rejected inputs; closed graph, max shortest path {max_depth}"
    );
}

#[path = "effects.rs"]
mod effects;

#[path = "validation_effects.rs"]
mod validation_effects;

mod validation_effect_controls {
    use super::validation_effects::*;

    const ORIGINAL: RequestId = RequestId {
        height: 4,
        header: [1; 32],
        generation: 1,
    };
    const REACQUIRED: RequestId = RequestId {
        generation: 2,
        ..ORIGINAL
    };

    #[test]
    fn stale_completion_preserves_pending_and_fresh_completion_decides() {
        let mut model = Machine::default();
        model.set_live(Live {
            current: Some(ORIGINAL),
            pending: None,
        });
        model.submit(ORIGINAL).unwrap();
        model.set_live(Live {
            current: None,
            pending: Some(REACQUIRED),
        });
        assert!(model.submit(REACQUIRED).is_err());
        assert!(model.complete(REACQUIRED).is_err());
        assert_eq!(model.complete(ORIGINAL), Ok(Completion::Unchanged));
        assert!(model.push(REACQUIRED).is_err());

        model.submit(REACQUIRED).unwrap();
        assert_eq!(
            model.complete(REACQUIRED),
            Ok(Completion::Decided(REACQUIRED))
        );
        assert!(model.finish().is_err());
        assert!(model.acknowledge(REACQUIRED).is_err());
        assert!(model.push(ORIGINAL).is_err());
        model.push(REACQUIRED).unwrap();
        assert!(model.finish().is_err());
        assert!(model.push(REACQUIRED).is_err());
        assert!(model.acknowledge(ORIGINAL).is_err());
        model.acknowledge(REACQUIRED).unwrap();
        assert!(model.acknowledge(REACQUIRED).is_err());
        model.finish().unwrap();
    }

    #[test]
    fn one_outstanding_reply_can_serve_a_retained_pending_role() {
        let mut model = Machine::default();
        model.set_live(Live {
            current: Some(ORIGINAL),
            pending: None,
        });
        model.submit(ORIGINAL).unwrap();
        model.set_live(Live {
            current: None,
            pending: Some(ORIGINAL),
        });
        assert_eq!(model.complete(ORIGINAL), Ok(Completion::Decided(ORIGINAL)));
        model.push(ORIGINAL).unwrap();
        model.acknowledge(ORIGINAL).unwrap();
        model.finish().unwrap();
    }

    #[test]
    fn current_reply_cannot_authorize_a_distinct_pending_header() {
        let other_header = RequestId {
            header: [2; 32],
            ..ORIGINAL
        };
        let mut model = Machine::default();
        model.set_live(Live {
            current: Some(ORIGINAL),
            pending: Some(other_header),
        });
        model.submit(ORIGINAL).unwrap();
        assert_eq!(
            model.complete(ORIGINAL),
            Ok(Completion::Validated(ORIGINAL))
        );
        assert!(model.push(other_header).is_err());
        model.finish().unwrap();
    }
}

mod pending_effect_controls {
    use super::effects::*;
    fn prepared() -> (Image, Choice) {
        let vote = Choice {
            height: 4,
            round: 0,
            value: Some([1; 32]),
        };
        (
            Image {
                height: 4,
                round: 0,
                lock: Some((0, [1; 32])),
                valid: Some(0),
                phase: Phase::Precommit,
                certificate: Some(Certificate {
                    round: 0,
                    value: [1; 32],
                    signers: vec![0, 1, 3],
                }),
                body: Some([1; 32]),
                intent: Some(vote),
                own: None,
            },
            vote,
        )
    }
    fn run(events: &[Event], legal: Option<Choice>) -> Result<Machine, &'static str> {
        let mut state = Machine::default();
        for event in events {
            state.advance(event, legal)?;
        }
        Ok(state)
    }
    #[test]
    fn positive_pending_effects() {
        let (intent, vote) = prepared();
        let signed = Image {
            own: Some(vote),
            ..intent.clone()
        };
        let result = run(
            &[
                Event::Installed(intent),
                Event::Sign,
                Event::Installed(signed.clone()),
                Event::Failed,
                Event::Restart(Some(signed)),
                Event::Sent(vote),
                Event::Sent(vote),
            ],
            Some(vote),
        )
        .unwrap();
        assert_eq!((result.signs, result.sends), (1, 2));
    }
    #[test]
    fn pending_effect_negative_controls() {
        let (intent, vote) = prepared();
        let signed = Image {
            own: Some(vote),
            ..intent.clone()
        };
        let cases = [
            (
                vec![Event::Sign],
                Some(vote),
                "signing without installed image",
            ),
            (
                vec![Event::Installed(intent.clone()), Event::Sent(vote)],
                Some(vote),
                "send before signed record is installed",
            ),
            (
                vec![Event::Installed(intent.clone()), Event::Sign, Event::Sign],
                Some(vote),
                "signing repeated before signed record was installed",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Sign,
                    Event::Installed(signed.clone()),
                    Event::Failed,
                    Event::Restart(Some(signed.clone())),
                    Event::Sign,
                ],
                Some(vote),
                "signing repeated after signed record was installed",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Installed(signed.clone()),
                ],
                Some(vote),
                "signed record without signing call",
            ),
            (
                vec![Event::Installed(Image {
                    lock: None,
                    ..intent.clone()
                })],
                Some(vote),
                "value intent without matching lock and evidence",
            ),
            (
                vec![Event::Installed(Image {
                    valid: None,
                    ..intent.clone()
                })],
                Some(vote),
                "value intent without matching lock and evidence",
            ),
            (
                vec![Event::Installed(Image {
                    certificate: None,
                    ..intent.clone()
                })],
                Some(vote),
                "value intent without matching lock and evidence",
            ),
            (
                vec![Event::Installed(Image {
                    body: Some([2; 32]),
                    ..intent.clone()
                })],
                Some(vote),
                "value intent without retained body",
            ),
            (
                vec![Event::Installed(Image {
                    body: None,
                    ..intent.clone()
                })],
                Some(vote),
                "value intent without retained body",
            ),
            (
                vec![Event::Installed(intent.clone())],
                None,
                "intent not authorized by voting reference",
            ),
            (
                vec![Event::Installed(intent.clone()), Event::Failed, Event::Sign],
                Some(vote),
                "effect after failed operation",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Failed,
                    Event::Sent(vote),
                ],
                Some(vote),
                "effect after failed operation",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Failed,
                    Event::Restart(None),
                ],
                Some(vote),
                "restart changed installed state",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Sign,
                    Event::Failed,
                    Event::Restart(Some(intent.clone())),
                    Event::Installed(signed.clone()),
                ],
                Some(vote),
                "signed record without signing call",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Sign,
                    Event::Installed(Image {
                        own: Some(Choice {
                            value: None,
                            ..vote
                        }),
                        ..signed.clone()
                    }),
                ],
                Some(vote),
                "signed record differs from intent",
            ),
            (
                vec![
                    Event::Installed(intent.clone()),
                    Event::Installed(Image {
                        intent: None,
                        ..intent.clone()
                    }),
                ],
                Some(vote),
                "lost authorized intent",
            ),
        ];
        for (events, legal, expected) in cases {
            assert_eq!(run(&events, legal).unwrap_err(), expected);
        }
    }
}

mod stronger_effect_controls {
    use super::effects::*;
    fn candidate() -> (Image, Choice) {
        let choice = Choice {
            height: 4,
            round: 0,
            value: Some([1; 32]),
        };
        (
            Image {
                height: 4,
                round: 0,
                phase: Phase::Precommit,
                lock: Some((0, [1; 32])),
                valid: Some(0),
                certificate: Some(Certificate {
                    round: 0,
                    value: [1; 32],
                    signers: vec![0, 1, 3],
                }),
                body: Some([1; 32]),
                intent: Some(choice),
                own: None,
            },
            choice,
        )
    }
    #[test]
    fn certificate_and_phase_negative_controls() {
        let (image, legal) = candidate();
        let mut bad = Vec::new();
        bad.push((
            Image {
                phase: Phase::Prevote,
                ..image.clone()
            },
            "intent outside precommit phase",
        ));
        let cert = image.certificate.clone().unwrap();
        for (certificate, error) in [
            (
                Certificate {
                    value: [2; 32],
                    ..cert.clone()
                },
                "certificate differs from intent",
            ),
            (
                Certificate {
                    round: 1,
                    ..cert.clone()
                },
                "certificate differs from intent",
            ),
            (
                Certificate {
                    signers: vec![0, 0, 3],
                    ..cert.clone()
                },
                "invalid certificate signer",
            ),
            (
                Certificate {
                    signers: vec![0, 1, 4],
                    ..cert.clone()
                },
                "invalid certificate signer",
            ),
            (
                Certificate {
                    signers: vec![0, 1],
                    ..cert.clone()
                },
                "certificate lacks quorum",
            ),
        ] {
            bad.push((
                Image {
                    certificate: Some(certificate),
                    ..image.clone()
                },
                error,
            ));
        }
        for (image, error) in bad {
            let mut machine = Machine::default();
            assert_eq!(
                machine.advance(&Event::Installed(image), Some(legal)),
                Err(error)
            );
            assert!(
                machine.durable.is_none() && machine.authorized.is_none(),
                "rejected observations must not commit state"
            );
        }
    }
    // Retaining a valid value is independent of having a local value intent.
    #[test]
    fn retained_valid_value_survives_later_images() {
        let (mut initial, _) = candidate();
        initial.intent = None;
        initial.lock = None;
        let mut machine = Machine::default();
        machine
            .advance(&Event::Installed(initial.clone()), None)
            .unwrap();
        for (height, round) in [
            (initial.height + 1, initial.round),
            (initial.height, initial.round + 1),
        ] {
            let mut outside = initial.clone();
            outside.height = height;
            outside.round = round;
            assert_eq!(
                machine.advance(&Event::Installed(outside), None),
                Err("image changed fixed voting scope")
            );
            assert_eq!(machine.durable, Some(initial.clone()));
        }
        let mut forgotten = initial.clone();
        forgotten.valid = None;
        forgotten.certificate = None;
        let mut replaced = initial.clone();
        replaced.certificate.as_mut().unwrap().value = [2; 32];
        for bad in [forgotten, replaced] {
            assert_eq!(
                machine.advance(&Event::Installed(bad), None),
                Err("lost or changed certified value")
            );
            assert_eq!(machine.durable, Some(initial.clone()));
        }
    }
    #[test]
    fn nil_intent_can_precede_phase_promotion_but_not_publication() {
        let choice = Choice {
            height: 4,
            round: 0,
            value: None,
        };
        let intent = Image {
            height: 4,
            round: 0,
            phase: Phase::Prevote,
            lock: None,
            valid: None,
            certificate: None,
            body: None,
            intent: Some(choice),
            own: None,
        };
        let mut machine = Machine::default();
        machine
            .advance(&Event::Installed(intent.clone()), Some(choice))
            .unwrap();
        machine.advance(&Event::Sign, Some(choice)).unwrap();
        machine
            .advance(
                &Event::Installed(Image {
                    own: Some(choice),
                    ..intent.clone()
                }),
                Some(choice),
            )
            .unwrap();
        assert_eq!(
            machine.advance(&Event::Sent(choice), Some(choice)),
            Err("send before phase publication")
        );
        machine
            .advance(
                &Event::Installed(Image {
                    phase: Phase::Precommit,
                    own: Some(choice),
                    ..intent
                }),
                Some(choice),
            )
            .unwrap();
        machine.advance(&Event::Sent(choice), Some(choice)).unwrap();
    }
}

#[test]
fn ordered_replies_are_inputs_and_round_entry_preserves_history() {
    let weights = [1; 4];
    let mut m = State::new(0, None, None);
    let original = m.clone();
    let proposal = Input::Proposal(
        Proposal {
            header: 1,
            generation: 0,
            value: 1,
            prior: None,
            justified: false,
        },
        Some(true),
    );
    assert_eq!(
        m.step_recorded(proposal, weights, Some(3), &[]),
        Err("incomplete approval replies"),
        "missing reply must be inconclusive"
    );
    assert_eq!(m, original);
    assert_eq!(
        m.step_recorded(Input::Poll, weights, Some(3), &[true]),
        Err("surplus approval replies")
    );
    assert_eq!(m, original);
    assert_eq!(
        m.step_recorded(proposal, weights, Some(3), &[false])
            .unwrap(),
        vec![Effect::Approval(1)]
    );
    assert_eq!(m.phase, Phase::Propose);
    assert_eq!(
        m.step_recorded(Input::Poll, weights, Some(3), &[true])
            .unwrap(),
        vec![Effect::Approval(1), Effect::Prevote(Some(1))]
    );
    m.step_recorded(Input::Prevote(0, Some(1)), weights, Some(3), &[])
        .unwrap();
    let before = m.clone();
    assert_eq!(
        m.step_recorded(Input::Prevote(1, Some(1)), weights, Some(3), &[]),
        Err("incomplete approval replies"),
        "missing reply must be inconclusive"
    );
    assert_eq!(m, before);
    let certified = Certified { round: 0, value: 1 };
    assert_eq!(
        m.step_recorded(Input::Prevote(1, Some(1)), weights, Some(3), &[true])
            .unwrap(),
        vec![
            Effect::Approval(1),
            Effect::Valid(certified),
            Effect::Lock(certified),
            Effect::Precommit(Some(1))
        ]
    );
    m.enter_round(1);
    assert_eq!(
        (m.lock, m.valid),
        (Some(certified), Some(certified)),
        "round entry lost lock/valid"
    );
    assert_eq!((m.prevote, m.precommit), (None, None));
    assert_eq!(m.votes, [None; 4]);
    assert_eq!(m.phase, Phase::Propose);
}

#[test]
fn late_polka_retains_nil_vote_and_earlier_lock() {
    let a = Certified { round: 0, value: 1 };
    let b = Certified { round: 1, value: 2 };
    let mut m = State::new(1, Some(a), Some(a));
    let weights = [1; 4];
    m.step(
        Input::Proposal(
            Proposal {
                header: 2,
                generation: 0,
                value: 2,
                prior: None,
                justified: false,
            },
            Some(true),
        ),
        weights,
        Some(3),
        true,
    )
    .unwrap();
    assert_eq!(m.prevote, Some(None));
    for signer in [0, 1] {
        m.step(Input::Prevote(signer, Some(2)), weights, Some(3), true)
            .unwrap();
    }
    assert!(m.prevote_timer_armed);
    m.step(Input::PrevoteExpired, weights, Some(3), true)
        .unwrap();
    assert_eq!(m.precommit, Some(None));
    assert_eq!(
        m.step(Input::Prevote(2, Some(2)), weights, Some(3), false)
            .unwrap(),
        vec![Effect::Approval(2)],
        "late polka was not retained"
    );
    assert_eq!(m.valid, Some(a));
    assert_eq!(
        m.step(Input::Poll, weights, Some(3), true).unwrap(),
        vec![Effect::Approval(2), Effect::Valid(b)],
        "late polka was not retained"
    );
    assert_eq!(m.valid, Some(b), "late polka was not retained");
    assert_eq!(m.lock, Some(a));
    assert_eq!(m.precommit, Some(None));
}

#[test]
fn completed_validity_belongs_to_the_exact_signed_header() {
    let weights = [1; 4];
    let mut state = State::new(0, None, None);
    let header = Proposal {
        header: 1,
        generation: 0,
        value: 1,
        prior: None,
        justified: false,
    };
    state
        .step(Input::Proposal(header, Some(true)), weights, None, true)
        .unwrap();
    assert_eq!(state.validity, Some(true));
    state
        .step(Input::Proposal(header, None), weights, None, true)
        .unwrap();
    assert_eq!(
        state.validity,
        Some(true),
        "exact retransmission lost completed validity"
    );

    state
        .step(
            Input::Proposal(
                Proposal {
                    header: 2,
                    ..header
                },
                None,
            ),
            weights,
            None,
            true,
        )
        .unwrap();
    assert_eq!(
        state.validity, None,
        "another signed header reused the old answer"
    );
    let before = state.clone();
    assert_eq!(
        state.step(Input::Validity(1, 0, true), weights, None, true),
        Err("validity for stale acquisition")
    );
    assert_eq!(state, before, "stale answer changed the candidate state");
    assert_eq!(
        state.step(
            Input::Proposal(
                Proposal {
                    header: 2,
                    value: 2,
                    ..header
                },
                None
            ),
            weights,
            None,
            true
        ),
        Err("same signed header changed its content")
    );
    assert_eq!(state, before, "invalid input changed the candidate state");
}

#[test]
fn reacquiring_the_same_header_requires_a_new_validity_answer() {
    let weights = [1; 4];
    let mut state = State::new(0, None, None);
    let first = Proposal {
        header: 1,
        generation: 1,
        value: 1,
        prior: None,
        justified: false,
    };
    state
        .step(Input::Proposal(first, Some(true)), weights, None, true)
        .unwrap();
    assert_eq!(state.validity, Some(true));
    state
        .step(
            Input::Proposal(
                Proposal {
                    generation: 2,
                    ..first
                },
                None,
            ),
            weights,
            None,
            true,
        )
        .unwrap();
    assert_eq!(
        state.validity, None,
        "reacquiring the same header reused a completed answer"
    );
    let before = state.clone();
    assert_eq!(
        state.step(Input::Validity(1, 1, true), weights, None, true),
        Err("validity for stale acquisition")
    );
    assert_eq!(state, before);
    state
        .step(Input::Validity(1, 2, true), weights, None, true)
        .unwrap();
    assert_eq!(state.validity, Some(true));
}
