//! Who holds the connection slots while an attacker, honest peers and finalizers compete for them.

use super::*;
use crate::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, MAGIC2_APP_CROSSLINK,
    new_keypair_from_connect_magic1,
};
use rand::{Rng, SeedableRng, seq::IndexedRandom};
use rand_chacha::ChaCha20Rng;
use shielded_transport_pigeon::pump::DisconnectReason;
use std::net::{Ipv4Addr, Ipv6Addr};

fn fuzz_rng() -> (u64, ChaCha20Rng) {
    let seed = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    (seed, ChaCha20Rng::seed_from_u64(seed))
}

fn node(inbound: usize, outbound: usize) -> (NetworkThreadHandle, Pump) {
    NetworkThreadHandle::new_unstarted(
        vec![new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap()],
        0,
        None,
        (1_000_000, 512 * 1024, 8 << 20),
        TransportLimits { max_inbound_connections: inbound, max_outbound_connections: outbound, ..Default::default() },
    )
}

fn address(ip: Ipv6Addr, rng: &mut impl Rng) -> STPAddress {
    STPAddress {
        ip,
        port: rng.random_range(1024..=u16::MAX),
        magic1: CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        key: (0..32).map(|_| rng.random()).collect(),
    }
}

/// A random address in public group `group`: even ones are IPv4 /16s, odd ones IPv6 /32s.
fn in_group(group: u16, rng: &mut impl Rng) -> Ipv6Addr {
    if group % 2 == 0 {
        Ipv4Addr::new(45, group as u8, rng.random(), rng.random()).to_ipv6_mapped()
    } else {
        let mut parts: [u16; 8] = rng.random();
        parts[0] = 0x2600;
        parts[1] = group;
        Ipv6Addr::from(parts)
    }
}

fn connect(handle: &mut NetworkThreadHandle, address: &STPAddress, session: [u8; 64], now: Instant) -> bool {
    let event = Event::Connected {
        peer: address.connection_key(),
        address: address.clone(),
        handshake_hash: session,
        magic2: MAGIC2_APP_CROSSLINK,
    };
    handle.handle_event(event, &mut SessionMessages::new(), now);
    handle.is_connected(address.connection_key())
}

/// What `flush_controls` does, without a running pump to drain its ring.
fn drop_closed(handle: &mut NetworkThreadHandle) {
    handle.peers.retain(|_, s| !s.closing);
    handle.pending_connects.clear();
}

#[test]
fn fuzz_address_groups_are_ipv4_16s_and_ipv6_32s() {
    let (seed, mut rng) = fuzz_rng();
    let (mut same, mut local) = (0, 0);
    for _ in 0..100_000 {
        let v4 = rng.random_bool(0.5);
        let bits: u128 = if v4 { 0xffff_0000_0000 | u128::from(rng.random::<u32>()) } else { rng.random() };
        let flip = rng.random_range(0..if v4 { 32 } else { 128 });
        let (a, b) = (Ipv6Addr::from(bits), Ipv6Addr::from(bits ^ (1 << flip)));
        let (Some(group_a), Some(group_b)) = (address_group(a), address_group(b)) else {
            local += 1;
            continue;
        };
        assert_eq!(group_a == group_b, flip < if v4 { 16 } else { 96 }, "seed {seed}: {a} {b}");
        same += usize::from(group_a == group_b);
    }
    assert!(same > 10_000 && local > 100, "seed {seed}: {same} same, {local} local");
    for ip in ["::1", "::ffff:127.0.0.1", "::ffff:10.1.2.3", "::ffff:192.168.0.9", "::ffff:172.20.0.2", "fd00::1", "fe80::1"] {
        assert_eq!(address_group(ip.parse().unwrap()), None, "{ip}");
    }
}

