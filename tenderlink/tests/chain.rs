//! The tenderlink chain boundary uses the unchanged BFT block/vote/fat-pointer formats.
use ed25519_zebra::{Signature, SigningKey, VerificationKey, VerificationKeyBytes};
use tenderlink::engine::{
    chain::{MAX_ROUND, decision_fat_pointer},
    *,
};
use zcash_primitives::bft::{
    fat_pointer_history::{History, Layer, Leaf}, scheme::TaggedSignature,
    BftBlock, Certificate, TFCHash, FatPointerToBftBlock, HashKeys, PubKeyID, Vote as ChainVote,
};

/// The roster cap the exports here are made under: twelve seats, so a two-byte signer bitmap.
const ROSTER_MAX_N: usize = 12;

fn key(i: usize) -> SigningKey {
    SigningKey::from([u8::try_from(i + 1).unwrap(); 32])
}
fn config(namespace: Id, weights: &[u64]) -> Config {
    Config::crosslink(
        namespace,
        weights
            .iter()
            .enumerate()
            .map(|(i, &weight)| Member::single_ed25519(VerificationKeyBytes::from(&key(i)).into(), weight))
            .collect(),
        4096,
        u64::MAX / 2,
        Timeouts {
            propose: 30,
            prevote: 15,
            precommit: 25,
            inc_propose: 5,
            inc_prevote: 1,
            inc_precommit: 3,
        },
    )
    .unwrap()
}
fn native(c: &Config) -> Config {
    Config::new(
        c.domain(),
        c.members().to_vec(),
        c.max_body(),
        c.rho(),
        c.timeouts(),
    )
    .unwrap()
}
fn block(version: u32, height: u32) -> BftBlock {
    let mut history = History::new(Layer::Bft);
    let mut parent = FatPointerToBftBlock::null();
    for cited in 0..height {
        // Nobody signs the genesis TFC.
        let signed = (cited > 0).then(|| (0, TaggedSignature::ed25519([3; 64])));
        parent = FatPointerToBftBlock::from_parts(
            TFCHash([u8::try_from(cited + 1).unwrap(); 32]),
            BftHeight64(cited.into()),
            0,
            Certificate::from_signers(signed).unwrap(),
        );
        history.extend(Leaf::from_pointer(&parent)).unwrap();
    }
    let mut block = BftBlock {
        version,
        height: zcash_primitives::bft::BftHeight(height),
        previous_block_fat_ptr: parent,
        fat_pointer_history_root: [0; 32],
        headers: vec![],
        slashforks: vec![],
        do_not_include_until_bc_height: zcash_primitives::bft::BlockHeight64(0),
    };
    block.set_parent_history(&history);
    block
}
fn header(c: &Config, height: u64, round: Round, body: &[u8]) -> Header {
    let signer = c.proposer(BftHeight64(height), round);
    Header::try_sign(
        c,
        &key(signer),
        ProposalContent {
            height: BftHeight64(height),
            round,
            valid_round: None,
            id: c.body_id(body),
            signer: signer as u32,
        },
    )
    .unwrap()
}
fn vote(
    c: &Config,
    signer: usize,
    height: u64,
    round: Round,
    kind: VoteKind,
    id: Option<Id>,
) -> Vote {
    Vote::try_sign(
        c,
        &key(signer),
        VoteContent {
            height: BftHeight64(height),
            round,
            kind,
            id,
            signer: signer as u32,
        },
    )
    .unwrap()
}
fn precommits(c: &Config, h: &Header, signers: &[usize]) -> Vec<Vote> {
    signers
        .iter()
        .map(|&signer| {
            vote(
                c,
                signer,
                h.content.height.0,
                h.content.round,
                VoteKind::Precommit,
                Some(h.content.id),
            )
        })
        .collect()
}
fn decision<'a>(h: &Header, votes: &'a [Vote]) -> Group<'a> {
    Group {
        kind: CertKind::Decision {
            round: h.content.round,
            id: h.content.id,
        },
        votes: Votes::Dense(votes),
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

#[test]
fn chain_votes_match_existing_bytes_parser_and_namespaces() {
    for namespace in [[0; 32], [91; 32]] {
        let c = config(namespace, &[1, 1, 1, 1]);
        for round in [0, 17, MAX_ROUND] {
            for kind in [VoteKind::Prevote, VoteKind::Precommit] {
                for id in [None, Some([73; 32])] {
                    let v = vote(&c, 2, 0x0102_0304_0506_0708, round, kind, id);
                    let canonical = ChainVote {
                        validator_address: PubKeyID(c.members()[2].identity),
                        value: TFCHash(id.unwrap_or([0; 32])),
                        height: v.content.height,
                        typ: kind == VoteKind::Precommit,
                        round: i32::try_from(round).unwrap(),
                    };
                    let bytes = canonical.to_bytes();
                    assert_eq!(ChainVote::from_bytes(&bytes), canonical);
                    assert_eq!(&bytes[..32], &c.members()[2].identity);
                    assert_eq!(&bytes[32..64], &id.unwrap_or([0; 32]));
                    assert_eq!(&bytes[64..72], &v.content.height.0.to_le_bytes());
                    let encoded_round = u32::try_from(round).unwrap()
                        | if kind == VoteKind::Precommit {
                            0x8000_0000
                        } else {
                            0
                        };
                    assert_eq!(&bytes[72..], &encoded_round.to_le_bytes());
                    // The vote's bytes and its namespace, under the vote context as FIPS 205
                    // binds one: 0, its length, then it.
                    let context = zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT;
                    let mut signed = vec![0, context.len() as u8];
                    signed.extend_from_slice(context);
                    signed.extend_from_slice(&bytes);
                    signed.extend_from_slice(&namespace);
                    assert_eq!(v.signature, Sig::ed25519(key(2).sign(&signed).to_bytes()));
                    assert!(v.verify(&c));
                    let PublicKey::Ed25519(hot_key) = c.members()[2].hot_key else {
                        unreachable!("the test's keys are Ed25519")
                    };
                    let vk = VerificationKey::try_from(VerificationKeyBytes::from(hot_key)).unwrap();
                    let raw: [u8; 64] = v.signature.as_bytes()[1..].try_into().unwrap();
                    assert!(vk.verify(&Signature::from(raw), &signed).is_ok());
                    assert!(!v.verify(&config([92; 32], &[1, 1, 1, 1])));
                }
            }
        }
    }
}

#[test]
fn modes_and_internal_signatures_are_separate() {
    let c = config([0; 32], &[1, 1, 1, 1]);
    let n = native(&c);
    let changed = config(c.domain(), &[4, 1, 1, 1]);
    assert!(c.is_crosslink());
    assert!(!n.is_crosslink());
    assert_ne!(c.hash(), n.hash());
    assert_ne!(c.hash(), changed.hash());
    assert_eq!(
        n.body_id(b"opaque native value"),
        body_id(b"opaque native value")
    );
    assert_ne!(
        c.body_id(b"opaque native value"),
        n.body_id(b"opaque native value")
    );
    for kind in [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit] {
        let a = vote(&c, 1, 7, 2, kind, None);
        let b = vote(&n, 1, 7, 2, kind, None);
        assert!(a.verify(&c));
        assert!(b.verify(&n));
        assert!(!a.verify(&n));
        assert!(!b.verify(&c));
        // The existing chain contract cannot bind weights/config hashes. The
        // host's agreed chain-state provenance supplies that binding instead.
        assert_eq!(a.verify(&changed), kind != VoteKind::Enter);
    }
    let h = header(&c, 7, 2, b"header body");
    assert!(h.verify(&c));
    assert!(!h.verify(&n));
    assert!(!h.verify(&changed));
    let nzero = vote(&n, 0, 7, u64::MAX, VoteKind::Precommit, Some([0; 32]));
    assert!(nzero.verify(&n));
    assert!(!nzero.verify(&c));
}

#[test]
fn exported_decisions_validate_and_roundtrip_without_resigning_or_reordering() {
    for namespace in [[0; 32], [19; 32]] {
        let c = config(namespace, &[4, 2, 1, 1]);
        for version in [1, 2] {
            for height in [0, 7] {
                let b = block(version, height);
                let bytes = b.to_proposal_bytes().unwrap();
                assert_eq!(c.body_id(&bytes), b.blake3_hash().0);
                let mut ledger = Vec::new();
                b.zcash_serialize(&mut ledger).unwrap();
                assert_eq!(c.body_id(&bytes), HashKeys::default().value_id.hash(&ledger));
                for round in [0, 17, MAX_ROUND] {
                    let h = header(&c, u64::from(height), round, &bytes);
                    let votes = precommits(&c, &h, &[0, 2, 3]);
                    let p = Proposal {
                        header: &h,
                        body: &bytes,
                    };
                    let pointer =
                        decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(u64::from(height)), p, decision(&h, &votes))
                            .unwrap();
                    assert!(pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(namespace), |i| c.signer_at(i)));
                    assert_eq!(pointer.points_at_block_hash(), b.blake3_hash());
                    // The bitmap names the signers' positions in the roster.
                    assert_eq!(pointer.certificate.positions().collect::<Vec<_>>(), vec![0, 2, 3]);
                    assert_eq!(pointer.certificate.signer_bitmap()[..2], [0b1101, 0]);
                    let template = pointer.get_vote_template();
                    assert!(template.typ);
                    assert_eq!(template.height, zcash_primitives::bft::BftHeight64(u64::from(height)));
                    assert_eq!(u64::try_from(template.round).unwrap(), round);
                    for ((position, signature), vote) in pointer.certificate.iter().zip(&votes) {
                        assert_eq!(position, vote.content.signer as usize);
                        assert_eq!(signature.as_bytes(), vote.signature.as_bytes());
                    }
                    let mut serialized = Vec::new();
                    pointer.zcash_serialize(&mut serialized).unwrap();
                    assert_eq!(serialized, pointer.to_bytes());
                    assert_eq!(
                        FatPointerToBftBlock::try_from_bytes(&serialized),
                        Some(pointer.clone())
                    );
                    let sparse = [Some(votes[0].clone()), None, Some(votes[1].clone()), Some(votes[2].clone())];
                    let g = Group {
                        kind: decision(&h, &votes).kind,
                        votes: Votes::Rows(&sparse),
                    };
                    assert_eq!(
                        decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(u64::from(height)), p, g).unwrap(),
                        pointer
                    );
                    assert!(!pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace([20; 32]), |i| c.signer_at(i)));
                }
            }
        }
    }
}

