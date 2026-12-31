//! Check the rows emitted by each synchronous operation, independently of TLC.
//! No dispatcher or background pump can add a row during a call.

use super::*;
use crate::stp::{CONNECT_MAGIC1_PQ3, MAGIC2_APP_CROSSLINK};
use network_trace::testing::TraceProbe;
use shielded_transport_pigeon::pump::{ConnectFailure, DisconnectReason};
use std::net::Ipv6Addr;

fn fixture() -> (NetworkThreadHandle, Pump, STPAddress, TraceProbe) {
    let key = |id| {
        crate::new_keypair_from_connect_magic1_with_seed(
            CONNECT_MAGIC1_PQ3,
            [id; 32],
        )
        .unwrap()
    };
    let seed = STPAddress::from(Ipv6Addr::LOCALHOST, 40_001, &key(2));
    let probe = TraceProbe::new(&seed);
    let limits = TransportLimits {
        rings: RingConfig {
            send: 8,
            control: 1,
            receive: 8,
        },
        ..Default::default()
    };
    let (mut handle, mut pump) = NetworkThreadHandle::new_unstarted_on(
        vec![key(1)],
        0,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        limits,
        Some(Ipv6Addr::LOCALHOST.into()),
    );
    pump.run_for(Duration::from_millis(1)); // Consume the startup Listen command.
    handle.seed_trace = Some(probe.observer());
    (handle, pump, seed, probe)
}

fn connected(address: &STPAddress) -> Event {
    Event::Connected {
        peer: address.connection_key(),
        address: address.clone(),
        handshake_hash: [1; 64],
        magic2: MAGIC2_APP_CROSSLINK,
    }
}

#[test]
fn initiate_and_flush_controls_distinguish_queued_blocked_and_accepted() {
    let (mut handle, mut pump, seed, probe) = fixture();
    let now = Instant::now();
    // Fill the sole STP control slot. This command needs no network response.
    assert!(handle.endpoint.try_disconnect(seed.connection_key()));
    probe.expect(&["Queued"], || handle.initiate(seed.clone(), now));
    probe.expect(&[], || handle.initiate(seed.clone(), now));
    probe.expect(&[], || handle.flush_controls());
    assert_eq!(handle.pending_connects.front(), Some(&seed));

    pump.run_for(Duration::from_millis(1));
    probe.expect(&["HandedOff"], || handle.flush_controls());
    assert!(handle.pending_connects.is_empty());
    probe.expect(&[], || handle.flush_controls());
}

#[test]
fn seed_recorder_loss_preserves_handoff_and_session_visibility() {
    for mode in ["enabled", "disabled", "receiver lost after queueing"] {
        let (mut handle, mut pump, seed, probe) = fixture();
        let mut probe = Some(probe);
        if mode == "disabled" {
            handle.seed_trace = None;
            probe = None;
        }
        let now = Instant::now();
        let peer = seed.connection_key();
        assert!(handle.endpoint.try_disconnect(peer));
        handle.initiate(seed.clone(), now);
        assert_eq!(handle.pending_connects.front(), Some(&seed), "{mode}");
        if let Some(probe) = &probe {
            assert_eq!(probe.take_events(), ["Queued"], "{mode}");
        }
        if mode == "receiver lost after queueing" {
            // Drop the recorder's receiver while the transport still holds its
            // observer, just as when the writer exits after an I/O error.
            drop(probe.take());
        }

        handle.flush_controls();
        assert_eq!(handle.pending_connects.front(), Some(&seed), "{mode}");
        if let Some(probe) = &probe {
            assert!(probe.take_events().is_empty(), "{mode}");
        }
        pump.run_for(Duration::from_millis(1));
        handle.flush_controls();
        assert!(handle.pending_connects.is_empty(), "{mode}");
        assert!(handle.connecting.contains_key(&peer), "{mode}");
        assert!(!handle.is_connected(peer), "{mode}");
        handle.handle_event(connected(&seed), &mut SessionMessages::new(), now);
        assert!(handle.is_connected(peer), "{mode}");
        if let Some(probe) = &probe {
            assert_eq!(probe.take_events(), ["HandedOff", "Authenticated"], "{mode}");
        }
    }
}

#[test]
fn hub_reports_the_requesting_consumer_even_when_filtered_or_coalesced() {
    let (handle, _pump, seed, probe) = fixture();
    let mut hub = Hub {
        handle,
        consumers: Default::default(),
        redial: HashMap::new(),
        lock_times: Default::default(),
        dial_only: Some(HashSet::new()),
    };
    let dial = || NetworkThreadPush {
        initiate_connections: vec![seed.clone()],
        ..Default::default()
    };
    probe.expect(&["BaseRequested"], || hub.service(Consumer::Base, dial()));
    assert_eq!(hub.handle.stats.dials_not_allowed, 1);
    hub.dial_only = None;
    probe.expect(&["BftRequested", "Queued", "HandedOff"], || {
        hub.service(Consumer::Bft, dial())
    });
    probe.expect(&["BaseRequested"], || hub.service(Consumer::Base, dial()));
    assert_eq!(hub.handle.connecting.len(), 1);
    probe.expect(&[], || {
        hub.service(Consumer::Bft, NetworkThreadPush::default())
    });
}

