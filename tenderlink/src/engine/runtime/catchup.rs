//! Exercise the production status/request loop with two active finalizers at one height.
//! Only the shared transport and host callbacks are outside this deterministic fixture.

use super::*;
use crate::engine::{CertKind, MemoryStore, Votes};
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use std::sync::mpsc;

const TICK: u64 = 10;
const GOAL: u64 = 7;
const HANDSHAKE: [u8; 64] = [42; 64];

fn signer(i: u8) -> SigningKey {
    SigningKey::from([i + 1; 32])
}

fn hot_key(i: u8) -> PublicKey {
    PublicKey::Ed25519(VerificationKeyBytes::from(&signer(i)).into())
}

fn identity(i: u8) -> PubKeyID {
    PubKeyID(crate::engine::single_key_identity(&hot_key(i)))
}

struct Endpoint {
    index: u8,
    key: SigningKey,
    config: RuntimeConfig,
    engine: Engine<MemoryStore>,
    network: Network,
    events: Events,
    sent: mpsc::Receiver<Vec<u8>>,
}

impl Endpoint {
    fn new(index: u8) -> Self {
        let (mut config, _) = tests::fixture();
        config.initial_roster = (0..4)
            .map(|i| SortedRosterMember {
                hot_key: hot_key(i),
                key_version: 0,
                pub_key: identity(i),
                stake: 1,
                cumulative_stake: u64::from(i) + 1,
            })
            .collect();
        config.active_roster_max_n = 4;
        config.max_connections = 4;
        config.max_members = 4;
        // Fit several leases and backoffs before any proposal timeout.
        config.rho = TICK;
        config.status_interval = Duration::from_millis(TICK);
        config.request_timeout = 3 * TICK;
        config.status_ttl = 10 * TICK;
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let key = signer(index);
        let mut engine = Engine::boot(MemoryStore::default(), key.clone(), c.clone()).unwrap();
        let mut events = Events::default();
        engine.set_emission(Emission::Guided);
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        let (outbound, sent) = mpsc::channel();
        let address = tests::address(41000 + u16::from(index));
        network.synthetic.push(crate::SyntheticBftPeerLink {
            address: address.clone(),
            handshake_hash: HANDSHAKE,
            inbound: mpsc::channel().1,
            outbound,
            alive: Arc::new(true.into()),
        });
        network.pull.current_connections.push((address, HANDSHAKE));
        Self {
            index,
            key,
            config,
            engine,
            network,
            events,
            sent,
        }
    }

    fn input(&mut self, bytes: Vec<u8>) {
        let key = self.network.synthetic[0].address.connection_key();
        self.network
            .pull
            .received_unreliable_messages
            .push_back((key, bytes));
    }

    fn tick(&mut self, now: u64) -> Vec<Vec<u8>> {
        self.network.sessions(&self.config, now).unwrap();
        self.engine
            .elapse_coalesced(now.min(TICK), &mut self.events)
            .unwrap();
        let local = identity(self.index);
        self.network
            .receive(&mut self.engine, &self.config, &mut self.events, local, now)
            .unwrap();
        self.network
            .exchange(
                Some(&mut self.engine),
                &self.config,
                &HotKeys::from(&self.key),
                &mut self.events,
                now,
            )
            .unwrap();
        self.sent.try_iter().collect()
    }

    fn elapse(&mut self, elapsed: u64) {
        self.engine
            .elapse_coalesced(elapsed, &mut self.events)
            .unwrap();
    }

    fn inject(&mut self, round: u64, kind: VoteKind) {
        let votes = [2, 3].map(|i| {
            Vote::sign(
                self.engine.c(),
                &signer(i),
                VoteContent {
                    height: BftHeight64(1),
                    round,
                    kind,
                    signer: u32::from(i),
                    id: None,
                },
            )
        });
        let groups = [Group {
            kind: if kind == VoteKind::Enter {
                CertKind::Jump { round }
            } else {
                CertKind::Row { round, kind }
            },
            votes: Votes::Dense(&votes),
        }];
        self.engine
            .receive(
                Frame {
                    message: Message::Ordinary,
                    outer: None,
                    proposal: None,
                    groups: &groups,
                },
                None,
                &mut self.events,
            )
            .unwrap();
        assert_eq!(self.engine.view().unwrap().round, round);
    }
}

