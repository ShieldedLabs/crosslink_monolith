//! Crash the real buffered signer while retaining only the last complete backend image.
use super::*;
use durable::{DurableStore, Limits};
use network_trace::signing::record;
use std::{cell::Cell, rc::Rc};

const LIMITS: Limits = Limits {
    max_members: 4,
    max_body: 1024,
};

#[derive(Clone, Copy)]
enum FailAt {
    Intent(VoteKind),
    Signed(VoteKind),
    Position(u64, u64),
}

#[derive(Default)]
struct Disk {
    bytes: Option<Vec<u8>>,
    fail_write: Option<FailAt>,
    apply_on_error: bool,
    failed: Rc<Cell<bool>>,
}

impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        durable::image_size(LIMITS).unwrap()
    }
    fn load(&mut self, target: &mut [u8]) -> Result<bool> {
        let Some(bytes) = &self.bytes else {
            return Ok(false);
        };
        target.copy_from_slice(bytes);
        Ok(true)
    }
    fn replace(&mut self, next: &[u8]) -> Result<()> {
        assert!(!self.failed.get(), "retried a failed backend");
        // Independently decode the bytes being installed. The production
        // checkpoint probe reads the working descriptor, not this copy.
        let candidate = Disk {
            bytes: Some(next.to_vec()),
            ..Disk::default()
        };
        let image = DurableStore::open_buffered(candidate, LIMITS)?;
        if let (Some(at), Some(d)) = (self.fail_write, image.descriptor()) {
            let fail = match at {
                FailAt::Intent(kind) => d.intents[kind.index()].is_some(),
                FailAt::Signed(kind) => image.own(kind).is_some(),
                FailAt::Position(h, r) => (d.height.0, d.round) == (h, r),
            };
            if fail {
                // Only the backend knows whether the replacement landed.
                // The engine gets the same error in either case.
                if self.apply_on_error {
                    self.bytes = Some(next.to_vec());
                    observe::signing_image("Applied", &image);
                } else {
                    record(|| "Retained".into());
                }
                self.failed.set(true);
                self.fail_write = None;
                return Err(Error::Storage);
            }
        }
        self.bytes = Some(next.to_vec());
        observe::signing_image("Installed", &image);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    BeforeWrite,
    IntentApplied, // The intent lands but the backend reports failure.
    BeforeSign,
    AfterSign,
    BeforePublish, // The signed record fails to persist.
    VoteApplied,   // The signed record lands but the backend reports failure.
    AfterPublish,  // A successful send, then a restart without another flush.
}

struct Interrupt {
    phase: VoteKind,
    cut: Cut,
    failed: Rc<Cell<bool>>,
    calls: Cell<usize>,
    sent: Vec<Vote>,
}

impl Sink for Interrupt {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        assert!(!self.failed.get(), "signer requested after a write error");
        if kind != Some(self.phase) {
            return sign();
        }
        assert_ne!(
            self.cut,
            Cut::BeforeWrite,
            "signer reached before durable authorization"
        );
        if self.cut != Cut::BeforeSign {
            let vote = sign()?;
            self.calls.set(self.calls.get() + 1);
            if self.cut != Cut::AfterSign {
                return Ok(vote);
            }
        }
        // Stop before write_own, even when the signer has already returned.
        Err(Error::Storage)
    }

    fn send(&mut self, _: Target, f: Frame<'_>) {
        assert!(!self.failed.get(), "sent a frame after a write error");
        if let Some(v) = f.outer {
            observe::signed_vote("Handoff", v);
            if v.content.kind == self.phase {
                self.sent.push(v.clone());
            }
        }
    }
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
        panic!("unexpected decision")
    }
}