#[test]
fn exporter_rejects_bad_certificates_and_noncanonical_or_wrong_height_bodies() {
    let c = config([12; 32], &[4, 2, 1, 1]);
    let bytes = block(2, 7).to_proposal_bytes().unwrap();
    let h = header(&c, 7, 1, &bytes);
    let votes = precommits(&c, &h, &[0, 1]); // six of eight is a strict quorum
    let p = Proposal {
        header: &h,
        body: &bytes,
    };
    assert!(decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(7), p, decision(&h, &votes)).is_ok());
    // Four members under a cap of three: the export names no position the network has no seat for.
    assert_eq!(decision_fat_pointer(&c, 3, BftHeight64(7), p, decision(&h, &votes)), Err(Error::Invalid));
    assert_eq!(
        decision_fat_pointer(&native(&c), ROSTER_MAX_N, BftHeight64(7), p, decision(&h, &votes)),
        Err(Error::Config)
    );
    assert_eq!(
        decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(8), p, decision(&h, &votes)),
        Err(Error::Invalid)
    );
    for kind in [
        CertKind::Polka {
            round: 1,
            id: h.content.id,
        },
        CertKind::Timeout { round: 1 },
        CertKind::Decision {
            round: 2,
            id: h.content.id,
        },
        CertKind::Decision {
            round: 1,
            id: [13; 32],
        },
    ] {
        assert_eq!(
            decision_fat_pointer(&c, ROSTER_MAX_N,
                BftHeight64(7),
                p,
                Group {
                    kind,
                    votes: Votes::Dense(&votes)
                }
            ),
            Err(Error::Invalid)
        );
    }
    for bad in [
        vec![],
        vec![votes[0].clone()],
        vec![votes[1].clone()],
        vec![votes[0].clone(), votes[0].clone()],
        vec![votes[1].clone(), votes[0].clone()], // genuine quorum, but chain-invalid order
    ] {
        assert_eq!(
            decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(7), p, decision(&h, &bad)),
            Err(Error::Invalid)
        );
    }
    for field in 0..7 {
        let mut bad = votes.clone();
        match field {
            0 => bad[1].signature[0] ^= 1,
            1 => bad[1].content.signer = u32::MAX,
            2 => bad[1].content.height.0 += 1,
            3 => bad[1].content.round += 1,
            4 => bad[1].content.kind = VoteKind::Prevote,
            5 => bad[1].content.id = None,
            _ => bad[1].content.id = Some([0; 32]),
        }
        assert_eq!(
            decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(7), p, decision(&h, &bad)),
            Err(Error::Invalid)
        );
    }
    let mut bad_header = h.clone();
    bad_header.signature[0] ^= 1;
    assert_eq!(
        decision_fat_pointer(&c, ROSTER_MAX_N,
            BftHeight64(7),
            Proposal {
                header: &bad_header,
                body: &bytes
            },
            decision(&h, &votes)
        ),
        Err(Error::Invalid)
    );
    let mut too_many_headers = bytes.clone();
    // The header count follows the version, height, parent fat pointer and history root.
    too_many_headers[4 + 4 + 92 + 32 + 2] = 1;
    let mut trailing = bytes.clone();
    trailing.push(0);
    for bad_body in [
        too_many_headers,
        trailing,
        vec![1, 2, 3],
        block(2, 8).to_proposal_bytes().unwrap(),
    ] {
        let bad_header = header(&c, 7, 1, &bad_body);
        let bad_votes = precommits(&c, &bad_header, &[0, 1]);
        assert_eq!(
            decision_fat_pointer(&c, ROSTER_MAX_N,
                BftHeight64(7),
                Proposal {
                    header: &bad_header,
                    body: &bad_body
                },
                decision(&bad_header, &bad_votes)
            ),
            Err(Error::Invalid)
        );
    }
    let mut mismatched = bytes.clone();
    *mismatched.last_mut().unwrap() ^= 1;
    assert_eq!(
        decision_fat_pointer(&c, ROSTER_MAX_N,
            BftHeight64(7),
            Proposal {
                header: &h,
                body: &mismatched
            },
            decision(&h, &votes)
        ),
        Err(Error::Invalid)
    );
}

#[derive(Default)]
struct Recorder {
    votes: Vec<Vote>,
    decisions: Vec<FatPointerToBftBlock>,
    config: Option<Config>,
}
impl Sink for Recorder {
    fn send(&mut self, _: Target, f: Frame<'_>) {
        if let Some(v) = f.outer {
            self.votes.push(v.clone());
        }
    }
    fn decided(&mut self, height: BftHeight64, p: Proposal<'_>, g: Group<'_>) {
        self.decisions
            .push(decision_fat_pointer(self.config.as_ref().unwrap(), ROSTER_MAX_N, height, p, g).unwrap());
    }
}
fn engine(c: &Config, height: u64) -> (Engine<MemoryStore>, Recorder) {
    let mut e = Engine::boot(MemoryStore::default(), key(0), c.clone()).unwrap();
    let mut s = Recorder {
        config: Some(c.clone()),
        ..Default::default()
    };
    e.init(c, BftHeight64(height), 0, &mut s).unwrap();
    (e, s)
}