#[derive(Debug, PartialEq)]
enum Loss {
    Reliable,
    FirstRequest,
    FirstReply,
    LateReply,
    AllReplies,
}

#[test]
fn guided_delivery_replays_identical_bare_vote_on_rho_without_a_request() {
    let mut endpoint = Endpoint::new(0);
    endpoint.network.sessions(&endpoint.config, 0).unwrap();
    // Supply established roster identity; this fixture does not test HELLO.
    endpoint.network.peers[0].member = Some(1);
    let initial: Vec<_> = endpoint.tick(0).into_iter()
        .filter(|bytes| bytes[0] == wire::FRAME_TAG).collect();
    assert_eq!(initial.len(), 1);
    wire::decode_frame(&initial[0], endpoint.config.limits()).unwrap().with_frame(|frame| {
        assert_eq!(FrameClass::of(frame), FrameClass::BareVote);
        assert_eq!(frame.outer.unwrap().content.kind, VoteKind::Enter);
        assert!(frame.proposal.is_none() && frame.groups.is_empty());
    });
    // No inbound status, request or acknowledgement is supplied. Check the
    // real timer boundary independently of the status interval.
    for (elapsed, now, expected) in [(TICK - 1, TICK - 1, 0), (1, TICK, 1), (TICK, 2 * TICK, 1)] {
        endpoint.elapse(elapsed);
        endpoint.network.exchange(
            Some(&mut endpoint.engine), &endpoint.config, &HotKeys::from(&endpoint.key),
            &mut endpoint.events, now,
        ).unwrap();
        let frames: Vec<_> = endpoint.sent.try_iter()
            .filter(|bytes| bytes[0] == wire::FRAME_TAG).collect();
        assert_eq!(frames.len(), expected, "at {now}");
        for bytes in frames {
            assert_eq!(bytes, initial[0]);
        }
    }
}

#[test]
fn guided_round_catchup_across_request_and_reply_loss() {
    use Loss::{AllReplies, FirstReply, FirstRequest, LateReply};
    for loss in [
        Loss::Reliable,
        FirstRequest,
        FirstReply,
        LateReply,
        AllReplies,
    ] {
        let mut behind = Endpoint::new(0);
        let mut ahead = Endpoint::new(1);
        ahead.inject(GOAL, VoteKind::Enter);
        let mut requests = Vec::new();
        let mut replies = Vec::new();
        let mut delayed = None;
        let mut delivered = false;
        let mut bare = 0;
        for now in (0..=500).step_by(TICK as usize) {
            let left = behind.tick(now);
            let right = ahead.tick(now);
            let round = behind.engine.view().unwrap().round;
            assert_eq!(round, if delivered { GOAL } else { 0 }, "{loss:?} at {now}");
            if delivered {
                break;
            }
            for bytes in left {
                if bytes[0] == wire::STATUS_TAG {
                    let status = wire::decode_status(&bytes).unwrap();
                    if let Some(token) = status.request {
                        if requests.last() != Some(&token) {
                            assert_eq!(status.sequence, token);
                            requests.push(token);
                        }
                        if loss == FirstRequest && requests.len() == 1 {
                            continue;
                        }
                    } else if let Some(reply) = delayed.take() {
                        // A valid response can arrive after its nomination expired.
                        behind.input(reply);
                        delivered = true;
                    }
                }
                ahead.input(bytes);
            }
            for bytes in right {
                if bytes[0] == wire::FRAME_TAG {
                    let frame = wire::decode_frame(&bytes, behind.config.limits()).unwrap();
                    if let Some(token) = frame.request {
                        assert!(requests.contains(&token) && !replies.contains(&token));
                        replies.push(token);
                        frame.with_frame(|f| {
                            assert_eq!(f.groups.len(), 1);
                            assert_eq!(f.groups[0].kind, CertKind::Jump { round: GOAL });
                        });
                        if loss == AllReplies || (loss == FirstReply && replies.len() == 1) {
                            continue;
                        }
                        if loss == LateReply {
                            delayed = Some(bytes);
                            continue;
                        }
                        delivered = true;
                    } else {
                        frame.with_frame(|f| {
                            assert_eq!(FrameClass::of(f), FrameClass::BareVote);
                            assert_eq!(f.outer.unwrap().content.round, GOAL);
                        });
                        bare += 1;
                    }
                }
                behind.input(bytes);
            }
        }
        assert!(bare > 0);
        assert_eq!(
            behind.engine.view().unwrap().round,
            if loss == AllReplies { 0 } else { GOAL }
        );
        match loss {
            Loss::Reliable | LateReply => assert_eq!((requests.len(), replies.len()), (1, 1)),
            FirstRequest => {
                assert_eq!(requests.len(), 2);
                assert_eq!(replies, requests[1..]);
            }
            FirstReply => assert_eq!((requests.len(), replies.len()), (2, 2)),
            AllReplies => assert!(requests.len() >= 3 && requests == replies),
        }
    }
}