fn run(phase: VoteKind, nil: bool, cut: Cut, mode: Emission, weights: [u64; 4]) {
    let c = config(weights);
    let pair = c.quorum(weights[0]);
    record(|| {
        if pair {
            return format!("Pair {mode:?}");
        }
        format!(
            "Case {phase:?} {} {cut:?} {mode:?}",
            if nil { "Nil" } else { "Block" }
        )
    });
    let id = (!nil).then(|| body_id(b"first"));
    let failed = Rc::new(Cell::new(false));
    let disk = Disk {
        bytes: None,
        fail_write: match cut {
            Cut::BeforeWrite | Cut::IntentApplied => Some(FailAt::Intent(phase)),
            Cut::BeforePublish | Cut::VoteApplied => Some(FailAt::Signed(phase)),
            _ => None,
        },
        apply_on_error: matches!(cut, Cut::IntentApplied | Cut::VoteApplied),
        failed: failed.clone(),
    };
    let write_error = disk.fail_write.is_some();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut engine = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    engine.set_emission(mode);
    let mut sink = Interrupt {
        phase,
        cut,
        failed,
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
    let peer_status = engine.status().unwrap();
    let mut result = if nil {
        engine.elapse(30, &mut sink)
    } else {
        engine.supply_proposal(
            engine.proposal_tag().unwrap(),
            b"first",
            Status::Valid,
            &mut sink,
        )
    };
    if phase == VoteKind::Precommit {
        result.unwrap();
        for i in [1, 2] {
            let v = vote(&c, i, 0, VoteKind::Prevote, id);
            result = engine.receive(ordinary(Some(&v), None, &[]), None, &mut sink);
            if i == 1 {
                result.unwrap();
            }
        }
    }
    let published = cut == Cut::AfterPublish;
    if published {
        result.unwrap();
        // A timeout can coincide with a periodic replay.
        assert!(!sink.sent.is_empty());
        assert!(sink.sent.iter().all(|v| *v == sink.sent[0]));
    } else {
        assert_eq!(result, Err(Error::Storage));
        assert!(!engine.is_active());
        assert!(sink.sent.is_empty());
    }
    assert_eq!(
        sink.calls.get(),
        usize::from(!matches!(
            cut,
            Cut::BeforeWrite | Cut::IntentApplied | Cut::BeforeSign
        ))
    );
    assert_eq!(sink.failed.get(), write_error);
    if write_error {
        assert!(engine.storage().is_poisoned());
        assert_eq!(engine.checkpoint(), Err(Error::Inactive));
        assert_eq!(engine.publication_checkpoint(), Err(Error::Inactive));
        assert_eq!(engine.elapse(c.rho, &mut sink), Err(Error::Inactive));
        assert_eq!(
            engine.elapse_coalesced(c.rho, &mut sink),
            Err(Error::Inactive)
        );
        assert_eq!(
            engine.serve(1, &peer_status, &mut sink),
            Err(Error::Inactive)
        );
        let v = vote(&c, 3, 0, VoteKind::Prevote, id);
        assert_eq!(
            engine.receive(ordinary(Some(&v), None, &[]), None, &mut sink),
            Err(Error::Inactive)
        );
        record(|| "Stopped".into());
    }
    record(|| "Crash".into());
    let disk = engine.into_storage().into_backend();
    assert!(disk.fail_write.is_none());
    // A new process has only the stored bytes, with no injected fault.
    let disk = Disk {
        bytes: disk.bytes,
        ..Disk::default()
    };
    let reopened = disk.failed.clone();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let saved = store.descriptor().unwrap();
    let authorized = cut != Cut::BeforeWrite;
    assert_eq!(
        saved.intents[phase.index()].map(|v| v.id),
        authorized.then_some(id)
    );
    assert_eq!(
        saved.locked_id,
        if authorized && phase == VoteKind::Precommit {
            id
        } else {
            None
        }
    );
    if pair {
        assert!(saved.intents[VoteKind::Precommit.index()].is_none());
        assert!(store.own(VoteKind::Precommit).is_none());
    }
    let stored_vote = store.own(phase).cloned();
    assert_eq!(stored_vote.is_some(), published || cut == Cut::VoteApplied);
    // Allow the recovered signer to finish any pending choice.
    let mut out = Interrupt {
        phase,
        cut: Cut::AfterPublish,
        failed: reopened,
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    let mut recovered =
        Engine::recover_with_emission(store, keys()[0].clone(), mode, &mut out).unwrap();
    if pair {
        // Recovery signs the pending nil prevote. Its weight alone triggers a
        // fresh nil precommit in the same call, without another peer event.
        let pc = recovered.own_current(VoteKind::Precommit).unwrap();
        assert_eq!(pc.content.id, None);
        assert!(pc.verify(&c));
    }
    if authorized {
        let v = recovered.own_current(phase).unwrap();
        assert_eq!(v.content.id, id);
        assert!(v.verify(&c));
        // A nil quorum also replays this prevote when arming the prevote timer.
        if pair {
            assert_eq!(out.sent, [v.clone(), v.clone()]);
        } else {
            assert_eq!(out.sent, [v.clone()]);
        }
        assert_eq!(out.calls.get(), usize::from(stored_vote.is_none()));
        if let Some(stored) = stored_vote {
            assert_eq!(*v, stored);
        }
        if published {
            assert_eq!(out.sent, [sink.sent[0].clone()]);
            // Check retransmission on the periodic grid and in a targeted reply.
            record(|| "Periodic".into());
            recovered.elapse(c.rho, &mut out).unwrap();
            let sent = out.sent.len();
            assert!(sent > 1);
            record(|| "Service".into());
            let mut peer = recovered.status().unwrap();
            peer.step = Step::Propose;
            peer.prevote_quorum = true;
            recovered.serve(1, &peer, &mut out).unwrap();
            assert_eq!(out.sent.len(), sent + 1);
            assert!(out.sent.iter().all(|v| *v == sink.sent[0]));
            assert_eq!(out.calls.get(), 0);
        }
        // Challenge the engine's intent guard directly, bypassing proposal selection.
        let other = Some(body_id(b"other"));
        assert_eq!(recovered.vote(phase, other, &mut out), Err(Error::Corrupt));
        if !nil {
            assert_eq!(recovered.vote(phase, None, &mut out), Err(Error::Corrupt));
        }
    }
    record(|| "End".into());
}

// Use public inputs to enter rounds, including the actual jump evidence needed on recovery.
fn jump(engine: &mut Engine<DurableStore<Disk>>, round: u64, sink: &mut Interrupt) -> Result<()> {
    let enter = vote(engine.c(), 1, round, VoteKind::Enter, None);
    let votes = [vote(engine.c(), 2, round, VoteKind::Prevote, None)];
    let groups = [Group {
        kind: CertKind::Row {
            round,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&votes),
    }];
    engine.receive(ordinary(Some(&enter), None, &groups), None, sink)
}

fn deliver_prevotes(
    height: u64,
    round: u64,
    engine: &mut Engine<DurableStore<Disk>>,
    sink: &mut Interrupt,
) {
    for signer in [1, 2] {
        let peer = Vote::sign(
            engine.c(),
            &keys()[signer],
            VoteContent {
                height: BftHeight64(height),
                round,
                kind: VoteKind::Prevote,
                id: None,
                signer: signer as u32,
            },
        );
        engine
            .receive(ordinary(Some(&peer), None, &[]), None, sink)
            .unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Advance {
    Retained,
    Applied,
    Success,
}

fn retirement(height: u64, round: u64, outcome: Advance, mode: Emission) {
    record(|| format!("Advance {height} {round} {outcome:?} {mode:?}"));
    let c = config([1; 4]);
    let disk = Disk {
        fail_write: (outcome != Advance::Success).then_some(FailAt::Position(height, round)),
        apply_on_error: outcome == Advance::Applied,
        ..Disk::default()
    };
    let mut sink = Interrupt {
        phase: VoteKind::Prevote,
        cut: Cut::AfterPublish,
        failed: disk.failed.clone(),
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut engine = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    engine.set_emission(mode);
    engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
    jump(&mut engine, 1, &mut sink).unwrap();
    engine
        .elapse(c.timeouts.at(0, 1).unwrap(), &mut sink)
        .unwrap();
    assert_eq!(sink.calls.get(), 1);
    let result = if height == 4 {
        jump(&mut engine, round, &mut sink)
    } else {
        engine
            .init(&c, BftHeight64(height), 0, &mut sink)
            .map(|started| assert!(started))
    };
    if outcome == Advance::Success {
        result.unwrap();
    } else {
        assert_eq!(result, Err(Error::Storage));
        assert!(!engine.is_active());
        assert_eq!(engine.checkpoint(), Err(Error::Inactive));
        record(|| "Stopped".into());
    }
    record(|| "Crash".into());
    let disk = Disk {
        bytes: engine.into_storage().into_backend().bytes,
        ..Disk::default()
    };
    sink.failed = disk.failed.clone();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut recovered =
        Engine::recover_with_emission(store, keys()[0].clone(), mode, &mut sink).unwrap();
    let expected = if outcome == Advance::Retained {
        (4, 1)
    } else {
        (height, round)
    };
    assert_eq!((recovered.d().height.0, recovered.d().round), expected);
    // Retry the old INIT and deliver the missing round 1 prevotes. Only a
    // retained checkpoint may complete the old nil quorum with a new signature.
    assert!(!recovered.init(&c, BftHeight64(4), 0, &mut sink).unwrap());
    deliver_prevotes(4, 1, &mut recovered, &mut sink);
    if expected != (4, 1) {
        assert!(recovered.own_current(VoteKind::Precommit).is_none());
        recovered
            .elapse(c.timeouts.at(0, round).unwrap(), &mut sink)
            .unwrap();
        deliver_prevotes(height, round, &mut recovered, &mut sink);
    }
    let v = recovered.own_current(VoteKind::Precommit).unwrap();
    assert_eq!((v.content.height.0, v.content.round), expected);
    assert!(v.verify(&c));
    record(|| "End".into());
}

#[test]
fn signing_recovery_boundaries() {
    let modes = [Emission::Reference, Emission::CompactLive, Emission::Guided];
    for phase in [VoteKind::Prevote, VoteKind::Precommit] {
        for nil in [false, true] {
            for cut in [
                Cut::BeforeWrite,
                Cut::IntentApplied,
                Cut::BeforeSign,
                Cut::AfterSign,
                Cut::BeforePublish,
                Cut::VoteApplied,
                Cut::AfterPublish,
            ] {
                for mode in modes {
                    run(phase, nil, cut, mode, [1; 4]);
                }
            }
        }
    }
    for (height, round) in [(4, 2), (5, 0)] {
        for outcome in [Advance::Retained, Advance::Applied, Advance::Success] {
            for mode in modes {
                retirement(height, round, outcome, mode);
            }
        }
    }
    for mode in modes {
        run(VoteKind::Prevote, true, Cut::BeforeSign, mode, [7, 1, 1, 1]);
    }
}
