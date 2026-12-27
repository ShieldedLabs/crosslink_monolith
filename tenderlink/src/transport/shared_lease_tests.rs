//! Production ownership/accounting with externally supplied native events.
//! Pumps are retained but never run: no public test address is contacted.
//! Grants are local admission opportunities, not socket sends or useful work.
use super::*;
use shielded_transport_pigeon::pump::{ConnectFailure, DisconnectReason};
use shielded_transport_pigeon::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
};
use std::net::Ipv4Addr;

fn address(index: u8) -> STPAddress {
    STPAddress {
        ip: Ipv4Addr::new(45, index, 0, 1).to_ipv6_mapped(),
        port: 42042,
        magic1: CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        key: vec![index; 32],
    }
}
fn timing() -> SharedLeasePolicy {
    SharedLeasePolicy {
        lease: Duration::from_secs(30),
        service_window: Duration::from_secs(5),
        min_established: Duration::from_secs(5),
        recall_interval: Duration::from_secs(1),
        max_releasing: 1,
    }
}
fn fixture(extras: u8, enabled: bool) -> (NetworkThreadHandle, Pump, Vec<STPAddress>, Instant) {
    let key =
        new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let (mut h, pump) = NetworkThreadHandle::new_unstarted(
        vec![key],
        0,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        TransportLimits {
            max_outbound_connections: 32,
            max_pending_connects: 32,
            ..Default::default()
        },
    );
    h.joint_policy = Some(capacity_plan::CapacityPolicy::default());
    let requests: Vec<_> = (1..=4 + extras)
        .map(address)
        .chain((20..=30).map(address))
        .chain((100..=109).map(address))
        .collect();
    h.configured = (1..=4 + extras)
        .map(address)
        .map(|a| a.connection_key())
        .collect();
    let now = Instant::now();
    let before = now - Duration::from_secs(100);
    for (index, tier) in (1..=4)
        .map(|i| (i, PeerTier::Other))
        .chain((40..=55).map(|i| (i, PeerTier::CurrentRoster)))
        .chain((20..=30).map(|i| (i, PeerTier::Other)))
    {
        let a = address(index);
        h.peers.insert(
            a.connection_key(),
            PeerState {
                address: a,
                handshake_hash: [index; 64],
                connected_at: before,
                admitted_at: before,
                outboxes: Default::default(),
                closing: false,
                inbound: false,
                tier,
                reconnecting: false,
            },
        );
    }
    if enabled {
        timing()
            .validate(h.joint_plan(h.joint_policy.unwrap()).unwrap())
            .unwrap();
        h.shared_leases.policy = Some(timing());
    }
    (h, pump, requests, now)
}
fn batch(h: &mut NetworkThreadHandle, requests: &[STPAddress], now: Instant) {
    for address in h.prepare_shared_requests(requests.to_vec(), now) {
        h.initiate(address, now);
    }
    h.flush_controls();
}
fn invariants(h: &NetworkThreadHandle) {
    let retained = h
        .peers
        .values()
        .filter(|p| !p.inbound && !p.closing)
        .count();
    assert!(retained + h.connecting.len() + h.shared_leases.retiring.len() <= 31);
    assert!(h.connecting.len() <= 31);
    for i in 1..=4 {
        assert!(
            h.peers
                .get(&address(i).connection_key())
                .is_some_and(PeerState::is_connected)
        );
    }
    for i in 40..=55 {
        assert!(
            h.peers
                .get(&address(i).connection_key())
                .is_some_and(PeerState::is_connected)
        );
    }
    for i in 20..=27 {
        assert!(
            h.peers
                .get(&address(i).connection_key())
                .is_some_and(PeerState::is_connected)
        );
    }
    assert!(h.shared_leases.owners.len() + h.shared_leases.retiring.len() <= 3);
}
#[test]
fn seven_seeds_legacy_starves_but_opt_in_waits_for_confirmed_release() {
    for enabled in [false, true] {
        let (mut h, _pump, requests, now) = fixture(3, enabled);
        batch(&mut h, &requests, now);
        let target = address(5).connection_key();
        assert!(!h.connecting.contains_key(&target));
        if !enabled {
            for i in 1..=120 {
                batch(&mut h, &requests, now + Duration::from_secs(i * 60));
            }
            assert_eq!(h.peers.len(), 31);
            assert!(!h.connecting.contains_key(&address(7).connection_key()));
            continue;
        }
        assert_eq!(h.shared_leases.retiring.len(), 1);
        assert_eq!(
            h.peers.len(),
            30,
            "command enqueue hides donor but must not free its accounted place"
        );
        invariants(&h);
        batch(&mut h, &requests, now + Duration::from_secs(1));
        assert!(!h.connecting.contains_key(&target));
        let donor = *h.shared_leases.retiring.keys().next().unwrap();
        h.handle_event(
            Event::Disconnected {
                peer: donor,
                reason: DisconnectReason::Local,
            },
            &mut SessionMessages::new(),
            now + Duration::from_secs(2),
        );
        batch(&mut h, &requests, now + Duration::from_secs(2));
        assert!(h.connecting.contains_key(&target));
        invariants(&h);
    }
}
#[test]
fn recurring_more_than_shared_seeds_and_ordinary_demand_preserve_anchors() {
    let (mut h, _pump, requests, start) = fixture(8, true);
    let mut releases = HashMap::new();
    let mut seed_attempts = HashMap::new();
    let mut ordinary_attempts = 0;
    let mut epoch = 60u8;
    for step in 0..=600 {
        let now = start + Duration::from_secs(step);
        let due: Vec<_> = releases
            .iter()
            .filter(|(_, until)| **until <= now)
            .map(|(key, _)| *key)
            .collect();
        for key in due {
            releases.remove(&key);
            h.handle_event(
                Event::Disconnected {
                    peer: key,
                    reason: DisconnectReason::Local,
                },
                &mut SessionMessages::new(),
                now,
            );
        }
        batch(&mut h, &requests, now);
        for (key, retiring) in &h.shared_leases.retiring {
            assert!(now >= retiring.owner.deadline);
            releases.entry(*key).or_insert(now + Duration::from_secs(2));
        }
        let pending: Vec<_> = h.connecting.keys().copied().collect();
        for key in pending {
            let a = h.shared_leases.attempts[&key].clone();
            if h.configured.contains(&key) {
                *seed_attempts.entry(key).or_insert(0usize) += 1;
            } else {
                ordinary_attempts += 1;
            }
            epoch = epoch.wrapping_add(1);
            h.handle_event(
                Event::Connected {
                    peer: key,
                    address: a,
                    handshake_hash: [epoch; 64],
                    magic2: MAGIC2_APP_CROSSLINK,
                },
                &mut SessionMessages::new(),
                now,
            );
        }
        invariants(&h);
    }
    assert!(
        ordinary_attempts >= 8,
        "shared ordinary demand must get real attempt turns too"
    );
    for i in 5..=12 {
        assert!(
            seed_attempts
                .get(&address(i).connection_key())
                .copied()
                .unwrap_or(0)
                >= 2,
            "excess seed{i} must recur beyond just three shared places: {seed_attempts:?}"
        );
    }
}
#[test]
fn policy_windows_reject_invalid_operator_values_without_defaults() {
    let plan = capacity_plan::CapacityPolicy::default()
        .resolve(32, 32, 7)
        .unwrap();
    timing().validate(plan).unwrap();
    for policy in [
        SharedLeasePolicy {
            service_window: timing().lease,
            ..timing()
        },
        SharedLeasePolicy {
            recall_interval: Duration::ZERO,
            ..timing()
        },
        SharedLeasePolicy {
            max_releasing: 4,
            ..timing()
        },
        SharedLeasePolicy {
            min_established: Duration::ZERO,
            ..timing()
        },
    ] {
        assert_eq!(
            policy.validate(plan),
            Err(CapacityError::InvalidSharedLease)
        );
    }
}