#[test]
fn bounds_and_nil_alias_fail_before_signing_and_invalid_peers_do_not_panic() {
    let c = config([3; 32], &[1, 1, 1, 1]);
    let (mut e, mut s) = engine(&c, 0);
    for kind in [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit] {
        let good = vote(&c, 1, 0, 0, kind, None);
        for round in [MAX_ROUND + 1, u64::from(u32::MAX), u64::MAX] {
            let content = VoteContent {
                round,
                ..good.content
            };
            assert_eq!(Vote::try_sign(&c, &key(1), content), Err(Error::Exhausted));
            let bad = Vote { content, ..good.clone() };
            assert!(!bad.verify(&c));
            e.receive(
                ordinary(Some(&bad), None, &[]),
                None,
                &mut s,
            )
            .unwrap();
            assert_eq!(e.view().unwrap().round, 0);
        }
        for content in [
            VoteContent {
                id: Some([0; 32]),
                ..good.content
            },
            VoteContent {
                signer: u32::MAX,
                ..good.content
            },
        ] {
            assert_eq!(Vote::try_sign(&c, &key(1), content), Err(Error::Invalid));
            let bad = Vote { content, ..good.clone() };
            assert!(!bad.verify(&c));
            e.receive(
                ordinary(Some(&bad), None, &[]),
                None,
                &mut s,
            )
            .unwrap();
        }
        assert_eq!(
            Vote::try_sign(&c, &key(2), good.content),
            Err(Error::Invalid)
        );
    }
    let bytes = block(2, 0).to_proposal_bytes().unwrap();
    let h = header(&c, 0, 0, &bytes);
    for content in [
        ProposalContent {
            round: MAX_ROUND + 1,
            ..h.content
        },
        ProposalContent {
            valid_round: Some(MAX_ROUND + 1),
            ..h.content
        },
    ] {
        assert_eq!(
            Header::try_sign(&c, &key(0), content),
            Err(Error::Exhausted)
        );
        let bad = Header { content, ..h.clone() };
        assert!(!bad.verify(&c));
        assert_eq!(
            e.receive(
                ordinary(
                    None,
                    Some(Proposal {
                        header: &bad,
                        body: &bytes
                    }),
                    &[]
                ),
                Some(Status::Valid),
                &mut s
            ),
            Err(Error::Invalid)
        );
    }
    let zero = ProposalContent {
        id: [0; 32],
        ..h.content
    };
    assert_eq!(Header::try_sign(&c, &key(0), zero), Err(Error::Invalid));
    let wrong_hash = Header::try_sign(
        &c,
        &key(0),
        ProposalContent {
            id: body_id(&bytes),
            ..h.content
        },
    )
    .unwrap();
    assert_eq!(
        e.receive(
            ordinary(
                None,
                Some(Proposal {
                    header: &wrong_hash,
                    body: &bytes
                }),
                &[]
            ),
            Some(Status::Valid),
            &mut s
        ),
        Err(Error::Invalid)
    );
}

#[test]
fn maximum_round_exhaustion_never_signs_or_publishes_a_truncated_round() {
    let c = config([8; 32], &[1, 1, 1, 1]);
    let (mut e, mut s) = engine(&c, 0);
    let enters = [
        vote(&c, 1, 0, MAX_ROUND, VoteKind::Enter, None),
        vote(&c, 2, 0, MAX_ROUND, VoteKind::Enter, None),
    ];
    let groups = [Group {
        kind: CertKind::Jump { round: MAX_ROUND },
        votes: Votes::Dense(&enters),
    }];
    e.receive(ordinary(None, None, &groups), None, &mut s)
        .unwrap();
    assert_eq!(e.view().unwrap().round, MAX_ROUND);
    let pcs: Vec<_> = (1..4)
        .map(|i| vote(&c, i, 0, MAX_ROUND, VoteKind::Precommit, None))
        .collect();
    let groups = [Group {
        kind: CertKind::Timeout { round: MAX_ROUND },
        votes: Votes::Dense(&pcs),
    }];
    e.receive(ordinary(None, None, &groups), None, &mut s)
        .unwrap();
    let before = s.votes.clone();
    let duration = c.timeouts().precommit + c.timeouts().inc_precommit * MAX_ROUND;
    assert_eq!(e.elapse(duration, &mut s), Err(Error::Exhausted));
    assert_eq!(e.view().unwrap().round, MAX_ROUND);
    assert_eq!(s.votes, before);
    assert!(
        s.votes
            .iter()
            .all(|v| v.content.round <= MAX_ROUND && v.verify(&c))
    );
    assert_eq!(e.elapse(0, &mut s), Err(Error::Inactive));
}

#[test]
fn engine_decisions_and_recovery_use_keyed_bodies_and_original_signatures() {
    for namespace in [[0; 32], [32; 32]] {
        let c = config(namespace, &[1]);
        let (mut e, mut s) = engine(&c, 7);
        let bytes = block(2, 7).to_proposal_bytes().unwrap();
        let before = e.storage().clone();
        let first_write = before.writes;
        e.supply_proposal(e.proposal_tag().unwrap(), &bytes, Status::Valid, &mut s)
            .unwrap();
        assert_eq!(e.view().unwrap().step, Step::Decided);
        assert_eq!(s.decisions.len(), 1);
        let pointer = s.decisions[0].clone();
        assert!(pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(namespace), |i| c.signer_at(i)));
        let last_write = e.storage().writes;
        let mut out = Recorder {
            config: Some(c.clone()),
            ..Default::default()
        };
        let recovered = Engine::recover(e.into_storage(), key(0), &mut out).unwrap();
        assert!(recovered.storage().config().unwrap().is_crosslink());
        assert_eq!(out.decisions, [pointer.clone()]);
        assert!(
            out.votes.is_empty(),
            "decided recovery must not sign or emit new votes"
        );
        assert_eq!(recovered.storage().writes, last_write);
        // Every crash boundary in local proposal publication/decision must
        // recover with the contextual hash, including unfinished header intent.
        let mut probe_sink = Recorder {
            config: Some(c.clone()),
            ..Default::default()
        };
        let probe = Engine::recover(before.clone(), key(0), &mut probe_sink).unwrap();
        let recovery_writes = probe.storage().writes - first_write;
        for cut in first_write..last_write {
            let mut store = before.clone();
            store.fail_at = Some(cut + recovery_writes);
            let mut sink = Recorder {
                config: Some(c.clone()),
                ..Default::default()
            };
            let mut e = Engine::recover(store, key(0), &mut sink).unwrap();
            assert_eq!(
                e.supply_proposal(e.proposal_tag().unwrap(), &bytes, Status::Valid, &mut sink),
                Err(Error::Storage)
            );
            let mut store = e.into_storage();
            store.clear_fault();
            let mut sink = Recorder {
                config: Some(c.clone()),
                ..Default::default()
            };
            let mut e = Engine::recover(store, key(0), &mut sink).unwrap();
            if let Some(tag) = e.proposal_tag() {
                e.supply_proposal(tag, &bytes, Status::Valid, &mut sink)
                    .unwrap();
            }
            assert_eq!(e.view().unwrap().step, Step::Decided, "cut {cut}");
            assert_eq!(sink.decisions, [pointer.clone()], "cut {cut}");
        }
    }
}

