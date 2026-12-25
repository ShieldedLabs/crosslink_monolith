//! An input call can ask the host more than once. Preserve each ordered reply.
use super::refinement_pilot::reference::spec as model;
use super::*;
use std::collections::VecDeque;
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    Approval(Id),
    Vote(VoteKind, Option<Id>),
}
struct Host {
    answers: VecDeque<bool>,
    events: Vec<Seen>,
}
impl Sink for Host {
    fn send(&mut self, _: Target, f: Frame<'_>) {
        if let Some(v) = f
            .outer
            .filter(|v| matches!(v.content.kind, VoteKind::Prevote | VoteKind::Precommit))
        {
            self.events.push(Seen::Vote(v.content.kind, v.content.id));
        }
    }
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
        panic!("no remote precommits supplied")
    }
    fn votes_for(&mut self, p: Proposal<'_>) -> bool {
        self.events.push(Seen::Approval(p.header.content.id));
        self.answers
            .pop_front()
            .expect("every actual callback must have an input reply")
    }
}
fn expected(effects: Vec<model::Effect>, id: Id) -> Vec<Seen> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            model::Effect::Approval(_) => Some(Seen::Approval(id)),
            model::Effect::Prevote(v) | model::Effect::ReplayPrevote(v) => {
                Some(Seen::Vote(VoteKind::Prevote, v.map(|_| id)))
            }
            model::Effect::Precommit(v) => Some(Seen::Vote(VoteKind::Precommit, v.map(|_| id))),
            _ => None,
        })
        .collect()
}
#[test]
fn ordered_callback_replies_are_part_of_the_input() {
    for answers in [
        vec![false, false],
        vec![false, true, false],
        vec![false, true, true],
        vec![true, false, false],
        vec![true, false, true],
        vec![true, true],
    ] {
        let c = config([1; 4]);
        let (mut e, _) = engine(&c, 3, 4, 0);
        let h = header(&c, 0, None, b"pilot");
        let mut m = model::State::new(0, None, None);
        let mut host = Host {
            answers: VecDeque::new(),
            events: Vec::new(),
        };
        for signer in [0, 1, 2] {
            let v = vote(&c, signer, 0, VoteKind::Prevote, Some(h.content.id));
            e.receive(ordinary(Some(&v), None, &[]), None, &mut host)
                .unwrap();
            assert!(
                m.step_recorded(model::Input::Prevote(signer, Some(1)), [1; 4], Some(3), &[])
                    .unwrap()
                    .is_empty()
            );
        }
        host.events.clear();
        host.answers = answers.clone().into();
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
            &mut host,
        )
        .unwrap();
        // This script has one height and one signed header. Only that exact
        // identity maps to reference header 1, independent of body equality.
        let tag = e.body_tag(e.d().slot.expect("scripted proposal is retained"));
        assert_eq!(tag.height, BftHeight64(4));
        assert_eq!(tag.header, h.identity(&c));
        let effects = m
            .steps_recorded(
                &[
                    model::Input::Proposal(
                        model::Proposal {
                            header: 1,
                            generation: tag.generation,
                            value: 1,
                            prior: None,
                            justified: false,
                        },
                        Some(true),
                    ),
                    model::Input::Poll,
                ],
                [1; 4],
                Some(3),
                &answers,
            )
            .unwrap();
        assert!(host.answers.is_empty());
        assert_eq!(host.events, expected(effects, h.content.id));
        assert_eq!(
            e.own_current(VoteKind::Prevote)
                .map(|v| v.content.id.is_some()),
            m.prevote.map(|v| v.is_some())
        );
        assert_eq!(
            e.own_current(VoteKind::Precommit)
                .map(|v| v.content.id.is_some()),
            m.precommit.map(|v| v.is_some())
        );
        assert_eq!(e.d().locked_id, m.lock.map(|_| h.content.id));
        if m.precommit.is_none() {
            let replies = if m.prevote.is_none() {
                vec![true, true]
            } else {
                vec![true]
            };
            host.events.clear();
            host.answers = replies.clone().into();
            let effects = m
                .step_recorded(
                    model::Input::Validity(1, tag.generation, true),
                    [1; 4],
                    Some(3),
                    &replies,
                )
                .unwrap();
            e.validity(tag, Status::Valid, &mut host).unwrap();
            assert_eq!(host.events, expected(effects, h.content.id));
            assert!(host.answers.is_empty());
            assert_eq!(
                e.own_current(VoteKind::Precommit).unwrap().content.id,
                Some(h.content.id)
            );
        }
    }
}
#[test]
fn incomplete_callback_evidence_is_not_a_pass() {
    for (replies, why) in [
        (vec![true], "incomplete approval replies"),
        (vec![false, true], "surplus approval replies"),
    ] {
        let mut m = model::State::new(0, None, None);
        for signer in [0, 1, 2] {
            m.step_recorded(model::Input::Prevote(signer, Some(1)), [1; 4], Some(3), &[])
                .unwrap();
        }
        let before = m.clone();
        assert_eq!(
            m.step_recorded(
                model::Input::Proposal(
                    model::Proposal {
                        header: 1,
                        generation: 0,
                        value: 1,
                        prior: None,
                        justified: false
                    },
                    Some(true)
                ),
                [1; 4],
                Some(3),
                &replies
            )
            .unwrap_err(),
            why
        );
        assert_eq!(
            m, before,
            "inconclusive evidence must not commit a reference successor"
        );
    }
}
