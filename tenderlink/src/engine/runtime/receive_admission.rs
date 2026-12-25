//! Default local ordering of an already bounded pull. A refused current-session
//! head moves before fresh traffic only when visible again. No place is held
//! against an absent peer. Existing admission bounds and exceptions still decide
//! whether a reordered packet fits; this module neither evicts nor decodes it.
use super::*;
use std::collections::{BTreeMap, HashSet};

pub(super) fn class(bytes: &[u8]) -> usize {
    usize::from(
        bytes.first() == Some(&wire::BODY_RESPONSE_TAG)
            || bytes.first() == Some(&payload::merkle_wire::LEAF)
            || (bytes.first() == Some(&wire::FRAME_TAG) && bytes.len() > 160),
    )
}

/// The recurring priority contract requires positive disjoint shares in both
/// owners. Larger whole records keep legacy elastic borrowing, without a turn bound.
pub(super) fn validate_limits(global: ReceiveUsage, peer: ReceiveUsage) -> io::Result<()> {
    if [global, peer].into_iter().any(|limit| {
        (0..2).any(|class| {
            let share = limit.reservation(class);
            share.messages == 0 || share.bytes == 0
        })
    }) {
        return Err(invalid(
            "fair receive admission requires positive control/bulk count and byte reservations globally and per peer",
        ));
    }
    Ok(())
}
pub(super) fn eligible(
    global: ReceiveUsage,
    peer: ReceiveUsage,
    class: usize,
    bytes: usize,
) -> bool {
    bytes > 0
        && [global, peer].into_iter().all(|limit| {
            let share = limit.reservation(class);
            share.messages > 0 && bytes <= share.bytes
        })
}