#[test]
fn configuration_banks_rebuild_the_mode_and_recovery_rejects_invalid_rounds() {
    let c = config([0; 32], &[1]);
    let (mut e, mut s) = engine(&c, 0);
    for (height, next) in [native(&c), config([1; 32], &[2, 1]), config([2; 32], &[1])]
        .into_iter()
        .enumerate()
    {
        e.init(&next, BftHeight64(height as u64 + 1), 100, &mut s).unwrap();
        assert_eq!(e.storage().config(), Some(&next));
        e = Engine::recover(e.into_storage(), key(0), &mut s).unwrap();
        assert_eq!(
            e.storage().config().unwrap().is_crosslink(),
            next.is_crosslink()
        );
        assert_eq!(e.view().unwrap().config, next.hash());
    }
    let mut store = e.into_storage();
    let mut d = store.descriptor().unwrap().clone();
    d.round = MAX_ROUND + 1;
    store.write_descriptor(&d).unwrap();
    let mut out = Recorder::default();
    assert!(matches!(
        Engine::recover(store, key(0), &mut out),
        Err(Error::Corrupt)
    ));
    assert!(out.votes.is_empty());
    assert!(out.decisions.is_empty());
}

#[test]
fn received_chain_decision_retains_keyed_body_across_pending_recovery() {
    let c = config([43; 32], &[1, 1, 1, 1]);
    let (mut e, mut sink) = engine(&c, 7);
    let bytes = block(2, 7).to_proposal_bytes().unwrap();
    let h = header(&c, 7, 9, &bytes);
    let votes = precommits(&c, &h, &[0, 1, 2]);
    let groups = [decision(&h, &votes)];
    let frame = Frame {
        message: Message::Dec,
        outer: None,
        proposal: Some(Proposal {
            header: &h,
            body: &bytes,
        }),
        groups: &groups,
    };
    e.receive(frame, None, &mut sink).unwrap();
    assert!(e.view().unwrap().pending.is_some());
    assert!(sink.decisions.is_empty());
    let mut out = Recorder {
        config: Some(c.clone()),
        ..Default::default()
    };
    let mut e = Engine::recover(e.into_storage(), key(0), &mut out).unwrap();
    assert!(out.decisions.is_empty());
    e.receive(frame, Some(Status::Valid), &mut out).unwrap();
    assert_eq!(e.view().unwrap().step, Step::Decided);
    assert_eq!(out.decisions.len(), 1);
    let pointer = &out.decisions[0];
    assert!(pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(c.domain()), |i| c.signer_at(i)));
    assert_eq!(pointer.points_at_block_hash().0, c.body_id(&bytes));
    assert_eq!(
        pointer
            .certificate
            .signatures()
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect::<Vec<_>>(),
        votes.iter().map(|v| v.signature.as_bytes().to_vec()).collect::<Vec<_>>()
    );
}

/// A node holding a hot key newer than its roster entry names signs with the named one and
/// co-signs with the newer; the co-signature verifies under the newer key in its own context, the
/// vote still verifies against the roster, and the certificate carries the primary signature only.
#[test]
fn newer_hot_key_co_signs_and_the_certificate_drops_the_co_signature() {
    use zcash_primitives::bft::scheme::Scheme;
    let keys: Vec<_> = (0..4u8)
        .map(|i| HotKeys::derived([0x60 + i; 32], Scheme::Blincs, [0x70 + i; 32], 1))
        .collect();
    let members: Vec<_> = keys
        .iter()
        .map(|k| Member {
            identity: k.identity(),
            hot_key: k.public_key(0).unwrap(),
            key_version: 0,
            weight: 1,
        })
        .collect();
    let c = Config::crosslink([5; 32], members, 4096, u64::MAX / 2, config([0; 32], &[1]).timeouts()).unwrap();
    let b = block(2, 3);
    let bytes = b.to_proposal_bytes().unwrap();
    let content = ProposalContent {
        height: BftHeight64(3),
        round: 0,
        valid_round: None,
        id: c.body_id(&bytes),
        signer: c.proposer(BftHeight64(3), 0) as u32,
    };
    let h = Header::try_sign(&c, &keys[content.signer as usize], content).unwrap();
    assert!(h.verify(&c));
    assert_eq!(h.cosig.as_ref().map(|cosig| cosig.key_version), Some(1));
    // Identity and equality leave the co-signature out.
    let bare = Header { cosig: None, ..h.clone() };
    assert_eq!(bare, h);
    assert_eq!(bare.identity(&c), h.identity(&c));
    let votes: Vec<_> = [0, 1, 2]
        .into_iter()
        .map(|signer| {
            Vote::try_sign(
                &c,
                &keys[signer],
                VoteContent {
                    height: BftHeight64(3),
                    round: 0,
                    kind: VoteKind::Precommit,
                    id: Some(content.id),
                    signer: signer as u32,
                },
            )
            .unwrap()
        })
        .collect();
    for (signer, vote) in votes.iter().enumerate() {
        assert!(vote.verify(&c));
        let cosig = vote.cosig.clone().expect("the newer key co-signs");
        assert_eq!(cosig.key_version, 1);
        let newer = keys[signer].public_key(1).unwrap();
        let mut signed = zcash_primitives::bft::VoteNamespace(c.domain())
            .signed_vote_bytes(&ChainVote {
                validator_address: PubKeyID(keys[signer].identity()),
                value: TFCHash(content.id),
                height: zcash_primitives::bft::BftHeight64(3),
                typ: true,
                round: 0,
            }.to_bytes())
            .to_vec();
        assert!(cosig.signature.verify(&newer, context::VOTE_COSIGN, &signed));
        assert!(!cosig.signature.verify(&newer, context::VOTE, &signed));
        signed[0] ^= 1;
        assert!(!cosig.signature.verify(&newer, context::VOTE_COSIGN, &signed));
    }
    let pointer = decision_fat_pointer(&c, ROSTER_MAX_N, BftHeight64(3), Proposal { header: &h, body: &bytes }, decision(&h, &votes)).unwrap();
    for (signature, vote) in pointer.certificate.signatures().iter().zip(&votes) {
        assert_eq!(signature.as_bytes(), vote.signature.as_bytes());
    }
    assert!(pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(c.domain()), |i| c.signer_at(i)));
    // The same votes signed by keys whose newest is the named one carry no co-signature.
    let same = HotKeys::derived([0x60; 32], Scheme::Blincs, [0x70; 32], 0);
    let vote = Vote::try_sign(&c, &same, votes[0].content).unwrap();
    assert_eq!(vote.cosig, None);
    assert_eq!(vote.signature, votes[0].signature);
}

