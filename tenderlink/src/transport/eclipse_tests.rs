//! Who holds the connection slots while an attacker, honest peers and finalizers compete for them.

use super::*;
use crate::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, MAGIC2_APP_CROSSLINK,
    new_keypair_from_connect_magic1,
};
use rand::{Rng, SeedableRng, seq::{IndexedRandom, IteratorRandom}};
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
    eprintln!("{same} same, {local} local");
    assert!(same > 10_000 && local > 100, "seed {seed}: {same} same, {local} local");
    for ip in ["::1", "::ffff:127.0.0.1", "::ffff:10.1.2.3", "::ffff:192.168.0.9", "::ffff:172.20.0.2", "fd00::1", "fe80::1"] {
        assert_eq!(address_group(ip.parse().unwrap()), None, "{ip}");
    }
}

fn session(rng: &mut impl Rng) -> [u8; 64] {
    rng.random::<[u8; 32]>().repeat(2).try_into().unwrap()
}

/// Peers were connected first, one to an address group, some of them proved finalizers. However
/// fast an attacker then opens, drops and re-handshakes connections, it displaces at most one of
/// them for each address group it has, none that is kept as a finalizer, and never holds more than
/// its groups' shares. Once its connections are past the grace, a newcomer finds a slot.
#[test]
fn fuzz_an_attacker_displaces_one_peer_per_address_group() {
    let (seed, mut rng) = fuzz_rng();
    let (mut displaced, mut started_full, mut ended_full) = (0, 0, 0);
    for _ in 0..200 {
        let slots = rng.random_range(8..=64);
        let (mut handle, _pump) = node(slots, 32);
        let mut now = Instant::now();
        let attacker_groups = rng.random_range(1..=6u16);
        let pace = rng.random_range(1..4_000);
        let rehandshakes = if rng.random_bool(0.5) { 0.0 } else { rng.random_range(0.0..0.3) };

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
            let hostile: Vec<STPAddress> =
                handle.peers.iter().filter(|(key, _)| !honest.contains(key)).map(|(_, s)| s.address.clone()).collect();
            for peer in hostile.iter().filter(|_| rng.random_bool(rehandshakes)).collect::<Vec<_>>() {
                assert!(connect(&mut handle, peer, session(&mut rng), now), "seed {seed}");
            }
            let attacker = address(in_group(rng.random_range(0..attacker_groups), &mut rng), &mut rng);
            connect(&mut handle, &attacker, session(&mut rng), now);
            drop_closed(&mut handle);
            let left = honest.iter().filter(|key| handle.is_connected(**key)).count();
            assert!(left >= least, "seed {seed}: {left} of {} left, {attacker_groups} hostile groups, {slots} slots", honest.len());
            assert!(kept.iter().all(|key| handle.is_connected(*key)), "seed {seed}: a kept finalizer was displaced");
            let hostile = handle.peers.len() - left;
            assert!(hostile <= usize::from(attacker_groups) * group_share(slots), "seed {seed}: {hostile} hostile of {slots}");
        }
        displaced += honest.iter().filter(|key| !handle.is_connected(**key)).count();

        now += EVICTION_GRACE;
        let hostile: Vec<STPAddress> =
            handle.peers.iter().filter(|(key, _)| !honest.contains(key)).map(|(_, s)| s.address.clone()).collect();
        for peer in &hostile {
            connect(&mut handle, peer, session(&mut rng), now);
        }
        let newcomer = address(in_group(200, &mut rng), &mut rng);
        ended_full += usize::from(handle.peers.len() == slots);
        assert!(connect(&mut handle, &newcomer, session(&mut rng), now), "seed {seed}: a newcomer was kept out");
    }
    eprintln!("{displaced} displaced, {started_full} started full, {ended_full} ended full");
    assert!(displaced > 150 && started_full > 50 && ended_full > 60, "seed {seed}");
}