/// At most two entries per current transport-authenticated session generation.
/// Ordered maps make refusal/acceptance logarithmic, without per-packet peer scans.
#[derive(Default)]
pub(super) struct RefusedHeads {
    order: [BTreeMap<u64, u64>; 2],
    rank: HashMap<(u64, usize), u64>,
    next: u64,
    first: usize,
}
impl RefusedHeads {
    pub(super) fn refused(&mut self, generation: u64, class: usize) {
        if self.rank.contains_key(&(generation, class)) {
            return;
        }
        if self.next == u64::MAX {
            // Preserve both FIFO orders without wrapping a live rank.
            let old = std::mem::take(&mut self.order);
            self.rank.clear();
            self.next = 0;
            for (class, queue) in old.into_iter().enumerate() {
                for (_, generation) in queue {
                    self.order[class].insert(self.next, generation);
                    self.rank.insert((generation, class), self.next);
                    self.next += 1;
                }
            }
        }
        self.order[class].insert(self.next, generation);
        self.rank.insert((generation, class), self.next);
        self.next += 1;
    }
    pub(super) fn accepted(&mut self, generation: u64, class: usize) {
        if let Some(rank) = self.rank.remove(&(generation, class)) {
            self.order[class].remove(&rank);
        }
    }
    pub(super) fn reorder(
        &mut self,
        peers: &[Peer],
        incoming: VecDeque<(ConnectionKey, Vec<u8>)>,
        global: ReceiveUsage,
        peer_limit: ReceiveUsage,
    ) -> VecDeque<(ConnectionKey, Vec<u8>)> {
        let current: HashMap<_, _> = peers
            .iter()
            .map(|p| (p.address.connection_key(), p))
            .collect();
        let eligible_sessions: HashSet<_> = peers
            .iter()
            .filter(|p| p.address.key.len() == 32)
            .flat_map(|p| {
                (0..2)
                    .filter(|&c| p.pending[c].usage.messages == 0)
                    .map(|c| (p.generation, c))
            })
            .collect();
        self.rank.retain(|key, _| eligible_sessions.contains(key));
        for (class, queue) in self.order.iter_mut().enumerate() {
            queue.retain(|_, generation| eligible_sessions.contains(&(*generation, class)));
        }
        let mut records: Vec<_> = incoming.into_iter().map(Some).collect();
        let mut heads = HashMap::new();
        for (index, record) in records.iter().enumerate() {
            let (connection, bytes) = record.as_ref().expect("unmoved input");
            let Some(peer) = current.get(connection) else {
                continue;
            };
            if plausible_received(bytes) && peer.address.key.len() == 32 {
                heads
                    .entry((peer.generation, class(bytes)))
                    .or_insert(index);
            }
        }
        let mut ready: [VecDeque<_>; 2] = std::array::from_fn(|c| {
            self.order[c]
                .values()
                .filter_map(|generation| heads.get(&(*generation, c)).copied())
                .filter(|&index| {
                    eligible(
                        global,
                        peer_limit,
                        c,
                        records[index].as_ref().expect("visible head").1.len(),
                    )
                })
                .collect()
        });
        let mut preferred = self.first;
        self.first = 1 - self.first;
        let mut ordered = VecDeque::with_capacity(records.len());
        loop {
            let c = if ready[preferred].is_empty() {
                1 - preferred
            } else {
                preferred
            };
            let Some(index) = ready[c].pop_front() else {
                break;
            };
            ordered.push_back(records[index].take().expect("unique peer/class head"));
            preferred = 1 - c;
        }
        // Moving only the first visible head preserves FIFO within each peer/class.
        ordered.extend(records.into_iter().flatten());
        ordered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_zebra::{SigningKey, VerificationKeyBytes};
    pub(super) fn runtime_fixture(
        fair: bool,
    ) -> (
        RuntimeConfig,
        Engine<super::super::super::MemoryStore>,
        Events,
        Network,
    ) {
        runtime_fixture_with_policy(Some(fair))
    }
    pub(super) fn runtime_fixture_with_policy(
        fair: Option<bool>,
    ) -> (RuntimeConfig, Engine<super::super::super::MemoryStore>, Events, Network) {
        let (mut config, key) = super::super::tests::fixture();
        config.initial_roster = (1..=4)
            .map(|id| {
                let hot_key = PublicKey::Ed25519(
                    VerificationKeyBytes::from(&SigningKey::from([id; 32])).into(),
                );
                SortedRosterMember {
                    pub_key: PubKeyID(super::super::super::single_key_identity(&hot_key)),
                    hot_key,
                    key_version: 0,
                    stake: 1,
                    cumulative_stake: u64::from(id),
                }
            })
            .collect();
        config.active_roster_max_n = 4;
        config.max_members = 4;
        config.max_connections = 4;
        if let Some(fair) = fair { config.fair_receive_admission = fair; }
        config.metrics = Some(Arc::new(RuntimeMetrics::default()));
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine =
            Engine::boot(super::super::super::MemoryStore::default(), key, c.clone()).unwrap();
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        network.pull.current_connections = (2..=4)
            .map(|id| {
                let key = crate::new_keypair_from_connect_magic1_with_seed(
                    crate::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                    [id; 32],
                )
                .unwrap();
                (
                    STPAddress::from(std::net::Ipv6Addr::LOCALHOST, 40_000 + u16::from(id), &key),
                    [id; 64],
                )
            })
            .collect();
        network.sessions(&config, 0).unwrap();
        // Real HELLO verification binds each BFT identity to the injected current
        // transport session. These session snapshots are synthetic, not wire evidence.
        for (i, peer) in network.peers.iter().enumerate() {
            network.pull.received_unreliable_messages.push_back((
                peer.address.connection_key(),
                hello_packet(&SigningKey::from([i as u8 + 2; 32]), &peer.handshake),
            ));
        }
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                0,
            )
            .unwrap();
        assert!(
            network
                .peers
                .iter()
                .all(|p| p.member.is_some() && p.public.is_some())
        );
        config.max_receive_per_tick = 1;
        (config, engine, events, network)
    }
    #[test]
    fn default_fairness_rejects_zero_class_shares_but_explicit_off_accepts_legacy_limits() {
        for (global_count, peer_count, global_bytes, peer_bytes) in [
            (1, 2, 1024, 1024),
            (2, 1, 1024, 1024),
            (2, 2, 1, 1024),
            (2, 2, 1024, 1),
            (2, 2, 2, 2),
        ] {
            for fair in [false, true] {
                let (mut config, _) = super::super::tests::fixture();
                let key = crate::stp::new_keypair_from_connect_magic1(
                    crate::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                )
                .unwrap();
                config.transport = SharedTransport::with_limits(
                    vec![key],
                    0,
                    None,
                    (1_000_000, 64 * 1024, 1 << 20),
                    crate::transport::TransportLimits {
                        consumer_inbox_messages: global_count,
                        consumer_inbox_bytes: global_bytes,
                        consumer_inbox_peer_messages: peer_count,
                        consumer_inbox_peer_bytes: peer_bytes,
                        ..Default::default()
                    },
                );
                config.fair_receive_admission = fair;
                assert_eq!(
                    Network::new(&config).is_ok(),
                    !fair
                        || (global_count >= 2
                            && peer_count >= 2
                            && global_bytes >= 2
                            && peer_bytes >= 2)
                );
            }
        }
        let usage = ReceiveUsage {
            messages: 2,
            bytes: 400,
        };
        assert!(eligible(usage, usage, 0, 200) && eligible(usage, usage, 1, 200));
        assert!(!eligible(usage, usage, 1, 201) && !eligible(usage, usage, 0, 0));
    }
    #[test]
    fn actual_default_runtime_reoffers_progress_with_explicit_disabled_negative_control() {
        for bulk in [false, true] {
            for fair in [false, true] {
                let (config, mut engine, mut events, mut network) = if fair {
                    runtime_fixture_with_policy(None)
                } else { runtime_fixture(false) };
                assert_eq!(config.fair_receive_admission, fair);
                let packet_bytes = if bulk { 200 } else { wire::STATUS_BYTES };
                network.rx_limit = ReceiveUsage {
                    messages: 2,
                    bytes: 4 * packet_bytes,
                };
                network.rx_peer_limit = ReceiveUsage {
                    messages: 2,
                    bytes: 2 * packet_bytes,
                };
                let mut served = Vec::new();
                for tick in 0..12 {
                    for peer in &network.peers {
                        let bytes = if bulk {
                            let mut frame = vec![0; packet_bytes];
                            frame[0] = wire::FRAME_TAG;
                            frame
                        } else {
                            wire::encode_status(wire::WireStatus {
                                sequence: tick + 1,
                                request: None,
                                snapshot: engine.status().unwrap(),
                            })
                            .unwrap()
                        };
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((peer.address.connection_key(), bytes));
                    }
                    network
                        .receive(
                            &mut engine,
                            &config,
                            &mut events,
                            config.initial_roster[0].pub_key,
                            tick + 1,
                        )
                        .unwrap();
                    served
                        .push((network.rx_cursor + network.peers.len() - 1) % network.peers.len());
                    assert!(network.rx_usage[0].plus(network.rx_usage[1]).messages <= 1);
                    assert!(network.rx_admission.rank.len() <= 2 * network.peers.len());
                }
                if fair {
                    assert_eq!(&served[..3], &[0, 1, 2]);
                    assert!(served.chunks_exact(3).all(|chunk| chunk == [0, 1, 2]));
                    if !bulk {
                        assert!(network.peers.iter().all(|p| p.last_sequence.is_some()));
                    }
                } else {
                    assert!(!served.contains(&2), "explicitly disabled negative control became fair");
                    if !bulk {
                        assert!(network.peers[2].last_sequence.is_none());
                    }
                }
            }
        }
    }
    #[test]
    fn opt_in_priority_does_not_remove_authenticated_finalizer_status_exception() {
        let (config, mut engine, mut events, mut network) = runtime_fixture(true);
        network.rx_limit = ReceiveUsage {
            messages: 1,
            bytes: wire::STATUS_BYTES,
        };
        network.rx_peer_limit = network.rx_limit;
        network.peers[0].member = None;
        network.peers[0].public = None;
        let old = network.peers[0].address.connection_key();
        let finalizer = network.peers[1].address.connection_key();
        network.rx_admission.refused(network.peers[0].generation, 0);
        let status = wire::encode_status(wire::WireStatus {
            sequence: 9,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        // Reordering puts the earlier refused, unproved HELLO before STATUS.
        // The existing bounded finalizer exception must still retain STATUS.
        network.pull.received_unreliable_messages = VecDeque::from([
            (finalizer, status),
            (old, vec![wire::HELLO_TAG, wire::VERSION]),
        ]);
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                1,
            )
            .unwrap();
        assert_eq!(network.peers[1].last_sequence, Some(9));
        assert!(network.peers[0].member.is_none());
    }
    #[test]
    fn visible_head_reordering_preserves_fifo_skips_silence_and_retires_sessions() {
        let (_config, _engine, _events, mut network) = runtime_fixture(true);
        let a = network.peers[0].address.connection_key();
        let b = network.peers[1].address.connection_key();
        let ga = network.peers[0].generation;
        let gb = network.peers[1].generation;
        let mut admission = RefusedHeads::default();
        admission.refused(ga, 0); // silent old head must hold no actual room
        admission.refused(gb, 0);
        admission.refused(gb, 1);
        let control = |id| vec![wire::HELLO_TAG, id];
        let bulk = |id| {
            let mut bytes = vec![id; 200];
            bytes[0] = wire::FRAME_TAG;
            bytes
        };
        let incoming =
            VecDeque::from([(b, control(1)), (b, bulk(3)), (b, control(2)), (b, bulk(4))]);
        let result = admission.reorder(
            &network.peers,
            incoming,
            network.rx_limit,
            network.rx_peer_limit,
        );
        assert_eq!(result.len(), 4);
        assert_eq!(
            result
                .iter()
                .filter(|(_, v)| class(v) == 0)
                .map(|(_, v)| v[1])
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(
            result
                .iter()
                .filter(|(_, v)| class(v) == 1)
                .map(|(_, v)| v[1])
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
        assert!(result.iter().all(|(key, _)| *key == b));
        network.peers[1].generation += 100;
        admission.reorder(
            &network.peers,
            VecDeque::from([(a, control(9))]),
            network.rx_limit,
            network.rx_peer_limit,
        );
        assert!(!admission.rank.keys().any(|(g, _)| *g == gb));
        // A current retained head prevents a later refused tail gaining priority.
        network.peers[0].pending[0].push(control(8));
        admission.reorder(
            &network.peers,
            VecDeque::new(),
            network.rx_limit,
            network.rx_peer_limit,
        );
        assert!(!admission.rank.contains_key(&(ga, 0)));
    }
    #[test]
    fn changed_oversized_head_uses_legacy_order_without_promoting_its_fitting_tail() {
        let (_config, _engine, _events, network) = runtime_fixture(true);
        let a = network.peers[0].address.connection_key();
        let b = network.peers[1].address.connection_key();
        let mut admission = RefusedHeads::default();
        admission.refused(network.peers[1].generation, 0);
        let usage = ReceiveUsage {
            messages: 2,
            bytes: 288,
        };
        let mut big = vec![0; 200];
        big[0] = wire::HELLO_TAG;
        let incoming = VecDeque::from([
            (a, vec![wire::HELLO_TAG, 1]),
            (b, big),
            (b, vec![wire::HELLO_TAG, 2]),
        ]);
        let ordered = admission.reorder(&network.peers, incoming.clone(), usage, usage);
        assert_eq!(
            ordered, incoming,
            "a changed oversized head cannot promote its later tail"
        );
    }
    #[test]
    fn refusal_tickets_are_unique_bounded_and_rebase_without_changing_class_fifo() {
        let mut admission = RefusedHeads::default();
        for generation in 0..4 {
            admission.refused(generation, 0);
            admission.refused(generation, 0);
        }
        admission.refused(7, 1);
        assert_eq!(admission.rank.len(), 5);
        admission.next = u64::MAX;
        admission.refused(8, 0);
        assert_eq!(
            admission.order[0].values().copied().collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 8]
        );
        admission.accepted(1, 0);
        assert_eq!(
            admission.order[0].values().copied().collect::<Vec<_>>(),
            vec![0, 2, 3, 8]
        );
        admission.reorder(
            &[],
            VecDeque::new(),
            ReceiveUsage::default(),
            ReceiveUsage::default(),
        );
        assert!(admission.rank.is_empty() && admission.order.iter().all(BTreeMap::is_empty));
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;
    #[test]
    fn default_variable_head_pressure_keeps_global_and_peer_count_byte_bounds() {
        let (config, mut engine, mut events, mut network) = super::tests::runtime_fixture_with_policy(None);
        let mut tick = 1;
        let mut cases = 0;
        for count in [1, 2, 3, 5] {
            for bytes in [144, 200, 288, 400, 600] {
                for peer_count in [1, 2] {
                    network.discard_inactive_inbox(&config);
                    network.rx_limit = ReceiveUsage {
                        messages: count,
                        bytes,
                    };
                    network.rx_peer_limit = ReceiveUsage {
                        messages: peer_count,
                        bytes,
                    };
                    for _ in 0..6 {
                        for peer in &network.peers {
                            for slot in 0..2 {
                                let status = wire::encode_status(wire::WireStatus {
                                    sequence: tick * 2 + slot,
                                    request: None,
                                    snapshot: engine.status().unwrap(),
                                })
                                .unwrap();
                                network
                                    .pull
                                    .received_unreliable_messages
                                    .push_back((peer.address.connection_key(), status));
                                let mut bulk = vec![0; 200];
                                bulk[0] = wire::FRAME_TAG;
                                network
                                    .pull
                                    .received_unreliable_messages
                                    .push_back((peer.address.connection_key(), bulk));
                            }
                        }
                        network
                            .receive(
                                &mut engine,
                                &config,
                                &mut events,
                                config.initial_roster[0].pub_key,
                                tick,
                            )
                            .unwrap();
                        tick += 1;
                        let mut total = [ReceiveUsage::default(); 2];
                        for peer in &network.peers {
                            let mut owned = ReceiveUsage::default();
                            for (class, queue) in peer.pending.iter().enumerate() {
                                let observed = ReceiveUsage {
                                    messages: queue.messages.len(),
                                    bytes: queue.messages.iter().map(Vec::len).sum(),
                                };
                                assert_eq!(observed, queue.usage);
                                total[class] = total[class].plus(observed);
                                owned = owned.plus(observed);
                            }
                            assert!(owned.messages <= peer_count && owned.bytes <= bytes);
                        }
                        assert_eq!(total, network.rx_usage);
                        let owned = total[0].plus(total[1]);
                        assert!(owned.messages <= count && owned.bytes <= bytes);
                        assert!(network.rx_admission.rank.len() <= network.peers.len() * 2);
                    }
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 40);
        assert!(
            config
                .metrics
                .as_ref()
                .unwrap()
                .snapshot()
                .scheduler_budget_discarded
                .messages
                > 0
        );
    }
}

#[cfg(test)]
mod opportunity_audit {
    use super::*;
    use ed25519_zebra::SigningKey;
    #[test]
    fn audit_visibility_fit_and_stable_session_are_separate_from_fair_runtime_order() {
        for mode in ["intermittent", "omitted", "oversized", "churn"] {
            let (mut config, mut engine, mut events, mut network) =
                super::tests::runtime_fixture(true);
            network.rx_limit = ReceiveUsage {
                messages: 2,
                bytes: 2 * wire::STATUS_BYTES,
            };
            network.rx_peer_limit = network.rx_limit;
            for turn in 0..12 {
                let now = turn * 4 + 1;
                if mode == "churn" {
                    let target = network.peers[2].address.connection_key();
                    let hash = [20 + turn as u8; 64];
                    network
                        .pull
                        .current_connections
                        .iter_mut()
                        .find(|(a, _)| a.connection_key() == target)
                        .unwrap()
                        .1 = hash;
                    network.sessions(&config, now).unwrap();
                    network
                        .pull
                        .received_unreliable_messages
                        .push_back((target, hello_packet(&SigningKey::from([4; 32]), &hash)));
                    config.max_receive_per_tick = 32;
                    network
                        .receive(
                            &mut engine,
                            &config,
                            &mut events,
                            config.initial_roster[0].pub_key,
                            now,
                        )
                        .unwrap();
                    config.max_receive_per_tick = 1;
                    assert!(
                        network.peers[2].member.is_some(),
                        "replacement was not reauthenticated"
                    );
                }
                for (index, peer) in network.peers.iter().enumerate() {
                    if index == 2
                        && (mode == "omitted" || (mode == "intermittent" && turn % 3 != 0))
                    {
                        continue;
                    }
                    let bytes = if index == 2 && mode == "oversized" {
                        let mut bytes = vec![0; 200];
                        bytes[0] = wire::FRAME_TAG;
                        bytes
                    } else {
                        wire::encode_status(wire::WireStatus {
                            sequence: turn + 1,
                            request: None,
                            snapshot: engine.status().unwrap(),
                        })
                        .unwrap()
                    };
                    network
                        .pull
                        .received_unreliable_messages
                        .push_back((peer.address.connection_key(), bytes));
                }
                network
                    .receive(
                        &mut engine,
                        &config,
                        &mut events,
                        config.initial_roster[0].pub_key,
                        now + 1,
                    )
                    .unwrap();
                assert!(network.rx_admission.rank.len() <= 2 * network.peers.len());
            }
            assert_eq!(
                network.peers[2].last_sequence.is_some(),
                mode == "intermittent",
                "mode={mode}"
            );
        }
    }
}

#[cfg(test)]
mod zero_share_audit {
    use super::*;
    #[test]
    fn audit_zero_bulk_count_reservation_is_not_a_mixed_class_progress_guarantee() {
        for count in [1, 2] {
            let (config, mut engine, mut events, mut network) = super::tests::runtime_fixture(true);
            network.rx_limit = ReceiveUsage {
                messages: count,
                bytes: 1024,
            };
            network.rx_peer_limit = ReceiveUsage {
                messages: count,
                bytes: 1024,
            };
            let mut target_pops = 0;
            for turn in 0..12 {
                for (index, peer) in network.peers.iter().enumerate() {
                    let bytes = if index == 2 {
                        let mut frame = vec![0; 200];
                        frame[0] = wire::FRAME_TAG;
                        frame
                    } else {
                        wire::encode_status(wire::WireStatus {
                            sequence: turn + 1,
                            request: None,
                            snapshot: engine.status().unwrap(),
                        })
                        .unwrap()
                    };
                    network
                        .pull
                        .received_unreliable_messages
                        .push_back((peer.address.connection_key(), bytes));
                }
                network
                    .receive(
                        &mut engine,
                        &config,
                        &mut events,
                        config.initial_roster[0].pub_key,
                        turn + 1,
                    )
                    .unwrap();
                target_pops += usize::from(network.rx_cursor == 0);
            }
            assert_eq!(target_pops > 0, count == 2, "count={count}");
        }
    }
}