#[test]
fn guided_round_catchup_via_predecessor_requires_precommit_timeout() {
    let mut behind = Endpoint::new(0);
    let mut ahead = Endpoint::new(1);
    let previous = GOAL - 1;
    let timeouts = ahead.config.timeouts;
    let duration = timeouts.precommit + previous * timeouts.inc_precommit;
    ahead.inject(previous, VoteKind::Enter);
    ahead.elapse(timeouts.propose + previous * timeouts.inc_propose);
    ahead.inject(previous, VoteKind::Prevote);
    ahead.inject(previous, VoteKind::Precommit);
    ahead.elapse(duration);
    assert_eq!(ahead.engine.view().unwrap().round, GOAL);

    let mut requested = None;
    for now in (0..=500).step_by(TICK as usize) {
        for bytes in behind.tick(now) {
            if bytes[0] == wire::STATUS_TAG {
                requested = wire::decode_status(&bytes).unwrap().request;
            }
            ahead.input(bytes);
        }
        for bytes in ahead.tick(now) {
            if bytes[0] == wire::FRAME_TAG {
                let frame = wire::decode_frame(&bytes, behind.config.limits()).unwrap();
                if frame.request.is_some() {
                    assert_eq!(frame.request, requested);
                    frame.with_frame(|f| {
                        assert_eq!(f.outer.unwrap().content.round, GOAL);
                        assert_eq!(f.groups.len(), 1);
                        assert_eq!(f.groups[0].kind, CertKind::Timeout { round: previous });
                    });
                    assert_eq!(behind.engine.view().unwrap().round, 0);
                    behind.input(bytes);
                    behind.tick(now + TICK);
                    // The certificate for r-1 jumps only to r-1. No more traffic is necessary.
                    assert_eq!(behind.engine.view().unwrap().round, previous);
                    behind.elapse(duration - 1);
                    assert_eq!(behind.engine.view().unwrap().round, previous);
                    behind.elapse(1);
                    assert_eq!(behind.engine.view().unwrap().round, GOAL);
                    return;
                }
            }
            behind.input(bytes);
        }
    }
    panic!("no response to the round gap");
}

