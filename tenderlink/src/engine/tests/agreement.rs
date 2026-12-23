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
