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
    let audit = std::env::var_os("RETENTION_AUDIT").is_some();
    let position = |slot: Option<usize>| slot.map_or_else(|| "-".into(), |i| i.to_string());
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
            let result = match e.slot_free(BodyAllocation::Fixture) {
                Ok(i) => {
                    assert!(i < 3 && !held.contains(&Some(i)));
                    Some(i)
                }
                Err(Error::Exhausted) => {
                    assert!((0..3).all(|i| held.contains(&Some(i))));
                    None
                }
                Err(error) => panic!("{error:?}"),
            };
            if audit {
                eprintln!(
                    "RETENTION_ALLOC Body Fixture {} {} {} {} {published} {}",
                    position(current),
                    position(valid),
                    position(pending),
                    position(intent),
                    position(result),
                );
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
        if audit {
            eprintln!(
                "RETENTION_ALLOC Certificate {} {} {} {i}",
                position(entry),
                position(valid),
                position(pending),
            );
        }
    }
}

fn retained_proposals_witness<S: Storage>(stage: &str, e: &Engine<S>) {
    if std::env::var_os("RETENTION_AUDIT").is_none() {
        return;
    }
    let descriptor = e.d();
    let identity = |slot: SlotRef| {
        let proposal = e.proposal(slot);
        let header = proposal.header.identity(e.c());
        assert_eq!(slot.header, header);
        format!(
            "{}:{}:{}:{}",
            slot.index,
            hex::encode(header),
            hex::encode(body_id(proposal.body)),
            proposal.header.content.round,
        )
    };
    eprintln!(
        "RETENTION_LIVE {stage} {} {} {} {}",
        descriptor.round,
        descriptor.valid_round.unwrap(),
        identity(descriptor.slot.unwrap()),
        identity(descriptor.vc.unwrap().proposal),
    );
}

#[test]
fn full_body_pool_stops_before_writing() {
    let c = config([1; 4]);
    let (mut e, mut out) = engine(&c, c.proposer(BftHeight64(4), 0), 4, 0);
    let tag = e.proposal_tag().unwrap();
    // The proposer asks its host about the valid value, so that slot holds a header.
    e.store.headers[1] = Some(header(&c, 0, None, b"old"));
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
        fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
            panic!("decision before the pending body check");
        }
    }

    let c = config([1; 4]);
    let me = c.proposer(BftHeight64(4), 1);
    let store = DurableStore::open_buffered(Disk::default(), LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[me].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.set_emission(Emission::Guided);
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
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
    assert!(e.store.header(old).is_none());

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
    let checked = checked_body::CheckedBody::new(&c, BftHeight64(4), id, p.body.to_vec()).unwrap();
    e.receive_checked_body(decision, &checked, &mut paused)
        .unwrap();
    let pending = e.d().pending.unwrap().proposal;
    assert_ne!(pending.index, old);
    assert_eq!(e.store.body(old), candidate);
    assert!(e.store.header(old).is_none());
    assert_eq!(e.store.body(pending.index), b"old");
    e
}

#[test]
fn validating_a_decided_header_does_not_authorize_another_header_with_the_same_body() {
    let c = config([1; 4]);
    let (mut e, mut out) = engine(&c, 3, 4, 0);
    let old = header(&c, 0, None, b"same");
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &old,
                body: b"same",
            }),
            &[],
        ),
        Some(Status::Invalid),
        &mut out,
    )
    .unwrap();
    let enter = [0, 2].map(|i| vote(&c, i, 1, VoteKind::Enter, None));
    let jump = [Group {
        kind: CertKind::Jump { round: 1 },
        votes: Votes::Dense(&enter),
    }];
    e.receive(ordinary(None, None, &jump), None, &mut out)
        .unwrap();
    let current = header(&c, 1, None, b"same");
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &current,
                body: b"same",
            }),
            &[],
        ),
        None,
        &mut out,
    )
    .unwrap();
    let current_slot = e.d().slot.unwrap();
    assert_eq!(e.d().statuses[current_slot.index], Status::Invalid);
    assert_ne!(current.identity(&c), old.identity(&c));
    let votes = [0, 1, 2].map(|i| vote(&c, i, 0, VoteKind::Precommit, Some(old.content.id)));
    let proof = [Group {
        kind: CertKind::Decision {
            round: 0,
            id: old.content.id,
        },
        votes: Votes::Dense(&votes),
    }];
    e.receive(
        Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal {
                header: &old,
                body: b"same",
            }),
            groups: &proof,
        },
        None,
        &mut out,
    )
    .unwrap();
    let pending = e.d().pending.unwrap().proposal;
    assert_ne!(pending.header, current_slot.header);
    e.validity(e.body_tag(pending), Status::Valid, &mut out)
        .unwrap();
    assert_eq!(
        e.d().statuses[current_slot.index],
        Status::Invalid,
        "one header's host answer crossed into another acquisition"
    );
}

