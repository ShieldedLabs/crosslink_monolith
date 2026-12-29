//! Guided proposal and DEC repair through the actual retained-evidence service.
use super::*;
use crate::engine::gossip::{Gap, Served, Skip};

struct Packet {
    target: Target,
    message: Message,
    outer: Option<Vote>,
    proposal: Option<(Header, Vec<u8>)>,
    groups: Vec<(CertKind, Vec<Vote>)>,
}

impl Packet {
    fn deliver(&self, receiver: &mut Engine<MemoryStore>, out: &mut Out) {
        let groups = self
            .groups
            .iter()
            .map(|(kind, votes)| Group {
                kind: *kind,
                votes: Votes::Dense(votes),
            })
            .collect::<Vec<_>>();
        receiver
            .receive(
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
                out,
            )
            .unwrap();
    }
}

#[derive(Default)]
struct Packets(Vec<Packet>);
impl Sink for Packets {
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {}
    fn send(&mut self, target: Target, frame: Frame<'_>) {
        self.0.push(Packet {
            target,
            message: frame.message,
            outer: frame.outer.cloned(),
            proposal: frame.proposal.map(|p| (p.header.clone(), p.body.to_vec())),
            groups: frame
                .groups
                .iter()
                .map(|g| (g.kind, g.votes.iter().cloned().collect()))
                .collect(),
        });
    }
}

fn participant(c: &Config, me: usize, emission: Emission) -> Engine<MemoryStore> {
    let mut e = Engine::boot(MemoryStore::default(), keys()[me].clone(), c.clone()).unwrap();
    e.set_emission(emission);
    e.init(c, BftHeight64(4), 0, &mut Out::default()).unwrap();
    e
}

#[test]
fn guided_repair_proposal_is_requested_and_retried_after_loss() {
    let c = config([1; 4]);
    let proposer = c.proposer(BftHeight64(4), 0);
    let peer = (proposer + 1) % 4;
    let mut source = participant(&c, proposer, Emission::Guided);
    let mut receiver = participant(&c, peer, Emission::Guided);
    let mut out = Out::default();
    let mut packets = Packets::default();
    let missing = receiver.status().unwrap();
    assert_eq!(missing.proposal, None);
    assert_eq!(
        source.serve(peer as u32, &missing, &mut packets).unwrap(),
        Served::Skipped(Skip::NoGap),
        "a request cannot manufacture a proposal the source does not retain"
    );
    assert!(packets.0.is_empty());
    source
        .supply_proposal(
            source.proposal_tag().unwrap(),
            b"guided-repair",
            Status::Valid,
            &mut packets,
        )
        .unwrap();
    assert!(packets
        .0
        .iter()
        .all(|p| p.proposal.is_none() && p.groups.is_empty()));
    // A lost request means no serve call. Rho replays only bare votes, even
    // though the sender retains a proposal the receiver needs.
    packets.0.clear();
    source.elapse(c.rho(), &mut packets).unwrap();
    assert!(!packets.0.is_empty());
    assert!(packets
        .0
        .iter()
        .all(|p| p.target == Target::All && p.proposal.is_none() && p.groups.is_empty()));
    assert_eq!(receiver.status().unwrap(), missing);

    packets.0.clear();
    assert_eq!(
        source.serve(peer as u32, &missing, &mut packets).unwrap(),
        Served::Sent(Gap::Proposal)
    );
    assert_eq!(packets.0.len(), 1);
    assert_eq!(packets.0[0].target, Target::Peer(peer as u32));
    assert_eq!(packets.0[0].proposal.as_ref().unwrap().1, b"guided-repair");
    // Drop the first reply: service must not mark the receiver repaired.
    packets.0.clear();
    assert_eq!(receiver.status().unwrap(), missing);
    assert_eq!(
        source.serve(peer as u32, &missing, &mut packets).unwrap(),
        Served::Sent(Gap::Proposal)
    );
    assert_eq!(packets.0.len(), 1);
    packets.0[0].deliver(&mut receiver, &mut out);
    assert_eq!(
        receiver.status().unwrap().proposal,
        Some(body_id(b"guided-repair"))
    );
    assert_eq!(receiver.status().unwrap().step, Step::Prevote);
    packets.0.clear();
    // The proposal came without the source's own prevote, which is all that is still missing.
    assert_eq!(
        source
            .serve(peer as u32, &receiver.status().unwrap(), &mut packets)
            .unwrap(),
        Served::Sent(Gap::Votes)
    );
    assert!(packets.0[0].proposal.is_none());
    packets.0[0].deliver(&mut receiver, &mut out);
    packets.0.clear();
    assert_eq!(
        source
            .serve(peer as u32, &receiver.status().unwrap(), &mut packets)
            .unwrap(),
        Served::Skipped(Skip::NoGap)
    );
    assert!(packets.0.is_empty());

    // Positive control: the same retained proposal is broadcast on rho in
    // Reference mode, so the periodic check above actually distinguishes modes.
    let mut reference = participant(&c, proposer, Emission::Reference);
    reference
        .supply_proposal(
            reference.proposal_tag().unwrap(),
            b"guided-repair",
            Status::Valid,
            &mut packets,
        )
        .unwrap();
    packets.0.clear();
    reference.elapse(c.rho(), &mut packets).unwrap();
    assert!(packets
        .0
        .iter()
        .any(|p| p.target == Target::All && p.proposal.is_some()));
}