/// Random connections, dials, proofs, losses and waits against the rules restated here.
#[test]
fn fuzz_connection_slots() {
    let (seed, mut rng) = fuzz_rng();
    let (mut inbound_evictions, mut outbound_evictions, mut group_evictions) = (0, 0, 0);
    let (mut rehandshaken_evictions, mut known_past_fresh) = (0, 0);
    let (mut finalizer_dials, mut other_dials, mut group_dials) = (0, 0, 0);
    let (mut refused_inbound, mut refused_outbound, mut refused_group) = (0, 0, 0);
    for _ in 0..300 {
        let limits = [rng.random_range(0..=24), rng.random_range(1..=24)];
        let (mut handle, _pump) = node(limits[0], limits[1]);
        let groups = if rng.random_bool(0.3) { rng.random_range(1..=4u16) } else { rng.random_range(1..=40) };
        let peers: Vec<STPAddress> = (0..rng.random_range(10..120))
            .map(|_| {
                let ip = if rng.random_bool(0.1) { Ipv6Addr::LOCALHOST } else { in_group(rng.random_range(0..groups), &mut rng) };
                address(ip, &mut rng)
            })
            .collect();
        handle.configured = peers.iter().filter(|_| rng.random_bool(0.03)).map(|a| a.connection_key()).collect();
        let mut now = Instant::now();
        // When each peer took its slot, and when its present session began.
        let mut since: HashMap<ConnectionKey, (Instant, Instant)> = HashMap::new();

        for _ in 0..400 {
            now += Duration::from_millis(rng.random_range(0..6_000));
            let action = rng.random_range(0..10);
            let mut peer = peers.choose(&mut rng).unwrap();
            // Our own dials would seldom be answered if a random peer connected each time.
            if action < 5 && rng.random_bool(0.4) {
                peer = peers.iter().filter(|a| handle.connecting.contains_key(&a.connection_key())).choose(&mut rng).unwrap_or(peer);
            }
            let key = peer.connection_key();
            let before: HashMap<ConnectionKey, (bool, PeerTier, bool)> =
                handle.peers.iter().map(|(key, s)| (*key, (s.inbound, s.tier, s.is_connected()))).collect();
            let kept = [handle.protected(false), handle.protected(true)];
            match action {
                0..5 => {
                    let inbound = !handle.connecting.contains_key(&key);
                    let accepted = connect(&mut handle, peer, session(&mut rng), now);
                    let gone: Vec<_> = before.iter().filter(|(key, p)| p.2 && !handle.is_connected(**key)).map(|(key, _)| *key).collect();
                    if before.contains_key(&key) {
                        assert!(accepted && gone.is_empty(), "seed {seed}: a new session changed who holds slots");
                        since.get_mut(&key).unwrap().1 = now;
                    } else {
                        let slots = limits[usize::from(!inbound)];
                        let configured = handle.configured.contains(&key);
                        let worth = handle.finalizer_addresses.get(&key).copied().unwrap_or_default();
                        let known = configured || worth > PeerTier::Other;
                        let others = || before.iter().filter(|(_, p)| p.0 == inbound).map(|(key, p)| (*key, p.1));
                        let unkept = || others().filter(|(key, _)| !kept[usize::from(inbound)].contains(key));
                        let group_size = |key: ConnectionKey| {
                            let group = address_group(key.ip);
                            let same = unkept().filter(|(other, _)| address_group(other.ip) == group).count();
                            if group.is_none() { 1 } else { same + usize::from(address_group(peer.ip) == group) }
                        };
                        let group_full = inbound && !known && group_size(key) > group_share(slots);
                        let full = others().count() >= slots;
                        let may_go = |other: &ConnectionKey| {
                            let (slot, session) = since[other];
                            let from = if handle.finalizer_addresses.contains_key(other) { session } else { slot };
                            before[other].2 && now - from >= EVICTION_GRACE
                        };
                        let rivals: Vec<_> = unkept()
                            .filter(|(other, _)| !group_full || address_group(other.ip) == address_group(key.ip))
                            .filter(|(_, tier)| inbound || configured || *tier < worth)
                            .collect();
                        // Whether `a` goes before `b` whatever their ages.
                        let before_by_rule = |a: &(ConnectionKey, PeerTier), b: &(ConnectionKey, PeerTier)| {
                            a.1 < b.1 || (a.1 == b.1 && group_size(a.0) > group_size(b.0))
                        };

                        assert!(gone.len() <= 1, "seed {seed}: {gone:?}");
                        assert_eq!(accepted, !(full || group_full) || gone.len() == 1, "seed {seed}");
                        assert!(gone.is_empty() || full || group_full, "seed {seed}: evicted with a slot free");
                        if let Some(victim) = gone.first() {
                            let victim = rivals.iter().find(|(other, _)| other == victim);
                            let victim = victim.unwrap_or_else(|| panic!("seed {seed}: evicted a peer that was to stay"));
                            assert!(may_go(&victim.0), "seed {seed}: evicted before it could prove itself");
                            for other in &rivals {
                                let sooner = before_by_rule(other, victim);
                                assert!(!sooner || (known && !may_go(&other.0)), "seed {seed}: {other:?} should have gone before {victim:?}");
                                let equal = !sooner && !before_by_rule(victim, other);
                                assert!(!equal || !may_go(&other.0) || since[&other.0].0 <= since[&victim.0].0, "seed {seed}: {other:?} is newer than {victim:?}");
                            }
                            known_past_fresh += usize::from(rivals.iter().any(|other| before_by_rule(other, victim)));
                            rehandshaken_evictions += usize::from(now - since[&victim.0].1 < EVICTION_GRACE);
                            group_evictions += usize::from(!full);
                            *if inbound { &mut inbound_evictions } else { &mut outbound_evictions } += 1;
                        } else if !accepted {
                            for other in rivals.iter().filter(|(other, _)| may_go(other)) {
                                let sooner = rivals.iter().any(|first| before_by_rule(first, other));
                                assert!(sooner && !known, "seed {seed}: refused, though {other:?} could go");
                            }
                            refused_group += usize::from(!full);
                            *if inbound { &mut refused_inbound } else { &mut refused_outbound } += 1;
                        }
                    }
                }
                5..7 => {
                    let skipped = handle.stats.dials_past_group_share;
                    let pending = handle.connecting.len();
                    handle.initiate(peer.clone(), now);
                    group_dials += handle.stats.dials_past_group_share - skipped;
                    if handle.connecting.len() > pending {
                        let finalizer = |key: &&ConnectionKey| handle.finalizer_addresses.contains_key(key);
                        let live = || handle.peers.iter().filter(|(_, s)| !s.inbound);
                        if finalizer(&&key) {
                            let held = live().filter(|(_, s)| s.tier > PeerTier::Other).count();
                            assert!(held + handle.connecting.keys().filter(finalizer).count() <= finalizer_share(limits[1]), "seed {seed}");
                            finalizer_dials += 1;
                        } else {
                            let others = || handle.connecting.keys().filter(|key| !finalizer(key));
                            assert!(live().count() + others().count() <= limits[1], "seed {seed}");
                            let shares = |key: &&ConnectionKey| {
                                address_group(key.ip) == address_group(peer.ip) && !handle.configured.contains(key) && !kept[0].contains(key)
                            };
                            let in_group = live().map(|(key, _)| key).filter(shares).count() + others().filter(shares).count();
                            let limited = address_group(key.ip).is_some() && !handle.configured.contains(&key);
                            assert!(!limited || in_group <= group_share(limits[1]), "seed {seed}: {in_group} dials in one group");
                            other_dials += 1;
                        }
                    }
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
                }
                8 => {
                    let reason = if rng.random_bool(0.5) { DisconnectReason::TimedOut } else { DisconnectReason::Replaced };
                    handle.handle_event(Event::Disconnected { peer: key, reason }, &mut SessionMessages::new(), now);
                }
                _ => handle.connecting.retain(|_, since| now - *since < Duration::from_secs(60)),
            }
            drop_closed(&mut handle);
            since.retain(|key, _| handle.peers.contains_key(key));
            for key in handle.peers.keys() {
                since.entry(*key).or_insert((now, now));
            }
            for (inbound, limit) in [(true, limits[0]), (false, limits[1])] {
                let held = handle.peers.values().filter(|s| s.inbound == inbound).count();
                assert!(held <= limit, "seed {seed}: {held} of {limit}, inbound {inbound}");
            }
        }
    }
    eprintln!(
        "evictions: {inbound_evictions} inbound, {outbound_evictions} outbound, {group_evictions} for a full group, \
         {rehandshaken_evictions} after a new handshake, {known_past_fresh} past a fresh group; \
         dials: {finalizer_dials} to finalizers, {other_dials} to others, {group_dials} past a group's share; \
         refused: {refused_inbound} inbound, {refused_outbound} outbound, {refused_group} for a full group",
    );
    assert!(inbound_evictions > 5_000 && outbound_evictions > 400 && group_evictions > 400, "seed {seed}");
    assert!(rehandshaken_evictions > 300 && known_past_fresh > 100, "seed {seed}");
    assert!(finalizer_dials > 1_000 && other_dials > 1_500 && group_dials > 300, "seed {seed}");
    assert!(refused_inbound > 3_000 && refused_outbound > 200 && refused_group > 100, "seed {seed}");
}

#[path = "../../../formal/consensus/admission/slots.rs"]
mod slots;

