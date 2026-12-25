//! Minimal actual-production capacity counterexample. Session/role state is
//! supplied as a synthetic precondition; no handshake or network timing is
//! fabricated. The real Hub and real joint_grant/initiate implementations run.
use super::*;
use shielded_transport_pigeon::stp::{new_keypair_from_connect_magic1, CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b};
use std::net::Ipv4Addr;

fn address(index: u8) -> STPAddress {
    STPAddress { ip: Ipv4Addr::new(45, index, 0, 1).to_ipv6_mapped(), port: 42042,
        magic1: CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, key: vec![index; 32] }
}
#[test]
fn established_reserved_seeds_and_ordinary_loans_can_exclude_an_excess_seed_forever() {
    let local = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let (mut handle, _) = NetworkThreadHandle::new_unstarted(vec![local], 0, None,
        (1_000_000, 512 * 1024, 8 << 20), TransportLimits { max_outbound_connections: 32,
            max_pending_connects: 32, ..Default::default() });
    let now = Instant::now();
    let admitted = now - EVICTION_GRACE - Duration::from_secs(1);
    let seed_addresses: Vec<_> = (1..=5).map(address).collect();
    handle.configured = seed_addresses.iter().map(|a| a.connection_key()).collect();
    handle.joint_policy = Some(capacity_plan::CapacityPolicy::default());
    let mut ordinary = Vec::new();
    for (index, tier) in (1..=4).map(|i| (i, PeerTier::Other))
        .chain((10..=25).map(|i| (i, PeerTier::CurrentRoster)))
        .chain((30..=40).map(|i| (i, PeerTier::Other))) {
        let a = address(index);
        let key = a.connection_key();
        if index >= 30 { ordinary.push(key); }
        handle.peers.insert(key, PeerState { address: a, handshake_hash: [index; 64],
            connected_at: admitted, admitted_at: admitted, outboxes: Default::default(),
            closing: false, inbound: false, tier, reconnecting: false });
    }
    let mut hub = Hub { handle, consumers: Default::default(), redial: Default::default(),
        lock_times: Default::default(), dial_only: None };
    let target = seed_addresses[4].connection_key();
    let initial: HashSet<_> = hub.handle.peers.keys().copied().collect();
    assert_eq!(initial.len(), 31); // + one reserved unused trial = global32
    assert_eq!(ordinary.len(), 11); // eight protected + three shared loans
    let plan = hub.handle.joint_plan(capacity_plan::CapacityPolicy::default()).unwrap();
    assert_eq!((plan.outbound.ordinary, plan.outbound.finalizers, plan.outbound.seeds,
        plan.outbound.replacement_trials), (8, 16, 4, 1));
    // Time and repeated eligible requests alone do not bypass !protected.
    for step in 0..=120 {
        hub.handle.initiate(seed_addresses[4].clone(), now + Duration::from_secs(step * 60));
        assert!(!hub.handle.connecting.contains_key(&target));
        assert!(hub.handle.pending_connects.is_empty());
        assert_eq!(hub.handle.peers.keys().copied().collect::<HashSet<_>>(), initial);
        assert!(hub.handle.peers.values().all(|p| p.is_connected()));
    }
    assert_eq!(hub.handle.stats.borrowed_live_recalls, 0);
    assert_eq!(hub.handle.stats.borrowed_queue_recalls, 0);
    // Nonvacuous control: one actual released shared ordinary place admits
    // the exact same configured key under the unchanged production function.
    hub.handle.peers.remove(&ordinary[0]);
    hub.handle.initiate(seed_addresses[4].clone(), now + Duration::from_secs(7_260));
    assert!(hub.handle.connecting.contains_key(&target));
    assert_eq!(hub.handle.pending_connects.len(), 1);
    assert_eq!(hub.handle.pending_connects[0].connection_key(), target);
    assert_eq!(hub.handle.peers.values().filter(|p| p.tier == PeerTier::CurrentRoster).count(), 16);
    assert_eq!(hub.handle.peers.keys().filter(|k| ordinary.contains(k)).count(), 10);
}
