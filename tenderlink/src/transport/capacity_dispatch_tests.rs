//! One eligible ordinary target, one occupied outbound place and one
//! independently scheduled control slot. The two pumps use only loopback.

use super::*;
use crate::stp::{
    new_keypair_from_connect_magic1, CONNECT_MAGIC1_PQ3 as MAGIC,
};
use network_trace::testing::TraceProbe;
use shielded_transport_pigeon::pump::DisconnectReason;
use std::io::ErrorKind;
use std::net::{Ipv6Addr, UdpSocket};

#[derive(Debug, PartialEq, Eq)]
enum Owner {
    Live,
    Retiring,
    Released,
}

#[derive(Debug, PartialEq, Eq)]
enum Dial {
    Absent,
    Queued,
    Accepted,
}

fn observe(
    caller: &NetworkThreadHandle,
    donor: ConnectionKey,
    target: &STPAddress,
) -> (Owner, Dial) {
    let owner = if caller.is_connected(donor) {
        Owner::Live
    } else if caller.shared_leases.is_retiring(&donor) {
        Owner::Retiring
    } else {
        Owner::Released
    };
    let key = target.connection_key();
    let dial = if let Some(admission) = caller.accepted_outbound.get(&key) {
        assert_eq!(&admission.address, target);
        assert!(admission.epoch.is_none());
        assert!(!caller.pending_connects.contains(target));
        assert_eq!(caller.connecting.get(&key), Some(&admission.requested_at));
        Dial::Accepted
    } else if caller.pending_connects.contains(target) {
        assert!(caller.connecting.contains_key(&key));
        Dial::Queued
    } else {
        assert!(!caller.connecting.contains_key(&key));
        Dial::Absent
    };
    (owner, dial)
}

fn node(limits: TransportLimits) -> (NetworkThreadHandle, Pump, STPAddress) {
    let key = new_keypair_from_connect_magic1(MAGIC).unwrap();
    let port = tests::free_port();
    let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
    let (handle, mut pump) = NetworkThreadHandle::new_unstarted_on(
        vec![key],
        port,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        limits,
        Some(Ipv6Addr::LOCALHOST.into()),
    );
    pump.run_for(Duration::from_millis(1)); // Consume the startup Listen command.
    (handle, pump, address)
}

fn wait_for_event(
    caller: &mut NetworkThreadHandle,
    caller_pump: &mut Pump,
    donor_pump: &mut Pump,
    wanted: impl Fn(&Event) -> bool,
) -> Event {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        caller_pump.run_for(Duration::from_millis(2));
        donor_pump.run_for(Duration::from_millis(2));
        while let Some(event) = caller.endpoint.try_recv() {
            if wanted(&event) {
                return event;
            }
        }
        assert!(Instant::now() < until, "native event did not arrive");
    }
}

