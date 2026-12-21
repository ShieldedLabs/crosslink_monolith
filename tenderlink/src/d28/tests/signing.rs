//! Crash the real buffered signer while retaining only the last complete backend image.
use super::*;
use durable::{DurableStore, Limits};
use network_trace::signing::record;
use std::{cell::Cell, rc::Rc};

const LIMITS: Limits = Limits {
    max_members: 4,
    max_body: 1024,
};

#[derive(Default)]
struct Disk {
    bytes: Option<Vec<u8>>,
    fail_write: Option<(VoteKind, Cut)>,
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
        if let (Some((kind, cut)), Some(d)) = (self.fail_write, image.descriptor()) {
            let fail = match cut {
                Cut::BeforeWrite | Cut::IntentApplied => d.intents[kind.index()].is_some(),
                Cut::BeforePublish | Cut::VoteApplied => image.own(kind).is_some(),
                _ => unreachable!(),
            };
            if fail {
                // Only the backend knows whether the replacement landed.
                // The engine gets the same error in either case.
                if matches!(cut, Cut::IntentApplied | Cut::VoteApplied) {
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
                self.sent.push(*v);
            }
        }
    }
    fn decided(&mut self, _: u64, _: Proposal<'_>, _: Group<'_>) {
        panic!("unexpected decision")
    }
}

fn run(phase: VoteKind, nil: bool, cut: Cut, mode: Emission) {
    record(|| {
        format!(
            "Case {phase:?} {} {cut:?} {mode:?}",
            if nil { "Nil" } else { "Block" }
        )
    });
    let c = config([1; 4]);
    let id = (!nil).then(|| body_id(b"first"));
    let write_error = matches!(
        cut,
        Cut::BeforeWrite | Cut::IntentApplied | Cut::BeforePublish | Cut::VoteApplied
    );
    let failed = Rc::new(Cell::new(false));
    let disk = Disk {
        bytes: None,
        fail_write: write_error.then_some((phase, cut)),
        failed: failed.clone(),
    };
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
    engine.init(&c, 4, 0, &mut sink).unwrap();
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
    let stored_vote = store.own(phase).copied();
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
    if authorized {
        let v = recovered.own_current(phase).unwrap();
        assert_eq!(v.content.id, id);
        assert!(v.verify(&c));
        assert_eq!(out.sent, [*v]);
        assert_eq!(out.calls.get(), usize::from(stored_vote.is_none()));
        if let Some(stored) = stored_vote {
            assert_eq!(*v, stored);
        }
        if published {
            assert_eq!(out.sent, [sink.sent[0]]);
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

#[test]
fn signing_recovery_boundaries() {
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
                for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
                    run(phase, nil, cut, mode);
                }
            }
        }
    }
}