/// The version a node co-signs with follows what its host's best chain last published for its
/// identity: nothing published leaves the version its keys began with, a published key the node
/// derives becomes the newest, a reorg that takes the certificate out drops it back, a higher one
/// published later takes over, and a published key the node does not derive (another secret, or
/// another build's scheme) is never co-signed with.
#[test]
fn newest_hot_key_follows_the_published_chain_and_falls_back_on_a_reorg() {
    use zcash_primitives::bft::scheme::Scheme;
    let keys = HotKeys::derived([0x61; 32], Scheme::Blincs, [0x71; 32], 0);
    let member = Member { identity: keys.identity(), hot_key: keys.public_key(0).unwrap(), key_version: 0, weight: 1 };
    let members = std::iter::once(member.clone())
        .chain((1..4u8).map(|i| {
            let other = HotKeys::derived([0x61 + i; 32], Scheme::Blincs, [0x71 + i; 32], 0);
            Member { identity: other.identity(), hot_key: other.public_key(0).unwrap(), key_version: 0, weight: 1 }
        }))
        .collect();
    let c = Config::crosslink([5; 32], members, 4096, u64::MAX / 2, config([0; 32], &[1]).timeouts()).unwrap();
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Precommit, id: Some(c.body_id(b"body")), signer: 0 };
    let cosigned_with = |keys: &HotKeys| Vote::try_sign(&c, keys, content).unwrap().cosig.map(|cosig| cosig.key_version);
    let v1 = keys.public_key(1).unwrap();
    let v2 = keys.public_key(2).unwrap();

    assert_eq!(keys.follow_published(None), None, "nothing published: unchanged");
    assert_eq!((keys.newest(), cosigned_with(&keys)), (0, None));

    assert_eq!(keys.follow_published(Some((1, &v1))), Some(0), "v1 mined");
    assert_eq!((keys.newest(), cosigned_with(&keys)), (1, Some(1)));
    assert_eq!(keys.follow_published(Some((1, &v1))), None, "each tick repeats it");

    assert_eq!(keys.follow_published(None), Some(1), "a reorg takes v1's certificate out");
    assert_eq!((keys.newest(), cosigned_with(&keys)), (0, None));

    assert_eq!(keys.follow_published(Some((2, &v2))), Some(0), "v2 mined on the new best chain");
    assert_eq!((keys.newest(), cosigned_with(&keys)), (2, Some(2)));

    // The chain going back to v1 (a reorg onto a branch holding only v1) goes back with it.
    assert_eq!(keys.follow_published(Some((1, &v1))), Some(2));
    assert_eq!(keys.newest(), 1);

    // A key the node does not derive at that version: no co-signing with it, back to v0.
    let other = HotKeys::derived([0x61; 32], Scheme::Blincs, [0x72; 32], 0).public_key(3).unwrap();
    assert_eq!(keys.follow_published(Some((3, &other))), Some(1));
    assert_eq!((keys.newest(), cosigned_with(&keys)), (0, None));

    // The roster naming the published version itself: no co-signature, whatever the chain says.
    let rostered = Member { hot_key: v2.clone(), key_version: 2, ..member };
    let c2 = Config::crosslink([5; 32], std::iter::once(rostered).chain(c.members()[1..].iter().cloned()).collect(), 4096, u64::MAX / 2, config([0; 32], &[1]).timeouts()).unwrap();
    keys.follow_published(Some((2, &v2)));
    assert_eq!(Vote::try_sign(&c2, &keys, content).unwrap().cosig, None);
}

/// A co-signature is kept only if it verifies under the key its signer last published, of a
/// version newer than the roster's; otherwise the vote or header is taken without it. The primary
/// signature alone decides validity, so a relay that corrupts or invents a co-signature cannot
/// censor a rotating finalizer, nor make others store and relay junk.
#[test]
fn co_signature_is_kept_only_under_the_published_key_and_never_decides_validity() {
    use zcash_primitives::bft::scheme::Scheme;
    let keys: Vec<_> = (0..4u8)
        .map(|i| HotKeys::derived([0x60 + i; 32], Scheme::Blincs, [0x70 + i; 32], 1))
        .collect();
    let members: Vec<_> = keys
        .iter()
        .map(|k| Member { identity: k.identity(), hot_key: k.public_key(0).unwrap(), key_version: 0, weight: 1 })
        .collect();
    let c = Config::crosslink([5; 32], members, 4096, u64::MAX / 2, config([0; 32], &[1]).timeouts()).unwrap();
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Precommit, id: Some(c.body_id(b"body")), signer: 0 };
    let vote = Vote::try_sign(&c, &keys[0], content).unwrap();
    let cosig = vote.cosig.clone().expect("the newer key co-signs");
    assert_eq!(cosig.key_version, 1);
    // What this node's runtime knows of published keys; another node's watch is its own.
    let watch = KeyWatch::default();
    let other_node = KeyWatch::default();
    let kept = |v: &Vote| v.with_verified_cosig(&c, &watch).cosig;

    // Nothing published: the vote stands on its signature, without the co-signature.
    let stripped = watch.cosignatures_stripped();
    assert!(vote.verify(&c));
    assert_eq!(kept(&vote), None);
    assert_eq!(watch.cosignatures_stripped(), stripped + 1);

    watch.set_published_hot_keys(BftHeight64(3), [(keys[0].identity(), 1, keys[0].public_key(1).unwrap())]);
    let verified = watch.cosignatures_verified();
    assert_eq!(kept(&vote), Some(cosig.clone()), "co-signed by the published key");
    assert_eq!(watch.cosignatures_verified(), verified + 1);
    assert_eq!(vote.with_verified_cosig(&c, &other_node).cosig, None, "another node's watch has published nothing");
    assert_eq!((other_node.cosignatures_verified(), other_node.cosignatures_stripped()), (0, 1));

    // A flipped byte, another identity's key, a version never published, and the roster's own
    // version are each dropped; the vote verifies and equals the original every time.
    let mut corrupted = vote.clone();
    corrupted.cosig.as_mut().unwrap().signature[3] ^= 1;
    let forged = Vote { cosig: Vote::try_sign(&c, &keys[1], VoteContent { signer: 1, ..content }).unwrap().cosig, ..vote.clone() };
    let junk = Vote { cosig: Some(CoSig { key_version: 7, ..cosig.clone() }), ..vote.clone() };
    let rostered = Vote { cosig: Some(CoSig { key_version: 0, ..cosig.clone() }), ..vote.clone() };
    for (what, v) in [("corrupted", corrupted.clone()), ("forged", forged), ("junk version", junk), ("roster version", rostered)] {
        let stripped = watch.cosignatures_stripped();
        assert!(v.verify(&c), "{what}: the vote stays valid");
        assert_eq!(v, vote, "{what}: equality leaves the co-signature out");
        assert_eq!(kept(&v), None, "{what}: dropped");
        assert_eq!(watch.cosignatures_stripped(), stripped + 1, "{what}: counted");
    }
    watch.set_published_hot_keys(BftHeight64(3), [(keys[0].identity(), 0, keys[0].public_key(0).unwrap())]);
    let rostered = Vote { cosig: Vote::try_sign(&c, &HotKeys::derived([0x60; 32], Scheme::Blincs, [0x70; 32], 0), content).unwrap().cosig, ..vote.clone() };
    assert_eq!(rostered.cosig, None, "keys whose newest is the roster's do not co-sign");

    // A received frame keeps only the co-signatures that verify before the engine sees it.
    watch.set_published_hot_keys(BftHeight64(3), [(keys[0].identity(), 1, keys[0].public_key(1).unwrap())]);
    let limits = wire::Limits { max_members: 4, max_body: 4096 };
    let others = [Vote::try_sign(&c, &keys[1], VoteContent { signer: 1, ..content }).unwrap(), vote];
    let groups = [Group { kind: CertKind::Row { round: 0, kind: VoteKind::Precommit }, votes: Votes::Dense(&others) }];
    let frame = Frame { message: Message::Ordinary, outer: Some(&corrupted), proposal: None, groups: &groups };
    let bytes = wire::encode_frame(frame, None, limits).unwrap();
    let mut decoded = wire::decode_frame(&bytes, limits).unwrap();
    decoded.keep_verified_cosigs(&c, &watch, Some(BftHeight64(3)));
    // A frame of another height than the engine's loses its co-signatures unchecked and uncounted.
    let mut elsewhere = wire::decode_frame(&bytes, limits).unwrap();
    let (verified, stripped) = (watch.cosignatures_verified(), watch.cosignatures_stripped());
    elsewhere.keep_verified_cosigs(&c, &watch, Some(BftHeight64(4)));
    elsewhere.with_frame(|frame| assert!(frame.groups[0].votes.iter().all(|vote| vote.cosig.is_none())));
    assert_eq!((watch.cosignatures_verified(), watch.cosignatures_stripped()), (verified, stripped));
    decoded.with_frame(|frame| {
        assert_eq!(frame.outer.unwrap().cosig, None, "the corrupted co-signature is gone");
        assert!(frame.outer.unwrap().verify(&c), "and the vote it came with stays");
        let votes: Vec<_> = frame.groups[0].votes.iter().collect();
        assert_eq!(votes[0].cosig, None, "keys[1] published nothing");
        assert_eq!(votes[1].cosig, Some(cosig), "the valid co-signature is kept");
    });

    // A header's co-signature likewise.
    let header_content = ProposalContent { height: BftHeight64(3), round: 0, valid_round: None, id: c.body_id(b"body"), signer: c.proposer(BftHeight64(3), 0) as u32 };
    let proposer = header_content.signer as usize;
    watch.set_published_hot_keys(BftHeight64(3), [(keys[proposer].identity(), 1, keys[proposer].public_key(1).unwrap())]);
    let h = Header::try_sign(&c, &keys[proposer], header_content).unwrap();
    assert!(h.with_verified_cosig(&c, &watch).cosig.is_some());
    let mut bad = h;
    bad.cosig.as_mut().unwrap().signature[0] ^= 1;
    assert!(bad.verify(&c), "a corrupted co-signature leaves the header valid");
    assert_eq!(bad.with_verified_cosig(&c, &watch).cosig, None);
}