fn no_datagram(socket: &UdpSocket) {
    assert_eq!(
        socket.recv(&mut [0; 2048]).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
}

#[test]
fn capacity_release_grant_and_fresh_dispatch_match_loopback() {
    use Dial::*;
    use Owner::*;

    // Independent bounded reference, one place and one retained dial.
    // Close queues the release, a terminal event frees the place, the next
    // request queues the dial and a fitting control service dispatches it.
    let expected = [
        (Live, Absent),
        (Retiring, Absent),
        (Retiring, Absent),
        (Released, Absent),
        (Released, Queued),
        (Released, Accepted),
    ];

    for dispatch_service in [true, false] {
        let (mut caller, mut caller_pump, caller_address) = node(TransportLimits {
            max_outbound_connections: 2,
            max_pending_connects: 2,
            unwanted_grace: Duration::ZERO,
            rings: RingConfig {
                control: 1,
                ..TransportLimits::default().rings
            },
            ..TransportLimits::default()
        });
        // One usable ordinary place and one reserved replacement trial.
        let policy = capacity_plan::CapacityPolicy {
            ordinary_basis_points: 5_000,
            finalizer_basis_points: 0,
            seed_reservation_cap: 0,
            replacement_trials: 1,
        };
        caller.joint_plan(policy).unwrap();
        caller.joint_policy = Some(policy);
        let (_donor, mut donor_pump, donor_address) = node(TransportLimits::default());
        let donor = donor_address.connection_key();

        let socket = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
        socket
            .connect((caller_address.ip, caller_address.port))
            .unwrap();
        socket.set_nonblocking(true).unwrap();
        let target = STPAddress::from(
            Ipv6Addr::LOCALHOST,
            socket.local_addr().unwrap().port(),
            &new_keypair_from_connect_magic1(MAGIC).unwrap(),
        );
        let probe = TraceProbe::new(&target);
        caller.seed_trace = Some(probe.observer());

        caller.service(NetworkThreadPush {
            initiate_connections: vec![donor_address],
            ..Default::default()
        });
        let established = wait_for_event(
            &mut caller,
            &mut caller_pump,
            &mut donor_pump,
            |event| matches!(event, Event::Connected { peer, .. } if *peer == donor),
        );
        caller.handle_event(established, &mut SessionMessages::new(), Instant::now());
        let mut actual = vec![observe(&caller, donor, &target)];

        // Drop the donor from the wanted list. Repeat service while the pump
        // is paused so acceptance of the close cannot masquerade as release.
        let offer = || NetworkThreadPush {
            initiate_connections: vec![target.clone()],
            ..Default::default()
        };
        caller.service(offer());
        actual.push(observe(&caller, donor, &target));
        assert!(caller.shared_leases.control_was_sent(&donor));
        caller.service(offer());
        actual.push(observe(&caller, donor, &target));
        no_datagram(&socket);

        let terminal = wait_for_event(
            &mut caller,
            &mut caller_pump,
            &mut donor_pump,
            |event| matches!(event, Event::Disconnected { peer, reason: DisconnectReason::Local } if *peer == donor),
        );
        caller.handle_event(terminal, &mut SessionMessages::new(), Instant::now());
        actual.push(observe(&caller, donor, &target));

        // A local disconnect for the already closed donor occupies the only
        // control entry during this service. The request is still eligible.
        assert!(caller.endpoint.try_disconnect(donor));
        caller.service(offer());
        actual.push(observe(&caller, donor, &target));
        assert_eq!(actual, expected[..5]);
        assert_eq!(probe.take_events(), ["Queued"]);
        caller_pump.run_for(Duration::from_millis(2));
        no_datagram(&socket);

        if dispatch_service {
            // No reoffer. An ordinary service must drain the original grant.
            caller.service(NetworkThreadPush::default());
        }
        actual.push(observe(&caller, donor, &target));
        caller_pump.run_for(Duration::from_millis(2));

        if dispatch_service {
            assert_eq!(actual, expected);
            assert_eq!(probe.take_events(), ["HandedOff"]);
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut datagram = [0; 2048];
            let length = socket
                .recv(&mut datagram)
                .expect("fresh dial at target socket");
            // A dial starts by asking for the peer's key. STP marks that request with `MAGIC + 60`.
            assert!(datagram[..length].starts_with(&(MAGIC + 60).to_le_bytes()[..6]));
        } else {
            assert_eq!(actual[5], (Released, Queued));
            assert_ne!(actual, expected, "grant alone cannot satisfy dispatch");
            assert!(probe.take_events().is_empty());
            no_datagram(&socket);
        }
    }
}

/// The released ordinary place leads to a native authenticated session and a reply on it.
/// The payloads are fixed transport test data whose bytes and current peer are checked.
#[test]
fn capacity_release_reaches_authenticated_request_and_reply() {
    let request = vec![0x01, 0x50, 0x31, 0x32, 0x31, 0x00];
    let reply = vec![0x01, 0x50, 0x31, 0x32, 0x31, 0x01];
    for dispatch_service in [false, true] {
        let (mut caller, mut caller_pump, caller_address) = node(TransportLimits {
            max_outbound_connections: 2,
            max_pending_connects: 2,
            unwanted_grace: Duration::ZERO,
            rings: RingConfig {
                control: 1,
                ..TransportLimits::default().rings
            },
            ..TransportLimits::default()
        });
        let policy = capacity_plan::CapacityPolicy {
            ordinary_basis_points: 5_000,
            finalizer_basis_points: 0,
            seed_reservation_cap: 0,
            replacement_trials: 1,
        };
        caller.joint_plan(policy).unwrap();
        caller.joint_policy = Some(policy);
        let (_donor, mut donor_pump, donor_address) = node(TransportLimits::default());
        let donor = donor_address.connection_key();
        let (mut target, mut target_pump, target_address) = node(TransportLimits::default());
        let target_key = target_address.connection_key();
        let caller_key = caller_address.connection_key();
        caller.service(NetworkThreadPush {
            initiate_connections: vec![donor_address],
            ..Default::default()
        });
        let connected = wait_for_event(
            &mut caller,
            &mut caller_pump,
            &mut donor_pump,
            |event| matches!(event, Event::Connected { peer, .. } if *peer == donor),
        );
        caller.handle_event(connected, &mut SessionMessages::new(), Instant::now());
        assert_eq!(
            observe(&caller, donor, &target_address),
            (Owner::Live, Dial::Absent)
        );
        let offer = || NetworkThreadPush {
            initiate_connections: vec![target_address.clone()],
            ..Default::default()
        };
        caller.service(offer());
        caller.service(offer());
        assert_eq!(
            observe(&caller, donor, &target_address),
            (Owner::Retiring, Dial::Absent)
        );
        let terminal = wait_for_event(
            &mut caller,
            &mut caller_pump,
            &mut donor_pump,
            |event| matches!(event, Event::Disconnected { peer, reason: DisconnectReason::Local } if *peer == donor),
        );
        caller.handle_event(terminal, &mut SessionMessages::new(), Instant::now());
        assert_eq!(
            observe(&caller, donor, &target_address),
            (Owner::Released, Dial::Absent)
        );
        assert!(caller.endpoint.try_disconnect(donor));
        caller.service(offer());
        assert_eq!(
            observe(&caller, donor, &target_address),
            (Owner::Released, Dial::Queued)
        );
        caller_pump.run_for(Duration::from_millis(2));
        if !dispatch_service {
            // Native pump progress alone cannot dispatch a grant still in the caller queue.
            for _ in 0..16 {
                caller_pump.run_for(Duration::from_millis(2));
                target_pump.run_for(Duration::from_millis(2));
            }
            assert_eq!(
                observe(&caller, donor, &target_address),
                (Owner::Released, Dial::Queued)
            );
            assert!(target.endpoint.try_recv().is_none());
            assert!(!caller.is_connected(target_key));
            assert!(!target.is_connected(caller_key));
            continue;
        }
        caller.service(NetworkThreadPush::default());
        assert_eq!(
            observe(&caller, donor, &target_address),
            (Owner::Released, Dial::Accepted)
        );
        let until = Instant::now() + Duration::from_secs(5);
        while !caller.is_connected(target_key) || !target.is_connected(caller_key) {
            caller_pump.run_for(Duration::from_millis(2));
            target_pump.run_for(Duration::from_millis(2));
            while let Some(event) = caller.endpoint.try_recv() {
                caller.handle_event(event, &mut SessionMessages::new(), Instant::now());
            }
            while let Some(event) = target.endpoint.try_recv() {
                target.handle_event(event, &mut SessionMessages::new(), Instant::now());
            }
            assert!(
                Instant::now() < until,
                "target did not establish a native session"
            );
        }
        let caller_session = caller.peers[&target_key].handshake_hash;
        let target_session = target.peers[&caller_key].handshake_hash;
        assert_eq!(caller_session, target_session);
        assert_eq!(
            caller.accepted_outbound[&target_key].epoch,
            Some(caller_session)
        );
        assert_eq!(caller.peers[&target_key].address, target_address);
        assert_eq!(target.peers[&caller_key].address.key, caller_address.key);
        let caller_wanted = vec![(target_address, caller_session)];
        let target_wanted = vec![(target.peers[&caller_key].address.clone(), target_session)];
        caller.service(NetworkThreadPush {
            wanted_connections: caller_wanted.clone(),
            send_unreliable: vec![(target_key, request.clone())],
            ..Default::default()
        });
        let mut replied = false;
        let mut completed = false;
        let until = Instant::now() + Duration::from_secs(5);
        while !completed {
            caller_pump.run_for(Duration::from_millis(2));
            target_pump.run_for(Duration::from_millis(2));
            let received = target.service(NetworkThreadPush {
                wanted_connections: target_wanted.clone(),
                ..Default::default()
            });
            for message in received.received_unreliable_messages {
                assert!(!replied, "request was delivered twice");
                assert_eq!(message, (caller_key, request.clone()));
                target.service(NetworkThreadPush {
                    wanted_connections: target_wanted.clone(),
                    send_unreliable: vec![(caller_key, reply.clone())],
                    ..Default::default()
                });
                replied = true;
            }
            let received = caller.service(NetworkThreadPush {
                wanted_connections: caller_wanted.clone(),
                ..Default::default()
            });
            for message in received.received_unreliable_messages {
                assert!(replied);
                assert!(!completed, "reply was delivered twice");
                assert_eq!(message, (target_key, reply.clone()));
                completed = true;
            }
            assert!(
                Instant::now() < until,
                "authenticated request/reply did not complete"
            );
        }
        assert_eq!(caller.peers[&target_key].handshake_hash, caller_session);
        assert_eq!(target.peers[&caller_key].handshake_hash, target_session);
    }
}

/// Dial a peer over loopback, after its hello whose answer it never gets if `hello`. STP then holds
/// the endpoint for the incoming handshake and ignores the dial. The transport's clock moves past
/// its deadline by hand, and STP's 15 s for the unfinished handshake pass in real time, with 5 s to
/// spare.
fn dial_after_an_incoming_hello(hello: bool) {
    let (mut caller, mut caller_pump, caller_address) = node(TransportLimits::default());
    caller.joint_policy = Some(capacity_plan::CapacityPolicy::default());
    let key = new_keypair_from_connect_magic1(MAGIC).unwrap();
    let port = tests::free_port();
    let peer_address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
    let peer = peer_address.connection_key();
    let start_peer = |port| {
        NetworkThreadHandle::new_unstarted_on(
            vec![key.clone()],
            port,
            None,
            (1_000_000, 512 * 1024, 8 << 20),
            TransportLimits::default(),
            Some(Ipv6Addr::LOCALHOST.into()),
        )
    };
    if hello {
        // The peer's identity dials from another port through two plain sockets, `tap` on its side
        // and `socket` on the peer's own port. They pass on its key request, the key and its hello,
        // and stop at the first packet of the answer, which shows that the caller holds the
        // handshake.
        let bind = |port: u16| {
            let socket = UdpSocket::bind((Ipv6Addr::LOCALHOST, port)).unwrap();
            socket.set_nonblocking(true).unwrap();
            socket
        };
        let receive = |socket: &UdpSocket| {
            let mut packet = [0; 2048];
            match socket.recv(&mut packet) {
                Ok(size) => Some(packet[..size].to_vec()),
                Err(error) => {
                    assert_eq!(error.kind(), ErrorKind::WouldBlock);
                    None
                }
            }
        };
        let (tap, socket) = (bind(0), bind(port));
        let half_port = tests::free_port();
        let (mut half, mut half_pump) = start_peer(half_port);
        let mut tap_address = caller_address.clone();
        tap_address.port = tap.local_addr().unwrap().port();
        half.service(NetworkThreadPush {
            initiate_connections: vec![tap_address],
            ..Default::default()
        });
        let until = Instant::now() + Duration::from_secs(5);
        'answered: loop {
            assert!(Instant::now() < until, "the hello was not answered");
            half_pump.run_for(Duration::from_millis(2));
            while let Some(packet) = receive(&tap) {
                socket.send_to(&packet, (Ipv6Addr::LOCALHOST, caller_address.port)).unwrap();
            }
            caller_pump.run_for(Duration::from_millis(2));
            while let Some(packet) = receive(&socket) {
                // Replies carry a code in byte 5: from 0x40 for the key, below it for the answer.
                assert_eq!(packet[2..5], [0xff; 3]);
                if packet[5] < 0x40 {
                    break 'answered;
                }
                tap.send_to(&packet, (Ipv6Addr::LOCALHOST, half_port)).unwrap();
            }
        }
    }
    let (_peer, mut peer_pump) = start_peer(port);
    let mut dial = |caller: &mut NetworkThreadHandle, now: Instant| {
        caller.service_sessions(
            NetworkThreadPush {
                initiate_connections: vec![peer_address.clone()],
                ..Default::default()
            },
            &HashMap::new(),
            now,
        );
    };
    let mut connects_within = |caller: &mut NetworkThreadHandle, time: Duration, now: Instant| {
        let until = Instant::now() + time;
        while !caller.is_connected(peer) && Instant::now() < until {
            caller_pump.run_for(Duration::from_millis(2));
            peer_pump.run_for(Duration::from_millis(2));
            caller.drain_events(&mut SessionMessages::new(), now);
        }
        caller.is_connected(peer)
    };

    let start = Instant::now();
    let mut requested = start;
    dial(&mut caller, start);
    assert!(caller.pending_connects.is_empty(), "STP accepted the command");
    if hello {
        assert!(!connects_within(&mut caller, Duration::from_secs(20), start));
        assert_eq!(caller.stats.connects_failed, 0, "STP reports nothing");
        requested = start + caller.limits.connect_timeout;
        dial(&mut caller, requested - Duration::from_nanos(1));
        assert_eq!(caller.connecting.get(&peer), Some(&start));
        dial(&mut caller, requested);
        assert_eq!(caller.connecting.get(&peer), Some(&requested), "dialled again");
        assert_eq!(caller.stats.connects_failed, 1);
    }
    assert!(connects_within(&mut caller, Duration::from_secs(5), requested));
    let session = caller.peers[&peer].handshake_hash;
    assert_eq!(caller.outbound_admitted_at(&peer_address, session), Some(requested));
}