#[test]
fn handle_event_reports_visibility_edges_and_failures_only_for_the_seed() {
    let (mut handle, _pump, seed, probe) = fixture();
    let peer = seed.connection_key();
    let mut other = seed.clone();
    other.port += 1;
    let now = Instant::now();
    let mut received = SessionMessages::new();
    let mut deliver = |event, expected: &[&str], live| {
        probe.expect(expected, || handle.handle_event(event, &mut received, now));
        assert_eq!(handle.is_connected(peer), live);
    };
    let failed = |address| Event::ConnectFailed {
        address,
        reason: ConnectFailure::TimedOut,
    };
    let lost = |reason| Event::Disconnected { peer, reason };
    deliver(failed(other.clone()), &[], false);
    deliver(connected(&other), &[], false);
    deliver(connected(&seed), &["Authenticated"], true);
    deliver(connected(&seed), &[], true);
    deliver(
        lost(DisconnectReason::NetworkChanged),
        &["Disconnected"],
        false,
    );
    deliver(failed(seed.clone()), &["DialFailed"], false);
    deliver(connected(&seed), &["Authenticated"], true);
    deliver(lost(DisconnectReason::TimedOut), &["Disconnected"], false);
    deliver(lost(DisconnectReason::TimedOut), &[], false);
}

#[test]
fn refused_sessions_and_unrelated_dials_are_silent() {
    let (mut handle, _pump, seed, probe) = fixture();
    let now = Instant::now();
    handle.limits.max_inbound_connections = 0;
    probe.expect(&[], || {
        handle.handle_event(connected(&seed), &mut SessionMessages::new(), now)
    });
    assert_eq!(handle.stats.inbound_refused, 1);
    assert!(!handle.is_connected(seed.connection_key()));
    let mut other = seed.clone();
    other.port += 1;
    probe.expect(&[], || handle.initiate(other, now));
    assert_eq!(handle.pending_connects.len(), 1);
}

#[test]
fn close_now_and_close_unwanted_report_loss_at_the_first_visibility_change() {
    for immediate in [true, false] {
        let (mut handle, _pump, seed, probe) = fixture();
        let now = Instant::now();
        let peer = seed.connection_key();
        probe.expect(&["Authenticated"], || {
            handle.handle_event(connected(&seed), &mut SessionMessages::new(), now)
        });
        if immediate {
            probe.expect(&["Disconnected"], || handle.close_now(peer));
        } else {
            let deadline = now + handle.limits.unwanted_grace;
            probe.expect(&[], || handle.close_unwanted(&[], now));
            assert!(handle.is_connected(peer));
            probe.expect(&["Disconnected"], || handle.close_unwanted(&[], deadline));
        }
        assert!(!handle.is_connected(peer));
        probe.expect(&[], || handle.close_now(peer));
        probe.expect(&[], || handle.flush_controls());
    }
}

#[test]
fn recovery_waits_for_disconnect_control_before_handing_off_seed() {
    let (mut handle, mut pump, mut seed, _) = fixture();
    seed.ip = "2600:1::1".parse().unwrap();
    let probe = TraceProbe::new(&seed);
    handle.seed_trace = Some(probe.observer());
    handle.limits.max_outbound_connections = 2;
    handle.configured = [seed.connection_key()].into_iter().collect();
    handle.recovery.configure(std::num::NonZeroUsize::new(1));
    let start = Instant::now();
    for ip in ["2600:2::1", "2600:3::1"] {
        let mut ordinary = seed.clone();
        ordinary.ip = ip.parse().unwrap();
        handle.initiate(ordinary.clone(), start);
        handle.handle_event(connected(&ordinary), &mut SessionMessages::new(), start);
        assert!(handle.is_connected(ordinary.connection_key()));
    }
    assert_eq!(handle.peers.len(), 2);
    assert!(handle.pending_connects.is_empty());
    assert!(handle.endpoint.try_disconnect(seed.connection_key()));
    let now = start + EVICTION_GRACE;
    probe.expect(&["Queued"], || handle.initiate(seed.clone(), now));
    for _ in 0..3 {
        probe.expect(&[], || {
            handle.flush_controls();
            handle.initiate(seed.clone(), now);
        });
        assert_eq!(handle.peers.values().filter(|s| s.closing).count(), 1);
        assert_eq!(handle.stats.seed_live_recalls, 1);
    }
    // Drain only disconnects. The pump never processes the public dial.
    pump.run_for(Duration::from_millis(1));
    probe.expect(&[], || handle.flush_controls());
    assert_eq!(handle.peers.len(), 1);
    assert_eq!(handle.pending_connects.front(), Some(&seed));
    pump.run_for(Duration::from_millis(1));
    probe.expect(&["HandedOff"], || handle.flush_controls());
    assert!(handle.pending_connects.is_empty());
    assert!(handle.connecting.contains_key(&seed.connection_key()));
    probe.expect(&[], || handle.flush_controls());
}
