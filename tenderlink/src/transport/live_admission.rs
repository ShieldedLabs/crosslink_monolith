//! Fair delivery after bounded ingress; this does not establish STP ingress fairness.
use super::*;
use admission_plan::{AdmissionPlan, Class, Offer, Policy, Session};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct FairInbox {
    plan: AdmissionPlan,
    sessions: BTreeMap<Vec<u8>, Session>,
    next: u64,
    policy: Policy,
}
impl FairInbox {
    pub(super) fn new(policy: Policy) -> Self {
        Self {
            plan: AdmissionPlan::new(policy).expect("validated policy"),
            sessions: BTreeMap::new(),
            next: 0,
            policy,
        }
    }
    pub(super) fn take(
        &mut self,
        peers: &HashMap<ConnectionKey, PeerState>,
        inbox: &mut SessionMessages,
        stats: &mut TransportStats,
    ) -> SessionMessages {
        // Full key authentication is conditional on STP's established handshake.
        // Multiple still-current sessions share one full identity and FIFO head.
        let mut current = BTreeMap::new();
        for state in peers
            .values()
            .filter(|s| s.is_connected() && s.address.key.len() == 32)
        {
            let class = if state.tier > PeerTier::Other {
                Class::Consensus
            } else {
                Class::Ordinary
            };
            current
                .entry(state.address.key.clone())
                .and_modify(|c| {
                    if class == Class::Consensus {
                        *c = class;
                    }
                })
                .or_insert(class);
        }
        let mut headed = BTreeSet::new();
        for (peer, hash, _) in inbox.iter() {
            if let Some(state) = peers.get(peer).filter(|s| {
                s.is_connected() && s.handshake_hash == *hash && s.address.key.len() == 32
            }) {
                if headed.insert(state.address.key.clone()) {
                    current.insert(
                        state.address.key.clone(),
                        if state.tier > PeerTier::Other {
                            Class::Consensus
                        } else {
                            Class::Ordinary
                        },
                    );
                }
            }
        }
        self.sessions.retain(|key, _| current.contains_key(key));
        let mut roster = Vec::new();
        for (key, class) in current {
            let session = *self.sessions.entry(key).or_insert_with(|| {
                let identity = self.next;
                self.next = self
                    .next
                    .checked_add(1)
                    .expect("admission identity space exhausted");
                Session {
                    identity,
                    generation: 0,
                }
            });
            roster.push((session, class));
        }
        self.plan
            .authenticated_roster(&roster)
            .expect("deduplicated full identities");
        let session_for = |peer: &ConnectionKey, hash: &[u8; 64]| {
            let state = peers.get(peer)?;
            if !state.is_connected() || state.handshake_hash != *hash {
                return None;
            }
            self.sessions.get(&state.address.key).copied()
        };
        // Index each identity's FIFO once. Additional borrowing passes do not
        // repeatedly scan or move an inbox full of one identity's messages.
        let mut queues: BTreeMap<Session, VecDeque<usize>> = BTreeMap::new();
        for (index, (peer, hash, _)) in inbox.iter().enumerate() {
            if let Some(session) = session_for(peer, hash) {
                queues.entry(session).or_default().push_back(index);
            }
        }
        let mut chosen = BTreeSet::new();
        let mut remaining = self.policy.global;
        let mut first = true;
        loop {
            let offers: Vec<_> = queues
                .iter()
                .filter_map(|(&session, queue)| {
                    queue.front().map(|&index| Offer {
                        session,
                        bytes: inbox[index].2.len(),
                    })
                })
                .collect();
            // A second current session with this identity cannot inherit a
            // finalizer role proved only on a different handshake.
            for (session, class) in &mut roster {
                if let Some(index) = queues.get(session).and_then(|q| q.front()) {
                    let state = &peers[&inbox[*index].0];
                    *class = if state.tier > PeerTier::Other {
                        Class::Consensus
                    } else {
                        Class::Ordinary
                    };
                }
            }
            self.plan
                .authenticated_roster(&roster)
                .expect("unique full identities");
            let selected = if first {
                self.plan.window(&offers)
            } else {
                self.plan.borrowed_window(&offers, remaining)
            }
            .expect("current unique heads");
            first = false;
            if selected.is_empty() {
                break;
            }
            for offer in selected {
                let index = queues
                    .get_mut(&offer.session)
                    .expect("offered queue")
                    .pop_front()
                    .expect("offered head");
                chosen.insert(index);
                remaining.count -= 1;
                remaining.bytes -= offer.bytes;
            }
            if remaining.count == 0 || remaining.bytes == 0 {
                break;
            }
        }
        let mut delivered = SessionMessages::new();
        let mut retained = SessionMessages::new();
        for (index, record) in std::mem::take(inbox).into_iter().enumerate() {
            if chosen.contains(&index) {
                delivered.push_back(record);
            } else if session_for(&record.0, &record.1).is_some() {
                retained.push_back(record);
            } else {
                stats.inbox_dropped_messages += 1;
                stats.inbox_dropped_bytes += record.2.len() as u64;
            }
        }
        *inbox = retained;
        delivered
    }
}

