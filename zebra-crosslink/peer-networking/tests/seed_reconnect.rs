//! Observe the packets a silent seed actually receives through the production STP pump.
use std::net::{Ipv6Addr, UdpSocket};
use std::time::{Duration, Instant};

use peer_networking::{CRYPTO_MAGIC, PeerManager};
use tenderlink::stp::{STPAddress, new_keypair_from_connect_magic1};
use tenderlink::transport::{Consumer, NetworkThreadPush, SharedTransport, TransportLimits};

fn node() -> (SharedTransport, STPAddress) {
    with_limits(TransportLimits::default())
}

fn with_limits(limits: TransportLimits) -> (SharedTransport, STPAddress) {
    let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
    // Only Linux binds loopback alone: elsewhere the port has to be free on every address.
    let port = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
    let transport = SharedTransport::with_bind_ip(
        vec![key],
        port,
        None,
        (1_000_000, 512 * 1024, 32 << 20),
        limits,
        Ipv6Addr::LOCALHOST.into(),
    );
    (transport, address)
}

#[test]
#[ignore = "uses the real STP handshake timeout (about 31 seconds)"]
fn silent_seed_receives_fresh_handshakes_within_deadline() {
    let (node_a, local) = node();
    let (node_b, seed) = node();
    let mut base = node_a.attach(Consumer::Base);
    let mut manager = PeerManager::new(local.clone(), vec![seed.clone()], 0);
    let mut live = Vec::new();
    let start = Instant::now();
    while live.is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "initial connection"
        );
        let mut push = NetworkThreadPush::default();
        manager.reconnect_seeds(&live, &mut push.initiate_connections);
        live = base.service(push).unwrap().current_connections;
        std::thread::sleep(Duration::from_millis(10));
    }

    // Replace B with a silent socket and have A explicitly drop the old session.
    drop(node_b);
    let receiver = UdpSocket::bind((seed.ip, seed.port)).unwrap();
    receiver.connect((local.ip, local.port)).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    manager.forget(&mut live, &seed);
    let disconnected = Instant::now();
    let mut trace = network_trace::WireTrace::disconnected();
    let mut last_start = disconnected;
    let mut first_hello = None;
    let mut packet = [0; 2048];
    loop {
        let mut push = NetworkThreadPush::default();
        manager.reconnect_seeds(&live, &mut push.initiate_connections);
        if !push.initiate_connections.is_empty() {
            trace.requested(disconnected.elapsed());
        }
        live = base.service(push).unwrap().current_connections;
        assert!(live.is_empty());
        let received = receiver.recv(&mut packet);
        let now = Instant::now();
        let at = now - disconnected;
        if now - last_start > Duration::from_secs(90) {
            // Preserve the silent tail even if no further hello ever arrives.
            trace.finish(at).expect("write wire trace");
            panic!("missed fresh handshake deadline");
        }
        let size = match received {
            Ok(size) => size,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => panic!("seed receive failed: {e}"),
        };
        let hello = &packet[..size];
        // STP 7 resends the saved Noise client hello verbatim for the same attempt.
        if !hello.starts_with(&CRYPTO_MAGIC.to_le_bytes()[..6]) {
            continue;
        }
        let repeated = first_hello.as_deref() == Some(hello);
        trace.hello(at, repeated);
        if repeated {
            continue;
        }
        if first_hello.is_some() {
            trace.finish(at).expect("write wire trace");
            break;
        }
        first_hello = Some(hello.to_vec());
        last_start = now;
    }
}

/// The expected rows come from the call arguments and returned sessions, independently
/// of the recorder. No synthetic transport events or per-process environment changes.
#[test]
#[ignore = "needs IPv6 loopback"]
fn production_observers_follow_seed_selection_and_shared_transport() {
    let (a, local) = node();
    let (_b, seed) = node();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node.trace");
    let capture = network_trace::Capture::open(&path, &seed).unwrap();
    assert!(network_trace::Capture::open(&path, &seed).is_err());
    a.set_seed_trace(capture.observer());
    let mut manager = PeerManager::new(local, vec![seed.clone()], 0);
    manager.set_seed_trace(capture.observer());
    let mut base = a.attach(Consumer::Base);
    let mut bft = a.attach(Consumer::Bft);

    let mut push = NetworkThreadPush::default();
    manager.reconnect_seeds(&[], &mut push.initiate_connections);
    assert_eq!(
        push.initiate_connections.as_slice(),
        std::slice::from_ref(&seed)
    );
    let mut live = base.service(push).unwrap().current_connections;
    let start = Instant::now();
    while live.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
        live = base
            .service(NetworkThreadPush::default())
            .unwrap()
            .current_connections;
    }

    // A pre-existing dial must not be attributed to reconnect_seeds.
    let mut prefilled = vec![seed.clone()];
    manager.reconnect_seeds(&live, &mut prefilled);
    assert_eq!(prefilled.len(), 1);
    manager.forget(&mut live, &seed);
    assert!(live.is_empty());
    base.service(NetworkThreadPush::default()).unwrap();
    // Backoff suppresses this request before it can reach the queue.
    bft.service(NetworkThreadPush {
        initiate_connections: vec![seed],
        ..Default::default()
    })
    .unwrap();
    drop(capture);

    let text = std::fs::read_to_string(path).unwrap();
    let events: Vec<_> = text
        .lines()
        .map(|line| line.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(
        events,
        [
            "Start",
            "Selection 0 1",
            "BaseRequested",
            "Queued",
            "HandedOff",
            "Authenticated",
            "Selection 1 0",
            "Disconnected",
            "BftRequested",
            "End",
        ]
    );
}