/// Four identities' keys, each beginning at version 0, and the roster naming each version-0 key
/// with weight 1.
fn rotating_roster() -> (Vec<HotKeys>, Config) {
    use zcash_primitives::bft::scheme::Scheme;
    let keys: Vec<_> = (0..4u8).map(|i| HotKeys::derived([0x40 + i; 32], Scheme::Blincs, [0x50 + i; 32], 0)).collect();
    let members: Vec<_> = keys
        .iter()
        .map(|k| Member { identity: k.identity(), hot_key: k.public_key(0).unwrap(), key_version: 0, weight: 1 })
        .collect();
    let timeouts = config([0; 32], &[1]).timeouts();
    // The scenes run member 0 at heights 3 and 7, where another member proposes round 0.
    let c = (0..=u8::MAX)
        .map(|byte| Config::crosslink([byte; 32], members.clone(), 4096, u64::MAX / 2, timeouts).unwrap())
        .find(|c| [3, 7].iter().all(|&height| c.proposer(BftHeight64(height), 0) != 0))
        .unwrap();
    (keys, c)
}

/// Fresh keys for member `i` of [`rotating_roster`] whose newest version is `version`, as when the
/// decided chain carries it (a clone would share, and move, the original's newest).
fn newest_at(i: u8, version: u64) -> HotKeys {
    use zcash_primitives::bft::scheme::Scheme;
    let keys = HotKeys::derived([0x40 + i; 32], Scheme::Blincs, [0x50 + i; 32], 0);
    let key = keys.public_key(version).unwrap();
    keys.follow_published(Some((version, &key)));
    keys
}

/// Optimistic refusal: once a node's decided chain carries member 1's version-1 key, member 1's
/// prevote signed with its roster key (version 0) is not counted without a co-signature by
/// version 1, whether it arrives alone or in a group, and is counted with one. A node that knows
/// of no rotation counts the bare vote, as before. The vote verifies throughout: the chain's rule
/// is unchanged.
#[test]
fn old_key_vote_counts_only_with_the_newest_keys_co_signature() {
    let (keys, c) = rotating_roster();
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(c.body_id(b"body")), signer: 1 };
    let bare = Vote::try_sign(&c, &keys[1], content).unwrap();
    assert_eq!(bare.cosig, None);
    let v1 = Vote::try_sign(&c, &newest_at(1, 1), content).unwrap();
    assert_eq!(v1.cosig.as_ref().map(|cosig| cosig.key_version), Some(1));
    let v2 = Vote::try_sign(&c, &newest_at(1, 2), content).unwrap();
    let other = Vote::try_sign(&c, &keys[2], VoteContent { signer: 2, ..content }).unwrap();

    // Whether a node at height 3 whose decided chain carries member 1's key of `published` counts
    // `vote` (its row 1 holds it), sent alone or in a row group.
    let counted = |published: Option<u64>, vote: &Vote, in_group: bool| -> bool {
        let mine = rotating_roster().0.swap_remove(0);
        let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
        let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
        e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
        let watch = mine.watch();
        if let Some(version) = published {
            watch.set_published_hot_keys(BftHeight64(3), [(keys[1].identity(), version, keys[1].public_key(version).unwrap())]);
        }
        // As the runtime does with every frame before the engine sees it.
        let vote = vote.with_verified_cosig(&c, watch);
        let refused = watch.votes_refused();
        let row = [other.clone(), vote.clone()];
        let groups = [Group { kind: CertKind::Row { round: 0, kind: VoteKind::Prevote }, votes: Votes::Dense(&row) }];
        let frame = if in_group { ordinary(None, None, &groups) } else { ordinary(Some(&vote), None, &[]) };
        e.receive(frame, None, &mut s).unwrap();
        let counted = e.prevotes()[1].is_some();
        assert_eq!(watch.votes_refused() > refused, !counted, "a refusal is counted exactly when the vote is not");
        assert_eq!(e.prevotes()[2].is_some(), in_group, "the group's other vote counts whether or not member 1's does");
        counted
    };
    for in_group in [false, true] {
        assert!(counted(None, &bare, in_group), "unaware of the rotation: counted as before (group: {in_group})");
        assert!(counted(None, &v1, in_group), "unaware, with a co-signature it cannot check: counted (group: {in_group})");
        assert!(!counted(Some(1), &bare, in_group), "aware, no co-signature: refused (group: {in_group})");
        assert!(counted(Some(1), &v1, in_group), "aware, co-signed by version 1: counted (group: {in_group})");
        assert!(!counted(Some(1), &v2, in_group), "co-signed by a version the node does not hold: refused (group: {in_group})");
        assert!(counted(Some(0), &bare, in_group), "the decided chain carries only the roster's version (group: {in_group})");
    }
    assert!(bare.verify(&c), "the refused vote is valid by the chain's rule");
}

/// A refused vote is dropped alone (Q25): in a polka of members 1 to 3, a node whose decided
/// chain carries member 1's version-1 key leaves out member 1's bare old-key prevote and still
/// counts members 2's and 3's, so a thief who attaches a stale vote to honest ones cannot get them
/// refused. Without member 1 the polka holds two of four, no quorum, so it does not justify a
/// proposal's valid round here. A node unaware of the rotation counts all three.
#[test]
fn a_group_with_one_stale_vote_still_counts_the_others() {
    let (keys, c) = rotating_roster();
    let id = c.body_id(b"body");
    let prevote = |i: usize| Vote::try_sign(&c, &keys[i], VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(id), signer: i as u32 }).unwrap();
    let polka = [prevote(1), prevote(2), prevote(3)];
    for aware in [false, true] {
        let mine = rotating_roster().0.swap_remove(0);
        let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
        let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
        e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
        if aware {
            mine.watch().set_published_hot_keys(BftHeight64(3), [(keys[1].identity(), 1, keys[1].public_key(1).unwrap())]);
        }
        let votes: Vec<_> = polka.iter().map(|vote| vote.with_verified_cosig(&c, mine.watch())).collect();
        let groups = [Group { kind: CertKind::Polka { round: 0, id }, votes: Votes::Dense(&votes) }];
        e.receive(ordinary(None, None, &groups), None, &mut s).unwrap();
        assert_eq!(e.prevotes()[1].is_some(), !aware, "member 1's bare vote counts only where the rotation is unknown");
        assert!(e.prevotes()[2].is_some() && e.prevotes()[3].is_some(), "the honest votes count (aware: {aware})");
        assert_eq!(mine.watch().votes_refused(), u64::from(aware));
    }
}