fn hub_for(h: NetworkThreadHandle) -> SharedTransport {
    SharedTransport(std::sync::Arc::new(std::sync::Mutex::new(Hub {
        handle: h,
        consumers: Default::default(),
        redial: HashMap::new(),
        lock_times: Default::default(),
        dial_only: None,
    })))
}
#[test]
fn availability_blocks_owned_attempts_and_backoff_but_not_full_or_waiting() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let pending = address(80);
    h.connecting.insert(pending.connection_key(), now);
    h.pending_connects.push_back(pending.clone());
    let started = address(81);
    h.connecting.insert(started.connection_key(), now);
    let shared = hub_for(h);
    let backed = address(82);
    {
        let mut hub = lock(&shared.0);
        hub.redial.insert(
            backed.connection_key(),
            Redial {
                strikes: 1,
                retry_at: now + Duration::from_secs(5),
            },
        );
        hub.consumers[0].attached = true;
        hub.retain_shared_intents(Consumer::Base, vec![address(83)], Instant::now());
    }
    let view = shared.dial_availability(now);
    for a in [address(1), pending, started, backed.clone()] {
        assert!(view.known_dial_unavailable(&a));
    }
    assert!(
        !view.known_dial_unavailable(&address(83)),
        "waiting is demand, not ownership"
    );
    assert!(
        !view.known_dial_unavailable(&address(84)),
        "global full must not remove candidates"
    );
    assert!(
        !shared
            .dial_availability(now + Duration::from_secs(5))
            .known_dial_unavailable(&backed)
    );
}
#[test]
fn joint_without_leases_retains_started_but_expires_unsent_attempts() {
    for one_place in [false, true] {
        let (mut h, _pump, _, now) = fixture(0, false);
        h.peers.clear();
        if one_place {
            h.joint_policy = None;
            h.recovery.configure(std::num::NonZeroUsize::new(1));
        }
        let started = address(80);
        let unsent = address(81);
        h.connecting.insert(started.connection_key(), now);
        h.connecting.insert(unsent.connection_key(), now);
        h.pending_connects.push_back(unsent.clone());
        h.service_sessions(
            NetworkThreadPush::default(),
            &HashMap::new(),
            now + h.limits.connect_timeout,
        );
        assert!(
            h.connecting.contains_key(&started.connection_key()),
            "native owns progress"
        );
        assert!(
            !h.connecting.contains_key(&unsent.connection_key()),
            "never handed to native"
        );
        h.handle_event(
            Event::ConnectFailed {
                address: started.clone(),
                reason: shielded_transport_pigeon::pump::ConnectFailure::TimedOut,
            },
            &mut SessionMessages::new(),
            now,
        );
        assert!(!h.connecting.contains_key(&started.connection_key()));
    }
}
fn dial(h: &mut NetworkThreadHandle, now: Instant) {
    let push = NetworkThreadPush {
        initiate_connections: vec![address(80)],
        ..Default::default()
    };
    h.service_sessions(push, &HashMap::new(), now);
    assert!(h.pending_connects.is_empty(), "handed to STP");
    assert!(h.connecting.contains_key(&address(80).connection_key()));
}
fn report_timeout(h: &mut NetworkThreadHandle, now: Instant) {
    let event = Event::ConnectFailed {
        address: address(80),
        reason: ConnectFailure::TimedOut,
    };
    h.handle_event(event, &mut SessionMessages::new(), now);
}
fn holds_a_lease(h: &NetworkThreadHandle) -> bool {
    let key = address(80).connection_key();
    let leases = &h.shared_leases;
    let holds = leases.attempts.contains_key(&key);
    assert_eq!(h.connecting.contains_key(&key), holds);
    if !holds {
        assert!(!leases.owners.contains_key(&key) && !leases.horizons.contains_key(&key));
        assert!(!leases.anchors.contains_key(&key));
    }
    holds
}
fn failed_dial_releases_its_lease(reported: bool) {
    let (mut h, _pump, _, now) = fixture(0, true);
    h.peers.clear();
    dial(&mut h, now);
    assert!(holds_a_lease(&h));
    if reported {
        report_timeout(&mut h, now + Duration::from_secs(30));
    } else {
        let deadline = now + h.limits.connect_timeout;
        h.service_sessions(NetworkThreadPush::default(), &HashMap::new(), deadline);
    }
    assert!(!holds_a_lease(&h));
    assert_eq!(h.stats.connects_failed, 1);
}
#[test]
fn a_lost_dial_releases_its_lease() {
    failed_dial_releases_its_lease(false);
}
#[test]
fn a_lost_dial_releases_its_lease_control() {
    failed_dial_releases_its_lease(true);
}
/// Dial a peer again after a first dial that STP `reported` in time or that we gave up, and have STP
/// report a timeout `after` that. Returns whether the second dial keeps its lease, and how many dials
/// count as failed.
fn second_dial_after_a_timeout(reported: bool, after: Duration) -> (bool, u64) {
    let (mut h, _pump, _, now) = fixture(0, true);
    h.peers.clear();
    dial(&mut h, now);
    if reported {
        report_timeout(&mut h, now + Duration::from_secs(30));
    }
    let again = now + h.limits.connect_timeout;
    dial(&mut h, again);
    assert_eq!(h.stats.connects_failed, 1);
    report_timeout(&mut h, again + after);
    (holds_a_lease(&h), h.stats.connects_failed)
}
#[test]
fn a_late_report_on_a_lost_dial_leaves_the_next_one_alone() {
    let own_timeout = Duration::from_secs(30);
    for late in [Duration::ZERO, own_timeout - Duration::from_nanos(1)] {
        assert_eq!(second_dial_after_a_timeout(false, late), (true, 1));
    }
    assert_eq!(second_dial_after_a_timeout(false, own_timeout), (false, 2));
}
#[test]
fn a_late_report_on_a_lost_dial_leaves_the_next_one_alone_control() {
    assert_eq!(second_dial_after_a_timeout(true, Duration::from_secs(30)), (false, 2));
}
#[test]
fn joint_without_leases_recall_waits_for_actual_terminal() {
    let (mut h, _pump, _, now) = fixture(0, false);
    h.configured = (1..=5).map(address).map(|a| a.connection_key()).collect();
    h.peers.remove(&address(4).connection_key());
    let extra = address(90);
    let mut p = h.peers.remove(&address(30).connection_key()).unwrap();
    p.address = extra.clone();
    h.peers.insert(extra.connection_key(), p);
    let mut replacement = h.peers.remove(&address(29).connection_key()).unwrap();
    replacement.address = address(30);
    h.peers.insert(address(30).connection_key(), replacement);
    let mut replacement = h.peers.remove(&address(28).connection_key()).unwrap();
    replacement.address = address(29);
    h.peers.insert(address(29).connection_key(), replacement);
    // Restore the full31 occupied places with one additional distinct ordinary.
    let before = now - Duration::from_secs(100);
    h.peers.insert(
        address(91).connection_key(),
        PeerState {
            address: address(91),
            handshake_hash: [91; 64],
            connected_at: before,
            admitted_at: before,
            outboxes: Default::default(),
            closing: false,
            inbound: false,
            tier: PeerTier::Other,
            reconnecting: false,
        },
    );
    let target = address(5);
    h.initiate(target.clone(), now);
    assert!(!h.connecting.contains_key(&target.connection_key()));
    assert_eq!(h.shared_leases.retiring.len(), 1);
    let victim = *h.shared_leases.retiring.keys().next().unwrap();
    h.flush_controls();
    h.initiate(target.clone(), now);
    assert!(
        !h.connecting.contains_key(&target.connection_key()),
        "control acceptance is not release"
    );
    h.handle_event(
        Event::Disconnected {
            peer: victim,
            reason: DisconnectReason::Local,
        },
        &mut SessionMessages::new(),
        now,
    );
    h.initiate(target.clone(), now);
    assert!(h.connecting.contains_key(&target.connection_key()));
}
#[test]
fn stale_failure_does_not_renew_current_owner_or_erase_anchor() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    h.prepare_shared_requests(requests, now);
    let key = address(30).connection_key();
    let before = h.shared_leases.owners[&key].deadline;
    h.handle_event(
        Event::ConnectFailed {
            address: address(30),
            reason: shielded_transport_pigeon::pump::ConnectFailure::TimedOut,
        },
        &mut SessionMessages::new(),
        now + Duration::from_secs(20),
    );
    assert_eq!(h.shared_leases.owners[&key].deadline, before);
    assert!(h.peers.contains_key(&key));
}
#[test]
fn withdrawn_registry_intents_do_not_demote_or_accumulate() {
    let (mut h, _pump, _, _) = fixture(3, true);
    h.peers.clear();
    let shared = hub_for(h);
    let mut hub = lock(&shared.0);
    hub.consumers[0].attached = true;
    hub.retain_shared_intents(Consumer::Base, vec![address(5)], Instant::now());
    assert_eq!(hub.consumers[0].shared_intents.len(), 1);
    hub.handle.configured = Default::default();
    assert!(
        hub.retain_shared_intents(Consumer::Base, vec![], Instant::now())
            .is_empty()
    );
    for index in 100..150 {
        hub.handle.finalizer_addresses =
            [(address(index).connection_key(), PeerTier::CurrentRoster)].into();
        hub.retain_shared_intents(Consumer::Base, vec![address(index)], Instant::now());
        assert_eq!(hub.consumers[0].shared_intents.len(), 1);
    }
}

