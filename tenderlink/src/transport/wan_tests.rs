//! Opt-in actual STP/Hub WAN fixture. No cloud credentials, consensus activation,
//! public peer discovery or real-chain finalizer claims. Printed keys are public.
use super::*;
use crate::engine::{self, HotKeys, PublicKey, Sig};
use ed25519_zebra::SigningKey;
use shielded_transport_pigeon::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::AtomicBool;

const REQUEST: u8 = 0xFA;
const RESPONSE: u8 = 0xFB;
const HEARTBEAT: u8 = 0xFC;
const PRESSURE: u8 = 0xFD;
const VERSION: u8 = 1;

#[derive(Clone)]
struct Remote {
    address: STPAddress,
    hot: Vec<u8>,
    role: String,
}
fn ip6(ip: IpAddr) -> Ipv6Addr {
    match ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        IpAddr::V6(ip) => ip,
    }
}
fn roles() -> Vec<String> {
    std::env::var("WAN_ROLES")
        .unwrap_or_else(|_| "ordinary,finalizer,silent,heartbeat".to_owned())
        .split(',')
        .map(|s| {
            assert!(matches!(
                s,
                "ordinary" | "finalizer" | "silent" | "heartbeat" | "pressure"
            ));
            s.to_owned()
        })
        .collect()
}
fn seconds(name: &str, default: u64) -> u64 {
    let value = std::env::var(name)
        .ok()
        .map(|s| s.parse().unwrap())
        .unwrap_or(default);
    assert!((1..=900).contains(&value), "{name} must be 1..900 seconds");
    value
}
impl Remote {
    fn line(&self) -> String {
        format!(
            "{},{},{},{},{}",
            self.address.ip,
            self.address.port,
            hex::encode(&self.address.key),
            hex::encode(&self.hot),
            self.role
        )
    }
    fn parse(line: &str) -> Self {
        let parts: Vec<_> = line
            .trim()
            .trim_start_matches("WAN_PEER ")
            .split(',')
            .collect();
        assert_eq!(
            parts.len(),
            5,
            "WAN peer needs IP,port,STP public key,tagged hot public key,role"
        );
        let role = parts[4].to_owned();
        assert!(matches!(
            role.as_str(),
            "ordinary" | "finalizer" | "silent" | "heartbeat" | "pressure" | "blackhole"
        ));
        let key = hex::decode(parts[2]).unwrap();
        assert_eq!(key.len(), 32);
        let hot = hex::decode(parts[3]).unwrap();
        assert!(PublicKey::from_bytes(&hot).is_some());
        Self {
            address: STPAddress {
                ip: ip6(parts[0].parse().unwrap()),
                port: parts[1].parse().unwrap(),
                magic1: CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                key,
            },
            hot,
            role,
        }
    }
}
struct Endpoint {
    remote: Remote,
    transport: SharedTransport,
    handle: ConsumerHandle,
    signer: SigningKey,
    connections: Vec<(STPAddress, [u8; 64])>,
    push: NetworkThreadPush,
    answered: HashMap<ConnectionKey, Instant>,
    heartbeat_at: Instant,
}
impl Endpoint {
    fn new(ip: IpAddr, port: u16, role: String) -> Self {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let signer = SigningKey::from(rand::random::<[u8; 32]>());
        let hot = HotKeys::from(&signer).public_key(0).unwrap().to_bytes();
        let remote = Remote {
            address: STPAddress::from(ip6(ip), port, &key),
            hot,
            role,
        };
        let transport =
            SharedTransport::new(vec![key], port, None, (1_000_000, 512 * 1024, 8 << 20));
        let handle = transport.attach(Consumer::Bft);
        Self {
            remote,
            transport,
            handle,
            signer,
            connections: Vec::new(),
            push: Default::default(),
            answered: HashMap::new(),
            heartbeat_at: Instant::now(),
        }
    }
    fn tick(&mut self, allowed: &HashSet<Ipv6Addr>) {
        self.push.wanted_connections = self
            .connections
            .iter()
            .filter(|(a, _)| allowed.contains(&a.ip))
            .cloned()
            .collect();
        let pull = self.handle.service(std::mem::take(&mut self.push)).unwrap();
        self.connections = pull.current_connections;
        let now = Instant::now();
        for (key, bytes) in pull.received_unreliable_messages {
            let Some((address, session)) = self
                .connections
                .iter()
                .find(|(a, _)| a.connection_key() == key)
            else {
                continue;
            };
            if !allowed.contains(&address.ip)
                || matches!(self.remote.role.as_str(), "silent" | "heartbeat")
            {
                continue;
            }
            if bytes.len() != 12
                || bytes[..2] != [REQUEST, VERSION]
                || self
                    .answered
                    .get(&key)
                    .is_some_and(|last| now.duration_since(*last) < Duration::from_millis(100))
            {
                continue;
            }
            self.answered.insert(key, now);
            let mut response = vec![RESPONSE, VERSION];
            response.extend_from_slice(&bytes[2..10]);
            response.extend_from_slice(session);
            response.extend_from_slice(&engine::runtime::hello_packet(
                HotKeys::from(&self.signer),
                session,
            ));
            self.push.send_unreliable.push((key, response));
            let burst = u16::from_le_bytes(bytes[10..12].try_into().unwrap()).min(16);
            for _ in 0..burst {
                self.push.send_unreliable.push((key, vec![PRESSURE; 256]));
            }
        }
        if self.remote.role == "heartbeat" && now >= self.heartbeat_at {
            for (address, _) in &self.connections {
                if allowed.contains(&address.ip) {
                    self.push
                        .send_unreliable
                        .push((address.connection_key(), vec![HEARTBEAT, VERSION]));
                }
            }
            self.heartbeat_at = now + Duration::from_millis(500);
        }
        self.answered.retain(|key, _| {
            self.connections
                .iter()
                .any(|(a, _)| a.connection_key() == *key)
        });
        let _ = &self.transport; // owns pump/dispatcher until this endpoint drops
    }
}
fn serve(
    mut endpoints: Vec<Endpoint>,
    allowed: HashSet<Ipv6Addr>,
    duration: Duration,
    stop: Arc<AtomicBool>,
) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
        for endpoint in &mut endpoints {
            endpoint.tick(&allowed);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("WAN_SERVER_DONE endpoints={}", endpoints.len());
}