#[test]
fn a_dial_stp_ignores_for_an_unfinished_incoming_handshake_is_given_up() {
    dial_after_an_incoming_hello(true);
}

#[test]
fn a_dial_stp_ignores_for_an_unfinished_incoming_handshake_is_given_up_control() {
    dial_after_an_incoming_hello(false);
}

/// STP's 30 s for a dial begin after it leaves our queue. The place is held through them however
/// long the dial waited there.
#[test]
fn a_started_dial_holds_its_place_until_its_own_deadline() {
    for (waited, given_up) in [(0, 60), (15, 60), (59, 59 + 45)] {
        let (mut caller, mut pump, _) = node(TransportLimits {
            rings: RingConfig {
                control: 1,
                ..TransportLimits::default().rings
            },
            ..TransportLimits::default()
        });
        caller.joint_policy = Some(capacity_plan::CapacityPolicy::default());
        let key = new_keypair_from_connect_magic1(MAGIC).unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, tests::free_port(), &key);
        let peer = address.connection_key();
        let service = |caller: &mut NetworkThreadHandle, dials: &[&STPAddress], now: Instant| {
            caller.service_sessions(
                NetworkThreadPush {
                    initiate_connections: dials.iter().copied().cloned().collect(),
                    ..Default::default()
                },
                &HashMap::new(),
                now,
            );
        };

        let start = Instant::now();
        if waited > 0 {
            assert!(caller.endpoint.try_disconnect(peer), "fills the control ring");
        }
        service(&mut caller, &[&address], start);
        assert_eq!(caller.pending_connects.len(), usize::from(waited > 0));
        if waited > 0 {
            pump.run_for(Duration::from_millis(2));
            service(&mut caller, &[], start + Duration::from_secs(waited));
            assert!(caller.pending_connects.is_empty());
        }

        let deadline = start + Duration::from_secs(given_up);
        service(&mut caller, &[], deadline - Duration::from_nanos(1));
        assert_eq!(caller.connecting.get(&peer), Some(&start));
        service(&mut caller, &[], deadline);
        assert!(caller.connecting.is_empty() && caller.started_dials.is_empty());
        assert!(!caller.accepted_outbound.contains_key(&peer));
        assert_eq!(caller.stats.connects_failed, 1);
    }
}