#[test]
fn full_control_ring_cannot_release_joint_capacity() {
    let (mut h, _pump, _, now) = fixture(0, false);
    while h.endpoint.try_disconnect(address(200).connection_key()) {}
    let victim = address(30).connection_key();
    h.close_at(victim, now);
    h.flush_controls();
    assert!(h.peers[&victim].closing);
    assert!(!h.shared_leases.control_was_sent(&victim));
    h.configured = (1..=5).map(address).map(|a| a.connection_key()).collect();
    h.initiate(address(5), now);
    assert!(!h.connecting.contains_key(&address(5).connection_key()));
}
#[test]
fn aliased_endpoint_withdrawal_cannot_inherit_a_claim() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let old = address(80);
    let mut new = old.clone();
    new.key[31] ^= 1;
    assert_eq!(old.connection_key(), new.connection_key());
    let key = old.connection_key();
    h.shared_leases
        .queue(old.clone(), joint_dials::Class::Ordinary);
    h.shared_leases.claims.insert(key, true);
    h.shared_leases.active_addresses = Some(vec![new.clone()]);
    h.shared_leases.active_ordinary = Some([key].into());
    let ordered = h.prepare_shared_requests(vec![new.clone()], now);
    assert!(!ordered.contains(&old));
    assert_eq!(h.shared_leases.candidates[&key].address, new);
    assert_ne!(
        h.shared_leases.claims.get(&key),
        Some(&true),
        "old ready grant must not transfer"
    );
}
#[test]
fn malformed_public_capacity_plan_returns_error_without_underflow() {
    let (h, _pump, _, _) = fixture(3, true);
    let mut plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    plan.outbound.flexible = 0;
    assert_eq!(
        timing().validate(plan),
        Err(capacity_plan::CapacityError::InvalidSharedLease)
    );
    let mut plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    plan.pending.flexible = 0;
    assert_eq!(
        timing().validate(plan),
        Err(capacity_plan::CapacityError::InvalidSharedLease)
    );
}
#[test]
fn delayed_first_connection_gets_window_but_rehandshake_never_renews_it() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    h.prepare_shared_requests(requests.clone(), now);
    let key = address(30).connection_key();
    let owner = h.shared_leases.owners.get_mut(&key).unwrap();
    owner.first_connected = None;
    owner.first_epoch = None;
    owner.deadline = now;
    h.peers.get_mut(&key).unwrap().connected_at = now + Duration::from_secs(29);
    h.prepare_shared_requests(requests.clone(), now + Duration::from_secs(29));
    let deadline = h.shared_leases.owners[&key].deadline;
    assert!(deadline >= now + Duration::from_secs(34));
    h.peers.get_mut(&key).unwrap().handshake_hash = [222; 64];
    h.peers.get_mut(&key).unwrap().connected_at = now + Duration::from_secs(90);
    h.prepare_shared_requests(requests, now + Duration::from_secs(90));
    // It may now be a retiring owner, but its original service window survives.
    let actual = h
        .shared_leases
        .owners
        .get(&key)
        .map(|o| o.deadline)
        .or_else(|| h.shared_leases.retiring.get(&key).map(|r| r.owner.deadline))
        .unwrap();
    assert_eq!(actual, deadline);
}
#[test]
fn promoted_surplus_finalizers_rotate_shared_places_preserving_ranked_sixteen() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    h.prepare_shared_requests(requests.clone(), now);
    let protected = h.ranked_finalizers(false, true);
    for index in 28..=30 {
        h.peers
            .get_mut(&address(index).connection_key())
            .unwrap()
            .tier = PeerTier::NextRoster;
    }
    batch(&mut h, &requests, now + Duration::from_secs(31));
    assert_eq!(h.shared_leases.retiring.len(), 1);
    let donor = *h.shared_leases.retiring.keys().next().unwrap();
    assert!(!protected.contains(&donor));
    assert_eq!(
        h.peers
            .values()
            .filter(|p| p.is_connected() && p.tier > PeerTier::Other)
            .count(),
        18
    );
    for key in protected {
        assert!(h.peers[&key].is_connected());
    }
    h.handle_event(
        Event::Disconnected {
            peer: donor,
            reason: DisconnectReason::Local,
        },
        &mut SessionMessages::new(),
        now + Duration::from_secs(32),
    );
    batch(&mut h, &requests, now + Duration::from_secs(32));
    assert!(h.connecting.contains_key(&address(5).connection_key()));
}
#[test]
fn queued_surplus_recall_is_rescued_when_churn_makes_victim_protected() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    h.prepare_shared_requests(requests.clone(), now);
    for index in 28..=30 {
        h.peers
            .get_mut(&address(index).connection_key())
            .unwrap()
            .tier = PeerTier::NextRoster;
    }
    h.prepare_shared_requests(requests, now + Duration::from_secs(31));
    let donor = *h.shared_leases.retiring.keys().next().unwrap();
    // Three unrelated finalizer losses leave exactly16, including the donor.
    for index in 40..43 {
        h.peers.remove(&address(index).connection_key());
    }
    h.capture_shared_closing();
    assert!(!h.shared_leases.is_retiring(&donor));
    assert!(h.peers[&donor].is_connected());
    assert_eq!(
        h.peers
            .values()
            .filter(|p| p.is_connected() && p.tier > PeerTier::Other)
            .count(),
        16
    );
}

