//! Deterministic controller inputs. These snapshots are simulated authentication
//! assertions, not captured STP sessions or evidence of network timing.
use super::*;
use std::net::{Ipv4Addr, Ipv6Addr};
use tenderlink::{stp::new_keypair_from_connect_magic1_with_seed, transport::RecoverySession};

#[test]
fn corrupt_derived_cache_is_preserved_and_rebuilt_only_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("peers-v1");
    let corrupt = b"peer-records-v1 1\nnot a record\n";
    std::fs::write(&path, corrupt).unwrap();
    let seed = address(2);
    let peer = address(3);
    let mut manager = PeerManager::new(address(1), vec![seed.clone()], 0);
    manager
        .enable_memory_records(Default::default(), 1000)
        .unwrap();
    manager.authenticated_session_success(&peer, None, 1000);
    assert!(
        initialize_records(&mut manager, Some(path.clone()), Default::default(), 1000)
            .unwrap()
            .is_none()
    );
    assert!(manager
        .checkpoint_records()
        .unwrap()
        .snapshot(1000)
        .records
        .is_empty());
    manager.authenticated_session_success(&seed, None, 1000);
    assert!(!manager.verified_authenticated_misconduct(&seed, 1000));
    manager.authenticated_session_success(&peer, None, 1000);
    assert_eq!(
        manager
            .checkpoint_records()
            .unwrap()
            .snapshot(1000)
            .records
            .len(),
        1
    );
    manager.flush_records(1000).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), corrupt);
}

#[test]
fn blocked_derived_cache_parent_falls_back_without_touching_original() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("regular-file");
    std::fs::write(&blocker, b"preserve me").unwrap();
    let mut manager = PeerManager::new(address(1), vec![], 0);
    assert!(initialize_records(
        &mut manager,
        Some(blocker.join("peers-v1")),
        Default::default(),
        1000
    )
    .unwrap()
    .is_none());
    manager.authenticated_session_success(&address(3), None, 1000);
    manager.flush_records(1000).unwrap();
    assert_eq!(std::fs::read(blocker).unwrap(), b"preserve me");
}

fn address(id: u8) -> STPAddress {
    let key = new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, [id; 32]).unwrap();
    let mut a = STPAddress::from(Ipv6Addr::LOCALHOST, 40_000 + u16::from(id), &key);
    a.ip = Ipv4Addr::new(45, id, 1, 1).to_ipv6_mapped();
    a
}
fn fixture() -> (Controller, PeerManager, SharedTransport, Instant) {
    let key = new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, [1; 32]).unwrap();
    // This endpoint binds loopback; tests never ask it to dial public addresses.
    let transport = SharedTransport::with_bind_ip(
        vec![key],
        0,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        Default::default(),
        Ipv6Addr::LOCALHOST.into(),
    );
    let now = Instant::now();
    let mut manager = PeerManager::new(address(1), vec![], 0);
    manager
        .enable_memory_records(Default::default(), 1000)
        .unwrap();
    let controller = Controller {
        report: None,
        monitor: Recovery::new(now, Default::default()).unwrap(),
        previous: HashMap::new(),
        chosen: HashSet::new(),
        offers: HashMap::new(),
        writer: None,
        checkpoint: now,
        last_time: 1000,
        recovering: false,
        last_report: now,
        last_progress: false,
        promotions: 0,
        interval: Duration::from_secs(6),
    };
    (controller, manager, transport, now)
}
fn snapshot(address: STPAddress, id: u8, connected: Instant, outbound: bool) -> RecoverySession {
    RecoverySession {
        address,
        handshake: [id; 64],
        connected,
        outbound,
        // Simulated transport-acceptance premise, not captured wire evidence.
        accepted_dial: outbound.then_some(connected),
        ordinary: true,
        replaceable: outbound,
        trial: false,
    }
}
fn record(
    manager: &PeerManager,
    address: &STPAddress,
    _wall: u64,
) -> peer_networking::records::Record {
    let identity: [u8; 32] = address.key.as_slice().try_into().unwrap();
    // Inspect the process-local clone: an exported restart snapshot intentionally
    // clears good_since and cannot demonstrate continuity interruption.
    manager
        .checkpoint_records()
        .unwrap()
        .get(&identity)
        .unwrap()
        .clone()
}