/// A height's votes are checked by the keys of the decision below it, by which their signers
/// co-sign, though the host sets the next height's keys as it applies a decision and the engine
/// takes frames of the decided height until its next tick. Member 1's bare prevote at height 3
/// counts when decision 3 is the first to carry its version-1 key, as when the roster snapshot
/// follows the certificate's block at once and no height co-signs; it is refused when decision 2
/// carries the key (control). A prevote co-signed by version 1 counts at height 3 though decision
/// 3 carries version 2, and a bare one is refused there.
#[test]
fn a_rotation_the_decided_height_carries_refuses_nothing_at_that_height() {
    let (keys, c) = rotating_roster();
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(c.body_id(b"body")), signer: 1 };
    let bare = Vote::try_sign(&c, &keys[1], content).unwrap();
    let v1 = Vote::try_sign(&c, &newest_at(1, 1), content).unwrap();
    let published = |version: u64| [(keys[1].identity(), version, keys[1].public_key(version).unwrap())];
    // Whether a node at height 3 counts `vote` once it has applied decisions 2 and 3, each
    // carrying member 1's key of the version given, or none.
    let counted = |at_2: Option<u64>, at_3: Option<u64>, vote: &Vote| -> bool {
        let mine = rotating_roster().0.swap_remove(0);
        let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
        let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
        e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
        let watch = mine.watch();
        watch.set_published_hot_keys(BftHeight64(3), at_2.map(published).into_iter().flatten());
        watch.set_published_hot_keys(BftHeight64(4), at_3.map(published).into_iter().flatten());
        // As the runtime does with every frame before the engine sees it.
        let vote = vote.with_verified_cosig(&c, watch);
        e.receive(ordinary(Some(&vote), None, &[]), None, &mut s).unwrap();
        let counted = e.prevotes()[1].is_some();
        assert_eq!(watch.votes_refused() > 0, !counted, "a refusal is counted exactly when the vote is not");
        counted
    };
    assert!(counted(None, Some(1), &bare), "only the decided height carries version 1: counted");
    assert!(!counted(Some(1), Some(1), &bare), "the height below carries version 1: refused");
    assert!(counted(Some(1), Some(2), &v1), "co-signed by the version the height below carries: counted");
    assert!(!counted(Some(1), Some(2), &bare), "no co-signature, the height below carrying version 1: refused");
}

/// The host may apply several fetched decisions before the engine's next tick takes the tip: a
/// prevote at the engine's height, co-signed by the version the decision below that height
/// carries, still verifies and counts once the host has set the keys of two heights above it.
#[test]
fn a_co_signed_vote_at_the_engines_height_verifies_after_two_decisions_between_ticks() {
    let (keys, c) = rotating_roster();
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(c.body_id(b"body")), signer: 1 };
    let v1 = Vote::try_sign(&c, &newest_at(1, 1), content).unwrap();
    let published = |version: u64| [(keys[1].identity(), version, keys[1].public_key(version).unwrap())];
    let mine = rotating_roster().0.swap_remove(0);
    let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
    let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
    e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
    let watch = mine.watch();
    // Decision 2 carries version 1, for height 3; decisions 3 and 4 are applied before a tick.
    watch.set_published_hot_keys(BftHeight64(3), published(1));
    watch.set_published_hot_keys(BftHeight64(4), published(2));
    watch.set_published_hot_keys(BftHeight64(5), published(2));
    let (verified, stripped) = (watch.cosignatures_verified(), watch.cosignatures_stripped());
    // As the runtime does with every frame before the engine sees it.
    let vote = v1.with_verified_cosig(&c, watch);
    assert_eq!(vote.cosig.as_ref().map(|cosig| cosig.key_version), Some(1), "the co-signature is kept");
    assert_eq!((watch.cosignatures_verified(), watch.cosignatures_stripped()), (verified + 1, stripped), "verified, not stripped");
    e.receive(ordinary(Some(&vote), None, &[]), None, &mut s).unwrap();
    assert!(e.prevotes()[1].is_some(), "counted");
    assert_eq!(watch.votes_refused(), 0);

    // A rollback to height 4 drops the set from 5, and the set below still checks its height.
    let v2_at_5 = Vote::try_sign(&c, &newest_at(1, 2), VoteContent { height: BftHeight64(5), ..content }).unwrap();
    assert!(v2_at_5.with_verified_cosig(&c, watch).cosig.is_some(), "height 5 is checked by the set from 5");
    watch.set_published_hot_keys(BftHeight64(4), published(1));
    assert!(v2_at_5.with_verified_cosig(&c, watch).cosig.is_none(), "the set from 5 is gone: height 5 is checked by the one from 4");
    assert!(v1.with_verified_cosig(&c, watch).cosig.is_some(), "height 3 is still checked by its own set");
}

/// Optimistic refusal of a proposal (Q23): once a node's decided chain carries the proposer's
/// version-1 key, the proposer's header signed with its roster key (version 0) is not installed
/// without a co-signature by version 1, and is with one; the frame's vote by another member counts
/// either way. A node that knows of no rotation installs the bare header, as before. The header
/// verifies throughout: the chain's rule is unchanged.
#[test]
fn old_key_proposal_is_taken_only_with_the_newest_keys_co_signature() {
    let (keys, c) = rotating_roster();
    let bytes = block(2, 3).to_proposal_bytes().unwrap();
    let proposer = c.proposer(BftHeight64(3), 0);
    assert_ne!(proposer, 0, "a peer proposes");
    let content = ProposalContent { height: BftHeight64(3), round: 0, valid_round: None, id: c.body_id(&bytes), signer: proposer as u32 };
    let bare = Header::try_sign(&c, &keys[proposer], content).unwrap();
    assert!(bare.cosig.is_none() && bare.verify(&c));
    let cosigned = Header::try_sign(&c, &newest_at(proposer as u8, 1), content).unwrap();
    let other = (1..4).find(|&i| i != proposer).unwrap();
    let vote = Vote::try_sign(&c, &keys[other], VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(content.id), signer: other as u32 }).unwrap();
    // Whether a node at height 3 whose decided chain carries the proposer's key of `published`
    // installs `header`, received with `vote`.
    let installed = |published: Option<u64>, header: &Header| -> bool {
        let mine = rotating_roster().0.swap_remove(0);
        let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
        let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
        e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
        let watch = mine.watch();
        if let Some(version) = published {
            watch.set_published_hot_keys(BftHeight64(3), [(keys[proposer].identity(), version, keys[proposer].public_key(version).unwrap())]);
        }
        let header = header.with_verified_cosig(&c, watch);
        e.receive(ordinary(Some(&vote), Some(Proposal { header: &header, body: &bytes }), &[]), Some(Status::Valid), &mut s).unwrap();
        assert!(e.prevotes()[other].is_some(), "the frame's vote counts whether or not its proposal does");
        let installed = e.view().unwrap().slot.is_some();
        assert_eq!(watch.proposals_refused() > 0, !installed, "a refusal is counted exactly when the header is left out");
        installed
    };
    assert!(installed(None, &bare), "unaware of the rotation: installed as before");
    assert!(!installed(Some(1), &bare), "aware, no co-signature: left out");
    assert!(installed(Some(1), &cosigned), "aware, co-signed by version 1: installed");
    assert!(installed(Some(0), &bare), "the decided chain carries only the roster's version");
}