#[test]
fn repeated_protected_request_cannot_amplify_one_pending_recall() {
    let (mut h, _pump, _, now) = fixture(0, false);
    h.configured = (1..=5).map(address).map(|a| a.connection_key()).collect();
    // Fourth protected seed missing, shared ordinary borrower holds its place.
    let mut p = h.peers.remove(&address(4).connection_key()).unwrap();
    p.address = address(90);
    h.peers.insert(address(90).connection_key(), p);
    while h.endpoint.try_disconnect(address(200).connection_key()) {}
    for step in 0..100 {
        h.initiate(address(5), now + Duration::from_secs(step));
        h.flush_controls();
    }
    assert_eq!(h.stats.borrowed_live_recalls, 1);
    assert_eq!(h.shared_leases.retiring.len(), 1);
    assert!(h.connecting.is_empty());
}
#[test]
fn coalesced_consumer_withdrawal_and_stale_tokens_are_scoped() {
    let (mut h, _pump, _, _) = fixture(3, true);
    h.peers.clear();
    let shared = hub_for(h);
    let base = shared.attach(Consumer::Base);
    let bft = shared.attach(Consumer::Bft);
    {
        let mut hub = lock(&shared.0);
        hub.retain_shared_intents(Consumer::Base, vec![address(80)], Instant::now());
        hub.retain_shared_intents(Consumer::Bft, vec![address(80)], Instant::now());
    }
    let token = base.shared_pending_requests()[0].0;
    assert!(!bft.withdraw_shared_request(token));
    assert!(base.withdraw_shared_request(token));
    assert_eq!(bft.shared_pending_requests().len(), 1);
    {
        lock(&shared.0).retain_shared_intents(Consumer::Base, vec![address(80)], Instant::now());
    }
    assert!(
        !base.withdraw_shared_request(token),
        "old request cannot cancel reoffer"
    );
    let old = base.shared_pending_requests()[0].0;
    let replacement = shared.attach(Consumer::Base);
    {
        lock(&shared.0).retain_shared_intents(Consumer::Base, vec![address(80)], Instant::now());
    }
    assert!(
        !replacement.withdraw_shared_request(old),
        "new consumer generation owns new token"
    );
    assert_eq!(bft.shared_pending_requests().len(), 1);
}
#[test]
fn last_withdrawal_cancels_only_unsent_recall_preserving_owner_deadline() {
    for sent in [false, true] {
        let (mut h, _pump, _, now) = fixture(3, true);
        let demand = address(5);
        h.prepare_shared_requests(vec![demand], now);
        let donor = *h.shared_leases.retiring.keys().next().unwrap();
        let deadline = h.shared_leases.retiring[&donor].owner.deadline;
        if sent {
            h.flush_controls();
        }
        h.shared_leases.active_addresses = Some(vec![]);
        h.shared_leases.active_ordinary = Some(HashSet::new());
        h.prepare_shared_requests(vec![], now + Duration::from_secs(1));
        assert_eq!(h.shared_leases.is_retiring(&donor), sent);
        if !sent {
            assert!(h.peers[&donor].is_connected());
            assert_eq!(h.shared_leases.owners[&donor].deadline, deadline);
        }
    }
}
#[test]
fn sent_old_alias_donor_cannot_complete_replacement_endpoint_claim() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let old = address(80);
    let mut new = old.clone();
    new.key[31] ^= 1;
    h.prepare_shared_requests(vec![old], now);
    let donor = *h.shared_leases.retiring.keys().next().unwrap();
    h.flush_controls();
    h.shared_leases.active_addresses = Some(vec![new.clone()]);
    h.shared_leases.active_ordinary = Some([new.connection_key()].into());
    h.prepare_shared_requests(vec![new.clone()], now + Duration::from_secs(1));
    // Simulate another independently queued claim: the old donor is not its receipt.
    h.shared_leases.claims.insert(new.connection_key(), false);
    h.shared_leases.terminal(donor);
    assert_eq!(h.shared_leases.claims[&new.connection_key()], false);
}
#[test]
fn same_tier_promotion_reconciles_shared_owners_with_existing_rank() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    h.prepare_shared_requests(requests.clone(), now);
    for index in 28..=30 {
        h.peers
            .get_mut(&address(index).connection_key())
            .unwrap()
            .tier = PeerTier::CurrentRoster;
    }
    let ranked = h.ranked_finalizers(false, true);
    h.prepare_shared_requests(requests, now + Duration::from_secs(31));
    let donor = *h.shared_leases.retiring.keys().next().unwrap();
    assert!(!ranked.contains(&donor));
    assert_eq!(
        h.shared_leases
            .anchors
            .values()
            .filter(|c| **c == joint_dials::Class::Finalizer)
            .count(),
        16
    );
    assert!(ranked.iter().all(|key| h.peers[key].is_connected()));
}
#[test]
fn promotion_and_demotion_keep_disjoint_ranked_minima_and_shared_bound() {
    let (mut h, _pump, requests, now) = fixture(3, true);
    for round in 0..8 {
        let tier = if round % 2 == 0 {
            PeerTier::CurrentRoster
        } else {
            PeerTier::Other
        };
        for index in 28..=30 {
            h.peers
                .get_mut(&address(index).connection_key())
                .unwrap()
                .tier = tier;
        }
        // Stay within original useful-service window, exercising reclassification
        // independently of whether an aged owner could later be recalled.
        h.prepare_shared_requests(requests.clone(), now + Duration::from_millis(round));
        h.capture_shared_closing();
        let ranked = h.ranked_finalizers(false, true);
        assert_eq!(ranked.len(), 16);
        assert!(ranked.iter().all(|key| h.peers[key].is_connected()));
        assert_eq!(
            h.shared_leases
                .anchors
                .values()
                .filter(|c| **c == joint_dials::Class::Ordinary)
                .count(),
            8
        );
        assert_eq!(
            h.shared_leases
                .anchors
                .values()
                .filter(|c| **c == joint_dials::Class::Finalizer)
                .count(),
            16
        );
        assert_eq!(
            h.shared_leases.anchors.len()
                + h.shared_leases.owners.len()
                + h.shared_leases.retiring.len(),
            31
        );
        assert!(h.shared_leases.owners.len() + h.shared_leases.retiring.len() <= 3);
    }
}

