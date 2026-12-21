//! Exercise the allocator separately from the engine paths that create references.
use super::*;
use coalesced::{Disk, LIMITS};
use durable::DurableStore;

fn slot(index: usize) -> SlotRef {
    SlotRef {
        index,
        header: [0; 32],
    }
}

fn region(index: usize) -> RegionRef {
    RegionRef {
        index,
        digest: [0; 32],
    }
}

fn certified(body: usize, proof: usize) -> Certified {
    Certified {
        proposal: slot(body),
        certificate: region(proof),
    }
}

// Each of N roles can be absent or point to any position, including an alias.
fn assignments<const N: usize>(slots: usize) -> impl Iterator<Item = [Option<usize>; N]> {
    let radix = slots + 1;
    (0..radix.pow(N as u32)).map(move |mut code| {
        std::array::from_fn(|_| {
            let digit = code % radix;
            code /= radix;
            digit.checked_sub(1)
        })
    })
}

#[test]
fn pool_role_assignments() {
    let c = config([1; 4]);
    let (mut e, _) = engine(&c, 0, 4, 1);
    let content = header(&c, 0, None, b"new").content;
    // Synthetic descriptors are inputs to slot selection only. Never publish
    // them or dereference their placeholder identities.
    for [current, valid, pending, intent] in assignments(3) {
        for published in [false, true] {
            let d = e.store.descriptor.as_mut().unwrap();
            d.slot = current.map(slot);
            d.vc = valid.map(|i| certified(i, 0));
            d.pending = pending.map(|i| certified(i, 1));
            d.proposal_intent = intent.map(|slot| ProposalIntent { content, slot });
            d.proposal_published = published;
            let held = [
                current,
                valid,
                pending,
                if published { None } else { intent },
            ];
            match e.slot_free() {
                Ok(i) => assert!(i < 3 && !held.contains(&Some(i))),
                Err(Error::Exhausted) => assert!((0..3).all(|i| held.contains(&Some(i)))),
                Err(error) => panic!("{error:?}"),
            }
        }
    }
    for [entry, valid, pending] in assignments(4) {
        let d = e.store.descriptor.as_mut().unwrap();
        d.entry = entry.map(region);
        d.vc = valid.map(|i| certified(0, i));
        d.pending = pending.map(|i| certified(1, i));
        let i = e.region_free().unwrap();
        assert!(i < 4 && ![entry, valid, pending].contains(&Some(i)));
    }
}

#[test]
fn full_body_pool_stops_before_writing() {
    let c = config([1; 4]);
    let (mut e, mut out) = engine(&c, c.proposer(4, 0), 4, 0);
    let tag = e.proposal_tag().unwrap();
    // Force exhaustion. This does not claim a protocol execution reaches it.
    let d = e.store.descriptor.as_mut().unwrap();
    d.slot = Some(slot(0));
    d.vc = Some(certified(1, 0));
    d.pending = Some(certified(2, 1));
    let before = (e.store.writes, out.sent.len());
    assert_eq!(
        e.supply_proposal(tag, b"new", Status::Valid, &mut out),
        Err(Error::Exhausted)
    );
    assert!(!e.is_active());
    assert_eq!((e.store.writes, out.sent.len()), before);
}