#[test]
fn paused_proposal_cannot_lend_its_slot_to_an_old_decision() {
    // Even identical bytes need separate storage. Signing the new proposal
    // would replace the old decision's header with a later one.
    for candidate in [b"new".as_slice(), b"old", b""] {
        let mut e = delayed_decision(candidate);
        let pending = e.d().pending.unwrap().proposal;
        let key = keys()[e.me].clone();
        let mut out = Out::default();
        e.validity(e.body_tag(pending), Status::Valid, &mut out)
            .unwrap();
        let expected = header(e.c(), 0, None, b"old");
        assert_eq!(out.decisions, [expected.clone()]);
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
        fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
            panic!("delivered a decision from an inconsistent checkpoint");
        }
        fn acquire(&mut self, _: ProposalTag) {
            panic!("requested a proposal from an inconsistent checkpoint");
        }
        fn retry(&mut self, _: BodyTag, _: Proposal<'_>) {
            panic!("requested validation from an inconsistent checkpoint");
        }
        fn votes_for(&mut self, _: Proposal<'_>) -> bool {
            panic!("requested voting approval from an inconsistent checkpoint");
        }
    }

    let e = delayed_decision(b"old");
    let key = keys()[e.me].clone();
    // A descriptor cannot borrow the reserved body, even without a header.
    let mut d = e.d().clone();
    let reserved = d.proposal_intent.unwrap().slot;
    d.pending.as_mut().unwrap().proposal.index = reserved;
    let mut store = e.into_storage();
    store.write_descriptor(&d).unwrap();
    store.flush().unwrap();
    let backend = store.into_backend();
    let writes_before = backend.write_count();
    let reopened = DurableStore::open_buffered(backend.clone(), LIMITS).unwrap();
    reopen_witness("overlap", &reopened);
    assert!(matches!(
        Engine::recover(reopened, key, &mut NoOutput),
        Err(Error::Corrupt)
    ));
    assert_eq!(backend.write_count(), writes_before);
    if std::env::var_os("RETENTION_AUDIT").is_some() {
        eprintln!("RETENTION_REOPEN rejected Corrupt");
    }
}

#[test]
fn replacement_drops_the_previous_header_before_any_new_signature() {
    let c = config([1; 4]);
    let (e, _) = engine(&c, 1, 4, 0);
    let mut store = e.into_storage();
    let old = header(&c, 0, None, b"old");
    for bytes in [b"old".as_slice(), b"new", b""] {
        for copy in [false, true] {
            store.write_body(0, b"old").unwrap();
            store.write_header(0, old.clone()).unwrap();
            if copy {
                store.write_body(1, bytes).unwrap();
                store.copy_body(1, 0).unwrap();
            } else {
                store.write_body(0, bytes).unwrap();
            }
            assert_eq!(store.body(0), bytes);
            assert!(store.header(0).is_none());
            let mut bad = header(&c, 1, None, bytes);
            bad.signature[0] ^= 1;
            assert_eq!(store.write_header(0, bad), Err(Error::Invalid));
            let wrong = header(&c, 1, None, b"different");
            assert_eq!(store.write_header(0, wrong.clone()), Err(Error::Invalid));
            assert!(store.header(0).is_none());
            // A custom backend can also supply a damaged, unreferenced
            // pair directly to recovery. Reject it before producing output.
            let mut damaged = store.clone();
            damaged.headers[0] = Some(wrong);
            assert!(matches!(
                Engine::recover(damaged, keys()[1].clone(), &mut Out::default()),
                Err(Error::Corrupt)
            ));
        }
    }
}