#[test]
fn public_controller_honors_explicit_disable_and_requires_compatible_minima() {
    let mut manager = PeerManager::new(address(1), vec![], 0);
    let mut config = crate::config::Config::default();
    assert!(config.network_public_peer_policy.is_some());
    config.network_public_peer_policy = None;
    assert!(config.network_public_peer_policy.is_none());
    assert!(Controller::start(
        &mut manager,
        &config,
        &zebra_chain::parameters::Network::Mainnet,
        4
    )
    .unwrap()
    .is_none());
    config.ephemeral = true;
    let mut policy = crate::config::PublicPeerPolicy::default();
    policy.pending = 1;
    config.network_public_peer_policy = Some(policy);
    assert!(Controller::start(
        &mut manager,
        &config,
        &zebra_chain::parameters::Network::Mainnet,
        4
    )
    .is_err());
}

#[test]
fn independent_selection_requires_outbound_post_offer_connection_within_thirty_seconds() {
    for (age_ms, outbound, expected) in [
        (29_999, true, true),
        (30_000, true, false),
        (1, false, false),
        (0, true, true),
    ] {
        let (mut c, mut m, transport, start) = fixture();
        let a = address(2);
        c.offers.insert(a.clone(), start);
        let connected = start + Duration::from_millis(age_ms);
        c.observe_snapshot(
            &mut m,
            &transport,
            &HashMap::new(),
            false,
            vec![snapshot(a, 2, connected, outbound)],
            connected,
            1000,
        );
        assert_eq!(
            c.chosen.contains(&[2; 64]),
            expected,
            "age={age_ms}, outbound={outbound}"
        );
    }
    let (mut c, mut m, transport, start) = fixture();
    let a = address(2);
    c.offers.insert(a.clone(), start + Duration::from_secs(1));
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a, 2, start, true)],
        start + Duration::from_secs(2),
        1000,
    );
    assert!(!c.chosen.contains(&[2; 64]));
}

#[test]
fn outbound_flag_without_fresh_accepted_dial_cannot_supply_independent_selection() {
    for kind in 0..3 {
        let (mut controller, mut manager, transport, start) = fixture();
        let peer = address(2);
        controller.offers.insert(peer.clone(), start);
        let connected = start + Duration::from_secs(1);
        let mut observed = snapshot(peer, 2, connected, true);
        observed.accepted_dial = match kind {
            0 => None,
            1 => Some(start - Duration::from_millis(1)),
            _ => Some(connected + Duration::from_millis(1)),
        };
        controller.observe_snapshot(&mut manager, &transport, &HashMap::new(), false,
            vec![observed], connected, 1000);
        assert!(!controller.chosen.contains(&[2; 64]), "unsupported admission kind={kind}");
    }
}

#[test]
fn same_handshake_is_one_success_between_checkpoints_and_replacement_retires_choice() {
    let (mut c, mut m, transport, start) = fixture();
    let a = address(2);
    c.offers.insert(a.clone(), start);
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start,
        1000,
    );
    assert!(c.chosen.contains(&[2; 64]));
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start + Duration::from_secs(1),
        1001,
    );
    assert_eq!(record(&m, &a, 1001).last_success, 1000);
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a.clone(), 3, start + Duration::from_secs(2), true)],
        start + Duration::from_secs(2),
        1002,
    );
    assert!(!c.chosen.contains(&[2; 64]));
    assert!(!c.chosen.contains(&[3; 64]));
    assert_eq!(record(&m, &a, 1002).last_success, 1002);
}

#[test]
fn private_and_wrong_selector_snapshots_do_not_authenticate_records() {
    let (mut c, mut m, transport, start) = fixture();
    let mut private = address(2);
    private.ip = Ipv6Addr::LOCALHOST;
    let mut wrong = address(3);
    wrong.magic1 ^= 1;
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![
            snapshot(private, 2, start, true),
            snapshot(wrong, 3, start, true),
        ],
        start,
        1000,
    );
    assert!(c.previous.is_empty());
    assert!(m
        .checkpoint_records()
        .unwrap()
        .snapshot(1000)
        .records
        .is_empty());
}