#[test]
fn protected_rehandshake_and_demotion_cannot_renew_original_horizon() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    let key = address(30).connection_key();
    fn sync(h: &mut NetworkThreadHandle, plan: capacity_plan::CapacityPlan, now: Instant) {
        let mut ledger = std::mem::take(&mut h.shared_leases);
        ledger.sync(h, plan, now);
        h.shared_leases = ledger;
    }
    sync(&mut h, plan, now);
    let original = h.shared_leases.owners[&key].deadline;
    for round in 1..=3 {
        h.peers.get_mut(&key).unwrap().tier = PeerTier::CurrentRoster;
        sync(&mut h, plan, now + Duration::from_secs(round * 100));
        assert!(h.shared_leases.anchors.contains_key(&key));
        let at = now + Duration::from_secs(round * 100 + 1);
        h.handle_event(
            Event::Connected {
                peer: key,
                address: address(30),
                handshake_hash: [round as u8 + 100; 64],
                magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
            },
            &mut SessionMessages::new(),
            at,
        );
        sync(&mut h, plan, at);
        h.peers.get_mut(&key).unwrap().tier = PeerTier::Other;
        sync(&mut h, plan, at + Duration::from_secs(1));
        assert_eq!(h.shared_leases.owners[&key].deadline, original);
        assert!(at > original);
        let reset_mutant = at
            + timing()
                .service_window
                .max(timing().min_established)
                .max(EVICTION_GRACE);
        assert!(
            reset_mutant > original,
            "negative control would renew at the rehandshake"
        );
    }
}

#[test]
fn horizon_history_is_live_bounded_and_new_native_lifetime_can_get_service() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    let key = address(30).connection_key();
    let mut ledger = std::mem::take(&mut h.shared_leases);
    ledger.sync(&h, plan, now);
    assert_eq!(ledger.horizons.len(), 31);
    let original = ledger.horizons[&key].1.deadline;
    ledger.terminal(key);
    assert!(!ledger.horizons.contains_key(&key));
    let later = now + Duration::from_secs(100);
    let peer = h.peers.get_mut(&key).unwrap();
    peer.admitted_at = later;
    peer.connected_at = later;
    peer.handshake_hash = [223; 64];
    ledger.sync(&h, plan, later);
    assert!(ledger.horizons[&key].1.deadline > original);
    assert_eq!(ledger.horizons[&key].1.first_connected, Some(later));
    h.peers.remove(&key);
    ledger.sync(&h, plan, later);
    assert!(!ledger.horizons.contains_key(&key));
    assert!(ledger.horizons.len() <= h.peers.len() + h.connecting.len() + ledger.retiring.len());
}

