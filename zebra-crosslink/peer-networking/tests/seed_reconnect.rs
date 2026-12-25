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
    for mode in [CaptureMode::On, CaptureMode::Off, CaptureMode::OpenFailure] {
        seed_selection_and_shared_transport(mode);
    }
}

#[derive(Clone, Copy)]
enum CaptureMode {
    On,
    Off,
    OpenFailure,
}

fn seed_selection_and_shared_transport(mode: CaptureMode) {
    let (a, local) = node();
    let (_b, seed) = node();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node.trace");
    let capture = match mode {
        CaptureMode::On => {
            let capture = network_trace::Capture::open(&path, &seed).unwrap();
            assert!(network_trace::Capture::open(&path, &seed).is_err());
            Some(capture)
        }
        CaptureMode::Off => None,
        CaptureMode::OpenFailure => {
            assert!(network_trace::Capture::open(dir.path(), &seed).is_err());
            None
        }
    };
    let mut manager = PeerManager::new(local, vec![seed.clone()], 0);
    if let Some(capture) = &capture {
        a.set_seed_trace(capture.observer());
        manager.set_seed_trace(capture.observer());
    }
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
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].0, seed);

    // A pre-existing dial must not be attributed to reconnect_seeds.
    let mut prefilled = vec![seed.clone()];
    manager.reconnect_seeds(&live, &mut prefilled);
    assert_eq!(prefilled.len(), 1);
    manager.forget(&mut live, &seed);
    assert!(live.is_empty());
    assert!(
        base.service(NetworkThreadPush::default())
            .unwrap()
            .current_connections
            .is_empty()
    );
    // Backoff suppresses this request before it can reach the queue.
    let skipped = bft.stats().redials_skipped;
    bft.service(NetworkThreadPush {
        initiate_connections: vec![seed],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(bft.stats().redials_skipped, skipped + 1);
    drop(capture);
    if !matches!(mode, CaptureMode::On) {
        assert!(!path.exists());
        return;
    }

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

/// Match the configured seed's trace to a first hello at its own socket.
#[test]
#[ignore = "needs IPv6 loopback"]
fn traced_seed_matches_its_own_first_wire_hello() {
    let (client, local) = node();
    let silent_seed = || {
        let sink = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
        sink.connect((local.ip, local.port)).unwrap();
        sink.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let address =
            STPAddress::from(Ipv6Addr::LOCALHOST, sink.local_addr().unwrap().port(), &key);
        (sink, address)
    };
    let (other_sink, other) = silent_seed();
    let (traced_sink, traced) = silent_seed();
    let mut manager = PeerManager::new(local.clone(), vec![other.clone(), traced.clone()], 0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected-seed.trace");
    let capture = network_trace::Capture::open(&path, &traced).unwrap();
    manager.set_seed_trace(capture.observer());
    client.set_seed_trace(capture.observer());
    let mut base = client.attach(Consumer::Base);
    let mut bft = client.attach(Consumer::Bft);

    // Send a control dial through a different consumer. Its real hello must
    // reach the other socket and none of its events may enter this capture.
    let mut packet = [0; 2048];
    let magic = CRYPTO_MAGIC.to_le_bytes();
    bft.service(NetworkThreadPush {
        initiate_connections: vec![other.clone()],
        ..Default::default()
    })
    .unwrap();
    let size = other_sink
        .recv(&mut packet)
        .expect("other seed's first hello");
    assert!(packet[..size].starts_with(&magic[..6]));
    traced_sink.set_nonblocking(true).unwrap();
    assert_eq!(
        traced_sink.recv(&mut packet).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the other seed's request must not reach the traced socket"
    );
    traced_sink.set_nonblocking(false).unwrap();

    let mut push = NetworkThreadPush::default();
    manager.reconnect_seeds(&[], &mut push.initiate_connections);
    assert_eq!(push.initiate_connections, [other, traced]);
    // Submit only the second offer, so the wire observation has one possible
    // cause in this window. There is no earlier attempt to the traced socket.
    push.initiate_connections.remove(0);
    base.service(push).unwrap();
    let size = traced_sink
        .recv(&mut packet)
        .expect("traced seed's first hello");
    assert!(packet[..size].starts_with(&magic[..6]));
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
            "End"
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
        client
            .set_joint_dial_policy(Some(Default::default()))
            .unwrap();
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
    exercise_four_places(7, 7, 1, 1, 1000, 1000);
}

/// Default outbound limits with 11 ordinary and 16 finalizer-eligible
/// addresses. Loopback is exempt from public group limits.
#[test]
#[ignore = "27 real held sessions, real silent handshake timeouts"]
fn default_32_places_hold_class_floors_and_rotate_fifth_seed_on_wire() {
    exercise_four_places(32, 256, 11, 16, 2500, 5000);
}

fn exercise_four_places(
    outbound: usize,
    pending: usize,
    ordinary_count: usize,
    finalizer_count: usize,
    ordinary_basis_points: usize,
    finalizer_basis_points: usize,
) {
    let held_count = ordinary_count + finalizer_count;
    use std::collections::{HashMap, HashSet};
    use tenderlink::transport::PeerTier;
    let (client, local) = with_limits(TransportLimits {
        max_pending_connects: pending,
        max_outbound_connections: outbound,
        ..Default::default()
    });
    // Separate small-buffer endpoints hold distinct transport sessions.
    let mut remotes = Vec::new();
    let mut held = Vec::new();
    for _ in 0..held_count {
        let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let port = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        held.push(STPAddress::from(Ipv6Addr::LOCALHOST, port, &key));
        remotes.push(SharedTransport::with_bind_ip(
            vec![key],
            port,
            None,
            (1_000_000, 64 * 1024, 1 << 20),
            TransportLimits {
                max_inbound_connections: 2,
                max_outbound_connections: 1,
                max_pending_connects: 1,
                ..Default::default()
            },
            Ipv6Addr::LOCALHOST.into(),
        ));
    }
    let ordinary: HashSet<_> = held[..ordinary_count]
        .iter()
        .map(STPAddress::connection_key)
        .collect();
    let finalizers: HashSet<_> = held[ordinary_count..]
        .iter()
        .map(STPAddress::connection_key)
        .collect();
    let expected: HashSet<_> = held.iter().map(STPAddress::connection_key).collect();
    assert_eq!(
        (ordinary.len(), finalizers.len(), expected.len()),
        (ordinary_count, finalizer_count, held_count)
    );
    let mut base = client.attach(Consumer::Base);
    base.set_finalizers(
        &[],
        held[ordinary_count..]
            .iter()
            .map(|a| (a.connection_key(), PeerTier::CurrentRoster))
            .collect::<HashMap<_, _>>(),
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
    let policy = tenderlink::transport::capacity_plan::CapacityPolicy {
        ordinary_basis_points,
        finalizer_basis_points,
        ..Default::default()
    };
    let plan = policy.resolve(outbound, pending, 5).unwrap();
    assert_eq!(
        (
            plan.outbound.ordinary,
            plan.outbound.finalizers,
            plan.outbound.seeds,
            plan.outbound.flexible,
            plan.outbound.replacement_trials
        ),
        if outbound == 32 {
            (8, 16, 4, 4, 1)
        } else {
            (1, 1, 4, 1, 1)
        }
    );
    client.set_joint_dial_policy(Some(policy)).unwrap();
    let mut live = base
        .service(NetworkThreadPush {
            initiate_connections: held,
            ..Default::default()
        })
        .unwrap()
        .current_connections;
    let setup = Instant::now();
    loop {
        let observed: HashSet<_> = live.iter().map(|(a, _)| a.connection_key()).collect();
        if observed == expected {
            break;
        }
        assert!(
            setup.elapsed() < Duration::from_secs(15),
            "{held_count} held handshakes missing: got {}",
            observed.len()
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
    let established: HashSet<_> = live.iter().map(|(a, h)| (a.connection_key(), *h)).collect();
    let manager = PeerManager::new(local, seeds, 0);
    let start = Instant::now();
    let mut fresh: Vec<Vec<Duration>> = vec![vec![]; 5];
    // All-prior comparison excludes delayed retransmissions of an older attempt.
    let mut seen: Vec<HashSet<Vec<u8>>> = (0..5).map(|_| HashSet::new()).collect();
    let mut repeated = 0;
    let mut observed_four = false;
    let mut packet = [0; 2048];
    loop {
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(110),
            "two fresh batches missing: {fresh:?}"
        );
        for (i, times) in fresh.iter().enumerate() {
            assert!(
                elapsed - times.last().copied().unwrap_or_default() <= Duration::from_secs(90),
                "fresh silent tail seed={i}: {fresh:?}"
            );
        }
        let mut push = NetworkThreadPush {
            wanted_connections: live,
            ..Default::default()
        };
        manager.reconnect_seeds(&push.wanted_connections, &mut push.initiate_connections);
        live = base.service(push).unwrap().current_connections;
        let actual: HashSet<_> = live.iter().map(|(a, _)| a.connection_key()).collect();
        assert_eq!(
            live.iter()
                .map(|(a, h)| (a.connection_key(), *h))
                .collect::<HashSet<_>>(),
            established,
            "held handshake replaced"
        );
        assert_eq!(actual, expected, "held ordinary/finalizer keys changed");
        assert_eq!(actual.intersection(&ordinary).count(), ordinary_count);
        assert_eq!(actual.intersection(&finalizers).count(), finalizer_count);
        let counts = client.connectivity();
        assert_eq!(counts.outbound_occupied, held_count);
        assert!(
            counts.pending_seeds <= 4,
            "seed capacity bypass: {counts:?}"
        );
        assert!(
            counts.outbound_occupied + counts.pending < outbound,
            "trial place borrowed: {counts:?}"
        );
        observed_four |= counts.pending_seeds == 4;
        for (index, sink) in sinks.iter().enumerate() {
            loop {
                let size = match sink.recv(&mut packet) {
                    Ok(s) => s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => panic!("loopback receive: {e}"),
                };
                let hello = &packet[..size];
                assert!(hello.starts_with(&CRYPTO_MAGIC.to_le_bytes()[..6]));
                if !seen[index].insert(hello.to_vec()) {
                    repeated += 1;
                    continue;
                }
                let at = start.elapsed();
                let before = fresh[index].last().copied().unwrap_or_default();
                assert!(
                    at - before <= Duration::from_secs(90),
                    "fresh deadline seed={index}: {fresh:?}"
                );
                fresh[index].push(at);
                eprintln!(
                    "{outbound} seed={index} distinct-all-prior hello={:.3}s",
                    at.as_secs_f64()
                );
            }
        }
        if fresh.iter().all(|times| times.len() >= 2) {
            assert!(observed_four && repeated > 0);
            eprintln!(
                "{outbound} ordinary={ordinary_count} finalizer-address-eligible={finalizer_count} fresh={fresh:?} repeats={repeated}"
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Task-owned WAN blackholes. Remote recorder/checker is an independent required
/// observation: passing this client alone establishes no remote packet receipt.
#[test]
#[ignore = "explicit owned WAN manifests and independently collected blackhole traces"]
fn wan_blackhole_seed_retries_with_live_default_class_floors() {
    fn encode_hex(bytes: impl AsRef<[u8]>) -> String {
        bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }
    fn decode_hex(text: &str) -> Result<Vec<u8>, std::num::ParseIntError> {
        assert!(text.is_ascii() && text.len() % 2 == 0);
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
            .collect()
    }
    use std::{
        collections::{HashMap, HashSet},
        io::Write,
        net::{IpAddr, SocketAddr},
    };
    use tenderlink::{
        engine::{self, PublicKey, Sig},
        transport::{PeerTier, address_group},
    };
    let mode = std::env::var("WAN_BLACKHOLE_MODE")
        .expect("generate, run or packet_control must be explicit");
    let manifest_path =
        std::env::var("WAN_BLACKHOLE_MANIFEST").expect("public seed manifest path required");
    if mode == "generate" {
        let endpoints =
            std::env::var("WAN_BLACKHOLE_ENDPOINTS").expect("owned IP:UDP-port endpoints required");
        let mut seeds = Vec::new();
        let mut groups = HashSet::new();
        for endpoint in endpoints.split(',') {
            let endpoint: SocketAddr = endpoint.parse().unwrap();
            let ip = match endpoint.ip() {
                IpAddr::V4(ip) => ip.to_ipv6_mapped(),
                IpAddr::V6(ip) => ip,
            };
            groups.insert(
                address_group(ip).expect("blackhole endpoint must have public address group"),
            );
            let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
            let address = STPAddress::from(ip, endpoint.port(), &key);
            seeds.push(serde_json::json!({"ip":ip.to_string(),"port":endpoint.port(),"key":encode_hex(address.key)}));
        }
        assert!(
            (5..=6).contains(&seeds.len()) && groups.len() >= 3,
            "need5/6 distinct owned endpoints in >=3 public groups"
        );
        let id_key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let run_id = encode_hex(STPAddress::from(Ipv6Addr::LOCALHOST, 0, &id_key).key);
        let value = serde_json::json!({"schema":1,"run_id":run_id,"magic_prefix":encode_hex(&CRYPTO_MAGIC.to_le_bytes()[..6]),"seeds":seeds});
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&manifest_path)
            .unwrap();
        writeln!(file, "{value}").unwrap();
        println!("WAN_BLACKHOLE_MANIFEST {}", value);
        return;
    }
    assert!(matches!(mode.as_str(), "run" | "packet_control"));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(manifest["schema"], 1);
    let run_id = manifest["run_id"].as_str().unwrap();
    assert!(run_id.bytes().all(|b| b.is_ascii_hexdigit()));
    let count: usize = std::env::var("WAN_BLACKHOLE_SEEDS")
        .unwrap_or_else(|_| "5".into())
        .parse()
        .unwrap();
    assert!((3..=6).contains(&count));
    let best_effort =
        std::env::var("WAN_BLACKHOLE_BEST_EFFORT").unwrap_or_else(|_| "false".into()) == "true";
    assert!(
        count <= 4 || best_effort,
        "strict90 rejects >4seed demand; explicitly choose best-effort"
    );
    let seeds: Vec<_> = manifest["seeds"]
        .as_array()
        .unwrap()
        .iter()
        .take(count)
        .map(|s| {
            let key = decode_hex(s["key"].as_str().unwrap()).unwrap();
            assert_eq!(key.len(), 32);
            STPAddress {
                ip: s["ip"].as_str().unwrap().parse().unwrap(),
                port: s["port"].as_u64().unwrap().try_into().unwrap(),
                magic1: CRYPTO_MAGIC,
                key,
            }
        })
        .collect();
    assert_eq!(seeds.len(), count);
    assert_eq!(
        seeds
            .iter()
            .map(|a| (a.ip, a.port))
            .collect::<HashSet<_>>()
            .len(),
        count,
        "one seed per distinct UDP endpoint"
    );
    assert_eq!(
        seeds
            .iter()
            .map(|a| a.key.clone())
            .collect::<HashSet<_>>()
            .len(),
        count,
        "one seed per full identity"
    );
    assert_eq!(
        manifest["magic_prefix"].as_str(),
        Some(encode_hex(&CRYPTO_MAGIC.to_le_bytes()[..6]).as_str())
    );
    assert_eq!(
        seeds
            .iter()
            .map(STPAddress::connection_key)
            .collect::<HashSet<_>>()
            .len(),
        count
    );
    assert!(
        seeds
            .iter()
            .map(|a| address_group(a.ip).unwrap())
            .collect::<HashSet<_>>()
            .len()
            >= 3
    );
    if mode == "packet_control" {
        // Explicit negative control: no useful links or held class floors. Idle
        // flexible capacity may admit all seeds; this is only a packet-path test.
        let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let public_ip: IpAddr = std::env::var("WAN_PUBLIC_IP").unwrap().parse().unwrap();
        let public_ip = match public_ip {
            IpAddr::V4(ip) => ip.to_ipv6_mapped(),
            IpAddr::V6(ip) => ip,
        };
        let port: u16 = std::env::var("WAN_BLACKHOLE_CLIENT_PORT")
            .unwrap_or_else(|_| "44000".into())
            .parse()
            .unwrap();
        let local = STPAddress::from(public_ip, port, &key);
        let client = SharedTransport::with_limits(
            vec![key],
            port,
            None,
            (1_000_000, 128 * 1024, 2 << 20),
            TransportLimits {
                max_pending_connects: 256,
                max_outbound_connections: 32,
                ..Default::default()
            },
        );
        client.set_configured_seed_order(seeds.iter().map(STPAddress::connection_key));
        client
            .set_joint_dial_policy(Some(Default::default()))
            .unwrap();
        let mut base = client.attach(Consumer::Base);
        let manager = PeerManager::new(local, seeds.clone(), 0);
        let marker = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).unwrap();
        let seconds: u64 = std::env::var("WAN_BLACKHOLE_SECONDS")
            .unwrap_or_else(|_| "125".into())
            .parse()
            .unwrap();
        assert!((65..=300).contains(&seconds));
        let path = std::env::var("WAN_BLACKHOLE_CLIENT_TRACE").unwrap();
        let mut trace = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        for (id, seed) in seeds.iter().enumerate() {
            marker
                .send_to(
                    format!("BLACKHOLE_START {run_id} {id}").as_bytes(),
                    SocketAddr::new(IpAddr::V6(seed.ip), seed.port),
                )
                .unwrap();
        }
        writeln!(trace,"{}",serde_json::json!({"event":"start","run_id":run_id,"seed_count":count,
            "best_effort":best_effort,"control_only":true,"held":0,"ordinary":0,"finalizer_address_eligible":0,
            "outbound":32,"pending_limit":256,"seed_cap":4})).unwrap();
        let start = Instant::now();
        let mut last = start;
        let mut max_gap = Duration::ZERO;
        let mut samples = 0;
        let mut last_sample = 0;
        loop {
            let now = Instant::now();
            max_gap = max_gap.max(now - last);
            last = now;
            let mut push = NetworkThreadPush::default();
            manager.reconnect_seeds(&[], &mut push.initiate_connections);
            assert!(
                base.service(push).unwrap().current_connections.is_empty(),
                "blackhole unexpectedly authenticated"
            );
            let counts = client.connectivity();
            assert_eq!(counts.outbound_occupied, 0);
            assert!(counts.pending_seeds <= count);
            samples += 1;
            let elapsed = start.elapsed();
            if elapsed.as_secs() > last_sample {
                last_sample = elapsed.as_secs();
                writeln!(
                    trace,
                    "{}",
                    serde_json::json!({"event":"sample","elapsed_ns":elapsed.as_nanos(),"held":0,
                    "fresh_proofs":0,"pending_seeds":counts.pending_seeds})
                )
                .unwrap();
            }
            if elapsed >= Duration::from_secs(seconds) {
                for (id, seed) in seeds.iter().enumerate() {
                    marker
                        .send_to(
                            format!("BLACKHOLE_END {run_id} {id}").as_bytes(),
                            SocketAddr::new(IpAddr::V6(seed.ip), seed.port),
                        )
                        .unwrap();
                }
                writeln!(trace,"{}",serde_json::json!({"event":"end","run_id":run_id,"control_only":true,
                    "samples":samples,"elapsed_ns":elapsed.as_nanos(),"max_service_gap_ns":max_gap.as_nanos()})).unwrap();
                trace.sync_all().unwrap();
                println!(
                    "WAN_BLACKHOLE_PACKET_CONTROL_DONE no held floors or useful links; remote checker required"
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[derive(Clone)]
    struct Remote {
        address: STPAddress,
        hot: Vec<u8>,
        finalizer: bool,
    }
    let peers_file =
        std::env::var("WAN_PEERS_FILE").expect("owned live challenge endpoint manifest required");
    let mut remotes = Vec::new();
    for line in std::fs::read_to_string(peers_file)
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("WAN_PEER "))
    {
        let fields: Vec<_> = line
            .trim_start_matches("WAN_PEER ")
            .trim()
            .split(',')
            .collect();
        assert_eq!(fields.len(), 5);
        if !matches!(fields[4], "ordinary" | "finalizer") {
            continue;
        }
        let finalizer = fields[4] == "finalizer";
        let wanted = if finalizer { 16 } else { 11 };
        if remotes
            .iter()
            .filter(|r: &&Remote| r.finalizer == finalizer)
            .count()
            >= wanted
        {
            continue;
        }
        let ip: IpAddr = fields[0].parse().unwrap();
        let ip = match ip {
            IpAddr::V4(ip) => ip.to_ipv6_mapped(),
            IpAddr::V6(ip) => ip,
        };
        assert!(address_group(ip).is_some());
        let key = decode_hex(fields[2]).unwrap();
        assert_eq!(key.len(), 32);
        let hot = decode_hex(fields[3]).unwrap();
        assert!(PublicKey::from_bytes(&hot).is_some());
        remotes.push(Remote {
            address: STPAddress {
                ip,
                port: fields[1].parse().unwrap(),
                magic1: CRYPTO_MAGIC,
                key,
            },
            hot,
            finalizer,
        });
    }
    assert_eq!(
        remotes.iter().filter(|r| !r.finalizer).count(),
        11,
        "need11 ordinary endpoints"
    );
    assert_eq!(
        remotes.iter().filter(|r| r.finalizer).count(),
        16,
        "need16 finalizer-address-eligible endpoints"
    );
    let mut ordinary_groups = HashMap::new();
    for r in remotes.iter().filter(|r| !r.finalizer) {
        *ordinary_groups
            .entry(address_group(r.address.ip).unwrap())
            .or_insert(0) += 1;
    }
    assert!(
        ordinary_groups.values().all(|n| *n <= 4),
        "ordinary public group share needs <=4 per /16 or /32"
    );
    let expected: HashSet<_> = remotes.iter().map(|r| r.address.connection_key()).collect();
    assert_eq!(expected.len(), 27);
    assert_eq!(
        remotes
            .iter()
            .map(|r| r.address.key.clone())
            .collect::<HashSet<_>>()
            .len(),
        27,
        "live STP full keys must be unique"
    );
    assert_eq!(
        remotes
            .iter()
            .map(|r| r.hot.clone())
            .collect::<HashSet<_>>()
            .len(),
        27,
        "live hot keys must be unique"
    );
    let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
    let public_ip: IpAddr = std::env::var("WAN_PUBLIC_IP")
        .expect("client owned public IP required")
        .parse()
        .unwrap();
    let public_ip = match public_ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        IpAddr::V6(ip) => ip,
    };
    let port: u16 = std::env::var("WAN_BLACKHOLE_CLIENT_PORT")
        .unwrap_or_else(|_| "44000".into())
        .parse()
        .unwrap();
    assert!(port >= 1024);
    let local = STPAddress::from(public_ip, port, &key);
    let client = SharedTransport::with_limits(
        vec![key],
        port,
        None,
        (1_000_000, 128 * 1024, 2 << 20),
        TransportLimits {
            max_pending_connects: 256,
            max_outbound_connections: 32,
            ..Default::default()
        },
    );
    client.set_configured_seed_order(seeds.iter().map(STPAddress::connection_key));
    client
        .set_joint_dial_policy(Some(Default::default()))
        .unwrap();
    let mut base = client.attach(Consumer::Base);
    let mut bft = client.attach(Consumer::Bft);
    bft.set_finalizers(
        &[],
        remotes
            .iter()
            .filter(|r| r.finalizer)
            .map(|r| (r.address.connection_key(), PeerTier::CurrentRoster))
            .collect(),
    );
    let manager = PeerManager::new(local, seeds.clone(), 0);
    let duration: u64 = std::env::var("WAN_BLACKHOLE_SECONDS")
        .unwrap_or_else(|_| "125".into())
        .parse()
        .unwrap();
    assert!((65..=300).contains(&duration));
    let trace_path = std::env::var("WAN_BLACKHOLE_CLIENT_TRACE")
        .expect("fresh client JSONL artifact path required");
    let mut trace = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(trace_path)
        .unwrap();
    let mut live = Vec::new();
    let mut live_base = Vec::new();
    let mut proofs = HashMap::new();
    let mut nonces = HashMap::new();
    let mut nonce = 0u64;
    let started = Instant::now();
    let mut phase = None;
    let mut established = HashSet::new();
    let mut last_challenge = Instant::now() - Duration::from_secs(1);
    let mut observed_reserved = false;
    let mut samples = 0;
    let mut last_sample = 0;
    let mut max_service_gap = Duration::ZERO;
    let mut last_service = Instant::now();
    let marker = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).unwrap();
    loop {
        let mut push = NetworkThreadPush {
            wanted_connections: live,
            ..Default::default()
        };
        if started.elapsed() < Duration::from_secs(30) {
            push.initiate_connections
                .extend(remotes.iter().map(|r| r.address.clone()));
        }
        if last_challenge.elapsed() >= Duration::from_secs(1) {
            nonce += 1;
            for r in &remotes {
                let mut request = vec![0xFA, 1];
                request.extend_from_slice(&nonce.to_le_bytes());
                request.extend_from_slice(&1u16.to_le_bytes());
                nonces.insert(r.address.connection_key(), nonce);
                push.send_unreliable
                    .push((r.address.connection_key(), request));
            }
            last_challenge = Instant::now();
        }
        let now = Instant::now();
        max_service_gap = max_service_gap.max(now - last_service);
        last_service = now;
        let result = bft.service(push).unwrap();
        live = result.current_connections;
        for (address, _) in &live {
            let pinned = remotes
                .iter()
                .find(|r| r.address.connection_key() == address.connection_key())
                .expect("unrequested live endpoint");
            assert_eq!(
                address.key, pinned.address.key,
                "truncated ConnectionKey is not a full STP identity pin"
            );
        }
        for (connection, bytes) in result.received_unreliable_messages {
            let Some(remote) = remotes
                .iter()
                .find(|r| r.address.connection_key() == connection)
            else {
                continue;
            };
            let Some((_, session)) = live.iter().find(|(a, _)| a.connection_key() == connection)
            else {
                continue;
            };
            let Some(expected_nonce) = nonces.get(&connection) else {
                continue;
            };
            if bytes.len() < 74
                || bytes[..2] != [0xFB, 1]
                || bytes[2..10] != expected_nonce.to_le_bytes()
                || bytes[10..74] != *session
            {
                continue;
            }
            let hello = &bytes[74..];
            let Some(public) = PublicKey::from_bytes(&remote.hot) else {
                continue;
            };
            if hello.len() < 34 + remote.hot.len()
                || hello[..2] != [engine::wire::HELLO_TAG, engine::wire::VERSION]
                || hello[34..34 + remote.hot.len()] != remote.hot
            {
                continue;
            }
            let identity: [u8; 32] = hello[2..34].try_into().unwrap();
            if identity != engine::single_key_identity(&public) {
                continue;
            }
            let Some(signature) = Sig::from_tagged(&hello[34 + remote.hot.len()..]) else {
                continue;
            };
            let mut message = blake3::Hasher::new_derive_key("Tenderlink STP hello v2");
            message.update(session);
            message.update(&identity);
            if signature.verify(
                &public,
                engine::context::HELLO,
                message.finalize().as_bytes(),
            ) {
                proofs.insert(connection, (*session, Instant::now()));
            }
        }
        // These are fixture roles authorized by the supplied public manifest,
        // backed by exact-session signed challenges, never a real chain roster.
        let proved: Vec<_> = remotes
            .iter()
            .filter(|r| r.finalizer)
            .filter_map(|r| {
                proofs
                    .get(&r.address.connection_key())
                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(10))
                    .map(|(hash, _)| (r.address.connection_key(), *hash, PeerTier::CurrentRoster))
            })
            .collect();
        bft.set_finalizers(
            &proved,
            remotes
                .iter()
                .filter(|r| r.finalizer)
                .map(|r| (r.address.connection_key(), PeerTier::CurrentRoster))
                .collect(),
        );
        if phase.is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "27 real live challenge sessions missing: live={} proofs={}",
                live.len(),
                proofs.len()
            );
            if live
                .iter()
                .map(|(a, _)| a.connection_key())
                .collect::<HashSet<_>>()
                == expected
                && expected.iter().all(|key| {
                    proofs
                        .get(key)
                        .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(5))
                })
            {
                established = live.iter().map(|(a, h)| (a.connection_key(), *h)).collect();
                for (id, seed) in seeds.iter().enumerate() {
                    marker
                        .send_to(
                            format!("BLACKHOLE_START {run_id} {id}").as_bytes(),
                            SocketAddr::new(IpAddr::V6(seed.ip), seed.port),
                        )
                        .unwrap();
                }
                writeln!(trace,"{}",serde_json::json!({"event":"start","run_id":run_id,"seed_count":count,"best_effort":best_effort,"held":27,"ordinary":11,"finalizer_address_eligible":16,"outbound":32,"pending_limit":256,"seed_cap":4})).unwrap();
                phase = Some(Instant::now());
            }
        } else {
            assert_eq!(
                live.iter()
                    .map(|(a, h)| (a.connection_key(), *h))
                    .collect::<HashSet<_>>(),
                established,
                "held session disappeared or changed handshake"
            );
            assert!(
                expected.iter().all(|key| proofs
                    .get(key)
                    .is_some_and(|(hash, at)| established.contains(&(*key, *hash))
                        && at.elapsed() < Duration::from_secs(10))),
                "held live response freshness lost"
            );
            let mut push = NetworkThreadPush {
                wanted_connections: live_base,
                ..Default::default()
            };
            manager.reconnect_seeds(&push.wanted_connections, &mut push.initiate_connections);
            live_base = base.service(push).unwrap().current_connections;
            let counts = client.connectivity();
            assert_eq!(counts.outbound_occupied, 27);
            assert!(counts.pending_seeds <= 4 && counts.outbound_occupied + counts.pending <= 31);
            observed_reserved |= counts.pending_seeds == count.min(4);
            samples += 1;
            let elapsed = phase.unwrap().elapsed();
            if elapsed.as_secs() > last_sample {
                last_sample = elapsed.as_secs();
                writeln!(trace,"{}",serde_json::json!({"event":"sample","elapsed_ns":elapsed.as_nanos(),"pending_seeds":counts.pending_seeds,"held":27,"fresh_proofs":proofs.len()})).unwrap();
            }
            if elapsed >= Duration::from_secs(duration) {
                for (id, seed) in seeds.iter().enumerate() {
                    marker
                        .send_to(
                            format!("BLACKHOLE_END {run_id} {id}").as_bytes(),
                            SocketAddr::new(IpAddr::V6(seed.ip), seed.port),
                        )
                        .unwrap();
                }
                assert!(observed_reserved && samples > 100);
                writeln!(trace,"{}",serde_json::json!({"event":"end","run_id":run_id,"elapsed_ns":elapsed.as_nanos(),"samples":samples,"observed_reserved":observed_reserved,"max_service_gap_ns":max_service_gap.as_nanos()})).unwrap();
                trace.sync_all().unwrap();
                eprintln!(
                    "WAN_BLACKHOLE_CLIENT_DONE seeds={count} best_effort={best_effort} samples={samples}; remote recorder/checker still required"
                );
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