#[test]
fn stale_or_repeated_commit_cannot_supply_three_recovery_windows() {
    let (mut c, mut m, transport, start) = fixture();
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![],
        start,
        1000,
    );
    let addresses = [address(2), address(3), address(4)];
    for (i, a) in addresses.iter().enumerate() {
        m.authenticated_session_success(a, Some([200 + (i % 2) as u8; 32]), 1000);
        c.offers.insert(a.clone(), start);
    }
    let request = start + Duration::from_secs(1);
    let mut peers = HashMap::new();
    for (i, a) in addresses.iter().enumerate() {
        let mut p = Peer::default();
        p.recovery_commit = Some(([2 + i as u8; 64], request));
        peers.insert(a.connection_key(), p);
    }
    for secs in [1, 20, 40, 60] {
        c.observe_snapshot(
            &mut m,
            &transport,
            &peers,
            true,
            addresses
                .iter()
                .enumerate()
                .map(|(i, a)| snapshot(a.clone(), 2 + i as u8, start, true))
                .collect(),
            start + Duration::from_secs(secs),
            1000 + secs,
        );
    }
    let d = c.monitor.tick(start + Duration::from_secs(60), false);
    assert_eq!(d.isolation.mode, isolation::Mode::Maximum);
    assert_eq!(d.isolation.consecutive_recovery_windows, 0);
    assert_eq!(d.isolation.useful_verified_links, 0);
    // Replacing the handshake cannot consume an old Peer recovery observation.
    c.observe_snapshot(
        &mut m,
        &transport,
        &peers,
        false,
        vec![snapshot(
            addresses[0].clone(),
            9,
            start + Duration::from_secs(61),
            true,
        )],
        start + Duration::from_secs(61),
        1061,
    );
    assert_eq!(
        c.monitor
            .tick(start + Duration::from_secs(61), false)
            .isolation
            .useful_verified_links,
        0
    );
}

#[test]
fn attributable_penalty_requires_observed_exact_session_and_timeouts_do_not_penalize() {
    let (mut c, mut m, transport, start) = fixture();
    let a = address(2);
    let wall = unix();
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start,
        wall,
    );
    c.penalize_impossible_chunk(&mut m, &a, [3; 64]);
    assert!(!m.record_penalized(&a, wall));
    let mut peers = HashMap::new();
    let mut p = Peer::default();
    p.requested_timeouts = 100;
    peers.insert(a.connection_key(), p);
    c.observe_snapshot(
        &mut m,
        &transport,
        &peers,
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start + Duration::from_secs(1),
        wall,
    );
    assert!(!m.record_penalized(&a, wall));
    c.penalize_impossible_chunk(&mut m, &a, [2; 64]);
    assert!(m.record_penalized(&a, wall));
    c.observe_snapshot(
        &mut m,
        &transport,
        &peers,
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start + Duration::from_secs(2),
        wall,
    );
    assert!(!c.previous.contains_key(&[2; 64]));
    assert_eq!(
        c.monitor
            .tick(start + Duration::from_secs(2), false)
            .isolation
            .live_links,
        0
    );
    // Snapshot omission and timeout produce no additional misconduct level.
    assert_eq!(record(&m, &a, wall).penalty_level, 1);
}