#[test]
fn new_identity_on_same_capacity_lifetime_cannot_renew_horizon() {
    let (mut h, _pump, _, now) = fixture(3, true);
    let plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    let old = address(30);
    let key = old.connection_key();
    let mut ledger = std::mem::take(&mut h.shared_leases);
    ledger.sync(&h, plan, now);
    h.shared_leases = ledger;
    let original = h.shared_leases.owners[&key].deadline;
    let admitted = h.peers[&key].admitted_at;
    h.peers.get_mut(&key).unwrap().tier = PeerTier::CurrentRoster;
    let mut ledger = std::mem::take(&mut h.shared_leases);
    ledger.sync(&h, plan, now);
    h.shared_leases = ledger;
    assert!(h.shared_leases.anchors.contains_key(&key));
    let mut new = old.clone();
    new.key[31] ^= 1;
    assert_eq!(new.connection_key(), key);
    let later = now + Duration::from_secs(100);
    h.handle_event(
        Event::Connected {
            peer: key,
            address: new.clone(),
            handshake_hash: [224; 64],
            magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        },
        &mut SessionMessages::new(),
        later,
    );
    assert_eq!(h.peers[&key].admitted_at, admitted);
    assert_eq!(
        h.peers[&key].tier,
        PeerTier::Other,
        "new handshake has no old roster proof"
    );
    let mut ledger = std::mem::take(&mut h.shared_leases);
    ledger.sync(&h, plan, later);
    h.shared_leases = ledger;
    let owner = &h.shared_leases.owners[&key];
    assert_eq!(owner.deadline, original);
    assert_eq!(owner.address.key, new.key);
    assert_eq!(
        owner.first_epoch,
        Some([224; 64]),
        "identity metadata must bind current identity"
    );
}

#[test]
fn overlap_seed_uses_one_reserved_place_despite_sixteen_other_finalizers() {
    for hinted in [false, true] {
        let (mut h, _pump, _, now) = fixture(0, false);
        let target = address(4);
        let key = target.connection_key();
        let mut borrower = h.peers.remove(&key).unwrap();
        borrower.address = address(90);
        h.peers.insert(address(90).connection_key(), borrower);
        if hinted {
            h.finalizer_addresses.insert(key, PeerTier::CurrentRoster);
        }
        assert_eq!(h.dial_class(&key), joint_dials::Class::Seed);
        h.initiate(target.clone(), now);
        assert!(!h.connecting.contains_key(&key));
        assert_eq!(h.stats.borrowed_live_recalls, 1);
        let donor = h.shared_leases.release_counts()[0].0;
        h.flush_controls();
        h.handle_event(
            Event::Disconnected {
                peer: donor,
                reason: DisconnectReason::Local,
            },
            &mut SessionMessages::new(),
            now,
        );
        h.initiate(target.clone(), now);
        assert!(h.connecting.contains_key(&key));
        assert_eq!(h.peers.len() + h.connecting.len(), 31);
        h.handle_event(
            Event::Connected {
                peer: key,
                address: target,
                handshake_hash: [240; 64],
                magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
            },
            &mut SessionMessages::new(),
            now,
        );
        h.peers.get_mut(&key).unwrap().tier = PeerTier::CurrentRoster;
        assert_eq!(h.dial_class(&key), joint_dials::Class::Seed);
        assert_eq!(
            h.peers
                .values()
                .filter(|p| p.is_connected() && p.tier > PeerTier::Other)
                .count(),
            17
        );
        assert_eq!(
            h.peers
                .iter()
                .filter(|(key, p)| p.is_connected()
                    && h.dial_class(key) == joint_dials::Class::Ordinary)
                .count(),
            11
        );
        assert_eq!(h.peers.len(), 31);
    }
}
#[test]
fn dual_role_finalizer_service_avoids_unnecessary_floor_recall() {
    let (mut h, _pump, _, now) = fixture(0, false);
    for index in 1..=4 {
        h.peers
            .get_mut(&address(index).connection_key())
            .unwrap()
            .tier = PeerTier::CurrentRoster;
    }
    for index in 52..=55 {
        let mut p = h.peers.remove(&address(index).connection_key()).unwrap();
        p.address = address(index + 40);
        p.tier = PeerTier::Other;
        h.peers.insert(address(index + 40).connection_key(), p);
    }
    let plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
    assert_eq!(h.joint_minimum(plan, joint_dials::Class::Finalizer), 12);
    assert_eq!(
        h.peers
            .values()
            .filter(|p| p.is_connected() && p.tier > PeerTier::Other)
            .count(),
        16
    );
    h.finalizer_addresses
        .insert(address(80).connection_key(), PeerTier::CurrentRoster);
    h.initiate(address(80), now);
    assert!(h.connecting.is_empty());
    assert_eq!(
        h.stats.borrowed_live_recalls, 0,
        "already has16 finalizer service peers"
    );
    for index in 1..=4 {
        h.peers
            .get_mut(&address(index).connection_key())
            .unwrap()
            .tier = PeerTier::Other;
    }
    assert_eq!(h.joint_minimum(plan, joint_dials::Class::Finalizer), 16);
    h.initiate(address(80), now);
    assert_eq!(
        h.stats.borrowed_live_recalls, 1,
        "demotion creates genuine finalizer service deficit"
    );
}
#[test]
fn inbound_configured_contact_satisfies_latched_seed_demand() {
    let (mut h, _pump, _, now) = fixture(0, false);
    h.peers.clear();
    h.joint_seed_demand = 1;
    // One actual current inbound configured contact: no phantom outbound loan holdback.
    let before = now - Duration::from_secs(100);
    h.peers.insert(
        address(1).connection_key(),
        PeerState {
            address: address(1),
            handshake_hash: [1; 64],
            connected_at: before,
            admitted_at: before,
            outboxes: Default::default(),
            closing: false,
            inbound: true,
            tier: PeerTier::CurrentRoster,
            reconnecting: false,
        },
    );
    for index in 20..50 {
        h.peers.insert(
            address(index).connection_key(),
            PeerState {
                address: address(index),
                handshake_hash: [index; 64],
                connected_at: before,
                admitted_at: before,
                outboxes: Default::default(),
                closing: false,
                inbound: false,
                tier: PeerTier::Other,
                reconnecting: false,
            },
        );
    }
    h.initiate(address(90), now);
    assert!(
        h.connecting.contains_key(&address(90).connection_key()),
        "inbound contact satisfies the latch without physical double counting"
    );
}
#[test]
fn overlap_promotion_demotion_and_configuration_churn_stay_disjoint() {
    let (mut h, _pump, _, now) = fixture(0, true);
    for round in 0..6 {
        let proved = round % 2 == 0;
        for index in 1..=4 {
            let key = address(index).connection_key();
            h.peers.get_mut(&key).unwrap().tier = if proved {
                PeerTier::CurrentRoster
            } else {
                PeerTier::Other
            };
            h.finalizer_addresses.insert(key, PeerTier::CurrentRoster);
            assert_eq!(h.dial_class(&key), joint_dials::Class::Seed);
        }
        let plan = h.joint_plan(h.joint_policy.unwrap()).unwrap();
        let mut ledger = std::mem::take(&mut h.shared_leases);
        ledger.sync(&h, plan, now);
        h.shared_leases = ledger;
        assert_eq!(
            h.joint_minimum(plan, joint_dials::Class::Finalizer),
            if proved { 12 } else { 16 }
        );
        assert_eq!(h.peers.len(), 31);
        assert_eq!(
            h.peers
                .keys()
                .filter(|key| h.dial_class(key) == joint_dials::Class::Seed)
                .count(),
            4
        );
        assert_eq!(
            h.peers
                .keys()
                .filter(|key| h.dial_class(key) == joint_dials::Class::Finalizer)
                .count(),
            16
        );
        assert_eq!(
            h.shared_leases
                .anchors
                .values()
                .filter(|c| **c == joint_dials::Class::Seed)
                .count(),
            4
        );
        assert!(h.shared_leases.owners.len() + h.shared_leases.retiring.len() <= 3);
    }
    h.configured = (1..=3).map(address).map(|a| a.connection_key()).collect();
    assert_eq!(
        h.dial_class(&address(4).connection_key()),
        joint_dials::Class::Finalizer
    );
    assert_eq!(h.peers.len(), 31);
    h.configured = (1..=4).map(address).map(|a| a.connection_key()).collect();
    assert_eq!(
        h.dial_class(&address(4).connection_key()),
        joint_dials::Class::Seed
    );
    assert_eq!(h.peers.len(), 31);
}

