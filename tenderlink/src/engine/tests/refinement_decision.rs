//! Compare one external decision package and its callback with the reference.
use super::*;
#[path = "../../../../formal/consensus/p108_pilot/decision_admission.rs"]
pub(super) mod reference;
use reference::{Admission, Ballot, Rejection, Subject};

fn subject(height: BftHeight64, round: Round, value: Id) -> Subject {
    Subject {
        height: height.0,
        round,
        value,
    }
}

pub(super) fn prediction(
    c: &Config,
    height: BftHeight64,
    proposal: Option<Proposal<'_>>,
    group: Group<'_>,
    status: Option<Status>,
) -> std::result::Result<Admission, Rejection> {
    let input = proposal.map(|p| {
        let h = p.header.content;
        reference::Proposal {
            subject: subject(h.height, h.round, h.id),
            signed_header: p.header.identity(c),
            authenticated: p.header.verify(c),
            body_digest: c.body_id(p.body),
        }
    });
    let certificate = match group.kind {
        CertKind::Decision { round, id } => Some(subject(height, round, id)),
        _ => None,
    };
    let ballots = group
        .votes
        .iter()
        .map(|vote| {
            let v = vote.content;
            Ballot {
                subject: v.id.map(|id| subject(v.height, v.round, id)),
                signer: v.signer as usize,
                authenticated_precommit: v.kind == VoteKind::Precommit && vote.verify(c),
            }
        })
        .collect::<Vec<_>>();
    reference::admit(
        height.0,
        std::array::from_fn(|i| c.members[i].weight),
        input,
        certificate,
        &ballots,
        status == Some(Status::Valid),
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Decision {
    height: BftHeight64,
    head: Header,
    body: Vec<u8>,
    kind: CertKind,
    votes: Vec<Vote>,
}

impl Decision {
    pub(super) fn observed(height: BftHeight64, proposal: Proposal<'_>, group: Group<'_>) -> Self {
        Self {
            height,
            head: proposal.header.clone(),
            body: proposal.body.to_vec(),
            kind: group.kind,
            votes: group.votes.iter().cloned().collect(),
        }
    }

    pub(super) fn expected(
        c: &Config,
        admission: &Admission,
        proposal: Proposal<'_>,
        votes: &[Vote],
    ) -> Self {
        assert_eq!(proposal.header.identity(c), admission.signed_header);
        assert_eq!(c.body_id(proposal.body), admission.proposal.value);
        Self {
            height: BftHeight64(admission.proposal.height),
            head: proposal.header.clone(),
            body: proposal.body.to_vec(),
            kind: CertKind::Decision {
                round: admission.proposal.round,
                id: admission.proposal.value,
            },
            votes: admission
                .signers
                .iter()
                .map(|&seat| {
                    votes
                        .iter()
                        .find(|v| v.content.signer as usize == seat)
                        .unwrap()
                        .clone()
                })
                .collect(),
        }
    }
}

#[derive(Default)]
struct Decisions(Vec<Decision>);
impl Sink for Decisions {
    fn send(&mut self, _: Target, frame: Frame<'_>) {
        assert!(frame.outer.is_none(), "observer must not publish a vote");
    }

    fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, group: Group<'_>) {
        self.0.push(Decision::observed(height, proposal, group));
    }
}

pub(super) fn decision_frame<'a>(
    proposal: Option<Proposal<'a>>,
    groups: &'a [Group<'a>],
) -> Frame<'a> {
    Frame {
        message: Message::Dec,
        outer: None,
        proposal,
        groups,
    }
}