#[test]
fn slot_decisions_match_finite_relation() {
    use slots::{Room, Seat};
    use PeerTier::*;
    let tiers = [Other, NextRoster, CurrentRoster];
    let (mut h, _pump) = node(3, 3);
    let mut rng = ChaCha20Rng::seed_from_u64(342);
    let a: Vec<_> = [0, 0, 1, 0].map(|g| address(in_group(g, &mut rng), &mut rng)).into();
    let k: Vec<_> = a.iter().map(STPAddress::connection_key).collect();
    let start = Instant::now();
    let now = start + EVICTION_GRACE + Duration::from_secs(2);
    let mut coverage = [0usize; 6];
    for n in 0..27 {
        for mask in 0..8 {
            for owner in 0..4 {
                let live: Vec<_> = (0..3).map(|i| Seat {
                    group: usize::from(i == 2),
                    role: n / [1, 3, 9][i] % 3,
                    operator: owner == i,
                    eligible: mask & (1 << i) != 0,
                }).collect();
                for inbound in [false, true] {
                    for (role, operator) in [(0,false), (1,false), (2,false), (0,true)] {
                        h.peers.clear();
                        h.configured.clear();
                        h.finalizer_addresses.clear();
                        for (i,p) in live.iter().enumerate() {
                            if p.operator { h.configured.insert(k[i]); }
                            h.peers.insert(k[i], PeerState {
                                address: a[i].clone(), handshake_hash: [1;64],
                                connected_at: if p.eligible { start + Duration::from_secs(i as u64) } else { now },
                                admitted_at: start + Duration::from_secs(i as u64),
                                outboxes: Default::default(), closing: false, inbound,
                                tier: tiers[p.role], reconnecting: !p.eligible && i != 2,
                            });
                            if i == 2 { h.finalizer_addresses.insert(k[i], NextRoster); }
                        }
                        if operator { h.configured.insert(k[3]); }
                        if role > 0 { h.finalizer_addresses.insert(k[3], tiers[role]); }
                        let held = h.protected(inbound);
                        for i in 0..3 {
                            assert_eq!(held.contains(&k[i]), slots::protected(&live, 3, i));
                        }
                        let want = slots::room(&live, 3, inbound, role, operator);
                        if !inbound { h.connecting.insert(k[3], now); }
                        let accepted = connect(&mut h, &a[3], [2;64], now);
                        assert_eq!(accepted, want != Room::Refuse, "{live:?} {want:?}");
                        for i in 0..3 {
                            assert_eq!(h.peers[&k[i]].closing, want == Room::Replace(i));
                        }
                        coverage[match want { Room::Replace(i) => i, Room::Refuse => 3, Room::Free => unreachable!() }] += 1;
                    }
                }
            }
        }
    }
    // Distinct pending key in the candidate prefix. Exercise both sides
    // of the global cap, total outbound cap and prefix rounding boundary.
    h.peers.clear();
    for cap in [1, 2, 8, 9] {
        h.limits.max_outbound_connections = cap;
        for bits in 0usize..32 {
            let flag = |i: usize| bits & (1usize << i) != 0usize;
            let pending = (true, flag(0), flag(1));
            h.limits.max_pending_connects = 1 + usize::from(flag(2));
            h.configured.clear();
            h.finalizer_addresses.clear();
            h.connecting.clear();
            h.pending_connects.clear();
            for (i, f, c) in [(0, flag(0), flag(1)), (3, flag(3), flag(4))] {
                if f { h.finalizer_addresses.insert(k[i], CurrentRoster); }
                if c { h.configured.insert(k[i]); }
            }
            h.connecting.insert(k[0], now);
            let want = slots::dial(&[], cap, h.limits.max_pending_connects, pending, flag(3), flag(4));
            h.initiate(a[3].clone(), now);
            h.initiate(a[3].clone(), now);
            assert_eq!(h.connecting.contains_key(&k[3]), want);
            assert_eq!(h.pending_connects.len(), usize::from(want));
            coverage[4 + usize::from(want)] += 1;
        }
    }
    assert_eq!(coverage.iter().sum::<usize>(), 7040);
    assert!(coverage.iter().all(|&n| n > 0), "{coverage:?}");
}

#[test]
fn slot_history_and_session_proof_have_different_lifetimes() {
    use PeerTier::*;
    let mut rng = ChaCha20Rng::seed_from_u64(343);
    let first = address(in_group(0, &mut rng), &mut rng);
    let next = address(in_group(0, &mut rng), &mut rng);
    let key = first.connection_key();
    for advertised in [false, true] {
        let (mut h, _pump) = node(2, 2);
        let start = Instant::now();
        let now = start + EVICTION_GRACE;
        let addresses = || if advertised { HashMap::from([(key, CurrentRoster)]) } else { HashMap::new() };
        assert!(connect(&mut h, &first, [1;64], start));
        h.set_finalizers(&[(key, [1;64], CurrentRoster)], addresses());
        assert!(h.protected(true).contains(&key));
        assert!(connect(&mut h, &first, [2;64], now));
        h.set_finalizers(&[(key, [1;64], CurrentRoster)], addresses());
        assert!(!h.protected(true).contains(&key));
        assert_eq!(h.peers[&key].admitted_at, start);
        assert_eq!(h.peers[&key].connected_at, now);
        // Same prefix at its limit despite a free total slot. A known
        // finalizer address gets fresh grace even before a new proof.
        let expected = slots::room(&[slots::Seat {
            group: 0, role: 0, operator: false, eligible: !advertised,
        }], 2, true, 0, false);
        assert_eq!(connect(&mut h, &next, [3;64], now), expected == slots::Room::Replace(0));
        assert_eq!(h.peers[&key].closing, !advertised);
        let closed = if advertised { &next } else { &first };
        assert!(!connect(&mut h, closed, [4;64], now));
    }
}

#[test]
fn live_and_pending_dials_share_the_outbound_budget() {
    use PeerTier::*;
    let (mut h, _pump) = node(2, 2);
    let mut rng = ChaCha20Rng::seed_from_u64(344);
    let [live, pending, candidate] = [0, 1, 0].map(|g| address(in_group(g, &mut rng), &mut rng));
    let key = live.connection_key();
    let now = Instant::now();
    h.initiate(live.clone(), now);
    assert!(connect(&mut h, &live, [1;64], now));
    let mut outcomes = [0; 2];
    for cap in [1, 2, 3, 8, 9] {
        h.limits.max_outbound_connections = cap;
        for (role, tier) in [Other, NextRoster, CurrentRoster].into_iter().enumerate() {
            for flags in 0..16usize {
                let owner = flags & 1 != 0;
                let advertised = flags & 2 != 0;
                let known = flags & 4 != 0;
                let configured = flags & 8 != 0;
                h.configured.clear();
                h.connecting.clear();
                h.pending_connects.clear();
                h.finalizer_addresses.clear();
                h.peers.get_mut(&key).unwrap().tier = tier;
                if owner { h.configured.insert(key); }
                if configured { h.configured.insert(candidate.connection_key()); }
                if advertised { h.finalizer_addresses.insert(pending.connection_key(), NextRoster); }
                if known { h.finalizer_addresses.insert(candidate.connection_key(), CurrentRoster); }
                h.connecting.insert(pending.connection_key(), now);
                let seats = [slots::Seat { group: 0, role, operator: owner, eligible: false }];
                let want = slots::dial(&seats, cap, h.limits.max_pending_connects,
                                       (false, advertised, false), known, configured);
                h.initiate(candidate.clone(), now);
                assert_eq!(h.connecting.contains_key(&candidate.connection_key()), want);
                assert_eq!(h.pending_connects.len(), usize::from(want));
                assert!(h.is_connected(key));
                outcomes[usize::from(want)] += 1;
            }
        }
    }
    assert_eq!(outcomes.iter().sum::<usize>(), 240);
    assert!(outcomes.iter().all(|&n| n > 0));
}

#[path = "../../../formal/consensus/admission/inbox.rs"]
mod inbox;

