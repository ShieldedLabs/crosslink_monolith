//! One height, three independent engines. Only seat 0 is scripted.
//! Transfer votes, proposals and certificates from the engines that made them.

use super::*;
use VoteKind::{Precommit, Prevote};

struct Peer(Engine<MemoryStore>, Out);

impl Peer {
    fn new(c: &Config, i: usize) -> Self {
        let (e, out) = engine(c, i, 4, 0);
        Self(e, out)
    }

    fn first(&mut self, c: &Config, body: &[u8]) {
        assert_eq!(c.proposer(BftHeight64(4), 0), 0);
        let h = header(c, 0, None, body);
        let p = Proposal { header: &h, body };
        self.0
            .receive(
                ordinary(None, Some(p), &[]),
                Some(Status::Valid),
                &mut self.1,
            )
            .unwrap();
    }

    fn follow(&mut self, leader: &Peer) {
        let d = leader.0.d();
        let p = leader.0.proposal(d.slot.unwrap());
        let proof = d.vc.map(|vc| leader.0.group(vc.certificate));
        self.0
            .receive(
                ordinary(None, Some(p), proof.as_slice()),
                Some(Status::Valid),
                &mut self.1,
            )
            .unwrap();
    }

    fn signed(&self, k: VoteKind) -> Vote {
        self.0.own_current(k).unwrap().clone()
    }

    fn learn(&mut self, votes: &[Vote]) {
        for v in votes {
            if v.content.signer as usize != self.0.me {
                self.0
                    .receive(ordinary(Some(v), None, &[]), None, &mut self.1)
                    .unwrap();
            }
        }
    }

    fn wait(&mut self, ticks: u64) {
        self.0.elapse(ticks, &mut self.1).unwrap();
    }

    fn decided(&self, r: u64, value: Id) {
        assert_eq!(self.1.decisions.len(), 1);
        let h = self.1.decisions[0].content;
        assert_eq!((h.round, h.id), (r, value));
    }
}

#[test]
fn replacement_and_two_decision_rounds() {
    let c = config([1; 4]);
    let [mut x, mut y, mut z] = [1, 2, 3].map(|i| Peer::new(&c, i));
    let a = body_id(b"A");
    x.first(&c, b"A");
    y.first(&c, b"A");
    z.first(&c, b"B");
    let pv = [
        vote(&c, 0, 0, Prevote, Some(a)),
        x.signed(Prevote),
        y.signed(Prevote),
    ];
    for peer in [&mut x, &mut y, &mut z] {
        peer.learn(&pv);
    }
    z.first(&c, b"A");
    assert_eq!(z.signed(Prevote).content.id, Some(body_id(b"B")));
    assert_eq!(z.signed(Precommit).content.id, Some(a));

    // Z receives a decision quorum. X and Y receive a mixed quorum and time out.
    let pc = [x.signed(Precommit), y.signed(Precommit)];
    z.learn(&pc);
    z.decided(0, a);
    for peer in [&mut x, &mut y] {
        peer.learn(&pc);
        peer.learn(&[vote(&c, 0, 0, Precommit, None)]);
        peer.wait(10);
        assert_eq!(peer.0.d().round, 1);
    }

    // X re-proposes A. The new quorum can finish without the decided seat.
    y.follow(&x);
    for kind in [Prevote, Precommit] {
        let q = [
            vote(&c, 0, 1, kind, Some(a)),
            x.signed(kind),
            y.signed(kind),
        ];
        x.learn(&q);
        y.learn(&q);
    }
    x.decided(1, a);
    y.decided(1, a);
}

fn physical_proposal(store: &MemoryStore, index: usize) -> String {
    let h = store.header(index).unwrap().content;
    let prior = h.valid_round.map_or_else(|| "-".into(), |r| r.to_string());
    format!(
        "{}:{}:{}:{prior}:{}:{}",
        h.height,
        h.round,
        h.signer,
        hex::encode(h.id),
        hex::encode(body_id(store.body(index))),
    )
}

fn retained_proposal(store: &MemoryStore, slot: SlotRef) -> String {
    assert_eq!(
        slot.header,
        store
            .header(slot.index)
            .unwrap()
            .identity(store.config().unwrap())
    );
    format!(
        "{}:{:?}",
        physical_proposal(store, slot.index),
        store.descriptor().unwrap().statuses[slot.index],
    )
}