#[test]
fn three_fresh_controller_windows_recover_without_chain_progress_evidence() {
    let (mut c, mut m, transport, start) = fixture();
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![],
        start,
        1000,
    );
    let addresses = [address(2), address(3), address(4)];
    for (i, a) in addresses.iter().enumerate() {
        m.authenticated_session_success(a, Some([200 + (i % 2) as u8; 32]), 1000);
        c.offers.insert(a.clone(), start);
    }
    for window in 0..3 {
        let request_second = window * 20 + 1;
        let request = start + Duration::from_secs(request_second);
        let mut peers = HashMap::new();
        for (i, a) in addresses.iter().enumerate() {
            let mut p = Peer::default();
            p.recovery_commit = Some(([2 + i as u8; 64], request));
            peers.insert(a.connection_key(), p);
        }
        for secs in [request_second, (window + 1) * 20] {
            c.observe_snapshot(
                &mut m,
                &transport,
                &peers,
                false,
                addresses
                    .iter()
                    .enumerate()
                    .map(|(i, a)| snapshot(a.clone(), 2 + i as u8, start, true))
                    .collect(),
                start + Duration::from_secs(secs),
                1000 + secs,
            );
        }
        let d = c
            .monitor
            .tick(start + Duration::from_secs((window + 1) * 20), false);
        assert_eq!(
            d.isolation.mode,
            if window == 2 {
                isolation::Mode::Healthy
            } else {
                isolation::Mode::Maximum
            }
        );
        assert!(!d.isolation.chain_progress);
    }
}

#[test]
fn fresh_requested_commits_restore_recovery_after_session_turnover() {
    use super::super::block_observation::Request;

    // Authentication snapshots and successful commit verdicts are supplied premises.
    // Exercise the native Request guard and controller together, without asserting
    // socket delivery, actual-send causality, or execution of the block validator.
    let (mut c, mut m, transport, start) = fixture();
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![],
        start,
        1000,
    );
    let addresses = [address(2), address(3), address(4)];
    for (i, a) in addresses.iter().enumerate() {
        m.authenticated_session_success(a, Some([200 + (i % 2) as u8; 32]), 1000);
        c.offers.insert(a.clone(), start);
    }
    let observe = |c: &mut Controller, m: &mut PeerManager, peers: &HashMap<ConnectionKey, Peer>,
                   epoch: u8, admitted: Instant, secs: u64| {
        let now = start + Duration::from_secs(secs);
        let sessions = addresses.iter().enumerate()
            .map(|(i, a)| snapshot(a.clone(), epoch + i as u8, admitted, true)).collect();
        c.observe_snapshot(m, &transport, peers, false, sessions, now, 1000 + secs);
        c.monitor.tick(now, false)
    };
    // Publish only a changed native observation, as the commit owner does. The
    // controller consumes this Peer field; its production caller is not run here.
    let publish = |p: &mut Peer, request: Request, session: [u8; 64], trusted, success| {
        let before = p.latest_committed_request;
        request.committed(
            Some(session),
            trusted,
            success,
            &mut p.latest_committed_request,
        );
        if p.latest_committed_request != before {
            p.recovery_commit = Some((session, p.latest_committed_request.unwrap()));
        }
    };
    let mut peers = HashMap::new();
    let old_at = start + Duration::from_secs(1);
    for (i, a) in addresses.iter().enumerate() {
        let epoch = [2 + i as u8; 64];
        let mut peer = Peer::default();
        let request = Request::start(old_at, Some(epoch), false, false).unwrap();
        publish(
            &mut peer,
            request.completed(epoch).unwrap(),
            epoch,
            false,
            true,
        );
        assert_eq!(peer.recovery_commit, Some((epoch, old_at)));
        peers.insert(a.connection_key(), peer);
    }
    assert_eq!(observe(&mut c, &mut m, &peers, 2, start, 1).isolation.useful_verified_links, 3);
    // Let prior evidence expire through an empty window before replacing sessions.
    // Legitimate earlier-window responses are not inherited replacement credit.
    for secs in [20, 40] {
        observe(&mut c, &mut m, &peers, 2, start, secs);
    }
    let before_turnover = c.monitor.tick(start + Duration::from_secs(40), false);
    assert_eq!(before_turnover.isolation.consecutive_recovery_windows, 0);
    assert_eq!(before_turnover.isolation.mode, isolation::Mode::Maximum);
    let connected = start + Duration::from_secs(41);
    for a in &addresses {
        c.offers.insert(a.clone(), connected);
    }
    let replaced = observe(&mut c, &mut m, &peers, 9, connected, 41);
    assert_eq!(replaced.isolation.live_links, 3);
    assert_eq!(replaced.isolation.useful_verified_links, 0);
    assert_eq!(replaced.isolation.evidence_count, 0);
    assert_eq!(replaced.isolation.consecutive_recovery_windows, 0);
    assert_eq!(replaced.isolation.mode, isolation::Mode::Maximum);
    println!("RECOVERY_TURNOVER replaced live=3 useful=0 evidence=0 windows=0");

    for window in 0..3 {
        let secs = 41 + window * 20;
        let at = start + Duration::from_secs(secs);
        for (i, a) in addresses.iter().enumerate() {
            let old_epoch = [2 + i as u8; 64];
            let epoch = [9 + i as u8; 64];
            let peer = peers.get_mut(&a.connection_key()).unwrap();
            let before = (peer.latest_committed_request, peer.recovery_commit);
            let retired = Request::start(at, Some(old_epoch), false, false).unwrap();
            assert!(retired.completed(epoch).is_none());
            publish(peer, retired, epoch, false, true);
            assert_eq!(
                (peer.latest_committed_request, peer.recovery_commit),
                before
            );
            assert!(Request::start(at, Some(epoch), true, false).is_none());
            let fresh = Request::start(at, Some(epoch), false, false)
                .unwrap()
                .completed(epoch)
                .unwrap();
            for (trusted, success) in [(true, true), (false, false)] {
                publish(peer, fresh, epoch, trusted, success);
                assert_eq!(
                    (peer.latest_committed_request, peer.recovery_commit),
                    before
                );
            }
            publish(peer, fresh, epoch, false, true);
            assert_eq!(peer.latest_committed_request, Some(at));
            assert_eq!(peer.recovery_commit, Some((epoch, at)));
        }
        // The same observed requests can be sampled repeatedly without inventing
        // more identities, new evidence, or completed recovery windows.
        for _ in 0..2 {
            let d = observe(&mut c, &mut m, &peers, 9, connected, secs);
            assert_eq!(d.isolation.useful_verified_links, 3);
            assert_eq!(d.isolation.evidence_count, 3);
            assert_eq!(d.isolation.consecutive_recovery_windows, window as u8);
        }
        let end = 60 + window * 20;
        let d = observe(&mut c, &mut m, &peers, 9, connected, end);
        assert_eq!(d.isolation.consecutive_recovery_windows,
                   if window == 2 { 0 } else { (window + 1) as u8 });
        assert_eq!(
            d.isolation.mode,
            if window == 2 {
                isolation::Mode::Healthy
            } else {
                isolation::Mode::Maximum
            }
        );
        assert!(!d.isolation.chain_progress);
        println!(
            "RECOVERY_TURNOVER end={end} windows={} mode={:?} chain_progress=false",
            d.isolation.consecutive_recovery_windows, d.isolation.mode
        );
    }
    assert!(transport.recovery_sessions().is_empty());
}