#[test]
#[ignore = "explicit owned-node WAN endpoint; needs WAN_PUBLIC_IP and WAN_ALLOWED_IPS"]
fn wan_transport_server() {
    let ip: IpAddr = std::env::var("WAN_PUBLIC_IP")
        .expect("WAN_PUBLIC_IP required")
        .parse()
        .unwrap();
    let base: u16 = std::env::var("WAN_PORT")
        .unwrap_or_else(|_| "42042".to_owned())
        .parse()
        .unwrap();
    let allowed: HashSet<_> = std::env::var("WAN_ALLOWED_IPS")
        .expect("WAN_ALLOWED_IPS exact client source IPs required")
        .split(',')
        .map(|ip| ip6(ip.parse().unwrap()))
        .collect();
    assert!(!allowed.is_empty());
    let endpoints: Vec<_> = roles()
        .into_iter()
        .enumerate()
        .map(|(i, role)| Endpoint::new(ip, base.checked_add(i as u16).unwrap(), role))
        .collect();
    for endpoint in &endpoints {
        println!("WAN_PEER {}", endpoint.remote.line());
    }
    use std::io::Write;
    std::io::stdout().flush().unwrap();
    serve(
        endpoints,
        allowed,
        Duration::from_secs(seconds("WAN_SECONDS", 300)),
        Arc::new(AtomicBool::new(false)),
    );
}

fn fresh(remote: &Remote, bytes: &[u8], session: [u8; 64], nonce: u64) -> bool {
    if bytes.len() < 74
        || bytes[..2] != [RESPONSE, VERSION]
        || bytes[2..10] != nonce.to_le_bytes()
        || bytes[10..74] != session
    {
        return false;
    }
    let hello = &bytes[74..];
    if hello.len() < 34 + remote.hot.len()
        || hello[..2] != [engine::wire::HELLO_TAG, engine::wire::VERSION]
        || hello[34..34 + remote.hot.len()] != remote.hot
    {
        return false;
    }
    let identity: [u8; 32] = hello[2..34].try_into().unwrap();
    let public = PublicKey::from_bytes(&remote.hot).unwrap();
    if identity != engine::single_key_identity(&public) {
        return false;
    }
    let Some(signature) = Sig::from_tagged(&hello[34 + remote.hot.len()..]) else {
        return false;
    };
    let mut message = blake3::Hasher::new_derive_key("Tenderlink STP hello v2");
    message.update(&session);
    message.update(&identity);
    signature.verify(
        &public,
        engine::context::HELLO,
        message.finalize().as_bytes(),
    )
}