/// Peers were connected first, one to an address group, some of them proved finalizers. However
/// fast an attacker then opens and drops connections, it displaces at most one of them for each
/// address group it has, none that is kept as a finalizer, and never holds more than its groups'
/// shares.
#[test]
fn fuzz_an_attacker_displaces_one_peer_per_address_group() {
    let (seed, mut rng) = fuzz_rng();
    let (mut displaced, mut started_full) = (0, 0);
    for _ in 0..200 {
        let slots = rng.random_range(8..=64);
        let (mut handle, _pump) = node(slots, 32);
        let mut now = Instant::now();
        let attacker_groups = rng.random_range(1..=6u16);
        let pace = rng.random_range(1..4_000);

        let mut honest = Vec::new();
        let mut proved = Vec::new();
        let first = if rng.random_bool(0.5) { slots } else { rng.random_range(1..=slots) };
        started_full += usize::from(first == slots);
        for i in 0..first {
            let peer = address(in_group(100 + i as u16, &mut rng), &mut rng);
            assert!(connect(&mut handle, &peer, [i as u8; 64], now), "seed {seed}");
            if rng.random_bool(0.3) {
                let tier = *[PeerTier::NextRoster, PeerTier::CurrentRoster].choose(&mut rng).unwrap();
                proved.push((peer.connection_key(), [i as u8; 64], tier));
            }
            honest.push(peer.connection_key());
            now += Duration::from_millis(rng.random_range(1..5_000));
        }
        handle.set_finalizers(&proved, HashMap::new());
        let kept = handle.protected(true);
        assert_eq!(kept.len(), proved.len().min(finalizer_share(slots)), "seed {seed}");
        let least = honest.len().min(slots.saturating_sub(attacker_groups.into()));

        for _ in 0..1_000 {
            now += Duration::from_millis(rng.random_range(0..pace));
            if rng.random_bool(0.2) {
                handle.peers.retain(|key, _| honest.contains(key) || rng.random_bool(0.8));
            }
            let attacker = address(in_group(rng.random_range(0..attacker_groups), &mut rng), &mut rng);
            connect(&mut handle, &attacker, rng.random::<[u8; 32]>().repeat(2).try_into().unwrap(), now);
            drop_closed(&mut handle);
            let left = honest.iter().filter(|key| handle.is_connected(**key)).count();
            assert!(left >= least, "seed {seed}: {left} of {} left, {attacker_groups} hostile groups, {slots} slots", honest.len());
            assert!(kept.iter().all(|key| handle.is_connected(*key)), "seed {seed}: a kept finalizer was displaced");
            let hostile = handle.peers.len() - left;
            assert!(hostile <= usize::from(attacker_groups) * group_share(slots), "seed {seed}: {hostile} hostile of {slots}");
        }
        displaced += honest.iter().filter(|key| !handle.is_connected(**key)).count();
    }
    assert!(displaced > 50 && started_full > 50, "seed {seed}: {displaced} displaced, {started_full} started full");
}