#[test]
fn disconnected_handshake_interrupts_good_behavior_without_new_misconduct() {
    let (mut c, mut m, transport, start) = fixture();
    let a = address(2);
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(a.clone(), 2, start, true)],
        start,
        1000,
    );
    m.authenticated_record_good_behavior(&a, 1000);
    assert_eq!(record(&m, &a, 1000).good_since, Some(1000));
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![],
        start + Duration::from_secs(1),
        1001,
    );
    let r = record(&m, &a, 1001);
    assert_eq!(r.good_since, None);
    assert_eq!(r.penalty_level, 0);
    assert!(c.previous.is_empty());
}

#[test]
fn simulated_trial_expires_without_verified_commit_and_reports_no_live_promotion() {
    let (mut c, mut m, transport, start) = fixture();
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![],
        start,
        1000,
    );
    let a = address(2);
    let mut trial = snapshot(a.clone(), 2, start, true);
    trial.trial = true;
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![trial],
        start,
        1000,
    );
    assert_eq!(c.monitor.current_trial(), Some([2; 64]));
    let mut trial = snapshot(a, 2, start, true);
    trial.trial = true;
    c.observe_snapshot(
        &mut m,
        &transport,
        &HashMap::new(),
        false,
        vec![trial],
        start + Duration::from_secs(30),
        1030,
    );
    assert_eq!(c.monitor.current_trial(), None);
    assert_eq!(
        c.monitor
            .tick(start + Duration::from_secs(30), false)
            .released_trials,
        1
    );
    // The injected snapshots never created real transport sessions.
    assert_eq!(c.promotions, 0);
    assert!(transport.recovery_sessions().is_empty());
}