// Stop at the pending decision, before the host answers the second body check.
fn delayed_decision(candidate: &[u8]) -> Engine<DurableStore<Disk>> {
    // The runtime can pause proposal signing after the host has validated the body.
    struct Paused;
    impl Sink for Paused {
        fn with_signing_permit<T>(
            &self,
            kind: Option<VoteKind>,
            sign: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            if kind.is_none() {
                return Err(Error::Stale);
            }
            sign()
        }
        fn send(&mut self, _: Target, _: Frame<'_>) {}
        fn decided(&mut self, _: u64, _: Proposal<'_>, _: Group<'_>) {
            panic!("decision before the pending body check");
        }
    }

    let c = config([1; 4]);
    let me = c.proposer(4, 1);
    let store = DurableStore::open_buffered(Disk::default(), LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[me].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.set_emission(Emission::Guided);
    e.init(&c, 4, 0, &mut out).unwrap();
    let h = header(&c, 0, None, b"old");
    let p = Proposal {
        header: &h,
        body: b"old",
    };
    // A stale Valid answer used to deliver different bytes immediately.
    // For identical bytes keep the old answer unresolved through restart.
    let prior = if candidate == p.body {
        Status::Invalid
    } else {
        Status::Valid
    };
    e.receive(ordinary(None, Some(p), &[]), Some(prior), &mut out)
        .unwrap();
    let old = e.d().slot.unwrap().index;

    // Enter round 1, release the old proposal, then reserve its slot for new bytes.
    let enter = [0, 2].map(|i| vote(&c, i, 1, VoteKind::Enter, None));
    let jump = [Group {
        kind: CertKind::Jump { round: 1 },
        votes: Votes::Dense(&enter),
    }];
    e.receive(ordinary(None, None, &jump), None, &mut out)
        .unwrap();
    let mut paused = Paused;
    e.supply_proposal(
        e.proposal_tag().unwrap(),
        candidate,
        Status::Valid,
        &mut paused,
    )
    .unwrap();
    assert_eq!(e.d().proposal_intent.unwrap().slot, old);
    assert!(!e.d().proposal_published);

    // A delayed decision supplies the exact old header. The runtime has checked
    // its body hash, but the new acquisition still needs a host validity answer.
    let id = h.content.id;
    let votes = [0, 2, 3].map(|i| vote(&c, i, 0, VoteKind::Precommit, Some(id)));
    let proof = [Group {
        kind: CertKind::Decision { round: 0, id },
        votes: Votes::Dense(&votes),
    }];
    let decision = Frame {
        message: Message::Dec,
        outer: None,
        proposal: Some(p),
        groups: &proof,
    };
    let checked = checked_body::CheckedBody::new(&c, 4, id, p.body.to_vec()).unwrap();
    e.receive_checked_body(decision, &checked, &mut paused)
        .unwrap();
    let pending = e.d().pending.unwrap().proposal;
    assert_ne!(pending.index, old);
    assert_eq!(e.store.body(old), candidate);
    assert_eq!(e.store.body(pending.index), b"old");
    e
}

#[test]
fn paused_proposal_cannot_lend_its_slot_to_an_old_decision() {
    // Even identical bytes need separate storage. Signing the new proposal
    // would replace the old decision's header with a later one.
    for candidate in [b"new", b"old"] {
        let mut e = delayed_decision(candidate);
        let pending = e.d().pending.unwrap().proposal;
        let key = keys()[e.me].clone();
        let mut out = Out::default();
        e.validity(e.body_tag(pending), Status::Valid, &mut out)
            .unwrap();
        let expected = header(e.c(), 0, None, b"old");
        assert_eq!(out.decisions, [expected]);
        // Discard the working store and decode only the committed bytes.
        let reopened =
            DurableStore::open_buffered(e.into_storage().into_backend(), LIMITS).unwrap();
        out.decisions.clear();
        let recovered =
            Engine::recover_with_emission(reopened, key, Emission::Guided, &mut out).unwrap();
        assert_eq!(recovered.d().step, Step::Decided);
        assert_eq!(out.decisions, [expected]);
        assert_eq!(recovered.store.body(pending.index), b"old");
    }
}

#[test]
fn recovery_rejects_an_unpublished_slot_shared_with_a_decision() {
    struct NoOutput;
    impl Sink for NoOutput {
        fn with_signing_permit<T>(
            &self,
            _: Option<VoteKind>,
            _: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            panic!("requested signing before rejecting the overlap");
        }
        fn send(&mut self, _: Target, _: Frame<'_>) {
            panic!("sent a frame from an inconsistent checkpoint");
        }
        fn decided(&mut self, _: u64, _: Proposal<'_>, _: Group<'_>) {
            panic!("delivered a decision from an inconsistent checkpoint");
        }
    }

    let e = delayed_decision(b"old");
    let key = keys()[e.me].clone();
    // Recreate the old descriptor. Both body hashes and the previous header
    // still match, but resuming signing would overwrite that header.
    let mut d = e.d().clone();
    let reserved = d.proposal_intent.unwrap().slot;
    d.pending.as_mut().unwrap().proposal.index = reserved;
    let mut store = e.into_storage();
    store.write_descriptor(&d).unwrap();
    store.flush().unwrap();
    let reopened = DurableStore::open_buffered(store.into_backend(), LIMITS).unwrap();
    assert!(matches!(
        Engine::recover(reopened, key, &mut NoOutput),
        Err(Error::Corrupt)
    ));
}
