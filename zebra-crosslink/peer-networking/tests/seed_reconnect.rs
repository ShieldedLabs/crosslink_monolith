//! Observe the packets a silent seed actually receives through the production STP pump.
use std::net::{Ipv6Addr, UdpSocket};
use std::time::{Duration, Instant};

use peer_networking::{PeerManager, CRYPTO_MAGIC};
use tenderlink::stp::{new_keypair_from_connect_magic1, STPAddress};
use tenderlink::transport::{Consumer, NetworkThreadPush, SharedTransport, TransportLimits};

fn node() -> (SharedTransport, STPAddress) {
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
        TransportLimits::default(),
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
    #[cfg(feature = "seed-trace")]
    let mut trace = network_trace::WireTrace::disconnected();
    let mut last_start = disconnected;
    let mut first_hello = None;
    let mut packet = [0; 2048];
    loop {
        let mut push = NetworkThreadPush::default();
        manager.reconnect_seeds(&live, &mut push.initiate_connections);
        #[cfg(feature = "seed-trace")]
        if !push.initiate_connections.is_empty() {
            trace.requested(disconnected.elapsed());
        }
        live = base.service(push).unwrap().current_connections;
        assert!(live.is_empty());
        let received = receiver.recv(&mut packet);
        let now = Instant::now();
        #[cfg(feature = "seed-trace")]
        let at = now - disconnected;
        if now - last_start > Duration::from_secs(90) {
            // Preserve the silent tail even if no further hello ever arrives.
            #[cfg(feature = "seed-trace")]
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
                continue
            }
            Err(e) => panic!("seed receive failed: {e}"),
        };
        let hello = &packet[..size];
        // STP 7 resends the saved Noise client hello verbatim for the same attempt.
        if !hello.starts_with(&CRYPTO_MAGIC.to_le_bytes()[..6]) {
            continue;
        }
        let repeated = first_hello.as_deref() == Some(hello);
        #[cfg(feature = "seed-trace")]
        trace.hello(at, repeated);
        if repeated {
            continue;
        }
        if first_hello.is_some() {
            #[cfg(feature = "seed-trace")]
            trace.finish(at).expect("write wire trace");
            break;
        }
        first_hello = Some(hello.to_vec());
        last_start = now;
    }
}

/// The expected rows come from the call arguments and returned sessions, independently
/// of the recorder. No synthetic transport events or per-process environment changes.
#[cfg(feature = "seed-trace")]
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