#[test]
fn inbox_status_priority_matches_retention_relation() {
    use crate::engine::wire::{HELLO_TAG, STATUS_BYTES, STATUS_TAG, VERSION};
    use PeerTier::*;
    let (mut handle, _pump) = node(4, 4);
    let mut rng = ChaCha20Rng::seed_from_u64(345);
    let now = Instant::now();
    let peers = [0, 1, 2].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    for a in &peers {
        assert!(connect(&mut handle, a, [1; 64], now));
    }
    let mut hub = Hub { handle, consumers: Default::default(), redial: HashMap::new(),
        lock_times: Default::default(), dial_only: None };
    let bft = Consumer::Bft as usize;
    let mut outcomes = [0usize; 4];
    for roles in 0usize..27 {
        let tier = |i: usize| (roles / [1, 3, 9][i]) % 3;
        for (i, k) in keys.iter().enumerate() {
            hub.handle.peers.get_mut(k).unwrap().tier = [Other, NextRoster, CurrentRoster][tier(i)];
        }
        for flags in 0usize..32 {
            let incoming = if flags & 8 != 0 { 0 } else { 2 };
            let count_cap = if flags & 16 != 0 { 2 } else { 3 };
            for (sizes, spare) in [([2,3],0), ([STATUS_BYTES, 3],0),
                                    ([STATUS_BYTES, STATUS_BYTES],0), ([2,3],STATUS_BYTES)] {
                let cap = sizes[0] + sizes[1] + spare;
                for variant in 0..3 {
                    let mut status = vec![0; STATUS_BYTES];
                    status[0] = STATUS_TAG;
                    status[1] = VERSION;
                    if variant == 1 { status[1] ^= 1; }
                    if variant == 2 { status.pop(); }
                    let mut messages = SessionMessages::new();
                    let records = std::array::from_fn(|i| {
                        let key = [0,1,incoming][i];
                        let matching = flags & (1 << i) == 0;
                        let packet = if i == 2 { status.clone() } else { vec![HELLO_TAG; sizes[i]] };
                        let bytes = packet.len();
                        messages.push_back((keys[key], [if matching { 1 } else { 2 }; 64], packet));
                        inbox::Record { key, bytes, matching, tier: tier(key) }
                    });
                    let peer_cap = STATUS_BYTES;
                    let expected = inbox::retained(records, cap, count_cap, peer_cap, variant == 0);
                    hub.consumers[bft] = Default::default();
                    hub.consumers[bft].attached = true;
                    let limits = &mut hub.handle.limits;
                    limits.consumer_inbox_messages = count_cap;
                    limits.consumer_inbox_bytes = cap;
                    limits.consumer_inbox_peer_messages = 1;
                    limits.consumer_inbox_peer_bytes = peer_cap;
                    let drops = hub.handle.stats.inbox_dropped_bytes;
                    hub.route(messages.clone());
                    let actual = &hub.consumers[bft];
                    assert!(actual.inbox.iter().eq(expected.iter().map(|&i| &messages[i])));
                    let mut by_peer = HashMap::new();
                    for &i in &expected { by_peer.insert(keys[records[i].key], (1, records[i].bytes)); }
                    assert_eq!(actual.inbox_by_peer, by_peer);
                    let bytes: usize = expected.iter().map(|&i| records[i].bytes).sum();
                    assert_eq!(actual.inbox_bytes, bytes);
                    let offered: usize = records.iter().map(|r| r.bytes).sum();
                    assert_eq!(hub.handle.stats.inbox_dropped_bytes - drops, (offered - bytes) as u64);
                    outcomes[(0..3).find(|i| !expected.contains(i)).unwrap_or(3)] += 1;
                }
            }
        }
    }
    assert_eq!(outcomes.iter().sum::<usize>(), 10_368);
    assert!(outcomes.iter().all(|&n| n > 0));
}

#[test]
fn rotation_preserves_ordinary_positions_and_skips_missing_seeds() {
    let mut rng = ChaCha20Rng::seed_from_u64(346);
    let peers = [0, 1, 2, 3, 4].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    let mut rotation: seed_rotation::ConfiguredPeers =
        [keys[2], keys[0], keys[2], keys[1]].into_iter().collect();
    let check = |rotation: &seed_rotation::ConfiguredPeers, input: &[usize], expected: &[usize]| {
        let requests = input.iter().map(|&i| peers[i].clone()).collect();
        assert!(
            rotation
                .order(requests)
                .iter()
                .eq(expected.iter().map(|&i| &peers[i]))
        );
    };
    check(&rotation, &[3, 0, 4, 1, 2], &[3, 2, 4, 0, 1]);
    rotation.granted(&keys[2]);
    check(&rotation, &[2, 3, 1, 4, 0], &[0, 3, 1, 4, 2]);
    check(&rotation, &[2, 3, 1], &[1, 3, 2]);
    rotation.granted(&keys[4]);
    check(&rotation, &[2, 3, 0, 4, 0, 1], &[0, 3, 0, 4, 1, 2]);
    rotation.granted(&keys[0]);
    check(&rotation, &[0, 1, 2], &[1, 2, 0]);
    rotation.granted(&keys[1]);
    check(&rotation, &[0, 1, 2], &[2, 0, 1]);
}

#[test]
fn only_a_new_seed_reservation_advances_rotation() {
    let (mut h, _pump) = node(2, 1);
    let mut rng = ChaCha20Rng::seed_from_u64(347);
    let peers = [0, 1, 2].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    h.configured = keys.into_iter().collect();
    let now = Instant::now();
    let next = |h: &NetworkThreadHandle| h.configured.order(peers.to_vec())[0].connection_key();
    h.initiate(peers[0].clone(), now);
    assert_eq!(next(&h), keys[1]);
    h.initiate(peers[0].clone(), now);
    h.initiate(peers[1].clone(), now);
    assert_eq!(next(&h), keys[1]);
    assert_eq!(h.connecting.len(), 1);
    h.handle_event(
        Event::ConnectFailed {
            address: peers[0].clone(),
            reason: shielded_transport_pigeon::pump::ConnectFailure::TimedOut,
        },
        &mut SessionMessages::new(),
        now,
    );
    assert_eq!(next(&h), keys[1]);
    assert!(h.connecting.is_empty() && h.pending_connects.is_empty());
    h.service(NetworkThreadPush {
        initiate_connections: peers.to_vec(),
        ..Default::default()
    });
    assert_eq!(next(&h), keys[2]);
    assert_eq!(h.connecting.keys().copied().collect::<Vec<_>>(), [keys[1]]);
}

