//! Finite correspondence through actual runtime HELLO and status handling.
use super::*;
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
#[path = "../../../../formal/consensus/admission/status_admission.rs"]
mod spec;

#[test]
fn status_admission_correspondence_current_roster_and_sequence() {
    let mut checked = 0;
    for current in [false, true] {
        for next_only in [false, true] {
            for previous in [None, Some(0), Some(1)] {
                for sequence in 0..=2 {
                    for request in [None, Some(0), Some(1), Some(2)] {
                        let (config, _, mut engine, mut events, mut network) =
                            tests::metrics_fixture();
                        let signer = SigningKey::from([if current { 2 } else { 3 }; 32]);
                        let hot = PublicKey::Ed25519(VerificationKeyBytes::from(&signer).into());
                        let identity = PubKeyID(crate::engine::single_key_identity(&hot));
                        let next: Arc<[(PubKeyID, PublicKey)]> = if next_only {
                            vec![(identity, hot)].into()
                        } else {
                            vec![].into()
                        };
                        network.set_rosters(&config.initial_roster, next);
                        let connection = network.peers[0].address.connection_key();
                        let hello = hello_packet(&signer, &network.peers[0].handshake);
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((connection, hello));
                        network
                            .receive(
                                &mut engine,
                                &config,
                                &mut events,
                                config.initial_roster[0].pub_key,
                                0,
                            )
                            .unwrap();
                        assert_eq!(network.peers[0].member.is_some(), current);
                        if !current && next_only {
                            assert!(network.finalizers.contains_key(&identity));
                        }
                        network.peers[0].last_sequence = previous;
                        network.peers[0].last_height = BftHeight64(0);
                        let before = config.metrics.as_ref().unwrap().snapshot();
                        let status = wire::encode_status(wire::WireStatus {
                            sequence,
                            request,
                            snapshot: engine.status().unwrap(),
                        })
                        .unwrap();
                        let bytes = status.len() as u64;
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((connection, status));
                        network
                            .receive(
                                &mut engine,
                                &config,
                                &mut events,
                                config.initial_roster[0].pub_key,
                                1,
                            )
                            .unwrap();
                        let after = config.metrics.as_ref().unwrap().snapshot();
                        let accepted = spec::accepted(current, previous, sequence, request);
                        assert_eq!(
                            after.processed.messages - before.processed.messages,
                            u64::from(accepted),
                            "current={current}, next={next_only}, previous={previous:?}, sequence={sequence}, request={request:?}"
                        );
                        assert_eq!(
                            after.rejected.bytes - before.rejected.bytes,
                            if accepted { 0 } else { bytes }
                        );
                        assert_eq!(
                            network.peers[0].last_sequence,
                            if accepted { Some(sequence) } else { previous }
                        );
                        assert_eq!(
                            network.peers[0].last_height,
                            if accepted {
                                engine.status().unwrap().height
                            } else {
                                BftHeight64(0)
                            }
                        );
                        assert_eq!(network.rx_usage, [ReceiveUsage::default(); 2]);
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 144);
}

#[path = "../../../../formal/consensus/admission/receive_room.rs"]
mod room;

#[test]
fn whole_tail_admission_matches_post_state_relation() {
    use room::{Decision, Offer, Queues};
    let (config, _, _, _, mut network) = tests::metrics_fixture();
    let shapes = [vec![], vec![1], vec![3], vec![2, 1]];
    let mut outcomes = [0usize; 5];
    let mut checked = 0;
    let limits = |[messages, bytes]: room::Limit| ReceiveUsage { messages, bytes };
    for code in 0usize..256 {
        let before: Queues = std::array::from_fn(|i| {
            std::array::from_fn(|c| shapes[(code >> (4 * i + 2 * c)) & 3].clone())
        });
        let totals = before.each_ref().map(|pair| {
            [
                pair.iter().map(Vec::len).sum::<usize>(),
                pair.iter().flatten().sum::<usize>(),
            ]
        });
        for extra in [[0, 0], [1, 0], [0, 3], [1, 2], [1, 4]] {
            let global = std::array::from_fn(|r| totals[0][r] + totals[1][r] + extra[r]);
            for local in [false, true] {
                let per_peer = if local {
                    std::array::from_fn(|r| totals[0][r].max(totals[1][r]))
                } else {
                    global
                };
                for flags in 0usize..8 {
                    let members = [flags & 1 != 0, flags & 2 != 0];
                    let cursor = flags >> 2;
                    for (class, tag) in [
                        (0, wire::STATUS_TAG),
                        (0, wire::FRAME_TAG),
                        (1, wire::BODY_RESPONSE_TAG),
                    ] {
                        for bytes in [1, 2, 4] {
                            let offer = Offer {
                                class,
                                bytes,
                                status: tag == wire::STATUS_TAG,
                                members,
                                global,
                                per_peer,
                                cursor,
                            };
                            let (decision, expected) = offer.decide(&before);
                            network.rx_limit = limits(global);
                            network.rx_peer_limit = limits(per_peer);
                            network.rx_evict_cursor = cursor;
                            network.rx_usage = Default::default();
                            for (i, peer) in network.peers.iter_mut().enumerate() {
                                peer.member = members[i].then_some(i as u32);
                                peer.pending = Default::default();
                                for c in 0..2 {
                                    for &size in &before[i][c] {
                                        peer.pending[c].push(vec![0; size]);
                                        network.rx_usage[c].add(size);
                                    }
                                }
                            }
                            network.retain_received(0, vec![tag; bytes], &config);
                            let mut next_cursor = cursor;
                            let kind = match decision {
                                Decision::Append => 0,
                                Decision::Reject => 1,
                                Decision::Reclaim(i, c) => {
                                    next_cursor = 1 - i;
                                    if c == class { 2 } else { 3 + i }
                                }
                            };
                            assert_eq!(network.rx_evict_cursor, next_cursor);
                            let mut total = [ReceiveUsage::default(); 2];
                            for (i, peer) in network.peers.iter().enumerate() {
                                for (c, queue) in peer.pending.iter().enumerate() {
                                    let sizes = &expected[i][c];
                                    assert!(
                                        queue
                                            .messages
                                            .iter()
                                            .map(Vec::len)
                                            .eq(sizes.iter().copied()),
                                        "case {checked} {before:?} -> {decision:?}"
                                    );
                                    let usage = limits([sizes.len(), sizes.iter().sum()]);
                                    assert_eq!(queue.usage, usage);
                                    total[c] = total[c].plus(usage);
                                }
                            }
                            assert_eq!(network.rx_usage, total);
                            outcomes[kind] += 1;
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 184_320);
    assert!(outcomes.iter().all(|&n| n > 0), "{outcomes:?}");
}

#[test]
fn retained_status_reaches_runtime_within_peer_class_bound() {
    let (mut config, _, mut engine, mut events, mut network) = tests::metrics_fixture();
    config.max_receive_per_tick = 1;
    config.max_connections = 4;
    let local = config.initial_roster[0].pub_key;
    let mut checked = 0;
    let mut tight = 0;
    let mut tick = 0;
    for n in 2..=4 {
        while network.pull.current_connections.len() < n {
            let mut address = network.pull.current_connections[0].0.clone();
            address.port = 41000 + n as u16;
            network
                .pull
                .current_connections
                .push((address, [n as u8; 64]));
        }
        network.sessions(&config, tick).unwrap();
        assert_eq!(network.peers.len(), n);
        for cursor in 0..n {
            for rank in 1..=4 {
                for mask in 0..(1usize << n) {
                    for prefer_control in [false, true] {
                        network.discard_inactive_inbox(&config);
                        network.rx_cursor = cursor;
                        for i in 0..n {
                            let peer = &mut network.peers[i];
                            peer.member = (i == 0).then_some(1);
                            peer.last_sequence = None;
                            peer.next_control = prefer_control;
                            let key = peer.address.connection_key();
                            for sequence in 1..=rank {
                                let bytes = wire::encode_status(wire::WireStatus {
                                    sequence: sequence as u64,
                                    request: None,
                                    snapshot: engine.status().unwrap(),
                                })
                                .unwrap();
                                network
                                    .pull
                                    .received_unreliable_messages
                                    .push_back((key, bytes));
                                if mask & (1 << i) != 0 {
                                    // As in the saturation regression, invalid bulk
                                    // consumes a pop but cannot establish delivery.
                                    let mut bulk = vec![0; 200 + sequence];
                                    bulk[0] = wire::FRAME_TAG;
                                    network
                                        .pull
                                        .received_unreliable_messages
                                        .push_back((key, bulk));
                                }
                            }
                        }
                        let bound = 2 * n * rank;
                        let mut remaining = network.pull.received_unreliable_messages.len();
                        let mut hit = None;
                        for turn in 1..=bound {
                            tick += 1;
                            network
                                .receive(&mut engine, &config, &mut events, local, tick)
                                .unwrap();
                            remaining -= 1;
                            assert_eq!(
                                network.rx_usage[0].messages + network.rx_usage[1].messages,
                                remaining
                            );
                            assert!(network.pull.received_unreliable_messages.is_empty());
                            if network.peers[0].last_sequence == Some(rank as u64) {
                                hit = Some(turn);
                                break;
                            }
                        }
                        let turn = hit.expect("retained target must be processed");
                        if cursor == 1 && !prefer_control && mask == (1 << n) - 1 {
                            assert_eq!(turn, bound);
                            tight += 1;
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!((checked, tight), (768, 12));
}
