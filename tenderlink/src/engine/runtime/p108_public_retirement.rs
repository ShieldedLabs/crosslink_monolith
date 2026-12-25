mod public_retirement {
    use super::*;
    use crate::engine::{CertKind, Header, MemoryStore, Storage, Votes};
    use std::sync::Mutex;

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
        original_request: BodyTag,
        live_tag: BodyTag,
        completed_identity: BodyTag,
        before: Observation,
        after: Observation,
    }
    #[derive(Debug, PartialEq, Eq)]
    enum Violation {
        PrematureDecision,
        ConsensusChanged,
        StorageWrite,
        VoteChanged,
        CallbackChanged,
    }

    // This oracle receives only observations, never the fault selector.
    fn admissible(boundary: &Boundary) -> Result<(), Violation> {
        if boundary.original_request == boundary.live_tag {
            return Ok(());
        }
        let (before, after) = (&boundary.before, &boundary.after);
        if before.descriptor.step != Step::Decided && after.descriptor.step == Step::Decided {
            return Err(Violation::PrematureDecision);
        }
        if before.descriptor != after.descriptor {
            return Err(Violation::ConsensusChanged);
        }
        if before.writes != after.writes {
            return Err(Violation::StorageWrite);
        }
        if before.votes != after.votes {
            return Err(Violation::VoteChanged);
        }
        if before.pushes != after.pushes || before.decision_scheduled != after.decision_scheduled {
            return Err(Violation::CallbackChanged);
        }
        Ok(())
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Effect {
        Requested(BodyTag),
        Answered(BodyTag),
        Pushed,
    }
    #[derive(Debug, PartialEq, Eq)]
    struct Outcome {
        boundary: Boundary,
        requests: Vec<BodyTag>,
        effects: Vec<Effect>,
        descriptor: crate::engine::Descriptor,
        header: Header,
        certificate: Vec<Vote>,
        peer_votes: Vec<Vec<Vote>>,
        pushed: Vec<(Vec<u8>, zcash_primitives::bft::FatPointerToTFC)>,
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
        let (mut host, release, calls) = blocked_validator();
        let pushes = Arc::new(Mutex::new(Vec::new()));
        let observed = pushes.clone();
        let effects = Arc::new(Mutex::new(Vec::new()));
        let observed_effects = effects.clone();
        host.push_decided = ClosureToPushDecidedBlock(Arc::new(move |value, pointer| {
            observed.lock().unwrap().push((value, pointer));
            observed_effects.lock().unwrap().push(Effect::Pushed);
            Box::pin(std::future::pending())
        }));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, 0, &config)
            .unwrap();
        let old = work.validations[0].tag;
        assert_eq!(work.asker.asked.unwrap().0, Asked::Body(old));
        let mut requests = vec![old];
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
        let expected_pointer = chain::decision_fat_pointer(
            &c,
            config.active_roster_max_n,
            height,
            Proposal {
                header: &header,
                body: &bytes,
            },
            groups[0],
        )
        .unwrap();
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
        let before = observe(&engine, &work, &events);
        let Asked::Body(completed_identity) = work.asker.asked.unwrap().0 else {
            panic!("body request");
        };
        release.send(()).unwrap();
        await_validator(&work);
        effects
            .lock()
            .unwrap()
            .push(Effect::Answered(completed_identity));
        rt.block_on(work.poll(&mut engine, &mut events, 2, &config, &host))
            .unwrap();
        let boundary = Boundary {
            original_request: old,
            live_tag: new,
            completed_identity,
            before,
            after: observe(&engine, &work, &events),
        };
        // Fresh arbitration is outside the stale-answer boundary. Its submission
        // is a legitimate effect, even though the old answer itself must do nothing.
        if engine.view().unwrap().step != Step::Decided {
            work.schedule(&mut engine, &host, &mut events, 3, &config)
                .unwrap();
            assert_eq!(work.asker.asked.unwrap().0, Asked::Body(new));
            requests.push(new);
            effects.lock().unwrap().push(Effect::Requested(new));
            release.send(()).unwrap();
            await_validator(&work);
            effects.lock().unwrap().push(Effect::Answered(new));
            rt.block_on(work.poll(&mut engine, &mut events, 3, &config, &host))
                .unwrap();
        }
        assert_eq!(engine.view().unwrap().step, Step::Decided);
        work.schedule(&mut engine, &host, &mut events, 4, &config)
            .unwrap();
        work.schedule(&mut engine, &host, &mut events, 5, &config)
            .unwrap();
        let pushes = pushes.lock().unwrap();
        assert_eq!(pushes.len(), 1);
        assert_eq!(pushes[0].0.0, bytes);
        assert_eq!(pushes[0].1, expected_pointer);
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            requests.len()
        );
        Outcome {
            boundary,
            requests,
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
            assert_eq!(admissible(&first.boundary), Ok(()));
            assert_eq!(first.requests.len(), 2);
            assert_eq!(
                first.effects,
                vec![
                    Effect::Requested(first.requests[0]),
                    Effect::Answered(first.requests[0]),
                    Effect::Requested(first.requests[1]),
                    Effect::Answered(first.requests[1]),
                    Effect::Pushed
                ]
            );
            assert_eq!(first, run(false, false, mode));
        }
    }
    #[test]
    fn public_protocol_retained_validation_sharing() {
        for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
            let first = run(true, false, mode);
            assert_eq!(admissible(&first.boundary), Ok(()));
            assert_eq!(first.boundary.after.descriptor.step, Step::Decided);
            assert_eq!(first.requests.len(), 1);
            assert_eq!(
                first.effects,
                vec![
                    Effect::Requested(first.requests[0]),
                    Effect::Answered(first.requests[0]),
                    Effect::Pushed
                ]
            );
            assert_eq!(first, run(true, false, mode));
        }
    }
    #[test]
    fn public_protocol_retagged_answer_negative_control() {
        for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
            let first = run(false, true, mode);
            assert_eq!(
                admissible(&first.boundary),
                Err(Violation::PrematureDecision)
            );
            assert_eq!(first.requests.len(), 1);
            assert_eq!(
                first.effects,
                vec![
                    Effect::Requested(first.requests[0]),
                    Effect::Answered(first.boundary.live_tag),
                    Effect::Pushed
                ]
            );
            assert_eq!(first, run(false, true, mode));
        }
    }
}
