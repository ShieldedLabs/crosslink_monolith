mod public_retirement {
    use super::super::p108_validation_effects as reference;
    use super::*;
    use crate::engine::{CertKind, Header, MemoryStore, Storage, Votes};
    use std::sync::Mutex;
    use zcash_primitives::bft::{Certificate, FatPointerToTFC, TFCHash, scheme::TaggedSignature};

    #[derive(Default)]
    struct ProtocolOut {
        votes: Vec<Vote>,
        decisions: Vec<(Header, Vec<u8>, CertKind, Vec<Vote>)>,
    }
    impl Sink for ProtocolOut {
        fn send(&mut self, _: Target, frame: Frame<'_>) {
            if let Some(vote) = frame.outer {
                if !self.votes.contains(vote) {
                    self.votes.push(vote.clone());
                }
            }
        }
        fn decided(&mut self, _: BftHeight64, proposal: Proposal<'_>, proof: Group<'_>) {
            self.decisions.push((
                proposal.header.clone(),
                proposal.body.to_vec(),
                proof.kind,
                proof.votes.iter().cloned().collect(),
            ));
        }
    }
    fn ordinary<'a>(
        outer: Option<&'a Vote>,
        proposal: Option<Proposal<'a>>,
        groups: &'a [Group<'a>],
    ) -> Frame<'a> {
        Frame {
            message: Message::Ordinary,
            outer,
            proposal,
            groups,
        }
    }
    fn emitted(out: &ProtocolOut, kind: VoteKind, round: u64) -> Vote {
        out.votes
            .iter()
            .find(|v| v.content.kind == kind && v.content.round == round)
            .expect("required vote emitted by the real engine")
            .clone()
    }

    // Every vote and the signed proposal originate in an initialized engine.
    // No positive path changes a descriptor, slot, generation or signature.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Observation {
        descriptor: crate::engine::Descriptor,
        writes: usize,
        votes: [Option<Vote>; 3],
        pushes: usize,
        decision_scheduled: bool,
    }
    #[derive(Debug, PartialEq, Eq)]
    struct Boundary {
        before: Observation,
        after: Observation,
    }

    fn compare_successor(
        boundary: &Boundary,
        expected: reference::Completion,
        pending: BodyTag,
    ) -> Result<(), &'static str> {
        let (before, after) = (&boundary.before, &boundary.after);
        let mut descriptor = before.descriptor.clone();
        match expected {
            reference::Completion::Unchanged => {
                if before.writes != after.writes {
                    return Err("stale completion wrote storage");
                }
            }
            reference::Completion::Decided(id) if id == identity(pending) => {
                let slot = descriptor
                    .pending
                    .expect("authenticated pending decision")
                    .proposal;
                descriptor.statuses[slot.index] = Status::Valid;
                descriptor.step = Step::Decided;
                if after.writes <= before.writes {
                    return Err("decision changed without writing storage");
                }
            }
            _ => return Err("completion outside this pending-decision fixture"),
        }
        if descriptor != after.descriptor {
            return Err("validation successor differs from reference");
        }
        if before.votes != after.votes {
            return Err("nonmember emitted a vote on validation completion");
        }
        if before.pushes != after.pushes || before.decision_scheduled != after.decision_scheduled {
            return Err("decision callback occurred in the validation poll");
        }
        Ok(())
    }
    fn identity(tag: BodyTag) -> reference::RequestId {
        reference::RequestId {
            height: tag.height.0,
            header: tag.header,
            generation: tag.generation,
        }
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Effect {
        Requested(BodyTag),
        Answered(BodyTag),
        Pushed,
        Acknowledged,
    }
    #[derive(Debug, PartialEq, Eq)]
    struct Outcome {
        initial_current: BodyTag,
        pending: BodyTag,
        completions: Vec<Boundary>,
        effects: Vec<Effect>,
        descriptor: crate::engine::Descriptor,
        header: Header,
        certificate: Vec<Vote>,
        peer_votes: Vec<Vec<Vote>>,
        pushed: Vec<(Vec<u8>, FatPointerToTFC)>,
    }

    // The schedule supplies live roles. The reference uses the submitted and
    // completed identities to decide whether each answer can change state.
    fn compare(outcome: &Outcome) -> Result<(), &'static str> {
        let mut model = reference::Machine::default();
        model.set_live(reference::Live {
            current: Some(identity(outcome.initial_current)),
            pending: None,
        });
        let mut boundaries = outcome.completions.iter();
        let pending = identity(outcome.pending);
        for effect in &outcome.effects {
            match *effect {
                Effect::Requested(tag) => model.submit(identity(tag))?,
                Effect::Answered(tag) => {
                    model.set_live(reference::Live {
                        current: None,
                        pending: Some(pending),
                    });
                    let expected = model.complete(identity(tag))?;
                    compare_successor(
                        boundaries.next().ok_or("missing validation boundary")?,
                        expected,
                        outcome.pending,
                    )?;
                }
                Effect::Pushed => model.push(pending)?,
                Effect::Acknowledged => model.acknowledge(pending)?,
            }
        }
        if boundaries.next().is_some() {
            return Err("validation boundary without completion");
        }
        model.finish()
    }

    fn run(retain_pending: bool, misattribute: bool, emission: Emission) -> Outcome {
        let (mut config, _) = fixture();
        let keys: Vec<_> = (1..=4).map(|i| SigningKey::from([i; 32])).collect();
        config.initial_roster = keys
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let hot_key = PublicKey::Ed25519(VerificationKeyBytes::from(key).into());
                SortedRosterMember {
                    pub_key: PubKeyID(crate::engine::single_key_identity(&hot_key)),
                    hot_key,
                    key_version: 0,
                    stake: 1,
                    cumulative_stake: i as u64 + 1,
                }
            })
            .collect();
        config.max_members = 4;
        config.active_roster_max_n = 4;
        // Draws the first member for round 0 of height 4.
        config.vote_namespace = [10; 32];
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let height = BftHeight64(4);
        assert_eq!(c.proposer(height, 0), 0);
        let bytes = body(4);
        let mut peers: Vec<_> = keys
            .iter()
            .map(|key| {
                let mut e = Engine::boot(MemoryStore::default(), key.clone(), c.clone()).unwrap();
                e.set_emission(Emission::Guided);
                let mut out = ProtocolOut::default();
                e.init(&c, height, 0, &mut out).unwrap();
                (e, out)
            })
            .collect();
        {
            let (e, out) = &mut peers[0];
            e.supply_proposal(e.proposal_tag().unwrap(), &bytes, Status::Valid, out)
                .unwrap();
        }
        let header = peers[0]
            .0
            .storage()
            .header(peers[0].0.view().unwrap().slot.unwrap().index)
            .unwrap()
            .clone();
        assert_eq!(header.content.round, 0);
        for (e, out) in peers.iter_mut().take(3).skip(1) {
            e.receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &header,
                        body: &bytes,
                    }),
                    &[],
                ),
                Some(Status::Valid),
                out,
            )
            .unwrap();
        }
        let prevotes: Vec<_> = peers
            .iter()
            .take(3)
            .map(|(_, out)| emitted(out, VoteKind::Prevote, 0))
            .collect();
        for (e, out) in &mut peers {
            for vote in &prevotes {
                e.receive(ordinary(Some(vote), None, &[]), None, out)
                    .unwrap();
            }
        }
        // P3 never received the proposal and reaches its hard prevote cutoff.
        {
            let (e, out) = &mut peers[3];
            e.elapse_coalesced(c.timeouts.propose + c.timeouts.prevote, out)
                .unwrap();
        }
        let precommits: Vec<_> = peers
            .iter()
            .map(|(_, out)| emitted(out, VoteKind::Precommit, 0))
            .collect();
        assert!(
            precommits[..3]
                .iter()
                .all(|v| v.content.id == Some(header.content.id))
        );
        assert_eq!(precommits[3].content.id, None);
        // Three precommits arm the timer, but only two name the body.
        for i in [1, 2] {
            let (e, out) = &mut peers[i];
            for j in [1, 2, 3] {
                e.receive(ordinary(Some(&precommits[j]), None, &[]), None, out)
                    .unwrap();
            }
            e.elapse_coalesced(c.timeouts.precommit, out).unwrap();
            assert_eq!(e.view().unwrap().round, 1);
            assert!(out.decisions.is_empty());
        }
        let enters: Vec<_> = [1, 2]
            .map(|i| emitted(&peers[i].1, VoteKind::Enter, 1))
            .into();
        // P0 obtains the complete old-round certificate through ordinary votes.
        {
            let (e, out) = &mut peers[0];
            for vote in &precommits[..3] {
                e.receive(ordinary(Some(vote), None, &[]), None, out)
                    .unwrap();
            }
        }
        let (dec_header, dec_body, dec_kind, certificate) = peers[0]
            .1
            .decisions
            .first()
            .expect("real round-zero decision")
            .clone();
        assert_eq!(dec_header, header);
        assert_eq!(dec_body, bytes);
        assert_eq!(
            dec_kind,
            CertKind::Decision {
                round: 0,
                id: header.content.id
            }
        );
        assert_eq!(certificate.len(), 3);
        let groups = [Group {
            kind: dec_kind,
            votes: Votes::Dense(&certificate),
        }];
        let decision = Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(Proposal {
                header: &header,
                body: &bytes,
            }),
            groups: &groups,
        };
        let mut engine =
            Engine::boot(MemoryStore::default(), SigningKey::from([9; 32]), c.clone()).unwrap();
        engine.set_emission(emission);
        let mut events = Events::default();
        engine.init(&c, height, 0, &mut events).unwrap();
        assert_eq!(engine.local_index(), None);
        engine
            .receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &header,
                        body: &bytes,
                    }),
                    &[],
                ),
                None,
                &mut events,
            )
            .unwrap();
        let (mut host, _, _) = blocked_validator();
        let (release, gate) = std::sync::mpsc::channel();
        let gate = Mutex::new(gate);
        let validated = Arc::new(Mutex::new(Vec::new()));
        let observed_validations = validated.clone();
        host.validate = ClosureToValidateProposedBlock(Arc::new(move |value| {
            observed_validations.lock().unwrap().push(value.0.clone());
            gate.lock().unwrap().recv().unwrap();
            Box::pin(async { (TMStatus::Pass, TMStatusReason::None) })
        }));
        let pushes = Arc::new(Mutex::new(Vec::new()));
        let observed = pushes.clone();
        let effects = Arc::new(Mutex::new(Vec::new()));
        let observed_effects = effects.clone();
        let (acknowledge, acknowledgement) = tokio::sync::oneshot::channel();
        let acknowledgement = Mutex::new(Some(acknowledgement));
        host.push_decided = ClosureToPushDecidedBlock(Arc::new(move |value, pointer| {
            observed.lock().unwrap().push((value, pointer));
            observed_effects.lock().unwrap().push(Effect::Pushed);
            let reply = acknowledgement
                .lock()
                .unwrap()
                .take()
                .expect("one decision push");
            Box::pin(async move { reply.await.expect("decision acknowledgement") })
        }));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, 0, &config)
            .unwrap();
        let initial_current = engine.body_tag(engine.view().unwrap().slot.unwrap());
        let Asked::Body(old) = work.asker.asked.unwrap().0 else {
            panic!("received body request");
        };
        effects.lock().unwrap().push(Effect::Requested(old));
        if retain_pending {
            engine.receive(decision, None, &mut events).unwrap();
        }
        let jump = [Group {
            kind: CertKind::Jump { round: 1 },
            votes: Votes::Dense(&enters),
        }];
        engine
            .receive(ordinary(None, None, &jump), None, &mut events)
            .unwrap();
        assert_eq!(engine.view().unwrap().round, 1);
        work.schedule(&mut engine, &host, &mut events, 1, &config)
            .unwrap();
        if !retain_pending {
            assert!(engine.view().unwrap().slot.is_none());
            assert!(work.validations.is_empty());
            assert_eq!(work.asker.asked.unwrap().0, Asked::Body(old));
            engine.receive(decision, None, &mut events).unwrap();
            work.schedule(&mut engine, &host, &mut events, 2, &config)
                .unwrap();
        }
        let pending = engine.view().unwrap().pending.unwrap();
        let new = engine.body_tag(pending.proposal);
        assert_eq!(engine.group(pending.certificate).kind, dec_kind);
        assert_eq!(
            engine
                .group(pending.certificate)
                .votes
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            certificate
        );
        assert_eq!(old.height, new.height);
        assert_eq!(old.header, new.header);
        assert_eq!(old.generation == new.generation, retain_pending);
        assert_eq!(
            engine.storage().header(pending.proposal.index),
            Some(&header)
        );
        assert_eq!(engine.storage().body(pending.proposal.index), bytes);
        assert_eq!(engine.proposal(pending.proposal).header.content.round, 0);
        let expected_signatures = Certificate::from_signers(certificate.iter().map(|vote| {
            (
                vote.content.signer.try_into().unwrap(),
                TaggedSignature::from_bytes(vote.signature.as_bytes()).unwrap(),
            )
        }))
        .unwrap();
        let expected_pointer = FatPointerToTFC::from_parts(
            TFCHash(header.content.id),
            height,
            header.content.round.try_into().unwrap(),
            expected_signatures,
        );
        // The sole mutation is an explicit negative control on callback identity.
        if misattribute {
            work.asker.asked.as_mut().unwrap().0 = Asked::Body(new);
        }
        let observe =
            |engine: &Engine<MemoryStore>, work: &HostWork, events: &Events| Observation {
                descriptor: engine.view().unwrap().clone(),
                writes: engine.storage().writes,
                votes: events.votes.clone(),
                pushes: pushes.lock().unwrap().len(),
                decision_scheduled: work.decision.is_some(),
            };
        let complete =
            |engine: &mut Engine<MemoryStore>, work: &mut HostWork, events: &mut Events, now| {
                let before = observe(engine, work, events);
                let Asked::Body(completed_identity) = work.asker.asked.unwrap().0 else {
                    panic!("received body completion");
                };
                release.send(()).unwrap();
                await_validator(work);
                rt.block_on(work.poll(engine, events, now, &config, &host))
                    .unwrap();
                assert!(work.asker.asked.is_none());
                effects
                    .lock()
                    .unwrap()
                    .push(Effect::Answered(completed_identity));
                Boundary {
                    before,
                    after: observe(engine, work, events),
                }
            };
        let mut completions = vec![complete(&mut engine, &mut work, &mut events, 2)];
        // Fresh arbitration is outside the stale-answer boundary. Its submission
        // is a legitimate effect, even though the old answer itself must do nothing.
        if engine.view().unwrap().step != Step::Decided {
            work.schedule(&mut engine, &host, &mut events, 3, &config)
                .unwrap();
            let Asked::Body(requested) = work.asker.asked.unwrap().0 else {
                panic!("received body request");
            };
            effects.lock().unwrap().push(Effect::Requested(requested));
            completions.push(complete(&mut engine, &mut work, &mut events, 3));
        }
        assert_eq!(engine.view().unwrap().step, Step::Decided);
        work.schedule(&mut engine, &host, &mut events, 4, &config)
            .unwrap();
        work.schedule(&mut engine, &host, &mut events, 5, &config)
            .unwrap();
        assert!(
            rt.block_on(work.poll(&mut engine, &mut events, 5, &config, &host))
                .unwrap()
                .is_none()
        );
        assert!(work.decision.is_some());
        let pushes = pushes.lock().unwrap();
        assert_eq!(pushes.len(), 1);
        assert_eq!(pushes[0].0.0, bytes);
        assert_eq!(pushes[0].1, expected_pointer);
        acknowledge
            .send(HostTip {
                height,
                certificate: pushes[0].1.clone(),
                next_roster: config.initial_roster.clone(),
                next_vote_namespace: zcash_primitives::bft::VoteNamespace(config.vote_namespace),
            })
            .unwrap();
        let tip = rt
            .block_on(work.poll(&mut engine, &mut events, 6, &config, &host))
            .unwrap()
            .expect("decision acknowledgement returned by the runtime");
        assert_eq!(tip.height, height);
        assert_eq!(tip.certificate, expected_pointer);
        assert!(work.decision.is_none());
        effects.lock().unwrap().push(Effect::Acknowledged);
        assert_eq!(*validated.lock().unwrap(), vec![bytes.clone(); completions.len()]);
        Outcome {
            initial_current,
            pending: new,
            completions,
            effects: effects.lock().unwrap().clone(),
            descriptor: engine.view().unwrap().clone(),
            header,
            certificate,
            peer_votes: peers.into_iter().map(|(_, out)| out.votes).collect(),
            pushed: pushes
                .iter()
                .map(|(value, pointer)| (value.0.clone(), pointer.clone()))
                .collect(),
        }
    }
    #[test]
    fn public_protocol_delayed_validation_reacquisition() {
        for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
            let first = run(false, false, mode);
            assert_eq!(compare(&first), Ok(()));
            assert_eq!(first.completions.len(), 2);
            assert_eq!(first, run(false, false, mode));
        }
    }
    #[test]
    fn public_protocol_retained_validation_sharing() {
        for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
            let first = run(true, false, mode);
            assert_eq!(compare(&first), Ok(()));
            assert_eq!(first.completions.len(), 1);
            assert_eq!(first, run(true, false, mode));
        }
    }
    #[test]
    fn public_protocol_retagged_answer_negative_control() {
        for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
            let first = run(false, true, mode);
            assert_eq!(
                compare(&first),
                Err("validation reply differs from submitted identity")
            );
            let [completion] = first.completions.as_slice() else {
                panic!("the retagged reply suppressed the fresh request");
            };
            assert_ne!(completion.before.descriptor.step, Step::Decided);
            assert_eq!(completion.after.descriptor.step, Step::Decided);
            assert_eq!(first, run(false, true, mode));
        }
    }
}