pub(in crate::engine) fn audit_reused_slot(store: &MemoryStore, slot: usize, boundary: &str) {
    let d = store.descriptor().unwrap();
    let retained = d.vc.unwrap().proposal;
    assert!(d.slot.is_none() && d.pending.is_none() && d.reservation() != Some(slot));
    assert_ne!(retained.index, slot);
    eprintln!(
        "CHOICE_SLOT_WRITE {boundary} {slot} {} {} {}",
        physical_proposal(store, slot),
        retained.index,
        retained_proposal(store, retained),
    );
}

pub(in crate::engine) fn audit_replacement_roles(store: &MemoryStore, boundary: &str) {
    let d = store.descriptor().unwrap();
    let current = d.slot.unwrap();
    let vc = d.vc.unwrap();
    let CertKind::Polka { round, id } = store.region_header(vc.certificate.index).unwrap().kind
    else {
        panic!("expected stored polka");
    };
    let pc = d.intents[2].map_or_else(
        || "-".into(),
        |v| {
            assert_eq!(v.kind, Precommit);
            format!(
                "{}:{}:C:{}:{}",
                v.height,
                v.round,
                v.signer,
                hex::encode(v.id.unwrap())
            )
        },
    );
    assert_eq!(d.intents[1].unwrap().id, None);
    assert!(d.pending.is_none() && d.proposal_intent.is_none());
    eprintln!(
        "CHOICE_SLOT_ROLES {boundary} {} {:?} {} {} {}:{} {} {}/V:{round}:{} {pc}",
        d.round,
        d.step,
        current.index,
        retained_proposal(store, current),
        d.locked_round.unwrap(),
        hex::encode(d.locked_id.unwrap()),
        d.valid_round.unwrap(),
        retained_proposal(store, vc.proposal),
        hex::encode(id),
    );
}

#[test]
fn later_lock_reuses_only_the_unreferenced_physical_slot() {
    let c = config([1; 4]);
    let audit = std::env::var("CHOICE_REPLACEMENT_AUDIT").ok();
    if let Some(mode) = &audit {
        assert_eq!(network_trace::choice::enabled(), mode == "on");
    }
    for has_quorum in [true, false] {
        let mut peer = Peer::new(&c, 3);
        peer.first(&c, b"A");
        let a = body_id(b"A");
        peer.learn(&[0, 1].map(|i| vote(&c, i, 0, Prevote, Some(a))));
        assert_eq!(peer.signed(Precommit).content.id, Some(a));
        let a_slot = peer.0.d().vc.unwrap().proposal;
        let a_header = peer.0.proposal(a_slot).header.clone();

        let entries = [0, 1].map(|i| vote(&c, i, 1, VoteKind::Enter, None));
        let jump = [Group {
            kind: CertKind::Jump { round: 1 },
            votes: Votes::Dense(&entries),
        }];
        peer.0
            .receive(ordinary(None, None, &jump), None, &mut peer.1)
            .unwrap();
        let b = header(&c, 1, None, b"B");
        let b_proposal = Proposal {
            header: &b,
            body: b"B",
        };
        peer.0
            .receive(
                ordinary(None, Some(b_proposal), &[]),
                Some(Status::Valid),
                &mut peer.1,
            )
            .unwrap();
        let b_slot = peer.0.d().slot.unwrap();
        assert_ne!(a_slot.index, b_slot.index);
        assert_eq!(peer.signed(Prevote).content.id, None);
        assert_eq!(peer.0.d().vc.unwrap().proposal, a_slot);
        assert_eq!(peer.0.d().locked_id, Some(a));

        let replacement = header(&c, 1, None, b"C");
        let subject = replacement.content.id;
        let votes = [0, 1, 2].map(|i| vote(&c, i, 1, Prevote, Some(subject)));
        let polka = [Group {
            kind: CertKind::Polka {
                round: 1,
                id: subject,
            },
            votes: Votes::Dense(&votes),
        }];
        let proposal = Proposal {
            header: &replacement,
            body: b"C",
        };
        peer.0
            .receive(
                ordinary(None, Some(proposal), if has_quorum { &polka } else { &[] }),
                Some(Status::Valid),
                &mut peer.1,
            )
            .unwrap();
        let d = peer.0.d();
        let current = d.slot.unwrap();
        assert_eq!(current.index, b_slot.index);
        assert_eq!(peer.0.proposal(a_slot).header, &a_header);
        assert_eq!(peer.0.proposal(a_slot).body, b"A");
        if has_quorum {
            assert_eq!(d.vc.unwrap().proposal, current);
            assert_eq!(d.locked_id, Some(subject));
            assert_eq!(peer.0.proposal(current).header, &replacement);
            assert_eq!(peer.0.proposal(current).body, b"C");
            assert_eq!(peer.signed(Precommit).content.id, Some(subject));
        } else {
            assert_eq!(d.vc.unwrap().proposal, a_slot);
            assert_eq!(d.locked_id, Some(a));
            assert_eq!(peer.0.proposal(current).header, &b);
            assert_eq!(peer.0.proposal(current).body, b"B");
            assert!(peer.0.own_current(Precommit).is_none());
        }
        if audit.is_some() {
            println!(
                "CHOICE_SLOT_OUTCOME {has_quorum} {} {}",
                physical_proposal(&peer.0.store, current.index),
                retained_proposal(&peer.0.store, d.vc.unwrap().proposal),
            );
        }
    }
}