#[test]
fn guided_repair_decision_is_requested_with_complete_certificate() {
    let c = config([1; 4]);
    let h = header(&c, 0, None, b"guided-decision");
    let votes = [0, 1, 2].map(|s| vote(&c, s, 0, VoteKind::Precommit, Some(h.content.id)));
    let groups = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: h.content.id,
        },
        votes: Votes::Dense(&votes),
    }];
    for emission in [Emission::Guided, Emission::Reference] {
        let mut source = participant(&c, 0, emission);
        let mut receiver = participant(&c, 3, Emission::Guided);
        let mut out = Out::default();
        let mut packets = Packets::default();
        source
            .receive(
                Frame {
                    message: Message::Dec,
                    outer: None,
                    proposal: Some(Proposal {
                        header: &h,
                        body: b"guided-decision",
                    }),
                    groups: &groups,
                },
                Some(Status::Valid),
                &mut out,
            )
            .unwrap();
        assert_eq!(source.status().unwrap().step, Step::Decided);
        assert_eq!(out.decisions, vec![h.clone()]);
        let missing = receiver.status().unwrap();
        source.elapse(c.rho(), &mut packets).unwrap();
        if emission == Emission::Reference {
            assert!(packets
                .0
                .iter()
                .any(|p| p.target == Target::All && p.message == Message::Dec));
            continue;
        }
        assert!(packets.0.is_empty(), "Guided rho must not replay DEC");
        assert_eq!(receiver.status().unwrap(), missing);
        assert_eq!(
            source.serve(3, &missing, &mut packets).unwrap(),
            Served::Sent(Gap::Decision)
        );
        assert_eq!(packets.0.len(), 1);
        // First reply is lost; the same status must still obtain a full DEC.
        packets.0.clear();
        assert_eq!(
            source.serve(3, &missing, &mut packets).unwrap(),
            Served::Sent(Gap::Decision)
        );
        assert_eq!(packets.0.len(), 1);
        let reply = &packets.0[0];
        assert_eq!(
            (reply.target, reply.message),
            (Target::Peer(3), Message::Dec)
        );
        assert!(reply.outer.is_none());
        assert_eq!(
            reply.proposal,
            Some((h.clone(), b"guided-decision".to_vec()))
        );
        assert_eq!(reply.groups.len(), 1);
        assert_eq!(
            reply.groups[0],
            (
                CertKind::Decision {
                    round: 0,
                    id: h.content.id
                },
                votes.to_vec()
            )
        );
        out.decisions.clear();
        reply.deliver(&mut receiver, &mut out);
        assert_eq!(receiver.status().unwrap().step, Step::Decided);
        assert_eq!(out.decisions, vec![h.clone()]);
        packets.0.clear();
        assert_eq!(
            source
                .serve(3, &receiver.status().unwrap(), &mut packets)
                .unwrap(),
            Served::Skipped(Skip::NoGap)
        );
        assert!(packets.0.is_empty());
    }
}