#[test]
fn reproposal_cannot_replace_the_certified_round_with_an_identical_body() {
    let c = config([1; 4]);
    let (mut e, mut out) = engine(&c, 1, 4, 0);
    let h = header(&c, 0, None, b"old");
    let id = Some(h.content.id);
    let p = Proposal {
        header: &h,
        body: b"old",
    };
    e.receive(ordinary(None, Some(p), &[]), Some(Status::Valid), &mut out)
        .unwrap();
    for i in [0, 2] {
        let v = vote(&c, i, 0, VoteKind::Prevote, id);
        e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
            .unwrap();
    }
    let old = e.d().vc.unwrap().proposal;
    assert_eq!(e.d().slot, Some(old));
    retained_proposals_witness("before", &e);
    assert_eq!(e.store.write_body(old.index, b"new"), Err(Error::Corrupt));
    assert_eq!(e.store.copy_body(1, old.index), Err(Error::Corrupt));
    // Put a valid but unused pair at the next destination. A copy must
    // discard this header even though the incoming bytes are identical.
    let next = e.slot_free(BodyAllocation::Fixture).unwrap();
    e.store.write_body(next, p.body).unwrap();
    e.store.write_header(next, h).unwrap();
    let enter = [0, 2].map(|i| vote(&c, i, 1, VoteKind::Enter, None));
    let jump = [Group {
        kind: CertKind::Jump { round: 1 },
        votes: Votes::Dense(&enter),
    }];
    e.receive(ordinary(None, None, &jump), None, &mut out)
        .unwrap();
    let new = e.d().slot.unwrap();
    assert_eq!(new.index, next);
    assert_ne!(new.header, old.header);
    assert_eq!(e.proposal(new).body, e.proposal(old).body);
    assert_eq!(e.proposal(new).header.content.round, 1);
    assert_eq!(e.d().vc.unwrap().proposal, old);
    audit_published_proposal("reproposal", &e, &out);
    retained_proposals_witness("after", &e);
    let mut store = e.into_storage();
    let recovered = Engine::recover(store.clone(), keys()[1].clone(), &mut out).unwrap();
    retained_proposals_witness("restored", &recovered);
    // Header, signature and body all match each other. Only the link to
    // the round-zero certificate is wrong.
    store
        .descriptor
        .as_mut()
        .unwrap()
        .vc
        .as_mut()
        .unwrap()
        .proposal = new;
    assert!(matches!(
        Engine::recover(store, keys()[1].clone(), &mut out),
        Err(Error::Corrupt)
    ));
}

#[test]
fn stale_slot_cleanup_preserves_the_reservation_and_delayed_decision() {
    for candidate in [b"old", b"new"] {
        let e = delayed_decision(candidate);
        let key = keys()[e.me].clone();
        let reserved = e.d().proposal_intent.unwrap().slot;
        let pending = e.d().pending.unwrap().proposal;
        let unused = e.slot_free(BodyAllocation::Fixture).unwrap();
        let old = e.proposal(pending).header.clone();
        let backend = e.into_storage().edited_image(|m| {
            m.headers[reserved] = Some(old.clone());
            m.bodies[unused] = b"unused".to_vec();
            m.headers[unused] = Some(old.clone());
        });
        let reopened = DurableStore::open_buffered(backend, LIMITS).unwrap();
        assert!(reopened.header(reserved).is_none() && reopened.header(unused).is_none());
        assert_eq!(reopened.body(reserved), candidate);
        assert_eq!(reopened.header(pending.index), Some(&old));
        let mut out = Out::default();
        let mut e = Engine::recover(reopened, key.clone(), &mut out).unwrap();
        assert_eq!(e.d().slot.unwrap().index, reserved);
        assert_eq!(e.store.header(reserved).unwrap().content.round, 1);
        assert_eq!(e.proposal(pending).header, &old);
        e.validity(e.body_tag(pending), Status::Valid, &mut out)
            .unwrap();
        assert_eq!(out.decisions, [old.clone()]);
        let saved = DurableStore::open(e.into_storage().into_backend(), LIMITS).unwrap();
        assert!(saved.header(unused).is_none());
        let recovered = Engine::recover(saved, key, &mut out).unwrap();
        assert_eq!(out.decisions, [old.clone(), old.clone()]);
        assert_eq!(recovered.proposal(pending).body, b"old");
    }
}

fn reopen_witness(stage: &str, store: &impl Storage) {
    if std::env::var_os("RETENTION_AUDIT").is_none() {
        return;
    }
    let d = store
        .descriptor()
        .expect("fixture checkpoint has a descriptor");
    let c = store
        .config()
        .expect("fixture checkpoint has its configuration");
    let intent = d.proposal_intent.expect("fixture reserved a proposal slot");
    let pending = d.pending.expect("fixture retained a decision");
    let reference = |r: SlotRef| format!("{}:{}", r.index, hex::encode(r.header));
    let physical_header = |slot| {
        store
            .header(slot)
            .map_or_else(|| "-".into(), |h| hex::encode(h.identity(c)))
    };
    let body = |slot| hex::encode(c.body_id(store.body(slot)));
    let index = pending.certificate.index;
    let region = store
        .region_header(index)
        .expect("fixture retained a proof header");
    let CertKind::Decision { id, round } = region.kind else {
        panic!("expected a decision certificate");
    };
    let votes: Vec<_> = store.region_rows(index).iter().flatten().collect();
    assert_eq!(
        votes
            .iter()
            .map(|vote| vote.content.signer)
            .collect::<Vec<_>>(),
        [0, 2, 3]
    );
    assert!(votes.iter().all(|vote| vote.content.height == d.height
        && vote.content.round == round
        && vote.content.kind == VoteKind::Precommit
        && vote.content.id == Some(id)));
    assert_eq!(pending.certificate.digest, region.digest);
    assert_eq!(region.count, votes.len());
    let current = d.slot.map_or_else(|| "-".into(), reference);
    let own = store
        .own_header()
        .map_or_else(|| "-".into(), |h| hex::encode(h.identity(c)));
    eprintln!(
        "RETENTION_REOPEN {stage} {} {} {} {current} {} {}:{} {} {} {} {} {} \
         {index}:{} {} {} {} {round} {own}",
        d.height,
        d.round,
        d.proposal_published,
        reference(pending.proposal),
        intent.slot,
        hex::encode(intent.content.id),
        physical_header(pending.proposal.index),
        body(pending.proposal.index),
        physical_header(intent.slot),
        body(intent.slot),
        votes.len(),
        hex::encode(pending.certificate.digest),
        hex::encode(region.digest),
        region.count,
        hex::encode(id),
    );
}

