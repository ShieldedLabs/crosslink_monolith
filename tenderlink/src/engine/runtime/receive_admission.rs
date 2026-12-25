//! Opt-in local ordering of an already bounded pull. A refused current-session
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
    ) -> VecDeque<(ConnectionKey, Vec<u8>)> {
        let current: HashMap<_, _> = peers
            .iter()
            .map(|p| (p.address.connection_key(), p))
            .collect();
        let eligible: HashSet<_> = peers
            .iter()
            .filter(|p| p.address.key.len() == 32)
            .flat_map(|p| {
                (0..2)
                    .filter(|&c| p.pending[c].usage.messages == 0)
                    .map(|c| (p.generation, c))
            })
            .collect();
        self.rank.retain(|key, _| eligible.contains(key));
        for (class, queue) in self.order.iter_mut().enumerate() {
            queue.retain(|_, generation| eligible.contains(&(*generation, class)));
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
        config.fair_receive_admission = fair;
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
    fn actual_runtime_reoffers_progress_under_distinct_busy_peers_with_default_negative_control() {
        for bulk in [false, true] {
            for fair in [false, true] {
                let (config, mut engine, mut events, mut network) = runtime_fixture(fair);
                let packet_bytes = if bulk { 200 } else { wire::STATUS_BYTES };
                network.rx_limit = ReceiveUsage {
                    messages: 1,
                    bytes: packet_bytes,
                };
                network.rx_peer_limit = network.rx_limit;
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
                    assert_eq!(network.rx_usage, [ReceiveUsage::default(); 2]);
                    assert!(
                        network
                            .peers
                            .iter()
                            .all(|p| p.pending.iter().all(|q| q.messages.is_empty()))
                    );
                    assert!(network.rx_admission.rank.len() <= 2 * network.peers.len());
                }
                if fair {
                    assert_eq!(&served[..3], &[0, 1, 2]);
                    assert!(served.chunks_exact(3).all(|chunk| chunk == [0, 1, 2]));
                    if !bulk {
                        assert!(network.peers.iter().all(|p| p.last_sequence.is_some()));
                    }
                } else {
                    assert!(
                        served.iter().all(|i| *i == 0),
                        "default negative control became fair"
                    );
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
        let result = admission.reorder(&network.peers, incoming);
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
        admission.reorder(&network.peers, VecDeque::from([(a, control(9))]));
        assert!(!admission.rank.keys().any(|(g, _)| *g == gb));
        // A current retained head prevents a later refused tail gaining priority.
        network.peers[0].pending[0].push(control(8));
        admission.reorder(&network.peers, VecDeque::new());
        assert!(!admission.rank.contains_key(&(ga, 0)));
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
        admission.reorder(&[], VecDeque::new());
        assert!(admission.rank.is_empty() && admission.order.iter().all(BTreeMap::is_empty));
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;
    #[test]
    fn opt_in_variable_head_pressure_keeps_global_and_peer_count_byte_bounds() {
        let (config, mut engine, mut events, mut network) = super::tests::runtime_fixture(true);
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