#[test]
fn later_certificate_unlocks_a_conflicting_prevote() {
    let c = config([1; 4]);
    let [mut x, mut y, mut z] = [1, 2, 3].map(|i| Peer::new(&c, i));
    let (a, b) = (body_id(b"A"), body_id(b"B"));
    x.first(&c, b"A");
    y.first(&c, b"A");
    z.first(&c, b"B");

    // Only Y learns the quorum for A. The two others time out with mixed votes.
    y.learn(&[vote(&c, 0, 0, Prevote, Some(a)), x.signed(Prevote)]);
    let split = [
        x.signed(Prevote),
        z.signed(Prevote),
        vote(&c, 0, 0, Prevote, None),
    ];
    for peer in [&mut x, &mut z] {
        peer.learn(&split);
        peer.wait(5);
    }
    let pc = [
        x.signed(Precommit),
        y.signed(Precommit),
        z.signed(Precommit),
    ];
    for peer in [&mut x, &mut y, &mut z] {
        peer.learn(&pc);
        peer.wait(10);
    }

    // Y must reject a fresh B. Only after precommitting nil does it learn
    // that B has a quorum. This changes its next proposal without relocking.
    let tag = x.0.proposal_tag().unwrap();
    x.0.supply_proposal(tag, b"B", Status::Valid, &mut x.1)
        .unwrap();
    y.follow(&x);
    z.follow(&x);
    assert_eq!(y.signed(Prevote).content.id, None);
    y.learn(&[x.signed(Prevote), z.signed(Prevote)]);
    y.wait(6);
    assert_eq!(y.signed(Precommit).content.id, None);
    let pv = [
        vote(&c, 0, 1, Prevote, Some(b)),
        x.signed(Prevote),
        z.signed(Prevote),
    ];
    for peer in [&mut x, &mut y, &mut z] {
        peer.learn(&pv);
    }
    assert_eq!(y.0.d().locked_id, Some(a));
    assert_eq!(y.0.d().valid_round, Some(1));
    let pc = [
        x.signed(Precommit),
        y.signed(Precommit),
        z.signed(Precommit),
    ];
    for peer in [&mut x, &mut y, &mut z] {
        peer.learn(&pc);
        peer.wait(12);
    }

    // Y is now the proposer. The round-1 certificate permits its prevote
    // despite the older lock. All three decide B without the faulty signer.
    assert_eq!(y.signed(Prevote).content.id, Some(b));
    x.follow(&y);
    z.follow(&y);
    for kind in [Prevote, Precommit] {
        let q = [x.signed(kind), y.signed(kind), z.signed(kind)];
        for peer in [&mut x, &mut y, &mut z] {
            peer.learn(&q);
        }
    }
    for peer in [&x, &y, &z] {
        peer.decided(2, b);
    }
}