#[test]
fn guided_eligible_proposal_and_decision_requests_retry_refused_sink_with_complete_frames() {
    struct BoundedSink {
        refuse: bool,
        limits: wire::Limits,
        frames: Vec<(Vec<u8>, Permit)>,
    }
    impl ReplySink for BoundedSink {
        fn send(
            &mut self,
            key: RequestKey,
            frame: Frame<'_>,
            permit: Permit,
        ) -> Result<(), Permit> {
            if self.refuse {
                return Err(permit);
            }
            let bytes = wire::encode_frame(frame, Some(key.sequence), self.limits).unwrap();
            self.frames.push((bytes, permit));
            Ok(())
        }
    }
    for decision in [false, true] {
        let mut endpoint = Endpoint::new(0);
        endpoint.inject(0, VoteKind::Enter);
        let requester = endpoint.engine.status().unwrap();
        let body = tests::body(1);
        let c = endpoint.engine.c().clone();
        let proposer = c.proposer(BftHeight64(1), 0) as u32;
        let id = c.body_id(&body);
        let header = Header::sign(
            &c,
            &signer(proposer as u8),
            ProposalContent {
                height: BftHeight64(1),
                round: 0,
                valid_round: None,
                id,
                signer: proposer,
            },
        );
        let votes: Vec<_> = (0..4)
            .map(|i| {
                Vote::sign(
                    &c,
                    &signer(i),
                    VoteContent {
                        height: BftHeight64(1),
                        round: 0,
                        kind: VoteKind::Precommit,
                        signer: u32::from(i),
                        id: Some(id),
                    },
                )
            })
            .collect();
        let groups = [Group {
            kind: CertKind::Decision { round: 0, id },
            votes: Votes::Dense(&votes),
        }];
        assert!(
            payload::complete(
                &mut endpoint.engine,
                Frame {
                    message: if decision {
                        Message::Dec
                    } else {
                        Message::Ordinary
                    },
                    outer: None,
                    proposal: Some(Proposal {
                        header: &header,
                        body: &body
                    }),
                    groups: if decision { &groups } else { &[] },
                },
                &mut endpoint.events,
                &mut endpoint.network.conflicts,
                &endpoint.config
            )
            .unwrap()
        );
        if decision {
            let d = endpoint.engine.view().unwrap();
            let slot = d.pending.unwrap().proposal;
            endpoint
                .engine
                .validity(
                    BodyTag {
                        height: d.height,
                        header: slot.header,
                        generation: d.body_generations[slot.index],
                    },
                    Status::Valid,
                    &mut endpoint.events,
                )
                .unwrap();
            assert_eq!(endpoint.engine.view().unwrap().step, Step::Decided);
        }
        let mut responder = Responder::try_new(SenderConfig {
            max_peers: 4,
            max_outgoing: 1,
            request_timeout: 100,
            status_ttl: 200,
        })
        .unwrap();
        responder
            .update(
                RequestStatus {
                    update: StatusUpdate {
                        peer: 1,
                        generation: 1,
                        sequence: 5,
                        status: requester,
                    },
                    request: Some(5),
                },
                0,
            )
            .unwrap();
        let mut sink = BoundedSink {
            refuse: true,
            limits: endpoint.config.limits(),
            frames: Vec::new(),
        };
        assert!(
            responder
                .poll(&mut endpoint.engine, 1, &mut sink)
                .unwrap()
                .is_empty()
        );
        assert_eq!(responder.active_requests(), 1);
        assert_eq!(responder.outstanding(), 0);
        responder
            .update(
                RequestStatus {
                    update: StatusUpdate {
                        peer: 1,
                        generation: 1,
                        sequence: 6,
                        status: requester,
                    },
                    request: Some(5),
                },
                2,
            )
            .unwrap();
        sink.refuse = false;
        let sent = responder.poll(&mut endpoint.engine, 3, &mut sink).unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].1,
            if decision {
                super::super::gossip::Gap::Decision
            } else {
                super::super::gossip::Gap::Proposal
            }
        );
        assert_eq!(responder.outstanding(), 1);
        assert_eq!(sink.frames.len(), 1);
        let decoded = wire::decode_frame(&sink.frames[0].0, endpoint.config.limits()).unwrap();
        assert_eq!(decoded.request, Some(5));
        decoded.with_frame(|frame| {
            assert_eq!(frame.proposal.unwrap().body, body);
            assert!(frame.proposal.unwrap().header.verify(&c));
            assert_eq!(
                frame.message,
                if decision {
                    Message::Dec
                } else {
                    Message::Ordinary
                }
            );
            assert_eq!(frame.groups.len(), usize::from(decision));
            if decision {
                assert_eq!(frame.groups[0].votes.len(), 4);
            }
        });
        assert!(
            responder
                .poll(&mut endpoint.engine, 4, &mut sink)
                .unwrap()
                .is_empty()
        );
        sink.frames.clear();
        assert_eq!(responder.outstanding(), 0);
    }
}