/// Observe a real first handshake, then a session and a decoded base HELLO
/// from the second seed. No simulated endpoint or synthetic terminal events.
#[test]
#[ignore = "IPv6 loopback, waits for a real silent handshake timeout"]
fn single_place_reaches_second_seed_after_silent_first() {
    second_seed_hello(false);
}

#[test]
#[ignore = "runs two real STP pumps and a silent UDP listener"]
fn joint_dials_reach_second_seed_while_first_is_still_pending() {
    second_seed_hello(true);
}

fn second_seed_hello(joint: bool) {
    use peer_networking::{PACKET_TYPE_HELLO, PROTOCOL_VERSION, PeerProtocol};
    let (client, local) = with_limits(TransportLimits {
        max_pending_connects: if joint { 12 } else { 1 },
        max_outbound_connections: if joint { 12 } else { 1 },
        ..Default::default()
    });
    let sink = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    sink.connect((local.ip, local.port)).unwrap();
    sink.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
    let silent = STPAddress::from(Ipv6Addr::LOCALHOST, sink.local_addr().unwrap().port(), &key);
    let (server, responsive) = node();
    let seeds = vec![silent, responsive.clone()];
    client.set_configured_seed_order(seeds.iter().map(STPAddress::connection_key));
    if joint {
        client.set_joint_dial_policy(Some(Default::default())).unwrap();
    }
    let mut base = client.attach(Consumer::Base);
    let mut remote = server.attach(Consumer::Base);
    let manager = PeerManager::new(local.clone(), seeds, 0);
    let mut sender = PeerManager::new(responsive.clone(), Vec::new(), 0);
    let start = Instant::now();
    let mut first = NetworkThreadPush::default();
    manager.reconnect_seeds(&[], &mut first.initiate_connections);
    assert_eq!(first.initiate_connections.len(), 2);
    assert!(base.service(first).unwrap().current_connections.is_empty());
    let mut packet = [0; 2048];
    let size = sink
        .recv(&mut packet)
        .expect("first seed must receive a handshake");
    assert!(packet[..size].starts_with(&CRYPTO_MAGIC.to_le_bytes()[..6]));

    let mut client_live = Vec::new();
    let mut server_live: Vec<(STPAddress, [u8; 64])> = Vec::new();
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "second seed HELLO missing"
        );
        let mut push = NetworkThreadPush::default();
        manager.reconnect_seeds(&client_live, &mut push.initiate_connections);
        push.wanted_connections = client_live;
        let result = base.service(push).unwrap();
        client_live = result.current_connections;
        assert!(client_live.len() <= 1);
        if let Some((peer, bytes)) = result.received_unreliable_messages.into_iter().next() {
            assert_eq!(peer, responsive.connection_key());
            assert_eq!(client_live.len(), 1);
            assert_eq!(client_live[0].0.connection_key(), peer);
            assert_eq!(bytes.first(), Some(&PACKET_TYPE_HELLO));
            let mut protocol = PeerProtocol::default();
            let (version, _) = protocol.receive_hello(&bytes[1..]).expect("complete HELLO");
            assert_eq!(version, PROTOCOL_VERSION);
            if joint {
                let counts = client.connectivity();
                assert_eq!(counts.pending_seeds, 1);
                assert_eq!(counts.queued, 0);
                assert_eq!(counts.visible_seeds, 1);
            }
            return;
        }
        let mut reply = NetworkThreadPush::default();
        sender.queue_hellos(
            server_live.iter().map(|(a, h)| (a.connection_key(), *h)),
            &mut reply.send_unreliable,
        );
        reply.wanted_connections = server_live;
        server_live = remote.service(reply).unwrap().current_connections;
        assert!(
            server_live
                .iter()
                .all(|(a, _)| a.connection_key() == local.connection_key())
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Actual loopback UDP Noise hellos, with one ordinary and one finalizer held.
/// Seven scaled places = one ordinary + one finalizer + four seed + one trial.
/// This tests the four-seed bottleneck without claiming the default 32-place
/// distribution or realistic internet timing has been validated.
#[test]
#[ignore = "real loopback STP timeouts, up to 110 seconds"]
fn four_protected_places_rotate_fifth_silent_seed_on_wire() {
    use std::collections::HashMap;
    use tenderlink::transport::{capacity_plan::CapacityPolicy, PeerTier};
    let (client, local) = with_limits(TransportLimits {
        max_pending_connects: 7,
        max_outbound_connections: 7,
        ..Default::default()
    });
    let (_ordinary_node, ordinary) = node();
    let (_finalizer_node, finalizer) = node();
    let mut base = client.attach(Consumer::Base);
    base.set_finalizers(
        &[],
        HashMap::from([(finalizer.connection_key(), PeerTier::CurrentRoster)]),
    );
    let mut sinks = Vec::new();
    let mut seeds = Vec::new();
    for _ in 0..5 {
        let sink = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
        sink.set_nonblocking(true).unwrap();
        let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        seeds.push(STPAddress::from(
            Ipv6Addr::LOCALHOST,
            sink.local_addr().unwrap().port(),
            &key,
        ));
        sinks.push(sink);
    }
    client.set_configured_seed_order(seeds.iter().map(STPAddress::connection_key));
    let policy = CapacityPolicy {
        ordinary_basis_points: 1_000,
        finalizer_basis_points: 1_000,
        ..Default::default()
    };
    let plan = policy.resolve(7, 7, seeds.len()).unwrap();
    assert_eq!(
        (
            plan.outbound.ordinary,
            plan.outbound.finalizers,
            plan.outbound.seeds,
            plan.outbound.flexible
        ),
        (1, 1, 4, 1)
    );
    client.set_joint_dial_policy(Some(policy)).unwrap();
    let mut live = base
        .service(NetworkThreadPush {
            initiate_connections: vec![ordinary.clone(), finalizer.clone()],
            ..Default::default()
        })
        .unwrap()
        .current_connections;
    let setup = Instant::now();
    while live.len() != 2 {
        assert!(
            setup.elapsed() < Duration::from_secs(10),
            "held class sessions failed to authenticate"
        );
        live = base
            .service(NetworkThreadPush {
                wanted_connections: live,
                ..Default::default()
            })
            .unwrap()
            .current_connections;
        std::thread::sleep(Duration::from_millis(10));
    }
    let manager = PeerManager::new(local, seeds, 0);
    let start = Instant::now();
    let mut fresh: Vec<Vec<Duration>> = vec![vec![]; 5];
    let mut previous: Vec<Option<Vec<u8>>> = vec![None; 5];
    let mut repeated = 0;
    let mut observed_four = false;
    let mut packet = [0; 2048];
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(110),
            "two fresh batches missing: {fresh:?}"
        );
        let mut push = NetworkThreadPush {
            wanted_connections: live,
            ..Default::default()
        };
        manager.reconnect_seeds(&push.wanted_connections, &mut push.initiate_connections);
        live = base.service(push).unwrap().current_connections;
        assert_eq!(
            live.len(),
            2,
            "held ordinary/finalizer sessions were displaced"
        );
        assert!(live
            .iter()
            .all(|(a, _)| a.connection_key() == ordinary.connection_key()
                || a.connection_key() == finalizer.connection_key()));
        let counts = client.connectivity();
        assert!(
            counts.pending_seeds <= 4,
            "fifth seed bypassed protected capacity: {counts:?}"
        );
        observed_four |= counts.pending_seeds == 4;
        for (index, sink) in sinks.iter().enumerate() {
            loop {
                let size = match sink.recv(&mut packet) {
                    Ok(size) => size,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("loopback receive: {error}"),
                };
                let hello = &packet[..size];
                assert!(
                    hello.starts_with(&CRYPTO_MAGIC.to_le_bytes()[..6]),
                    "unexpected wire packet"
                );
                if previous[index].as_deref() == Some(hello) {
                    repeated += 1;
                    continue;
                }
                let at = start.elapsed();
                let before = fresh[index].last().copied().unwrap_or_default();
                assert!(
                    at - before <= Duration::from_secs(90),
                    "fresh wire deadline seed {index}: {fresh:?}"
                );
                fresh[index].push(at);
                previous[index] = Some(hello.to_vec());
                eprintln!(
                    "loopback seed {index} fresh hello at {:.3}s",
                    at.as_secs_f64()
                );
            }
        }
        if fresh.iter().all(|batch| batch.len() >= 2) {
            assert!(
                observed_four,
                "never exercised four simultaneous seed places"
            );
            assert!(
                repeated > 0,
                "never distinguished retransmission from fresh hello"
            );
            eprintln!("loopback four-place batches {fresh:?}; repeated={repeated}");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