/// Random connections, dials, proofs, losses and waits against the rules restated here.
#[test]
fn fuzz_connection_slots() {
    let (seed, mut rng) = fuzz_rng();
    let (mut evictions, mut group_evictions, mut finalizer_dials, mut group_dials, mut refused) = (0, 0, 0, 0, 0);
    for _ in 0..300 {
        let limits = [rng.random_range(0..=24), rng.random_range(1..=24)];
        let (mut handle, _pump) = node(limits[0], limits[1]);
        let groups = rng.random_range(1..=40u16);
        let peers: Vec<STPAddress> = (0..rng.random_range(10..120))
            .map(|_| {
                let ip = if rng.random_bool(0.1) { Ipv6Addr::LOCALHOST } else { in_group(rng.random_range(0..groups), &mut rng) };
                address(ip, &mut rng)
            })
            .collect();
        handle.configured = peers.iter().filter(|_| rng.random_bool(0.03)).map(|a| a.connection_key()).collect();
        let mut now = Instant::now();

        for _ in 0..400 {
            now += Duration::from_millis(rng.random_range(0..6_000));
            let peer = peers.choose(&mut rng).unwrap();
            let key = peer.connection_key();
            let before: HashMap<ConnectionKey, (bool, PeerTier, Instant)> =
                handle.peers.iter().map(|(key, s)| (*key, (s.inbound, s.tier, s.connected_at))).collect();
            let was_connected: Vec<_> = before.keys().filter(|key| handle.is_connected(**key)).copied().collect();
            let kept = [handle.protected(false), handle.protected(true)];
            let sizes = |inbound: bool| {
                let mut sizes: HashMap<u128, usize> = HashMap::new();
                for key in before.iter().filter(|(key, p)| p.0 == inbound && !kept[usize::from(inbound)].contains(key)).map(|(key, _)| key) {
                    if let Some(group) = address_group(key.ip) {
                        *sizes.entry(group).or_default() += 1;
                    }
                }
                sizes
            };
            match rng.random_range(0..10) {
                0..5 => {
                    let inbound = !handle.connecting.contains_key(&key);
                    let known = before.contains_key(&key);
                    let accepted = connect(&mut handle, peer, rng.random::<[u8; 32]>().repeat(2).try_into().unwrap(), now);
                    refused += usize::from(!accepted);
                    let gone: Vec<_> = was_connected.iter().filter(|key| !handle.is_connected(**key)).collect();
                    assert!(gone.len() <= usize::from(accepted && !known), "seed {seed}: {gone:?}");
                    if let [victim] = gone[..] {
                        let (victim_inbound, tier, since) = before[victim];
                        let sizes = sizes(inbound);
                        assert_eq!(victim_inbound, inbound, "seed {seed}");
                        assert!(!kept[usize::from(inbound)].contains(victim), "seed {seed}: evicted a kept peer");
                        assert!(now - since >= EVICTION_GRACE, "seed {seed}: evicted before it could prove itself");
                        let held = before.values().filter(|p| p.0 == inbound).count();
                        if held < limits[usize::from(!inbound)] {
                            assert_eq!(address_group(victim.ip), address_group(key.ip), "seed {seed}: slots were free");
                            group_evictions += 1;
                        } else if address_group(victim.ip) != address_group(key.ip) {
                            let size = |ip| address_group(ip).map_or(1, |group| sizes[&group]);
                            for (other, p) in &before {
                                let candidate = p.0 == inbound && !kept[usize::from(inbound)].contains(other);
                                assert!(
                                    !candidate || p.1 > tier || (p.1 == tier && size(other.ip) <= size(victim.ip)),
                                    "seed {seed}: {other:?} should have gone before {victim:?}",
                                );
                            }
                        }
                        evictions += 1;
                    }
                    let exempt = handle.configured.contains(&key) || handle.finalizer_addresses.contains_key(&key);
                    if let Some(group) = address_group(key.ip).filter(|_| accepted && inbound && !known && !exempt) {
                        let count = handle.peers.iter()
                            .filter(|(key, s)| s.inbound && !s.closing && address_group(key.ip) == Some(group) && !kept[1].contains(key))
                            .count();
                        let was = sizes(true).get(&group).copied().unwrap_or(0);
                        assert!(count <= was.max(group_share(limits[0])), "seed {seed}: {count} in one group of {}", limits[0]);
                    }
                }
                5..7 => {
                    let skipped = handle.stats.dials_past_group_share;
                    handle.initiate(peer.clone(), now);
                    group_dials += handle.stats.dials_past_group_share - skipped;
                    finalizer_dials += usize::from(handle.connecting.contains_key(&key) && handle.finalizer_addresses.contains_key(&key));
                    let to_finalizers = handle.connecting.keys().filter(|key| handle.finalizer_addresses.contains_key(key)).count();
                    assert!(handle.connecting.len() <= limits[1] + to_finalizers, "seed {seed}");
                }
                7 => {
                    // As the engine reports them: some live sessions, and addresses it remembers.
                    let mut proved = Vec::new();
                    let mut addresses = HashMap::new();
                    for peer in &peers {
                        if rng.random_bool(0.2) {
                            let tier = *[PeerTier::NextRoster, PeerTier::CurrentRoster].choose(&mut rng).unwrap();
                            addresses.insert(peer.connection_key(), tier);
                            if let Some(state) = handle.peers.get(&peer.connection_key()) {
                                proved.push((peer.connection_key(), state.handshake_hash, tier));
                            }
                        }
                    }
                    handle.set_finalizers(&proved, addresses);
                    handle.connecting.retain(|key, _| !handle.finalizer_addresses.contains_key(key));
                }
                8 => {
                    let event = Event::Disconnected { peer: key, reason: DisconnectReason::TimedOut };
                    handle.handle_event(event, &mut SessionMessages::new(), now);
                }
                _ => handle.connecting.retain(|_, since| now - *since < Duration::from_secs(60)),
            }
            drop_closed(&mut handle);
            for (inbound, limit) in [(true, limits[0]), (false, limits[1])] {
                let held = handle.peers.values().filter(|s| s.inbound == inbound).count();
                assert!(held <= limit, "seed {seed}: {held} of {limit}, inbound {inbound}");
            }
        }
    }
    assert!(
        evictions > 1_000 && group_evictions > 100 && finalizer_dials > 100 && group_dials > 100 && refused > 1_000,
        "seed {seed}: {evictions} evictions, {group_evictions} inside a group, {finalizer_dials} finalizer dials, \
         {group_dials} dials past a group's share, {refused} refused",
    );
}