/// A refused proposal meets Rule 6: a node whose decided chain carries the proposer's version-1
/// key leaves out the bare old-key header, so it holds no proposal, casts no prevote before the
/// propose deadline, and prevotes nil at it. With the co-signed header (control) the node installs
/// it and prevotes for its value before the deadline, and the deadline changes nothing.
#[test]
fn a_refused_proposal_is_not_installed_and_the_node_prevotes_nil_at_the_deadline() {
    let (keys, c) = rotating_roster();
    let bytes = block(2, 3).to_proposal_bytes().unwrap();
    let proposer = c.proposer(BftHeight64(3), 0);
    assert_ne!(proposer, 0, "a peer proposes");
    let content = ProposalContent { height: BftHeight64(3), round: 0, valid_round: None, id: c.body_id(&bytes), signer: proposer as u32 };
    let bare = Header::try_sign(&c, &keys[proposer], content).unwrap();
    let cosigned = Header::try_sign(&c, &newest_at(proposer as u8, 1), content).unwrap();
    let propose = c.timeouts().propose;
    assert!(propose > 1);
    for (header, refused) in [(&bare, true), (&cosigned, false)] {
        let mine = rotating_roster().0.swap_remove(0);
        let mut e = Engine::boot(MemoryStore::default(), &mine, c.clone()).unwrap();
        let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
        e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
        let watch = mine.watch();
        watch.set_published_hot_keys(BftHeight64(3), [(keys[proposer].identity(), 1, keys[proposer].public_key(1).unwrap())]);
        let header = header.with_verified_cosig(&c, watch);
        e.receive(ordinary(None, Some(Proposal { header: &header, body: &bytes }), &[]), Some(Status::Valid), &mut s).unwrap();
        assert_eq!(e.view().unwrap().slot.is_none(), refused, "installed exactly when not refused (refused: {refused})");
        assert_eq!(watch.proposals_refused() > 0, refused);
        let own_prevote = |e: &Engine<MemoryStore>| e.prevotes()[0].as_ref().map(|v| (v.content.round, v.content.id));
        e.elapse(propose - 1, &mut s).unwrap();
        let before = if refused { None } else { Some((0, Some(content.id))) };
        assert_eq!(own_prevote(&e), before, "before the propose deadline (refused: {refused})");
        e.elapse(1, &mut s).unwrap();
        let at = if refused { (0, None) } else { (0, Some(content.id)) };
        assert_eq!(own_prevote(&e), Some(at), "at the propose deadline (refused: {refused})");
        assert_eq!(e.view().unwrap().slot.is_none(), refused, "the deadline installs nothing");
    }
}

/// A certificate the node assembles while every other member rotates reaches quorum from their
/// co-signed votes, and exports without the co-signatures, verifying under the roster's keys as
/// the chain checks it.
#[test]
fn certificate_assembled_from_co_signed_votes_reaches_quorum() {
    let (keys, c) = rotating_roster();
    let mut e = Engine::boot(MemoryStore::default(), &keys[0], c.clone()).unwrap();
    let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
    e.init(&c, BftHeight64(7), 0, &mut s).unwrap();
    keys[0].watch().set_published_hot_keys(BftHeight64(7), (1..4).map(|i| (keys[i].identity(), 1, keys[i].public_key(1).unwrap())));
    let rotated: Vec<_> = (0..4).map(|i| newest_at(i, 1)).collect();
    let bytes = block(2, 7).to_proposal_bytes().unwrap();
    let proposer = c.proposer(BftHeight64(7), 0);
    assert_ne!(proposer, 0, "a peer proposes");
    let h = Header::try_sign(&c, &rotated[proposer], ProposalContent { height: BftHeight64(7), round: 0, valid_round: None, id: c.body_id(&bytes), signer: proposer as u32 }).unwrap();
    let h = h.with_verified_cosig(&c, keys[0].watch());
    e.receive(ordinary(None, Some(Proposal { header: &h, body: &bytes }), &[]), Some(Status::Valid), &mut s).unwrap();
    for kind in [VoteKind::Prevote, VoteKind::Precommit] {
        for i in 1..4 {
            let v = Vote::try_sign(&c, &rotated[i], VoteContent { height: BftHeight64(7), round: 0, kind, id: Some(h.content.id), signer: i as u32 }).unwrap();
            let v = v.with_verified_cosig(&c, keys[0].watch());
            assert!(v.cosig.is_some(), "kept on arrival");
            e.receive(ordinary(Some(&v), None, &[]), None, &mut s).unwrap();
        }
    }
    assert_eq!(keys[0].watch().votes_refused(), 0);
    assert_eq!(e.view().unwrap().step, Step::Decided);
    let pointer = s.decisions.last().expect("the co-signed votes decide the height");
    assert!(pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(c.domain()), |i| c.signer_at(i)));
}

/// Two prevotes one identity signed at one height and round for different values make one
/// evidence bundle, holding both votes and the bytes they sign; seeing the pair again adds none,
/// and the same vote twice (control) makes none.
#[test]
fn equivocation_makes_one_evidence_bundle_and_a_repeated_vote_none() {
    let (keys, c) = rotating_roster();
    let mut e = Engine::boot(MemoryStore::default(), &keys[0], c.clone()).unwrap();
    let mut s = Recorder { config: Some(c.clone()), ..Default::default() };
    e.init(&c, BftHeight64(3), 0, &mut s).unwrap();
    let watch = keys[0].watch();
    // The log the host names; a file from an earlier run of this test is kept, never truncated.
    let log = std::env::temp_dir().join(format!("tenderlink-evidence-{}-{}.jsonl", std::process::id(), line!()));
    std::fs::write(&log, "earlier\n").unwrap();
    watch.log_evidence_to(Some(log.clone()));
    let content = VoteContent { height: BftHeight64(3), round: 0, kind: VoteKind::Prevote, id: Some(c.body_id(b"a")), signer: 1 };
    let a = Vote::try_sign(&c, &keys[1], content).unwrap();
    let b = Vote::try_sign(&c, &keys[1], VoteContent { id: Some(c.body_id(b"b")), ..content }).unwrap();
    for v in [&a, &a] {
        e.receive(ordinary(Some(v), None, &[]), None, &mut s).unwrap();
    }
    assert!(watch.evidence().is_empty(), "the same vote twice is no equivocation");
    for v in [&b, &a, &b] {
        e.receive(ordinary(Some(v), None, &[]), None, &mut s).unwrap();
    }
    let bundles = watch.evidence();
    assert_eq!(bundles.len(), 1, "one pair, one bundle");
    let bundle = &bundles[0];
    assert_eq!((bundle.identity, bundle.height, bundle.round, bundle.kind), (keys[1].identity(), BftHeight64(3), 0, VoteKind::Prevote));
    assert_eq!((bundle.key_version, &bundle.hot_key), (0, &keys[1].public_key(0).unwrap()));
    assert_eq!([bundle.votes[0].vote.content.id, bundle.votes[1].vote.content.id], [a.content.id, b.content.id]);
    for signed in &bundle.votes {
        assert!(signed.vote.signature.verify(&bundle.hot_key, signed.context, &signed.message), "each vote checks from the bundle alone");
    }
    // The bundle was appended to the log as it was recorded, once.
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged, format!("earlier\n{}\n", bundle.to_json()));
    assert!(bundle.to_json().contains(&format!(r#""message":"{}""#, hex::encode(&bundle.votes[1].message))));
    std::fs::remove_file(&log).unwrap();
}
