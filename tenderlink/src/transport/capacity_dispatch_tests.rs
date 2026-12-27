//! One eligible ordinary target, one occupied outbound place and one
//! independently scheduled control slot. The two pumps use only loopback.

use super::*;
use crate::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b as MAGIC, new_keypair_from_connect_magic1,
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
    let (handle, pump) = NetworkThreadHandle::new_unstarted_on(
        vec![key],
        port,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        limits,
        Some(Ipv6Addr::LOCALHOST.into()),
    );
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
                .expect("fresh hello at target socket");
            assert!(datagram[..length].starts_with(&MAGIC.to_le_bytes()[..6]));
        } else {
            assert_eq!(actual[5], (Released, Queued));
            assert_ne!(actual, expected, "grant alone cannot satisfy dispatch");
            assert!(probe.take_events().is_empty());
            no_datagram(&socket);
        }
    }
}