#[test]
fn group_eligibility_precedes_retention_without_rejecting_global_capacity_wait() {
    fn setup() -> (SharedTransport, Pump, Instant, Vec<(STPAddress, [u8; 64])>) {
        let (mut h, pump, _, now) = fixture(0, true);
        // Four floor-protected ordinary peers fill one public group. The only
        // shared owners are in other groups, so recalling one cannot help it.
        for index in 20..=23 {
            let mut peer = h.peers.remove(&address(index).connection_key()).unwrap();
            peer.address.ip = address(20).ip;
            h.peers.insert(peer.address.connection_key(), peer);
        }
        let wanted = h
            .peers
            .values()
            .map(|p| (p.address.clone(), p.handshake_hash))
            .collect();
        let shared = hub_for(h);
        lock(&shared.0).consumers[0].attached = true;
        (shared, pump, now, wanted)
    }
    let (shared, _pump, now, wanted) = setup();
    let blocked: Vec<_> = (100..132)
        .map(|index| {
            let mut a = address(index);
            a.ip = address(20).ip;
            a
        })
        .collect();
    let honest = address(220);
    let key = honest.connection_key();
    {
        let mut hub = lock(&shared.0);
        hub.service_with_clock(
            Consumer::Base,
            NetworkThreadPush {
                wanted_connections: wanted.clone(),
                initiate_connections: blocked,
                ..Default::default()
            },
            || now,
        );
        assert_eq!(
            hub.consumers[0].shared_intents.len(),
            0,
            "ineligible prefix never consumes retained capacity"
        );
        assert!(hub.handle.shared_group_room(&honest, None));
        assert!(hub.handle.shared_leases.retiring.is_empty());
        for step in 1..=100 {
            hub.service_with_clock(
                Consumer::Base,
                NetworkThreadPush {
                    wanted_connections: wanted.clone(),
                    initiate_connections: vec![honest.clone()],
                    ..Default::default()
                },
                || now + Duration::from_secs(step),
            );
            assert!(hub.consumers[0].shared_intents.contains_key(&key));
            assert!(
                !hub.handle.connecting.contains_key(&key),
                "no native terminal release supplied"
            );
            assert_eq!(hub.handle.shared_leases.retiring.len(), 1);
        }
        eprintln!(
            "production Hub:32 group-blocked offers rejected before retention; honest request survives100 waits for confirmed release"
        );
    }
    // Negative control: global capacity is equally full, but the honest one-shot
    // offer is retained and can cause a recall when the blocked prefix is absent.
    let (control, _control_pump, at, wanted) = setup();
    let mut hub = lock(&control.0);
    hub.service_with_clock(
        Consumer::Base,
        NetworkThreadPush {
            wanted_connections: wanted,
            initiate_connections: vec![honest],
            ..Default::default()
        },
        || at,
    );
    assert!(hub.consumers[0].shared_intents.contains_key(&key));
    assert_eq!(hub.handle.shared_leases.retiring.len(), 1);
}