#[test]
fn decision_admission_matches_weighted_certificate_and_validation() {
    let c = config([5, 2, 1, 1]);
    let height = BftHeight64(4);
    let bytes = b"certified body";
    let h = header(&c, 0, None, bytes);
    let id = h.content.id;
    let proposal = Proposal {
        header: &h,
        body: bytes,
    };
    // The wire order is deliberately different from the retained signer order.
    let good = [1, 0].map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(id)));
    let exactly_two_thirds = [2, 0].map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(id)));
    let light = [1, 2, 3].map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(id)));
    let duplicate = [good[0].clone(), good[1].clone(), good[1].clone()];
    let prevote = [
        good[0].clone(),
        good[1].clone(),
        vote(&c, 1, 0, VoteKind::Prevote, Some(id)),
    ];
    let wrong_vote = [
        good[0].clone(),
        good[1].clone(),
        vote(&c, 1, 0, VoteKind::Precommit, None),
    ];
    let kind = CertKind::Decision { round: 0, id };
    let group = |votes| Group {
        kind,
        votes: Votes::Dense(votes),
    };

    for (input, evidence, error) in [
        (None, group(&good), Rejection::Proposal),
        (
            Some(Proposal {
                header: &h,
                body: b"other body",
            }),
            group(&good),
            Rejection::Proposal,
        ),
        (
            Some(proposal),
            Group {
                kind: CertKind::Decision { round: 1, id },
                ..group(&good)
            },
            Rejection::Certificate,
        ),
        (Some(proposal), group(&light), Rejection::Quorum),
        (Some(proposal), group(&exactly_two_thirds), Rejection::Quorum),
        (Some(proposal), group(&duplicate), Rejection::Ballot),
        (Some(proposal), group(&prevote), Rejection::Ballot),
        (Some(proposal), group(&wrong_vote), Rejection::Ballot),
    ] {
        let mut engine =
            Engine::boot(MemoryStore::default(), SigningKey::from([9; 32]), c.clone()).unwrap();
        let mut sink = Decisions::default();
        engine.init(&c, height, 0, &mut sink).unwrap();
        let before = engine.d().clone();
        let writes = engine.store.writes;
        assert_eq!(prediction(&c, height, input, evidence, None), Err(error));
        assert_eq!(
            engine.receive(decision_frame(input, &[evidence]), None, &mut sink),
            Err(Error::Invalid)
        );
        assert_eq!(engine.d(), &before);
        assert_eq!(engine.store.writes, writes);
        assert!(sink.0.is_empty());
    }

    for status in [None, Some(Status::Invalid), Some(Status::Valid)] {
        let mut engine =
            Engine::boot(MemoryStore::default(), SigningKey::from([9; 32]), c.clone()).unwrap();
        let mut sink = Decisions::default();
        engine.init(&c, height, 0, &mut sink).unwrap();
        let evidence = group(&good);
        let expected = prediction(&c, height, Some(proposal), evidence, status).unwrap();
        let decision = decision_frame(Some(proposal), std::slice::from_ref(&evidence));
        engine.receive(decision, status, &mut sink).unwrap();

        let pending = engine.d().pending.unwrap();
        let tag = engine.body_tag(pending.proposal);
        let exact = Decision::expected(&c, &expected, proposal, &good);
        assert_eq!(tag.header, expected.signed_header);
        assert_eq!(
            Decision::observed(
                height,
                engine.proposal(pending.proposal),
                engine.group(pending.certificate)
            ),
            exact
        );
        assert_eq!(engine.d().step == Step::Decided, expected.ready);
        if !expected.ready {
            engine.validity(tag, Status::Invalid, &mut sink).unwrap();
            assert!(sink.0.is_empty());
            assert_ne!(engine.d().step, Step::Decided);
            engine.validity(tag, Status::Valid, &mut sink).unwrap();
        }
        assert_eq!(engine.d().step, Step::Decided);
        assert_eq!(sink.0.as_slice(), std::slice::from_ref(&exact));
        let writes = engine.store.writes;
        engine
            .receive(decision, Some(Status::Valid), &mut sink)
            .unwrap();
        assert_eq!(engine.store.writes, writes);
        assert_eq!(sink.0, [exact]);
    }
}