#[derive(Default)]
struct Outcome {
    connected: HashSet<ConnectionKey>,
    fresh: HashMap<ConnectionKey, u128>,
    verified_sessions: HashMap<ConnectionKey, HashSet<[u8; 64]>>,
    proofs: HashMap<ConnectionKey, (Vec<u8>, [u8; 64], u64)>,
    heartbeat: usize,
    pressure: usize,
    replay_controls: usize,
    floor_samples: usize,
    floor_violations: usize,
    capacity_violations: usize,
    freshness_violations: usize,
    max_verified_gap_ms: u128,
    max_rtt_ms: u128,
    floor_first_ms: Option<u128>,
    floor_observation_start_ms: Option<u128>,
    inbox_dropped: u64,
}
struct Phase<'a> {
    peers: &'a [Remote],
    seconds: u64,
    slots: usize,
    policy: Option<capacity_plan::CapacityPolicy>,
    shared_lease: Option<capacity_plan::SharedLeasePolicy>,
    seeds: Vec<ConnectionKey>,
    seed_after: Duration,
    prior: &'a Outcome,
    pressure: bool,
}
fn probe(phase: Phase<'_>) -> Outcome {
    // Reply acceptance has a separate 3-second deadline. Request pacing adds
    // 500 ms between successes, so a rolling freshness window is a distinct
    // explicit observation parameter, not the same bound.
    let freshness = Duration::from_millis(
        std::env::var("WAN_FRESHNESS_MS")
            .ok()
            .map(|s| s.parse::<u64>().unwrap())
            .unwrap_or(3_000),
    );
    assert!(!freshness.is_zero());
    eprintln!(
        "WAN_TIMING reply_deadline_ms=3000 post_success_request_gap_ms=500 rolling_freshness_ms={}",
        freshness.as_millis()
    );
    let local =
        new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let limits = TransportLimits {
        max_outbound_connections: phase.slots,
        max_pending_connects: phase.slots,
        consumer_inbox_messages: 128,
        consumer_inbox_peer_messages: 32,
        consumer_inbox_bytes: 128 << 10,
        consumer_inbox_peer_bytes: 32 << 10,
        ..Default::default()
    };
    let local_port = std::env::var("WAN_LOCAL_PORT")
        .ok()
        .map(|s| s.parse().unwrap())
        .unwrap_or(0);
    let transport = if let Ok(bind_ip) = std::env::var("WAN_BIND_IP") {
        SharedTransport::with_bind_ip(
            vec![local],
            local_port,
            None,
            (1_000_000, 512 * 1024, 8 << 20),
            limits,
            bind_ip.parse().unwrap(),
        )
    } else {
        SharedTransport::with_limits(
            vec![local],
            local_port,
            None,
            (1_000_000, 512 * 1024, 8 << 20),
            limits,
        )
    };
    transport.set_configured_seed_order(phase.seeds.clone());
    transport.set_joint_dial_policy(phase.policy).unwrap();
    transport
        .set_shared_lease_policy(phase.shared_lease)
        .unwrap();
    if phase.policy.is_some() {
        use admission_plan::{Limit, Policy};
        transport
            .set_authenticated_admission(Some(Policy {
                global: Limit {
                    count: 64,
                    bytes: 64 << 10,
                },
                reserved: [Limit {
                    count: 32,
                    bytes: 32 << 10,
                }; 2],
            }))
            .unwrap();
    }
    let mut handle = transport.attach(Consumer::Bft);
    let known: HashMap<_, _> = phase
        .peers
        .iter()
        .filter(|p| {
            p.role == "finalizer" && phase.prior.fresh.contains_key(&p.address.connection_key())
        })
        .map(|p| (p.address.connection_key(), PeerTier::CurrentRoster))
        .collect();
    handle.set_finalizers(&[], known.clone());
    let by_key: HashMap<_, _> = phase
        .peers
        .iter()
        .map(|p| (p.address.connection_key(), p))
        .collect();
    let mut connections = Vec::new();
    let mut requests: HashMap<ConnectionKey, (u64, [u8; 64], Instant)> = HashMap::new();
    let mut next_request: HashMap<ConnectionKey, Instant> = HashMap::new();
    let mut authenticated = HashMap::new();
    let mut last_verified = HashMap::new();
    let mut outcome = Outcome::default();
    let mut nonce = rand::random::<u64>() >> 1;
    let start = Instant::now();
    let deadline = start + Duration::from_secs(phase.seconds);
    let mut push = NetworkThreadPush::default();
    let mut floor_started = false;
    let mut next_report = start;
    while Instant::now() < deadline {
        let now = Instant::now();
        push.wanted_connections = connections;
        push.initiate_connections = phase
            .peers
            .iter()
            .filter(|p| {
                !phase.seeds.contains(&p.address.connection_key())
                    || now.duration_since(start) >= phase.seed_after
            })
            .map(|p| p.address.clone())
            .collect();
        let pull = handle.service(std::mem::take(&mut push)).unwrap();
        connections = pull.current_connections;
        if now.duration_since(start) < phase.seed_after {
            assert!(
                connections
                    .iter()
                    .all(|(address, _)| !phase.seeds.contains(&address.connection_key())),
                "seed demand must begin after the held class floors, not during setup"
            );
        }
        for (address, _) in &connections {
            let remote = by_key
                .get(&address.connection_key())
                .expect("only explicitly dialled fixture peers");
            assert_eq!(
                address.key, remote.address.key,
                "full current STP public key must match the pin; ConnectionKey alone is truncated"
            );
            assert_eq!(address.ip, remote.address.ip);
            assert_eq!(address.port, remote.address.port);
        }
        let sessions: HashMap<_, _> = connections
            .iter()
            .map(|(a, hash)| (a.connection_key(), *hash))
            .collect();
        for (key, bytes) in pull.received_unreliable_messages {
            if bytes.first() == Some(&HEARTBEAT) {
                outcome.heartbeat += 1;
                continue;
            }
            if bytes.first() == Some(&PRESSURE) {
                outcome.pressure += 1;
                continue;
            }
            let Some(remote) = by_key.get(&key) else {
                continue;
            };
            let Some(&(token, hash, issued)) = requests.get(&key) else {
                continue;
            };
            let received_at = Instant::now();
            if received_at.saturating_duration_since(issued) > Duration::from_secs(3)
                || sessions.get(&key) != Some(&hash)
                || !fresh(remote, &bytes, hash, token)
            {
                continue;
            }
            assert!(
                !fresh(remote, &bytes, hash, token.wrapping_add(1)),
                "stale nonce control must fail"
            );
            let mut wrong_session = hash;
            wrong_session[0] ^= 1;
            assert!(
                !fresh(remote, &bytes, wrong_session, token),
                "wrong-session hello control must fail"
            );
            if let Some((old, _, old_nonce)) = phase.prior.proofs.get(&key) {
                assert!(
                    !fresh(remote, old, hash, *old_nonce),
                    "prior STP session must not authenticate the current one"
                );
            }
            outcome.replay_controls += 1;
            outcome.max_rtt_ms = outcome
                .max_rtt_ms
                .max(received_at.saturating_duration_since(issued).as_millis());
            outcome
                .fresh
                .entry(key)
                .or_insert(received_at.duration_since(start).as_millis());
            outcome
                .verified_sessions
                .entry(key)
                .or_default()
                .insert(hash);
            outcome.proofs.insert(key, (bytes, hash, token));
            authenticated.insert(key, hash);
            if let Some((old_hash, at)) = last_verified.get(&key) {
                if *old_hash == hash {
                    outcome.max_verified_gap_ms = outcome
                        .max_verified_gap_ms
                        .max(received_at.saturating_duration_since(*at).as_millis());
                }
            }
            last_verified.insert(key, (hash, received_at));
            requests.remove(&key);
            next_request.insert(key, now + Duration::from_millis(500));
        }
        for (address, hash) in &connections {
            let key = address.connection_key();
            outcome.connected.insert(key);
            if requests.get(&key).is_some_and(|(_, h, issued)| {
                h == hash && now.duration_since(*issued) < Duration::from_secs(3)
            }) {
                continue;
            }
            if next_request.get(&key).is_some_and(|when| now < *when) {
                continue;
            }
            nonce = nonce.checked_add(1).unwrap();
            let mut request = vec![REQUEST, VERSION];
            request.extend_from_slice(&nonce.to_le_bytes());
            let burst: u16 = if phase.pressure
                && by_key
                    .get(&key)
                    .is_some_and(|p| matches!(p.role.as_str(), "ordinary" | "pressure"))
            {
                8
            } else {
                0
            };
            request.extend_from_slice(&burst.to_le_bytes());
            push.send_unreliable.push((key, request));
            requests.insert(key, (nonce, *hash, now));
        }
        let proved: Vec<_> = authenticated
            .iter()
            .filter(|(key, hash)| {
                sessions.get(key) == Some(hash)
                    && by_key.get(key).is_some_and(|p| p.role == "finalizer")
            })
            .map(|(key, hash)| (*key, *hash, PeerTier::CurrentRoster))
            .collect();
        handle.set_finalizers(&proved, known.clone());
        if let Some(policy) = phase.policy {
            let plan = policy
                .resolve(phase.slots, phase.slots, phase.seeds.len())
                .unwrap();
            let hub = lock(&transport.0);
            let live = hub
                .handle
                .peers
                .iter()
                .filter(|(_, p)| p.is_connected() && !p.inbound);
            let mut ordinary = 0;
            let mut finalizers = 0;
            let mut total = 0;
            let mut responsive_ordinary = 0;
            for (key, peer) in live {
                total += 1;
                if phase.seeds.contains(key) {
                    continue;
                }
                if peer.tier == PeerTier::CurrentRoster {
                    finalizers += 1;
                } else if !known.contains_key(key) {
                    ordinary += 1;
                    if by_key
                        .get(key)
                        .is_some_and(|p| matches!(p.role.as_str(), "ordinary" | "pressure"))
                        && last_verified.get(key).is_some_and(|(hash, at)| {
                            *hash == peer.handshake_hash
                                && now.saturating_duration_since(*at) <= freshness
                        })
                    {
                        responsive_ordinary += 1;
                    }
                }
            }
            assert!(total <= phase.slots);
            let occupied: HashSet<_> = hub
                .handle
                .peers
                .iter()
                .filter(|(_, p)| !p.inbound && !p.closing)
                .map(|(key, _)| *key)
                .chain(hub.handle.connecting.keys().copied())
                .collect();
            assert!(
                occupied.len() <= plan.outbound.total - plan.outbound.replacement_trials,
                "joint unique retained/pending occupancy must respect the actual reserved trial place"
            );
            assert!(
                hub.handle.connecting.len() <= plan.pending.total - plan.pending.replacement_trials
            );
            assert!(
                hub.handle
                    .pending_connects
                    .iter()
                    .all(|a| hub.handle.connecting.contains_key(&a.connection_key()))
            );
            outcome.inbox_dropped = hub.handle.stats.inbox_dropped_messages;
            let want_final = plan.outbound.finalizers.min(known.len());
            let want_ordinary = plan.outbound.ordinary.min(
                phase
                    .peers
                    .iter()
                    .filter(|p| {
                        !matches!(p.role.as_str(), "finalizer" | "silent" | "blackhole")
                            && !phase.seeds.contains(&p.address.connection_key())
                    })
                    .count(),
            );
            if finalizers >= want_final
                && ordinary >= want_ordinary
                && responsive_ordinary >= want_ordinary
            {
                floor_started = true;
                outcome
                    .floor_first_ms
                    .get_or_insert(now.duration_since(start).as_millis());
            }
            if floor_started {
                outcome
                    .floor_observation_start_ms
                    .get_or_insert(now.duration_since(start).as_millis());
                outcome.floor_samples += 1;
                if finalizers < want_final
                    || ordinary < want_ordinary
                    || responsive_ordinary < want_ordinary
                {
                    outcome.floor_violations += 1;
                    outcome.capacity_violations +=
                        usize::from(finalizers < want_final || ordinary < want_ordinary);
                    outcome.freshness_violations +=
                        usize::from(responsive_ordinary < want_ordinary);
                    if outcome.floor_violations <= 3 {
                        eprintln!(
                            "WAN_FLOOR_MISS elapsed_ms={} ordinary_capacity={} proved_finalizers={} responsive_ordinary={} rolling_freshness_ms={}",
                            now.duration_since(start).as_millis(),
                            ordinary,
                            finalizers,
                            responsive_ordinary,
                            freshness.as_millis()
                        );
                    }
                }
            }
            if now >= next_report {
                eprintln!(
                    "WAN_SAMPLE elapsed_ms={} live={} ordinary_capacity={} proved_finalizers={} floor_ordinary_capacity={} floor_finalizers={} connected_seen={} fresh_seen={} pending={} queued={} groups={} fresh_responsive_ordinary={}",
                    now.duration_since(start).as_millis(),
                    total,
                    ordinary,
                    finalizers,
                    want_ordinary,
                    want_final,
                    outcome.connected.len(),
                    outcome.fresh.len(),
                    hub.handle.connecting.len(),
                    hub.handle.pending_connects.len(),
                    hub.handle.connectivity().outbound_groups,
                    responsive_ordinary,
                );
                next_report = now + Duration::from_secs(5);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    outcome
}
fn check_fresh_distinction(peers: &[Remote], outcome: &Outcome, require_connected_controls: bool) {
    let mut connected_silent = 0;
    let mut connected_heartbeat = 0;
    for peer in peers {
        let key = peer.address.connection_key();
        if matches!(peer.role.as_str(), "silent" | "heartbeat" | "blackhole") {
            assert!(
                !outcome.fresh.contains_key(&key),
                "connection or heartbeat must not become useful fresh response"
            );
            if outcome.connected.contains(&key) && peer.role == "silent" {
                connected_silent += 1;
            }
            if outcome.connected.contains(&key) && peer.role == "heartbeat" {
                connected_heartbeat += 1;
            }
        }
    }
    let roles = ["ordinary", "finalizer", "silent", "heartbeat", "blackhole"];
    for role in roles {
        let declared = peers.iter().filter(|p| p.role == role).count();
        let connected = peers
            .iter()
            .filter(|p| p.role == role && outcome.connected.contains(&p.address.connection_key()))
            .count();
        let verified = peers
            .iter()
            .filter(|p| p.role == role && outcome.fresh.contains_key(&p.address.connection_key()))
            .count();
        eprintln!(
            "WAN_ROLE role={role} declared={declared} connected={connected} fresh={verified}"
        );
    }
    eprintln!(
        "WAN_OBSERVED connected={} fresh={} heartbeats={} pressure_packets={} replay_controls={} max_rtt_ms={}",
        outcome.connected.len(),
        outcome.fresh.len(),
        outcome.heartbeat,
        outcome.pressure,
        outcome.replay_controls,
        outcome.max_rtt_ms
    );
    if require_connected_controls {
        assert!(
            connected_silent > 0,
            "need a connected app-silent negative control"
        );
        assert!(
            connected_heartbeat > 0 && outcome.heartbeat > 0,
            "need a real heartbeat-only negative control"
        );
    }
    assert!(outcome.replay_controls > 0);
    eprintln!(
        "WAN_NEGATIVE connected_silent={connected_silent} connected_heartbeat={connected_heartbeat} heartbeat_packets={} replay_rejections={}",
        outcome.heartbeat,
        outcome.replay_controls * 2
    );
}

#[test]
#[ignore = "explicit owned-node WAN client; manifest contains public test identities only"]
fn wan_transport_client() {
    let text =
        std::fs::read_to_string(std::env::var("WAN_PEER_FILE").expect("WAN_PEER_FILE required"))
            .unwrap();
    let peers: Vec<_> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(Remote::parse)
        .collect();
    assert_eq!(
        peers
            .iter()
            .map(|p| p.address.connection_key())
            .collect::<HashSet<_>>()
            .len(),
        peers.len(),
        "manifest ConnectionKey collisions are invalid"
    );
    assert_eq!(
        peers
            .iter()
            .map(|p| &p.address.key)
            .collect::<HashSet<_>>()
            .len(),
        peers.len(),
        "manifest full STP public identities must be unique"
    );
    assert_eq!(
        peers.iter().map(|p| &p.hot).collect::<HashSet<_>>().len(),
        peers.len(),
        "test-roster hot keys must be unique"
    );
    let mut per_group = HashMap::new();
    for peer in &peers {
        if let Some(group) = address_group(peer.address.ip) {
            *per_group.entry(group).or_insert(0usize) += 1;
        }
    }
    let preflight_slots = 96usize.max(per_group.values().copied().max().unwrap_or(0) * 8);
    eprintln!("WAN_PREFLIGHT_CONFIG auth_only_slots={preflight_slots} unchanged_group_divisor=8");
    let groups: HashSet<_> = peers
        .iter()
        .filter_map(|p| address_group(p.address.ip))
        .collect();
    assert!(
        groups.len() >= 2,
        "real WAN run requires at least two public address groups"
    );
    let mode = std::env::var("WAN_MODE").unwrap_or_else(|_| "fresh".to_owned());
    let empty = Outcome::default();
    let warmup = probe(Phase {
        peers: &peers,
        seconds: seconds("WAN_WARMUP", 20),
        slots: preflight_slots,
        policy: None,
        shared_lease: None,
        seeds: Vec::new(),
        seed_after: Duration::ZERO,
        prior: &empty,
        pressure: false,
    });
    check_fresh_distinction(&peers, &warmup, true);
    let expected = peers
        .iter()
        .filter(|p| matches!(p.role.as_str(), "ordinary" | "finalizer" | "pressure"))
        .count();
    assert_eq!(
        warmup.fresh.len(),
        expected,
        "every responsive endpoint must pass fresh current-session hello preflight"
    );
    eprintln!(
        "WAN_PREFLIGHT groups={} connected={} fresh={} max_rtt_ms={}",
        groups.len(),
        warmup.connected.len(),
        warmup.fresh.len(),
        warmup.max_rtt_ms
    );
    if mode == "fresh" {
        return;
    }
    assert!(matches!(mode.as_str(), "strict" | "excess" | "rotate"));
    assert!(
        peers
            .iter()
            .filter(
                |p| p.role == "finalizer" && warmup.fresh.contains_key(&p.address.connection_key())
            )
            .count()
            >= 16,
        "the default32 phase requires at least16 actually authenticated test finalizers"
    );
    assert!(
        peers.iter().filter(|p| p.role == "ordinary").count() >= 9,
        "default32 phase needs8 responsive ordinary candidates after selecting a useful seed"
    );
    let useful = peers
        .iter()
        .find(|p| p.role == "ordinary")
        .unwrap()
        .address
        .connection_key();
    let mut seeds: Vec<_> = peers
        .iter()
        .filter(|p| matches!(p.role.as_str(), "silent" | "blackhole"))
        .map(|p| p.address.connection_key())
        .collect();
    if mode == "strict" {
        seeds.truncate(3);
    }
    seeds.push(useful);
    for role in ["silent", "blackhole", "ordinary"] {
        let selected = peers
            .iter()
            .filter(|p| p.role == role && seeds.contains(&p.address.connection_key()))
            .count();
        eprintln!("WAN_SEEDS mode={mode} role={role} selected={selected}");
    }
    let seed_after = Duration::from_secs(seconds("WAN_SEED_AFTER", 20));
    let shared_lease = if mode == "rotate" {
        let number = |name: &str| {
            std::env::var(name)
                .unwrap_or_else(|_| panic!("explicit {name} required"))
                .parse::<u64>()
                .unwrap()
        };
        Some(capacity_plan::SharedLeasePolicy {
            lease: Duration::from_millis(number("WAN_LEASE_MS")),
            service_window: Duration::from_millis(number("WAN_SERVICE_WINDOW_MS")),
            min_established: Duration::from_millis(number("WAN_MIN_ESTABLISHED_MS")),
            recall_interval: Duration::from_millis(number("WAN_RECALL_INTERVAL_MS")),
            max_releasing: usize::try_from(number("WAN_MAX_RELEASING")).unwrap(),
        })
    } else {
        None
    };
    if let Some(policy) = shared_lease {
        eprintln!(
            "WAN_LEASE lease_ms={} service_window_ms={} min_established_ms={} recall_interval_ms={} max_releasing={}",
            policy.lease.as_millis(),
            policy.service_window.as_millis(),
            policy.min_established.as_millis(),
            policy.recall_interval.as_millis(),
            policy.max_releasing
        );
    }
    let result = probe(Phase {
        peers: &peers,
        seconds: seconds("WAN_SECONDS", 120),
        slots: 32,
        policy: Some(capacity_plan::CapacityPolicy::default()),
        shared_lease,
        seeds: seeds.clone(),
        seed_after,
        prior: &warmup,
        pressure: true,
    });
    check_fresh_distinction(&peers, &result, false);
    eprintln!(
        "WAN_FLOOR_RESULT capacity_violations={} rolling_freshness_violations={} max_verified_same_session_gap_ms={}",
        result.capacity_violations, result.freshness_violations, result.max_verified_gap_ms
    );
    assert!(
        result.pressure > 0,
        "competing ordinary packets must actually reach the client"
    );
    eprintln!(
        "WAN_PRESSURE connection_demand={} receive_packets={} inbox_refusals={} receive_refusal_observed={}",
        peers.len(),
        result.pressure,
        result.inbox_dropped,
        result.inbox_dropped > 0
    );
    eprintln!(
        "WAN_FLOOR_INTERVAL first_achieved_ms={:?} observation_start_ms={:?} samples={} scope=continuous_maintenance_after_achievement_not_initial_availability response_window_ms=3000",
        result.floor_first_ms, result.floor_observation_start_ms, result.floor_samples
    );
    assert!(
        result.floor_samples > 0,
        "class floors must be observed under pressure"
    );
    assert!(
        result
            .floor_first_ms
            .is_some_and(|at| at < seed_after.as_millis()),
        "held class floors must be achieved before seed demand to avoid a vacuous recovery test"
    );
    assert_eq!(
        result.floor_violations, 0,
        "report actual WAN floor violations rather than assuming the model"
    );
    let useful_ms = result.fresh.get(&useful).copied();
    let recovery_ms = useful_ms.map(|ms| ms.saturating_sub(seed_after.as_millis()));
    eprintln!(
        "WAN_RESULT mode={mode} seeds={} reserved_seeds=4 groups={} floor_samples={} floor_violations={} fresh_seen={} useful_seed_first_response_ms={} max_rtt_ms={} interpretation={}",
        seeds.len(),
        groups.len(),
        result.floor_samples,
        result.floor_violations,
        result.fresh.len(),
        recovery_ms.map_or_else(|| "none".to_owned(), |n| n.to_string()),
        result.max_rtt_ms,
        if mode == "strict" {
            "observed_wire_response_not_general_90s_proof"
        } else if mode == "rotate" {
            "bounded_shared_rotation_observation_no_general_delivery_bound"
        } else {
            "excess_seeds_best_effort_no_strict_90s_claim"
        }
    );
    if mode == "rotate" {
        assert!(
            seeds.len() > 4,
            "shared rotation must exercise excess seed demand"
        );
        assert!(
            seeds.iter().all(|key| result.connected.contains(key)),
            "every configured seed must reach an actual handshake"
        );
        assert!(
            recovery_ms.is_some(),
            "the waiting useful excess seed must receive a verified fixture response"
        );
        let epochs = result
            .verified_sessions
            .get(&useful)
            .map_or(0, HashSet::len);
        eprintln!("WAN_ROTATION useful_verified_epochs={epochs} all_configured_handshakes=true");
        if std::env::var("WAN_EXPECT_RECURRING").as_deref() == Ok("1") {
            assert!(
                epochs >= 2,
                "useful excess seed must complete fixture service in two distinct STP sessions"
            );
        }
    }
    if mode == "strict" {
        assert!(
            recovery_ms.is_some_and(|ms| ms <= 90_000),
            "configured useful seed did not provide a verified fresh wire response within90s"
        );
    }
}

#[test]
fn wan_fixture_proof_rejects_nonce_session_and_hot_key_replays() {
    let endpoint = Endpoint::new("127.0.0.1".parse().unwrap(), 0, "finalizer".to_owned());
    let parsed = Remote::parse(&endpoint.remote.line());
    let session = [7; 64];
    let nonce = 42u64;
    let mut response = vec![RESPONSE, VERSION];
    response.extend_from_slice(&nonce.to_le_bytes());
    response.extend_from_slice(&session);
    response.extend_from_slice(&engine::runtime::hello_packet(
        HotKeys::from(&endpoint.signer),
        &session,
    ));
    assert!(fresh(&parsed, &response, session, nonce));
    assert!(!fresh(&parsed, &response, session, nonce + 1));
    assert!(!fresh(&parsed, &response, [8; 64], nonce));
    let other = Endpoint::new("127.0.0.1".parse().unwrap(), 0, "finalizer".to_owned());
    assert!(!fresh(&other.remote, &response, session, nonce));
}

#[test]
#[ignore = "explicit real-STP loopback selftest of WAN fixture; about32seconds"]
fn wan_local_selftest() {
    struct StopJoin(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
    impl Drop for StopJoin {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
            if let Some(thread) = self.1.take() {
                let _ = thread.join();
            }
        }
    }
    let kinds = [
        "ordinary",
        "ordinary",
        "ordinary",
        "finalizer",
        "finalizer",
        "silent",
        "heartbeat",
    ];
    let endpoints: Vec<_> = kinds
        .into_iter()
        .map(|role| {
            Endpoint::new(
                "127.0.0.1".parse().unwrap(),
                super::tests::free_port(),
                role.to_owned(),
            )
        })
        .collect();
    let peers: Vec<_> = endpoints.iter().map(|e| e.remote.clone()).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let guard = StopJoin(
        stop,
        Some(std::thread::spawn(move || {
            serve(
                endpoints,
                HashSet::from([ip6("127.0.0.1".parse().unwrap())]),
                Duration::from_secs(90),
                thread_stop,
            )
        })),
    );
    let empty = Outcome::default();
    let warm = probe(Phase {
        peers: &peers,
        seconds: 5,
        slots: 32,
        policy: None,
        shared_lease: None,
        seeds: Vec::new(),
        seed_after: Duration::ZERO,
        prior: &empty,
        pressure: false,
    });
    check_fresh_distinction(&peers, &warm, true);
    assert_eq!(warm.fresh.len(), 5);
    let useful = peers[0].address.connection_key();
    let result = probe(Phase {
        peers: &peers,
        seconds: 26,
        slots: 6,
        policy: Some(capacity_plan::CapacityPolicy {
            replacement_trials: 0,
            ..Default::default()
        }),
        shared_lease: None,
        seeds: vec![useful],
        seed_after: Duration::from_secs(8),
        prior: &warm,
        pressure: true,
    });
    check_fresh_distinction(&peers, &result, false);
    assert!(address_group(peers[0].address.ip).is_none());
    assert!(
        !result.fresh.contains_key(&useful),
        "the public-only recall policy must not be presented as a loopback recall guarantee"
    );
    assert!(result.pressure > 0);
    assert!(result.floor_samples > 0);
    assert_eq!(result.floor_violations, 0);
    eprintln!(
        "WAN_LOCAL_ONLY fresh={} floor_samples={} pressure={} max_rtt_ms={}",
        result.fresh.len(),
        result.floor_samples,
        result.pressure,
        result.max_rtt_ms
    );
    drop(guard);
}