#[test]
fn configured_order_matches_cyclic_scan_for_short_request_lists() {
    let mut rng = ChaCha20Rng::seed_from_u64(348);
    let peers = [0, 1, 2, 3, 4].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    let mut checked = 0;
    // Keys 0..4 form the configured ring. Key 4 is ordinary.
    for cursor in 0..4 {
        let mut rotation: seed_rotation::ConfiguredPeers = keys[..4].iter().copied().collect();
        rotation.granted(&keys[(cursor + 3) % 4]);
        for len in 0..=5 {
            for mut word in 0..5usize.pow(len) {
                let requests: Vec<_> = (0..len).map(|_| {
                    let key = word % 5;
                    word /= 5;
                    key
                }).collect();
                let input = requests.iter().map(|&i| peers[i].clone()).collect();
                let output = rotation.order(input);
                let mut expected = (0..4).flat_map(|offset| {
                    let key = (cursor + offset) % 4;
                    requests.iter().copied().filter(move |&i| i == key)
                });
                assert_eq!(output.len(), requests.len());
                for (&original, actual) in requests.iter().zip(output) {
                    let id = if original == 4 { 4 } else { expected.next().unwrap() };
                    assert_eq!(actual, peers[id]);
                }
                assert!(expected.next().is_none());
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 15_624);
}

#[test]
fn configured_capacity_after_confirmed_release() {
    use shielded_transport_pigeon::pump::ConnectFailure;
    let (mut h, _pump) = node(8, 8);
    let mut rng = ChaCha20Rng::seed_from_u64(349);
    let now = Instant::now();
    let peers: Vec<_> = (0..11)
        .map(|g| address(in_group(g, &mut rng), &mut rng))
        .collect();
    let keys: Vec<_> = peers.iter().map(STPAddress::connection_key).collect();
    h.configured = keys[8..].iter().copied().collect();
    h.finalizer_addresses
        .insert(keys[1], PeerTier::CurrentRoster);
    h.finalizer_addresses.insert(keys[7], PeerTier::NextRoster);
    let mut outcomes = [0; 5];
    let mut checks = 0;
    for pending_limit in 1..=6 {
        for outbound_limit in 3..=8 {
            for flags in 0..18 {
                let cap = slots::Capacity {
                    pending_limit,
                    outbound_limit,
                    pending_finalizers: flags % 2,
                    borrowed_pending: flags / 2 % 3,
                    borrowed_live: flags / 6,
                };
                if !cap.fits(0, 0, 0) {
                    continue;
                }
                h.limits.max_pending_connects = pending_limit;
                h.limits.max_outbound_connections = outbound_limit;
                for x in 0..=cap.borrowed_pending {
                    for y in 0..=cap.borrowed_live {
                        h.peers.clear();
                        h.connecting.clear();
                        h.pending_connects.clear();
                        for i in 0..2 + cap.borrowed_live {
                            h.connecting.insert(keys[i], now);
                            assert!(connect(&mut h, &peers[i], [1; 64], now));
                        }
                        h.set_finalizers(
                            &[(keys[1], [1; 64], PeerTier::CurrentRoster)],
                            h.finalizer_addresses.clone(),
                        );
                        for i in (4..5 + cap.borrowed_pending).chain(7..7 + cap.pending_finalizers)
                        {
                            h.connecting.insert(keys[i], now);
                            h.pending_connects.push_back(peers[i].clone());
                        }
                        // External terminal events, never a claim that Rust
                        // initiates recall or that STP releases on a deadline.
                        for a in &peers[5..5 + x] {
                            h.handle_event(
                                Event::ConnectFailed {
                                    address: a.clone(),
                                    reason: ConnectFailure::TimedOut,
                                },
                                &mut SessionMessages::new(),
                                now,
                            );
                        }
                        for &peer in &keys[2..2 + y] {
                            h.handle_event(
                                Event::Disconnected {
                                    peer,
                                    reason: DisconnectReason::TimedOut,
                                },
                                &mut SessionMessages::new(),
                                now,
                            );
                        }
                        for grants in 1..=3 {
                            checks += 1;
                            let i = 7 + grants;
                            h.initiate(peers[i].clone(), now);
                            let admitted = h.connecting.contains_key(&keys[i]);
                            assert_eq!(
                                admitted,
                                cap.fits(grants, x, y),
                                "{cap:?} {x} {y} {grants}"
                            );
                            if cap.plan(grants) == Some((x, y)) {
                                assert!(admitted);
                                outcomes[usize::from(x > 0) + 2 * usize::from(y > 0)] += 1;
                            }
                            if !admitted {
                                outcomes[4] += 1;
                            }
                            assert!(h.is_connected(keys[0]) && h.is_connected(keys[1]));
                            assert_eq!(h.peers[&keys[1]].tier, PeerTier::CurrentRoster);
                            assert!(h.connecting.contains_key(&keys[4]));
                            assert_eq!(h.pending_connects.len(), h.connecting.len());
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checks, 3_120);
    assert!(outcomes.iter().all(|&n| n > 0), "{outcomes:?}");
}

#[test]
fn recovery_uses_only_unsent_ordinary_dials_and_holds_the_place_across_failure() {
    use shielded_transport_pigeon::pump::ConnectFailure;
    let mut rng = ChaCha20Rng::seed_from_u64(350);
    let peers = [0, 1, 2, 3, 4].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    let now = Instant::now();
    for handed_off in [false, true] {
        for enabled in [false, true] {
            let (mut h, _pump) = node(3, 3);
            h.limits.max_pending_connects = 3;
            h.configured = [keys[3], keys[4]].into_iter().collect();
            if enabled {
                h.recovery.configure(std::num::NonZeroUsize::new(1));
            }
            for a in &peers[..3] {
                h.initiate(a.clone(), now);
            }
            assert_eq!(h.pending_connects.len(), 3);
            if handed_off {
                h.flush_controls();
                assert!(h.pending_connects.is_empty());
            }
            h.initiate(peers[3].clone(), now);
            let recalled = enabled && !handed_off;
            assert_eq!(h.stats.seed_queue_recalls, u64::from(recalled));
            assert_eq!(h.connecting.contains_key(&keys[3]), recalled);
            assert_eq!(h.connecting.contains_key(&keys[2]), !recalled);
            assert_eq!(h.connecting.len(), 3);
            if !recalled {
                continue;
            }
            assert!(
                h.pending_connects
                    .iter()
                    .eq([&peers[0], &peers[1], &peers[3]])
            );
            h.flush_controls();
            h.handle_event(
                Event::ConnectFailed {
                    address: peers[3].clone(),
                    reason: ConnectFailure::TimedOut,
                },
                &mut SessionMessages::new(),
                now,
            );
            // Earlier ordinary refill cannot steal the place across a retry.
            h.initiate(peers[2].clone(), now);
            assert!(!h.connecting.contains_key(&keys[2]));
            h.initiate(peers[4].clone(), now);
            assert!(h.connecting.contains_key(&keys[4]));
            assert_eq!(h.stats.evicted, 0);
        }
    }
}

#[test]
fn recovery_recalls_at_most_one_live_peer_until_a_seed_connects() {
    use shielded_transport_pigeon::pump::ConnectFailure;
    let mut rng = ChaCha20Rng::seed_from_u64(351);
    let peers = [0, 1, 2, 3, 4, 5].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    let start = Instant::now();
    let mature = start + EVICTION_GRACE + Duration::from_secs(2);
    let mut decisions = [0usize; 2];
    for floor in 1..=3 {
        for roles in 0..27 {
            for flags in 0usize..8 {
                let (mut h, _pump) = node(3, 3);
                h.configured = [keys[3], keys[4]].into_iter().collect();
                h.recovery.configure(std::num::NonZeroUsize::new(floor));
                let mut ordinary = Vec::new();
                for i in 0..3 {
                    let when = start + Duration::from_secs(i as u64);
                    h.initiate(peers[i].clone(), when);
                    assert!(connect(&mut h, &peers[i], [1; 64], when));
                    let role = roles / [1, 3, 9][i] % 3;
                    let state = h.peers.get_mut(&keys[i]).unwrap();
                    state.tier = [
                        PeerTier::Other,
                        PeerTier::NextRoster,
                        PeerTier::CurrentRoster,
                    ][role];
                    if role == 0 {
                        if flags & (1 << i) == 0 {
                            ordinary.push(i);
                        } else {
                            h.finalizer_addresses.insert(keys[i], PeerTier::NextRoster);
                        }
                    }
                }
                h.initiate(
                    peers[3].clone(),
                    start + EVICTION_GRACE - Duration::from_millis(1),
                );
                assert!(h.connecting.is_empty());
                assert_eq!(h.stats.evicted, 0);
                h.initiate(peers[3].clone(), mature);
                let recall = ordinary.len() > floor;
                assert_eq!(h.stats.seed_live_recalls, u64::from(recall));
                assert_eq!(h.connecting.contains_key(&keys[3]), recall);
                decisions[usize::from(recall)] += 1;
                for i in 0..3 {
                    assert_eq!(
                        h.peers[&keys[i]].closing,
                        recall && ordinary.last() == Some(&i)
                    );
                }
                if !recall {
                    continue;
                }
                drop_closed(&mut h);
                h.handle_event(
                    Event::ConnectFailed {
                        address: peers[3].clone(),
                        reason: ConnectFailure::TimedOut,
                    },
                    &mut SessionMessages::new(),
                    mature,
                );
                h.initiate(peers[5].clone(), mature);
                assert!(h.connecting.is_empty());
                h.initiate(peers[4].clone(), mature);
                assert!(h.connecting.contains_key(&keys[4]));
                assert_eq!(h.stats.evicted, 1);
                assert!(connect(&mut h, &peers[4], [2; 64], mature));
                h.initiate(peers[3].clone(), mature);
                assert_eq!(h.stats.evicted, 1);
                assert!(!h.connecting.contains_key(&keys[3]));
                h.handle_event(
                    Event::Disconnected {
                        peer: keys[4],
                        reason: DisconnectReason::TimedOut,
                    },
                    &mut SessionMessages::new(),
                    mature,
                );
                h.initiate(peers[5].clone(), mature);
                assert!(h.connecting.contains_key(&keys[5]));
            }
        }
    }
    assert_eq!(decisions.iter().sum::<usize>(), 648);
    assert!(decisions.iter().all(|&n| n > 0));
}

#[test]
fn recovery_timeout_and_churn_do_not_authorize_a_second_recall() {
    let (mut h, _pump) = node(4, 3);
    let mut rng = ChaCha20Rng::seed_from_u64(352);
    let peers = [0, 1, 2, 3, 4].map(|g| address(in_group(g, &mut rng), &mut rng));
    let keys = peers.each_ref().map(STPAddress::connection_key);
    let start = Instant::now();
    h.configured = [keys[3]].into_iter().collect();
    h.recovery.configure(std::num::NonZeroUsize::new(1));
    // No prior eviction is needed. The first local grant still consumes the claim.
    for i in 0..2 {
        h.initiate(peers[i].clone(), start);
        assert!(connect(&mut h, &peers[i], [1; 64], start));
    }
    h.initiate(peers[3].clone(), start);
    h.flush_controls();
    // A finalizer may enter through its separate dial share. Once it
    // connects the live table is full again. The seed attempt keeps its place:
    // a started dial has STARTED_DIAL_TIMEOUT from the service that first saw it.
    h.finalizer_addresses.insert(keys[2], PeerTier::NextRoster);
    h.initiate(peers[2].clone(), start);
    assert!(connect(&mut h, &peers[2], [1; 64], start));
    let wanted = (0..3).map(|i| (peers[i].clone(), [1; 64])).collect();
    let now = start + h.limits.connect_timeout;
    h.service_sessions(
        NetworkThreadPush {
            wanted_connections: wanted,
            initiate_connections: vec![peers[4].clone(), peers[3].clone()],
            ..Default::default()
        },
        &HashMap::new(),
        now,
    );
    assert_eq!(h.connecting.len(), 1);
    assert_eq!(h.connecting[&keys[3]], start);
    assert_eq!(h.stats.seed_live_recalls, 0);
    assert_eq!(h.stats.seed_queue_recalls, 0);
    for &key in &keys[..3] {
        assert!(h.is_connected(key));
    }
}

#[test]
fn recovery_never_reclaims_a_finalizer_or_a_private_borrower() {
    let mut rng = ChaCha20Rng::seed_from_u64(353);
    let seed = address(in_group(0, &mut rng), &mut rng);
    let private = address(Ipv6Addr::LOCALHOST, &mut rng);
    let advertised = address(in_group(1, &mut rng), &mut rng);
    let now = Instant::now();
    let (mut h, _pump) = node(3, 2);
    h.limits.max_pending_connects = 2;
    h.configured = [seed.connection_key()].into_iter().collect();
    h.recovery.configure(std::num::NonZeroUsize::new(1));
    h.finalizer_addresses
        .insert(advertised.connection_key(), PeerTier::CurrentRoster);
    h.initiate(private.clone(), now);
    h.initiate(advertised.clone(), now);
    h.initiate(seed, now);
    assert!(h.pending_connects.iter().eq([&private, &advertised]));
    assert_eq!(h.stats.seed_queue_recalls, 0);
}

#[test]
fn recovery_leaves_the_only_pending_place_shared() {
    use shielded_transport_pigeon::pump::ConnectFailure;
    let mut rng = ChaCha20Rng::seed_from_u64(354);
    let seed = address(in_group(0, &mut rng), &mut rng);
    let other = address(in_group(1, &mut rng), &mut rng);
    let now = Instant::now();
    for advertised in [false, true] {
        let (mut h, _pump) = node(3, 3);
        h.limits.max_pending_connects = 1;
        h.configured = [seed.connection_key()].into_iter().collect();
        h.recovery.configure(std::num::NonZeroUsize::new(1));
        if advertised {
            h.finalizer_addresses
                .insert(other.connection_key(), PeerTier::CurrentRoster);
        }
        h.initiate(seed.clone(), now);
        assert!(h.connecting.contains_key(&seed.connection_key()));
        h.flush_controls();
        h.handle_event(
            Event::ConnectFailed {
                address: seed.clone(),
                reason: ConnectFailure::TimedOut,
            },
            &mut SessionMessages::new(),
            now,
        );
        h.initiate(other.clone(), now);
        assert!(h.connecting.contains_key(&other.connection_key()));
        h.initiate(seed.clone(), now);
        assert!(h.pending_connects.iter().eq([&other]));
        assert_eq!(h.stats.seed_queue_recalls, 0);
    }
}

#[test]
fn directional_slots_follow_live_churn_and_repeated_handshakes() {
    use slots::{DirectedSeat, Room, Seat};
    let mut rng = ChaCha20Rng::seed_from_u64(355);
    let mut coverage = [[0usize; 3]; 2];
    let mut pooled_errors = [0usize; 2];
    let mut departures = [0usize; 2];
    let mut handshakes = [0usize; 2];
    for capacity in [3, 8, 9] {
        for reverse in [false, true] {
            let (mut h, _pump) = node(capacity, capacity);
            let start = Instant::now();
            let mut live: Vec<(STPAddress, DirectedSeat)> = Vec::new();
            for inbound in [false, true] {
                for group in 0..capacity {
                    let a = address(in_group(group as u16, &mut rng), &mut rng);
                    let admitted = if reverse {
                        start
                    } else {
                        start + Duration::from_millis(group as u64)
                    };
                    if !inbound {
                        h.connecting.insert(a.connection_key(), admitted);
                    }
                    assert!(connect(&mut h, &a, [1; 64], admitted));
                    live.push((
                        a,
                        DirectedSeat {
                            seat: Seat {
                                group,
                                role: 0,
                                operator: false,
                                eligible: true,
                            },
                            inbound,
                        },
                    ));
                }
            }
            // Equal-age incumbents rank by key within each direction.
            if reverse {
                live.sort_by_key(|(a, _)| a.connection_key());
            }
            for step in 0..96 {
                let now = start + (EVICTION_GRACE + Duration::from_secs(1)) * (step + 1);
                // Repeated handshakes retain each incumbent's direction and slot age.
                for (a, p) in &live {
                    let key = a.connection_key();
                    let admitted = h.peers[&key].admitted_at;
                    assert!(connect(&mut h, a, [step as u8 + 2; 64], now));
                    assert_eq!(h.peers[&key].inbound, p.inbound);
                    assert_eq!(h.peers[&key].admitted_at, admitted);
                    handshakes[usize::from(p.inbound)] += 1;
                }
                let inbound = (step % 2 == 0) ^ reverse;
                if step % 7 == 0 {
                    if let Some(i) = live.iter().position(|(_, p)| p.inbound == inbound) {
                        let (a, _) = live.remove(i);
                        h.handle_event(
                            Event::Disconnected {
                                peer: a.connection_key(),
                                reason: DisconnectReason::TimedOut,
                            },
                            &mut SessionMessages::new(),
                            now,
                        );
                        departures[usize::from(inbound)] += 1;
                    }
                }
                let group = step as usize % 3;
                let operator = step % 5 == 0;
                let a = address(in_group(group as u16, &mut rng), &mut rng);
                let key = a.connection_key();
                if operator {
                    h.configured.insert(key);
                }
                let model: Vec<_> = live.iter().map(|(_, p)| *p).collect();
                let expected = slots::directional_room(&model, capacity, inbound, group, operator);
                // A single pooled table must disagree on admission in both directions.
                let mut pooled = model.clone();
                for peer in &mut pooled {
                    peer.inbound = inbound;
                }
                let wrong = slots::directional_room(&pooled, capacity, inbound, group, operator);
                if (expected == Room::Refuse) != (wrong == Room::Refuse) {
                    pooled_errors[usize::from(inbound)] += 1;
                }
                if !inbound {
                    h.connecting.insert(key, now);
                }
                assert_eq!(
                    connect(&mut h, &a, [step as u8 + 2; 64], now),
                    expected != Room::Refuse
                );
                for (i, (old, p)) in live.iter().enumerate() {
                    assert_eq!(
                        h.peers[&old.connection_key()].closing,
                        expected == Room::Replace(i)
                    );
                    if p.inbound != inbound {
                        assert!(h.is_connected(old.connection_key()));
                    }
                }
                coverage[usize::from(inbound)][match expected {
                    Room::Free => 0,
                    Room::Replace(_) => 1,
                    Room::Refuse => 2,
                }] += 1;
                if let Room::Replace(i) = expected {
                    live.remove(i);
                }
                if expected != Room::Refuse {
                    live.push((
                        a,
                        DirectedSeat {
                            seat: Seat {
                                group,
                                role: 0,
                                operator,
                                eligible: true,
                            },
                            inbound,
                        },
                    ));
                }
                drop_closed(&mut h);
                assert_eq!(h.peers.len(), live.len());
            }
        }
    }
    assert_eq!(coverage.iter().flatten().sum::<usize>(), 576);
    assert!(coverage.iter().flatten().all(|&n| n > 0), "{coverage:?}");
    assert!(pooled_errors.iter().all(|&n| n > 0), "{pooled_errors:?}");
    assert!(departures.iter().all(|&n| n > 0));
    assert!(handshakes.iter().all(|&n| n > 1000));
}

#[test]
fn recovery_waits_after_seed_loss_but_does_not_delay_a_free_place() {
    let mut rng = ChaCha20Rng::seed_from_u64(357);
    let [seed, a, b] = [1, 2, 3].map(|g| address(in_group(g, &mut rng), &mut rng));
    let start = Instant::now();
    let loss = start + EVICTION_GRACE;
    for (filled, local) in [(false, false), (true, false), (true, true)] {
        let (mut h, _pump) = node(2, 2);
        h.configured = [seed.connection_key()].into_iter().collect();
        h.recovery.configure(std::num::NonZeroUsize::new(1));
        for peer in [&a, &b].into_iter().take(if filled { 2 } else { 1 }) {
            h.initiate(peer.clone(), start);
            assert!(connect(&mut h, peer, [1; 64], start));
        }
        assert!(connect(&mut h, &seed, [2; 64], start));
        if local {
            h.close_at(seed.connection_key(), loss);
            h.close_at(seed.connection_key(), loss + Duration::from_secs(1));
        }
        h.handle_event(
            Event::Disconnected { peer: seed.connection_key(), reason: DisconnectReason::TimedOut },
            &mut SessionMessages::new(), loss + Duration::from_secs(u64::from(local)),
        );
        h.initiate(seed.clone(), loss + Duration::from_millis(9999));
        assert_eq!(h.connecting.contains_key(&seed.connection_key()), !filled);
        assert_eq!(h.stats.seed_live_recalls, 0);
        h.initiate(seed.clone(), loss + Duration::from_secs(10));
        assert!(h.connecting.contains_key(&seed.connection_key()));
        assert_eq!(h.stats.seed_live_recalls, u64::from(filled));
    }
}

#[test]
fn connectivity_distinguishes_occupied_visible_and_pending() {
    let mut rng = ChaCha20Rng::seed_from_u64(358);
    let [a,b,c] = [1,2,3].map(|g| address(in_group(g, &mut rng), &mut rng));
    let now = Instant::now();
    let (mut h, _pump) = node(3, 3);
    h.configured = [a.connection_key(), c.connection_key(), c.connection_key()].into_iter().collect();
    assert!(connect(&mut h, &a, [1;64], now));
    h.initiate(b.clone(), now);
    assert!(connect(&mut h, &b, [2;64], now));
    h.initiate(c.clone(), now);
    let initial = h.connectivity();
    assert_eq!(initial, Connectivity {
        inbound_groups: 1, outbound_groups: 1,
        inbound_occupied: 1, outbound_occupied: 1,
        configured: 2, visible_seeds: 1, pending_seeds: 1,
        queued: 1, pending: 1, ..Default::default()
    });
    h.handle_event(Event::Disconnected { peer: a.connection_key(), reason: DisconnectReason::NetworkChanged },
                   &mut SessionMessages::new(), now);
    h.flush_controls();
    assert_eq!(h.connectivity(), Connectivity {
        inbound_groups: 0, visible_seeds: 0, reconnecting: 1, queued: 0, ..initial
    });
}

#[test]
fn joint_dials_preserve_the_trial_and_count_overlapping_keys_once() {
    let now = Instant::now();
    let mut rng = ChaCha20Rng::seed_from_u64(359);
    let addresses: Vec<_> = (0..60)
        .map(|g| address(in_group(g, &mut rng), &mut rng))
        .collect();
    for cap in [28, 29, 32, 256] {
        for started in [false, true] {
            let (mut h, _pump) = node(32, 32);
            h.limits.max_pending_connects = cap;
            h.configured = addresses[31..36]
                .iter()
                .map(STPAddress::connection_key)
                .collect();
            for a in &addresses[35..52] {
                h.finalizer_addresses
                    .insert(a.connection_key(), PeerTier::NextRoster);
            }
            h.joint_policy = Some(Default::default());
            for a in &addresses[..31] {
                h.initiate(a.clone(), now);
            }
            if cap < 29 {
                assert!(h.connecting.is_empty());
                continue;
            }
            let places = 31.min(cap - 1);
            assert_eq!(h.connecting.len(), places);
            if started {
                h.flush_controls();
                assert!(h.pending_connects.is_empty());
            }
            for a in &addresses[31..52] {
                h.initiate(a.clone(), now);
                assert_eq!(h.connecting.len(), places);
            }
            let present = |a: &&STPAddress| h.connecting.contains_key(&a.connection_key());
            assert_eq!(
                addresses[..31].iter().filter(present).count(),
                places - if started { 0 } else { 20 }
            );
            assert_eq!(
                addresses[31..35].iter().filter(present).count(),
                if started { 0 } else { 4 }
            );
            assert_eq!(
                addresses[35..52].iter().filter(present).count(),
                if started { 0 } else { 16 }
            );
            assert_eq!(h.stats.borrowed_queue_recalls, if started { 0 } else { 20 });
            assert_eq!(h.stats.borrowed_live_recalls, 0);
        }
    }
}

#[test]
fn joint_dials_recall_only_after_grace_and_keep_failed_seed_places() {
    use shielded_transport_pigeon::pump::ConnectFailure;
    let start = Instant::now();
    let mut rng = ChaCha20Rng::seed_from_u64(360);
    let addresses: Vec<_> = (0..36)
        .map(|g| address(in_group(g, &mut rng), &mut rng))
        .collect();
    let (mut h, _pump) = node(32, 32);
    h.configured = addresses[31..35]
        .iter()
        .map(STPAddress::connection_key)
        .collect();
    h.joint_policy = Some(Default::default());
    for a in &addresses[..31] {
        h.initiate(a.clone(), start);
        assert!(connect(&mut h, a, [1; 64], start));
    }
    let loss = start + EVICTION_GRACE;
    h.recovery.lost_at = Some(loss);
    for a in &addresses[31..35] {
        h.initiate(a.clone(), loss + Duration::from_millis(9999));
    }
    assert!(h.connecting.is_empty());
    let now = loss + Duration::from_secs(10);
    for a in &addresses[31..35] {
        h.initiate(a.clone(), now);
    }
    assert_eq!(h.stats.borrowed_live_recalls, 4);
    assert!(h.connecting.is_empty(), "a close request has not released native capacity");
    h.flush_controls();
    let retired: Vec<_> = h.shared_leases.release_counts().into_iter().map(|(key, _)| key).collect();
    for peer in retired {
        h.handle_event(Event::Disconnected { peer, reason: shielded_transport_pigeon::pump::DisconnectReason::Local }, &mut SessionMessages::new(), now);
    }
    for a in &addresses[31..35] { h.initiate(a.clone(), now); }
    assert_eq!(h.connecting.len(), 4);
    for a in &addresses[31..35] {
        h.handle_event(
            Event::ConnectFailed {
                address: a.clone(),
                reason: ConnectFailure::TimedOut,
            },
            &mut SessionMessages::new(),
            now,
        );
    }
    h.initiate(addresses[35].clone(), now);
    assert!(h.connecting.is_empty());
    for a in &addresses[31..35] {
        h.initiate(a.clone(), now);
    }
    assert_eq!(h.connecting.len(), 4);
    assert_eq!(h.stats.borrowed_live_recalls, 4);
}

#[test]
fn joint_dials_match_minimum_release_relation() {
    use slots::{Grant, Joint};
    let (mut h, _pump) = node(32, 32);
    let mut rng = ChaCha20Rng::seed_from_u64(361);
    let addresses: Vec<_> = (0..33)
        .map(|g| address(in_group(g, &mut rng), &mut rng))
        .collect();
    let start = Instant::now();
    let seed = &addresses[32];
    h.configured = [seed.connection_key()].into_iter().collect();
    h.joint_policy = Some(Default::default());
    let mut counts = [0; 4];
    for pending in [25, 28, 31] {
        for live in 0..=31 {
            for queued in 0..=32 - live {
                for started in 0..=(32 - live - queued).min(2) {
                    for grace_elapsed in [false, true] {
                        h.limits.max_pending_connects = pending + 1;
                        h.peers.clear();
                        h.connecting.clear();
                        h.pending_connects.clear();
                        h.joint_seed_demand = 0;
                        for (i, a) in addresses.iter().take(live + queued + started).enumerate() {
                            h.connecting.insert(a.connection_key(), start);
                            if i < live {
                                assert!(connect(&mut h, a, [1; 64], start));
                            } else if i < live + queued {
                                h.pending_connects.push_back(a.clone());
                            }
                        }
                        let case = Joint {
                            outbound: 31,
                            pending,
                            minimum: 8,
                            live,
                            queued,
                            started,
                            grace_elapsed,
                        };
                        let before = h.connectivity();
                        h.initiate(
                            seed.clone(),
                            if grace_elapsed {
                                start + EVICTION_GRACE
                            } else {
                                start
                            },
                        );
                        let after = h.connectivity();
                        let granted = h.connecting.contains_key(&seed.connection_key());
                        let (decision, index) = match (
                            granted,
                            after.withdrawn - before.withdrawn,
                            after.recalled - before.recalled,
                        ) {
                            (true, 0, 0) => (Grant::Free, 0),
                            (true, 1, 0) => (Grant::Withdraw, 1),
                            (false, 0, 1) => {
                                // The relation selects a close, not a native release.
                                // Only a subsequent terminal event enables the grant.
                                let retired = h.shared_leases.release_counts();
                                assert_eq!(retired.len(), 1);
                                h.flush_controls();
                                h.handle_event(Event::Disconnected { peer: retired[0].0, reason: shielded_transport_pigeon::pump::DisconnectReason::Local }, &mut SessionMessages::new(), start + EVICTION_GRACE);
                                h.initiate(seed.clone(), start + EVICTION_GRACE);
                                assert!(h.connecting.contains_key(&seed.connection_key()));
                                (Grant::Close, 2)
                            },
                            (false, 0, 0) => (Grant::Blocked, 3),
                            other => panic!("unexpected side effect {other:?} {case:?}"),
                        };
                        assert_eq!(decision, case.grant(), "{case:?}");
                        counts[index] += 1;
                    }
                }
            }
        }
    }
    assert_eq!(counts.iter().sum::<usize>(), 9504);
    assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
}

#[test]
fn spare_trial_rechecks_current_donor_and_session_at_swap() {
    let mut rng = ChaCha20Rng::seed_from_u64(375);
    let peers: Vec<_> = (0..16).map(|g| address(in_group(g.max(1), &mut rng), &mut rng)).collect();
    let start = Instant::now();
    for case in 0..7 {
        let (mut h, _pump) = node(16, 16);
        h.joint_policy = Some(Default::default());
        for (i, p) in peers[..15].iter().enumerate() {
            h.initiate(p.clone(), start);
            assert!(connect(&mut h, p, [i as u8; 64], start));
        }
        let now = start + EVICTION_GRACE;
        let trial = &peers[15];
        assert!(!h.start_trial(trial, start));
        assert!(h.start_trial(trial, now));
        assert!(!h.start_trial(trial, now));
        assert!(connect(&mut h, trial, [15; 64], now));
        let donor = peers[0].connection_key();
        let key = trial.connection_key();
        let mut at = now + Duration::from_secs(30);
        match case {
            1 => { h.finalizer_addresses.insert(donor, PeerTier::NextRoster); }
            2 => { h.configured.insert(donor); }
            3 => { assert!(connect(&mut h, &peers[0], [40;64], now)); }
            4 => { at += Duration::from_millis(1); }
            5 => { assert!(connect(&mut h, trial, [41;64], now)); }
            _ => {}
        }
        assert_eq!(h.finish_trial([15;64], (case != 6).then_some([0;64]), at), case == 0);
        assert_eq!(h.is_connected(donor), case != 0);
        assert_eq!(h.is_connected(key), case == 0 || case == 5);
        assert!(h.trial.is_none());
    }
}