#[test]
fn restart_after_signing_reuses_the_saved_signature() {
    struct NoNewProposal {
        backend: Disk,
        vote_signers: std::cell::Cell<usize>,
        sends: usize,
    }
    impl Sink for NoNewProposal {
        fn with_signing_permit<T>(
            &self,
            kind: Option<VoteKind>,
            sign: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            assert!(kind.is_some(), "proposal already signed");
            self.vote_signers.set(self.vote_signers.get() + 1);
            sign()
        }
        fn send(&mut self, _: Target, frame: Frame<'_>) {
            let saved = DurableStore::open(self.backend.clone(), LIMITS).unwrap();
            let d = saved.descriptor().unwrap();
            assert!(d.proposal_published);
            let reserved = d.proposal_intent.unwrap().slot;
            assert_eq!(saved.header(reserved), saved.own_header());
            if let Some(vote) = frame.outer {
                assert_eq!(saved.own(vote.content.kind), Some(vote));
            }
            if let Some(proposal) = frame.proposal {
                assert_eq!(saved.header(reserved), Some(proposal.header));
                assert_eq!(saved.body(reserved), proposal.body);
            }
            self.sends += 1;
        }
        fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
            panic!("decision before the pending body check");
        }
    }

    // An eager store can crash after recording its signature, before or after
    // copying it to the reserved position.
    for copied in [false, true] {
        let e = delayed_decision(b"old");
        let key = keys()[e.me].clone();
        let reserved = e.d().proposal_intent.unwrap().slot;
        let pending = e.d().pending.unwrap().proposal;
        let old = e.proposal(pending).header.clone();
        let signed = header(e.c(), 1, None, b"old");
        let mut backend = e.into_storage().edited_image(|m| {
            *m.own_header = Some(signed.clone());
            m.headers[reserved] = copied.then_some(signed.clone());
        });
        if std::env::var_os("RETENTION_AUDIT").is_some() {
            let mut image = vec![0; backend.block_size()];
            assert!(backend.load(&mut image).unwrap());
            eprintln!("RETENTION_REOPEN image {copied} {}", blake3::hash(&image));
        }
        let mut sink = NoNewProposal {
            backend: backend.clone(),
            vote_signers: std::cell::Cell::new(0),
            sends: 0,
        };
        let writes_before = backend.write_count();
        let store = DurableStore::open(backend, LIMITS).unwrap();
        assert!(store.header(reserved).is_none());
        assert_eq!(store.own_header(), Some(&signed));
        reopen_witness("opened", &store);
        let e = Engine::recover(store, key, &mut sink).unwrap();
        assert!(e.d().proposal_published);
        assert_eq!(e.store.header(reserved), Some(&signed));
        assert_eq!(e.proposal(pending).header, &old);
        let saved = DurableStore::open(e.into_storage().into_backend(), LIMITS).unwrap();
        assert!(saved.descriptor().unwrap().proposal_published);
        assert_eq!(saved.header(reserved), Some(&signed));
        assert_eq!(saved.header(pending.index), Some(&old));
        reopen_witness("published", &saved);
        if std::env::var_os("RETENTION_AUDIT").is_some() {
            let writes = sink.backend.write_count() - writes_before;
            eprintln!(
                "RETENTION_REOPEN effects {} {} {writes}",
                sink.vote_signers.get(),
                sink.sends
            );
        }
    }
}

#[test]
fn live_conflicts_are_never_repaired() {
    for overlap in [true, false] {
        let e = delayed_decision(b"old");
        let reserved = e.d().proposal_intent.unwrap().slot;
        let pending = e.d().pending.unwrap().proposal;
        let old = e.proposal(pending).header.clone();
        let backend = e.into_storage().edited_image(|m| {
            if overlap {
                m.headers[reserved] = Some(old.clone());
                m.descriptor
                    .as_mut()
                    .unwrap()
                    .pending
                    .as_mut()
                    .unwrap()
                    .proposal
                    .index = reserved;
            } else {
                m.bodies[pending.index] = b"new".to_vec();
            }
        });
        assert!(matches!(
            DurableStore::open(backend, LIMITS),
            Err(Error::Corrupt)
        ));
    }
}