/// Make room only by reclaiming a non-head record of an already represented
/// full identity. Never evict a retained authenticated identity's first offer.
pub(super) fn reclaim_excess(
    peers: &HashMap<ConnectionKey, PeerState>,
    to: &mut ConsumerState,
    incoming: (ConnectionKey, [u8; 64], usize),
    policy: Policy,
    limits: &TransportLimits,
    stats: &mut TransportStats,
) {
    let (peer, hash, bytes) = incoming;
    let Some(state) = peers
        .get(&peer)
        .filter(|s| s.is_connected() && s.handshake_hash == hash && s.address.key.len() == 32)
    else {
        return;
    };
    if !to.attached
        || bytes > limits.consumer_inbox_peer_bytes
        || bytes > limits.consumer_inbox_bytes
        || limits.consumer_inbox_peer_messages == 0
        || limits.consumer_inbox_messages == 0
    {
        return;
    }
    let identity = |key: &ConnectionKey, hash: &[u8; 64]| {
        peers
            .get(key)
            .filter(|s| s.is_connected() && s.handshake_hash == *hash && s.address.key.len() == 32)
    };
    let (peer_count, peer_bytes) = to.inbox_by_peer.get(&peer).copied().unwrap_or_default();
    if peer_count >= limits.consumer_inbox_peer_messages
        || peer_bytes
            .checked_add(bytes)
            .is_none_or(|n| n > limits.consumer_inbox_peer_bytes)
    {
        return;
    }
    if to.inbox.len() < limits.consumer_inbox_messages
        && to.inbox_bytes.saturating_add(bytes) <= limits.consumer_inbox_bytes
    {
        return;
    }
    if to.inbox.iter().any(|(key, hash, _)| {
        identity(key, hash).is_some_and(|s| s.address.key == state.address.key)
    }) {
        return;
    }
    let class = |s: &PeerState| if s.tier > PeerTier::Other { 0 } else { 1 };
    let incoming_class = class(state);
    let mut seen = BTreeSet::new();
    let mut totals = [(0usize, 0usize); 2];
    let mut candidates = Vec::new();
    for (index, (key, hash, message)) in to.inbox.iter().enumerate() {
        if let Some(s) = identity(key, hash) {
            let c = class(s);
            totals[c].0 += 1;
            totals[c].1 += message.len();
            if !seen.insert(s.address.key.clone()) {
                candidates.push((index, c));
            }
        }
    }
    let floors = [
        (
            totals[0].0.min(policy.reserved[0].count),
            totals[0].1.min(policy.reserved[0].bytes),
        ),
        (
            totals[1].0.min(policy.reserved[1].count),
            totals[1].1.min(policy.reserved[1].bytes),
        ),
    ];
    let mut removed_bytes = 0;
    let mut victims = Vec::new();
    for (index, c) in candidates.into_iter().rev() {
        let old_bytes = to.inbox[index].2.len();
        let same = c == incoming_class;
        let projected_count = totals[c].0 - 1 + usize::from(same);
        let projected_bytes = totals[c].1 - old_bytes + if same { bytes } else { 0 };
        if projected_count < floors[c].0 || projected_bytes < floors[c].1 {
            continue;
        }
        totals[c].0 -= 1;
        totals[c].1 -= old_bytes;
        removed_bytes += old_bytes;
        victims.push(index);
        if to.inbox.len() - victims.len() < limits.consumer_inbox_messages
            && to.inbox_bytes - removed_bytes + bytes <= limits.consumer_inbox_bytes
        {
            break;
        }
    }
    // Commit only if the incoming whole record fits after all selected recalls.
    if to.inbox.len() - victims.len() >= limits.consumer_inbox_messages
        || to.inbox_bytes - removed_bytes + bytes > limits.consumer_inbox_bytes
    {
        return;
    }
    for index in victims {
        let (key, _, message) = to.inbox.remove(index).expect("candidate exists");
        to.inbox_bytes -= message.len();
        if let Some(counts) = to.inbox_by_peer.get_mut(&key) {
            counts.0 -= 1;
            counts.1 -= message.len();
            if counts.0 == 0 {
                to.inbox_by_peer.remove(&key);
            }
        }
        stats.inbox_dropped_messages += 1;
        stats.inbox_dropped_bytes += message.len() as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use admission_plan::Limit;
    use shielded_transport_pigeon::stp::{
        CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
    };
    use std::net::Ipv6Addr;
    fn peer(tier: PeerTier, port: u16) -> (ConnectionKey, PeerState) {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        (
            address.connection_key(),
            PeerState {
                address,
                handshake_hash: [port as u8; 64],
                connected_at: Instant::now(),
                admitted_at: Instant::now(),
                outboxes: Default::default(),
                closing: false,
                inbound: true,
                tier,
                reconnecting: false,
            },
        )
    }
    fn policy() -> Policy {
        Policy {
            global: Limit { count: 2, bytes: 6 },
            reserved: [Limit { count: 1, bytes: 3 }; 2],
        }
    }
    #[test]
    fn retained_heads_protect_both_classes_and_borrow_slack() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let mut inbox = VecDeque::from([
            (a, [1; 64], vec![0x80; 3]),
            (a, [1; 64], vec![0x80; 3]),
            (b, [2; 64], vec![0x80; 3]),
        ]);
        let mut fair = FairInbox::new(policy());
        let mut stats = TransportStats::default();
        let first = fair.take(&peers, &mut inbox, &mut stats);
        assert_eq!(first.len(), 2);
        assert!(
            first.iter().any(|r| r.0 == b),
            "FIFO negative control would serve only a"
        );
        assert_eq!(inbox.len(), 1);
        assert_eq!(fair.take(&peers, &mut inbox, &mut stats).len(), 1);
        assert!(inbox.is_empty());
    }
    #[test]
    fn current_handshake_full_key_and_connected_state_are_required() {
        let (a, mut pa) = peer(PeerTier::CurrentRoster, 1);
        let mut fair = FairInbox::new(policy());
        for (hash, reconnecting, closing, short_key) in [
            ([2; 64], false, false, false),
            ([1; 64], true, false, false),
            ([1; 64], false, true, false),
            ([1; 64], false, false, true),
        ] {
            pa.reconnecting = reconnecting;
            pa.closing = closing;
            if short_key {
                pa.address.key.truncate(2);
            }
            let mut inbox = VecDeque::from([(a, hash, vec![0x80; 3])]);
            let mut stats = TransportStats::default();
            let peers = HashMap::from([(a, pa)]);
            assert!(fair.take(&peers, &mut inbox, &mut stats).is_empty());
            assert!(inbox.is_empty());
            assert_eq!(stats.inbox_dropped_messages, 1);
            pa = peers.into_values().next().unwrap();
        }
    }
    #[test]
    fn full_identity_is_not_counted_twice_across_sessions() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, mut pb) = peer(PeerTier::Other, 2);
        pb.address.key = pa.address.key.clone();
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let mut inbox = VecDeque::from([(a, [1; 64], vec![0x80; 3]), (b, [2; 64], vec![0x80; 3])]);
        let mut stats = TransportStats::default();
        let one = Policy {
            global: Limit { count: 1, bytes: 3 },
            reserved: [Limit { count: 1, bytes: 3 }, Limit { count: 0, bytes: 0 }],
        };
        let delivered = FairInbox::new(one).take(&peers, &mut inbox, &mut stats);
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].0, a);
        assert_eq!(stats.inbox_dropped_messages, 0);
        assert_eq!(inbox.len(), 1);
        assert_eq!(
            FairInbox::new(policy())
                .take(&peers, &mut inbox, &mut stats)
                .len(),
            1
        );
    }
    #[test]
    fn hub_opt_in_survives_later_attach_and_preserves_bounds_and_first_heads() {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let limits = TransportLimits {
            consumer_inbox_messages: 2,
            consumer_inbox_bytes: 6,
            ..Default::default()
        };
        let shared = SharedTransport::with_limits(
            vec![key],
            0,
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        assert!(lock(&shared.0).handle.admission_policy.is_none());
        shared.set_authenticated_admission(Some(policy())).unwrap();
        let mut consumer = shared.attach(Consumer::Bft);
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let (c, pc) = peer(PeerTier::Other, 3);
        let wanted = vec![
            (pa.address.clone(), pa.handshake_hash),
            (pb.address.clone(), pb.handshake_hash),
            (pc.address.clone(), pc.handshake_hash),
        ];
        {
            let mut hub = lock(&shared.0);
            hub.handle.peers.extend([(a, pa), (b, pb), (c, pc)]);
            hub.route(VecDeque::from([
                (a, [1; 64], vec![0x81; 3]),
                (a, [1; 64], vec![0x81; 3]),
            ]));
            hub.route(VecDeque::from([(b, [2; 64], vec![0x81; 3])]));
            let queue = &hub.consumers[Consumer::Bft as usize];
            assert_eq!(queue.inbox.len(), 2);
            assert_eq!(queue.inbox_bytes, 6);
            assert!(queue.inbox.iter().any(|r| r.0 == b));
            assert_eq!(queue.inbox_by_peer[&a], (1, 3));
            hub.route(VecDeque::from([(c, [3; 64], vec![0x81; 3])]));
            assert!(
                !hub.consumers[Consumer::Bft as usize]
                    .inbox
                    .iter()
                    .any(|r| r.0 == c),
                "all retained first heads must survive"
            );
        }
        let pull = consumer
            .service(NetworkThreadPush {
                wanted_connections: wanted,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(pull.received_unreliable_messages.len(), 2);
        assert!(
            lock(&shared.0).consumers[Consumer::Bft as usize]
                .inbox
                .is_empty()
        );
        let invalid = Policy {
            global: Limit { count: 3, bytes: 6 },
            ..policy()
        };
        assert_eq!(
            shared.set_authenticated_admission(Some(invalid)),
            Err(admission_plan::Error::IncompatibleMinima)
        );
        assert_eq!(lock(&shared.0).handle.admission_policy, Some(policy()));
        shared.set_authenticated_admission(None).unwrap();
        assert!(lock(&shared.0).handle.admission_policy.is_none());
    }

    #[test]
    fn additional_passes_share_slack_without_multiplying_global_limits() {
        let (a, pa) = peer(PeerTier::Other, 1);
        let peers = HashMap::from([(a, pa)]);
        let mut inbox = VecDeque::from([
            (a, [1; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
        ]);
        let mut stats = TransportStats::default();
        let delivered = FairInbox::new(policy()).take(&peers, &mut inbox, &mut stats);
        assert_eq!(delivered.len(), 2);
        assert_eq!(inbox.len(), 1);
        assert_eq!(delivered.iter().map(|r| r.2.len()).sum::<usize>(), 6);
    }
    #[test]
    fn multi_record_recall_is_transactional_and_keeps_class_floor() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 4,
            consumer_inbox_bytes: 4,
            ..Default::default()
        };
        let base = Policy {
            global: Limit { count: 4, bytes: 4 },
            reserved: [Limit { count: 1, bytes: 1 }; 2],
        };
        for (reserved, expected) in [
            (Limit { count: 1, bytes: 1 }, 1),
            (Limit { count: 3, bytes: 3 }, 4),
        ] {
            let mut to = ConsumerState {
                attached: true,
                ..Default::default()
            };
            to.inbox = (0..4).map(|_| (a, [1; 64], vec![0x81])).collect();
            to.inbox_bytes = 4;
            to.inbox_by_peer.insert(a, (4, 4));
            let mut stats = TransportStats::default();
            let policy = Policy {
                reserved: [reserved, base.reserved[1]],
                ..base
            };
            reclaim_excess(
                &peers,
                &mut to,
                (b, [2; 64], 3),
                policy,
                &limits,
                &mut stats,
            );
            assert_eq!(to.inbox.len(), expected);
            assert_eq!(to.inbox_bytes, expected);
            assert_eq!(to.inbox_by_peer[&a], (expected, expected));
            assert_eq!(stats.inbox_dropped_messages, (4 - expected) as u64);
        }
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn opt_in_one_message_windows_deliver_over_real_stp_loopback() {
        let node = || {
            let key =
                new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                    .unwrap();
            let port = super::super::tests::free_port();
            let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
            let transport = SharedTransport::with_bind_ip(
                vec![key],
                port,
                None,
                (1_000_000, 512 * 1024, 32 << 20),
                TransportLimits::default(),
                std::net::IpAddr::V6(Ipv6Addr::LOCALHOST),
            );
            (transport, address)
        };
        let (sender, _) = node();
        let (receiver, address) = node();
        receiver
            .set_authenticated_admission(Some(Policy {
                global: Limit { count: 1, bytes: 3 },
                reserved: [Limit { count: 0, bytes: 0 }, Limit { count: 1, bytes: 3 }],
            }))
            .unwrap();
        let mut send = sender.attach(Consumer::Bft);
        let mut recv = receiver.attach(Consumer::Bft);
        let mut sending = Vec::new();
        let mut receiving = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while sending.is_empty() || receiving.is_empty() {
            let a = send
                .service(NetworkThreadPush {
                    initiate_connections: vec![address.clone()],
                    wanted_connections: sending,
                    ..Default::default()
                })
                .unwrap();
            sending = a.current_connections;
            let b = recv
                .service(NetworkThreadPush {
                    wanted_connections: receiving,
                    ..Default::default()
                })
                .unwrap();
            receiving = b.current_connections;
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let a = send
            .service(NetworkThreadPush {
                wanted_connections: sending.clone(),
                send_unreliable: (0..3)
                    .map(|i| (address.connection_key(), vec![0x81, i, 0]))
                    .collect(),
                ..Default::default()
            })
            .unwrap();
        sending = a.current_connections;
        let mut seen = BTreeSet::new();
        while seen.len() < 3 {
            sending = send
                .service(NetworkThreadPush {
                    wanted_connections: sending,
                    ..Default::default()
                })
                .unwrap()
                .current_connections;
            let b = recv
                .service(NetworkThreadPush {
                    wanted_connections: receiving,
                    ..Default::default()
                })
                .unwrap();
            receiving = b.current_connections;
            assert!(b.received_unreliable_messages.len() <= 1);
            for (_, message) in b.received_unreliable_messages {
                seen.insert(message[1]);
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(seen, BTreeSet::from([0, 1, 2]));
    }
    #[test]
    fn ordinary_head_cannot_inherit_another_sessions_finalizer_proof() {
        let (a, mut pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, mut pb) = peer(PeerTier::Other, 2);
        let (c, mut pc) = peer(PeerTier::CurrentRoster, 3);
        pa.address.key = vec![1; 32];
        pb.address.key = pa.address.key.clone();
        pc.address.key = vec![2; 32];
        let peers = HashMap::from([(a, pa), (b, pb), (c, pc)]);
        let one = Policy {
            global: Limit { count: 1, bytes: 3 },
            reserved: [Limit { count: 1, bytes: 3 }, Limit { count: 0, bytes: 0 }],
        };
        let mut fair = FairInbox::new(one);
        let mut inbox = VecDeque::from([
            (b, [2; 64], vec![0x81; 3]),
            (a, [1; 64], vec![0x81; 3]),
            (c, [3; 64], vec![0x81; 3]),
        ]);
        let result = fair.take(&peers, &mut inbox, &mut TransportStats::default());
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].0, c,
            "an identity-wide tier union would wrongly reserve b's unproved head"
        );
        assert_eq!(inbox.len(), 2);
    }

    #[test]
    fn peer_cap_rejection_never_recalls_other_peers_records() {
        let (a, pa) = peer(PeerTier::CurrentRoster, 1);
        let (b, pb) = peer(PeerTier::Other, 2);
        let peers = HashMap::from([(a, pa), (b, pb)]);
        let limits = TransportLimits {
            consumer_inbox_messages: 4,
            consumer_inbox_bytes: 4,
            consumer_inbox_peer_messages: 1,
            ..Default::default()
        };
        let mut to = ConsumerState {
            attached: true,
            ..Default::default()
        };
        to.inbox = VecDeque::from([
            (a, [1; 64], vec![0x81]),
            (a, [1; 64], vec![0x81]),
            (a, [1; 64], vec![0x81]),
            (b, [0; 64], vec![0x81]),
        ]);
        to.inbox_bytes = 4;
        to.inbox_by_peer.extend([(a, (3, 3)), (b, (1, 1))]);
        let mut stats = TransportStats::default();
        reclaim_excess(
            &peers,
            &mut to,
            (b, [2; 64], 3),
            policy(),
            &limits,
            &mut stats,
        );
        assert_eq!(to.inbox.len(), 4);
        assert_eq!(stats.inbox_dropped_messages, 0);
    }
}