#[test]
fn controller_restart_restores_penalty_but_no_session_or_recovery_credit() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::config::Config {
        cache_dir: directory.path().to_owned(),
        ephemeral: false,
        network_public_peer_policy: Some(Default::default()),
        ..Default::default()
    };
    let network = zebra_chain::parameters::Network::Mainnet;
    let (_, _, transport, _) = fixture();
    let mut manager = PeerManager::new(address(1), vec![], 0);
    let mut controller = Controller::start(&mut manager, &config, &network, 0)
        .unwrap()
        .unwrap();
    let peer = address(2);
    let now = Instant::now();
    controller.observe_snapshot(
        &mut manager,
        &transport,
        &HashMap::new(),
        false,
        vec![snapshot(peer.clone(), 2, now, true)],
        now,
        unix(),
    );
    controller.penalize_impossible_chunk(&mut manager, &peer, [2; 64]);
    assert!(manager.record_penalized(&peer, unix()));
    controller.shutdown(&mut manager);

    config.check_public_peer_storage(&network).unwrap();
    let mut manager = PeerManager::new(address(1), vec![], 0);
    let mut restored = Controller::start(&mut manager, &config, &network, 0)
        .unwrap()
        .unwrap();
    assert!(manager.record_penalized(&peer, unix()));
    assert_eq!(record(&manager, &peer, unix()).penalty_level, 1);
    assert!(restored.chosen.is_empty() && restored.previous.is_empty());
    assert_eq!(
        restored
            .monitor
            .tick(Instant::now(), false)
            .isolation
            .useful_verified_links,
        0
    );
    restored.shutdown(&mut manager);
}

#[test]
fn timeout_diagnostic_never_crosses_the_observed_handshake() {
    let mut peer = Peer::default();
    peer.requested_timeouts = 100;
    assert_eq!(current_requested_timeouts(&peer, [2; 64]), 0);
    peer.requested_timeout_session = Some([1; 64]);
    assert_eq!(current_requested_timeouts(&peer, [2; 64]), 0);
    assert_eq!(current_requested_timeouts(&peer, [1; 64]), 100);
    peer.requested_timeout_session = Some([2; 64]);
    peer.requested_timeouts = 1;
    assert_eq!(current_requested_timeouts(&peer, [1; 64]), 0);
    assert_eq!(current_requested_timeouts(&peer, [2; 64]), 1);
}

/// Whether discovery dials a peer again after a session of `hours`, in a node outside recovery.
fn dials_again_after_a_session_of(hours: u64) -> bool {
    use rand::SeedableRng;
    let (mut c, mut m, transport, start) = fixture();
    let peer = address(2);
    let mut observe = |m: &mut PeerManager, seconds: u64, sessions| {
        c.observe_snapshot(
            m,
            &transport,
            &HashMap::new(),
            false,
            sessions,
            start + Duration::from_secs(seconds),
            1000 + seconds,
        );
    };
    for hour in 0..=hours {
        observe(&mut m, hour * 3600, vec![snapshot(peer.clone(), 2, start, true)]);
    }
    let dropped = hours * 3600 + 60;
    observe(&mut m, dropped, vec![]);
    m.update_record_time(1000 + dropped, false);
    let mut dials = Vec::new();
    m.select_peers(
        start + Duration::from_secs(dropped),
        &[],
        &mut rand::rngs::StdRng::seed_from_u64(342),
        &mut dials,
        &mut Vec::new(),
    );
    dials == [peer]
}

#[test]
fn peer_is_dialled_again_after_a_session_longer_than_the_preferred_age() {
    assert!(dials_again_after_a_session_of(48));
}

#[test]
fn peer_is_dialled_again_after_a_session_longer_than_the_preferred_age_control() {
    assert!(dials_again_after_a_session_of(1));
}