/// A pending repair survives one transport-session replacement when current authentication
/// and delivery resume. STP and host callbacks are supplied by the deterministic fixture.
#[test]
fn guided_fixed_round_repair_resumes_after_session_replacement() {
    for authenticate_replacement in [false, true] {
        let mut behind = Endpoint::new(0);
        let mut ahead = Endpoint::new(1);
        ahead.inject(GOAL, VoteKind::Enter);
        let mut old_hello = None;
        let mut old_token = None;
        let mut old_reply = None;
        let mut replace_at = 0;
        for now in (0..=200).step_by(TICK as usize) {
            for bytes in behind.tick(now) {
                if bytes[0] == wire::STATUS_TAG {
                    if let Some(token) = wire::decode_status(&bytes).unwrap().request {
                        old_token = Some(token);
                    }
                }
                ahead.input(bytes);
            }
            for bytes in ahead.tick(now) {
                if bytes[0] == wire::HELLO_TAG {
                    old_hello = Some(bytes.clone());
                }
                if bytes[0] == wire::FRAME_TAG {
                    let frame = wire::decode_frame(&bytes, behind.config.limits()).unwrap();
                    if frame.request.is_some() {
                        assert_eq!(frame.request, old_token);
                        old_reply = Some(bytes);
                        continue;
                    }
                }
                behind.input(bytes);
            }
            assert_eq!(behind.engine.view().unwrap().round, 0);
            if old_reply.is_some() {
                replace_at = now + TICK;
                break;
            }
        }
        let old_token = old_token.expect("the original session requested the fixed-round witness");
        let old_reply = old_reply.expect("the original reply is deliberately withheld");
        let old_generation = behind.network.peers[0].generation;
        let replacement = [43; 64];
        for endpoint in [&mut behind, &mut ahead] {
            endpoint.network.pull.received_unreliable_messages.clear();
            endpoint.network.synthetic[0].handshake_hash = replacement;
            endpoint.network.pull.current_connections[0].1 = replacement;
            endpoint.network.sessions(&endpoint.config, replace_at).unwrap();
            assert_eq!(endpoint.network.peers[0].member, None);
        }
        assert_ne!(behind.network.peers[0].generation, old_generation);
        // Both the old HELLO and an otherwise valid complete proof arrive on the new,
        // unproved connection. Neither can authenticate it or change the receiver's round.
        behind.input(old_hello.expect("the old session emitted its HELLO"));
        behind.input(old_reply);
        let behind_hello = behind.tick(replace_at);
        let ahead_hello = ahead.tick(replace_at);
        assert_eq!(behind.network.peers[0].member, None);
        assert_eq!(behind.engine.view().unwrap().round, 0);
        if authenticate_replacement {
            for bytes in behind_hello {
                ahead.input(bytes);
            }
            for bytes in ahead_hello {
                behind.input(bytes);
            }
        }
        let replacement_generation = behind.network.peers[0].generation;
        let mut requests = Vec::new();
        let mut delivered = false;
        for now in ((replace_at + TICK)..=(replace_at + 500)).step_by(TICK as usize) {
            let outbound = behind.tick(now);
            assert_eq!(behind.engine.view().unwrap().round, if delivered { GOAL } else { 0 });
            if delivered {
                break;
            }
            for bytes in outbound {
                if bytes[0] == wire::HELLO_TAG && !authenticate_replacement {
                    continue;
                }
                if bytes[0] == wire::STATUS_TAG {
                    if let Some(token) = wire::decode_status(&bytes).unwrap().request {
                        // Authentication may precede the first status of the new session.
                        // Withhold an old nomination until current status resets its lease.
                        if !behind.network.receiver.requests().any(|request| {
                            request.sequence == token && request.generation == replacement_generation
                        }) {
                            continue;
                        }
                        assert_ne!(token, old_token);
                        requests.push(token);
                    }
                }
                ahead.input(bytes);
            }
            for bytes in ahead.tick(now) {
                if bytes[0] == wire::HELLO_TAG && !authenticate_replacement {
                    continue;
                }
                if bytes[0] == wire::FRAME_TAG {
                    let frame = wire::decode_frame(&bytes, behind.config.limits()).unwrap();
                    if let Some(token) = frame.request {
                        if !requests.contains(&token) {
                            continue;
                        }
                        frame.with_frame(|frame| {
                            assert_eq!(frame.groups.len(), 1);
                            assert_eq!(frame.groups[0].kind, CertKind::Jump { round: GOAL });
                        });
                        delivered = true;
                    }
                }
                behind.input(bytes);
            }
        }
        assert_eq!(delivered, authenticate_replacement);
        assert_eq!(behind.engine.view().unwrap().round, if authenticate_replacement { GOAL } else { 0 });
        assert_eq!(!requests.is_empty(), authenticate_replacement);
        assert_eq!(behind.network.peers[0].member, authenticate_replacement.then_some(1));
        println!(
            "SESSION_CATCHUP authenticated={authenticate_replacement} old_generation={old_generation} new_generation={replacement_generation} old_token={old_token} new_tokens={requests:?} round={}",
            behind.engine.view().unwrap().round,
        );
    }
}