#[test]
fn young_same_group_shared_donor_allows_one_shot_retention_with_full_controls() {
    let (mut h, _pump, _, now) = fixture(0, true);
    for index in 24..=26 {
        let mut p = h.peers.remove(&address(index).connection_key()).unwrap();
        p.address.ip = address(26).ip;
        h.peers.insert(p.address.connection_key(), p);
    }
    let mut donor = h.peers.remove(&address(30).connection_key()).unwrap();
    donor.address.ip = address(26).ip;
    donor.admitted_at = now;
    donor.connected_at = now;
    let donor_key = donor.address.connection_key();
    h.peers.insert(donor_key, donor);
    while h.endpoint.try_disconnect(address(250).connection_key()) {}
    let wanted: Vec<_> = h
        .peers
        .values()
        .map(|p| (p.address.clone(), p.handshake_hash))
        .collect();
    let shared = hub_for(h);
    let mut hub = lock(&shared.0);
    hub.consumers[0].attached = true;
    let mut offer = address(200);
    offer.ip = address(26).ip;
    let key = offer.connection_key();
    hub.service_with_clock(
        Consumer::Base,
        NetworkThreadPush {
            wanted_connections: wanted.clone(),
            initiate_connections: vec![offer],
            ..Default::default()
        },
        || now,
    );
    assert!(hub.handle.shared_leases.owners.contains_key(&donor_key));
    assert!(hub.consumers[0].shared_intents.contains_key(&key));
    assert!(
        hub.handle.shared_leases.retiring.is_empty(),
        "young donor keeps its service window"
    );
    hub.service_with_clock(
        Consumer::Base,
        NetworkThreadPush {
            wanted_connections: wanted,
            ..Default::default()
        },
        || now + Duration::from_secs(31),
    );
    assert!(
        hub.consumers[0].shared_intents.contains_key(&key),
        "no reoffer needed"
    );
    assert!(hub.handle.shared_leases.is_retiring(&donor_key));
    assert!(!hub.handle.shared_leases.control_was_sent(&donor_key));
    assert!(
        hub.handle.peers[&donor_key].closing,
        "full command ring retains physical ownership"
    );
    assert!(!hub.handle.connecting.contains_key(&key));
}
#[test]
fn held_or_native_owned_full_identity_rejects_alternate_until_actual_release() {
    for state in 0..4 {
        let (mut h, _pump, _, now) = fixture(0, true);
        let original = address(80);
        h.peers.clear();
        if state == 0 || state == 3 {
            let before = now - Duration::from_secs(100);
            h.peers.insert(
                original.connection_key(),
                PeerState {
                    address: original.clone(),
                    handshake_hash: [80; 64],
                    connected_at: before,
                    admitted_at: before,
                    outboxes: Default::default(),
                    closing: false,
                    inbound: false,
                    tier: PeerTier::Other,
                    reconnecting: false,
                },
            );
        } else {
            h.initiate(original.clone(), now);
            assert!(h.connecting.contains_key(&original.connection_key()));
            if state == 2 {
                h.flush_controls();
                assert!(h.pending_connects.is_empty());
            }
        }
        if state == 3 {
            h.close_at(original.connection_key(), now);
            h.flush_controls();
            assert!(!h.peers.contains_key(&original.connection_key()));
            assert!(h.shared_leases.is_retiring(&original.connection_key()));
        }
        let mut alternate = address(81);
        alternate.key = original.key.clone();
        assert_ne!(alternate.connection_key(), original.connection_key());
        let shared = hub_for(h);
        let mut hub = lock(&shared.0);
        hub.consumers[0].attached = true;
        hub.retain_shared_intents(Consumer::Base, vec![alternate.clone()], now);
        assert!(
            hub.consumers[0].shared_intents.is_empty(),
            "held/queued/started full identity is not a second opportunity"
        );
        if state == 0 || state == 3 {
            hub.handle.handle_event(
                Event::Disconnected {
                    peer: original.connection_key(),
                    reason: if state == 3 {
                        DisconnectReason::Local
                    } else {
                        DisconnectReason::TimedOut
                    },
                },
                &mut SessionMessages::new(),
                now,
            );
        } else {
            hub.handle.handle_event(
                Event::ConnectFailed {
                    address: original,
                    reason: shielded_transport_pigeon::pump::ConnectFailure::TimedOut,
                },
                &mut SessionMessages::new(),
                now,
            );
        }
        hub.retain_shared_intents(Consumer::Base, vec![alternate.clone()], now);
        assert!(
            hub.consumers[0]
                .shared_intents
                .contains_key(&alternate.connection_key()),
            "an alternate remains valid fallback after terminal release"
        );
    }
}
#[test]
fn later_group_churn_does_not_evict_previously_retained_one_shot() {
    let (h, _pump, _, now) = fixture(0, true);
    let shared = hub_for(h);
    let mut hub = lock(&shared.0);
    hub.consumers[0].attached = true;
    let offer = address(80);
    let key = offer.connection_key();
    hub.retain_shared_intents(Consumer::Base, vec![offer.clone()], now);
    let token = hub.consumers[0].shared_intents[&key].token;
    for index in 20..=23 {
        let mut peer = hub
            .handle
            .peers
            .remove(&address(index).connection_key())
            .unwrap();
        peer.address.ip = offer.ip;
        hub.handle.peers.insert(peer.address.connection_key(), peer);
    }
    assert!(!hub.handle.shared_group_room(&offer, None));
    hub.retain_shared_intents(Consumer::Base, vec![], now);
    assert_eq!(
        hub.consumers[0].shared_intents[&key].token, token,
        "later ineligibility preserves the accepted one-shot; churn fairness remains conditional"
    );
}

/// Whether the queue of waiting dials takes one more, `after` it was filled if `filled`, on a node
/// with no free place.
fn full_queue_takes_a_dial(filled: bool, after: Duration) -> bool {
    let (mut h, _pump, _, now) = fixture(0, true);
    h.limits.max_pending_connects = 4;
    let shared = hub_for(h);
    let mut hub = lock(&shared.0);
    hub.consumers[0].attached = true;
    if filled {
        let waiting = (100..104).map(address).collect();
        assert_eq!(hub.retain_shared_intents(Consumer::Base, waiting, now).len(), 4);
    }
    hub.retain_shared_intents(Consumer::Base, vec![address(200)], now + after)
        .contains(&address(200))
}
#[test]
fn waiting_dials_expire_and_leave_room_for_others() {
    let longest_wait = timing().lease * 2;
    assert!(!full_queue_takes_a_dial(true, longest_wait - Duration::from_nanos(1)));
    assert!(full_queue_takes_a_dial(true, longest_wait));
}
#[test]
fn waiting_dials_expire_and_leave_room_for_others_control() {
    assert!(full_queue_takes_a_dial(false, Duration::ZERO));
}

/// The order in which the node tries two dials to these addresses, asked for one after the other.
fn dial_order(first: u8, second: u8) -> Vec<STPAddress> {
    let (h, _pump, _, now) = fixture(0, true);
    let shared = hub_for(h);
    let mut hub = lock(&shared.0);
    hub.consumers[0].attached = true;
    hub.retain_shared_intents(Consumer::Base, vec![address(first)], now);
    hub.retain_shared_intents(Consumer::Base, vec![address(second)], now + Duration::from_secs(1))
}
#[test]
fn waiting_dials_are_tried_oldest_first() {
    assert_eq!(dial_order(200, 100), [address(200), address(100)]);
}
#[test]
fn waiting_dials_are_tried_oldest_first_control() {
    assert_eq!(dial_order(100, 200), [address(100), address(200)]);
}
