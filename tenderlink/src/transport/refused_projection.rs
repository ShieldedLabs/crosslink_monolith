//! Differential projection with synthetic current sessions. Routes and services
//! are real Hub code; no STP ingress, authentication or wire timing is claimed.
use super::*;
use crate::stp::{
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
};
use admission_plan::{Limit, Policy};
use std::net::Ipv6Addr;

#[derive(Clone, Copy)]
enum Rule {
    Rotate,
    FixedClass,
    Forget,
    Pin,
}
#[derive(Clone)]
struct Reference {
    queue: Vec<usize>,
    claim: Option<usize>,
    first: usize,
    rule: Rule,
}
fn class(peer: usize) -> usize {
    usize::from(peer >= 2)
}
impl Reference {
    fn new(rule: Rule) -> Self {
        Self {
            queue: vec![],
            claim: None,
            first: 0,
            rule,
        }
    }
    fn interval(&mut self, visible: &[usize]) -> Option<usize> {
        let old_claim = self.claim.take();
        let winner = match old_claim {
            Some(p) => visible.contains(&p).then_some(p),
            None => visible.first().copied(),
        };
        self.queue.retain(|p| Some(*p) != winner);
        for &p in visible {
            if Some(p) != winner && !self.queue.contains(&p) {
                self.queue.push(p);
            }
        }
        self.claim = if matches!(self.rule, Rule::Forget) {
            None
        } else if matches!(self.rule, Rule::Pin) && old_claim.is_some() && winner.is_none() {
            old_claim
        } else {
            let preferred = if matches!(self.rule, Rule::FixedClass) {
                0
            } else {
                self.first
            };
            let index = self
                .queue
                .iter()
                .position(|p| class(*p) == preferred)
                .or_else(|| (!self.queue.is_empty()).then_some(0));
            index.map(|i| self.queue.remove(i))
        };
        self.first = 1 - self.first;
        winner
    }
}
fn fixture() -> (Hub, Pump, Vec<STPAddress>, Instant) {
    let local =
        new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let (mut handle, pump) = NetworkThreadHandle::new_unstarted_on(
        vec![local],
        0,
        None,
        (1_000_000, 64 * 1024, 1 << 20),
        TransportLimits {
            consumer_inbox_messages: 1,
            consumer_inbox_bytes: 3,
            consumer_inbox_peer_messages: 1,
            consumer_inbox_peer_bytes: 3,
            ..Default::default()
        },
        Some(Ipv6Addr::LOCALHOST.into()),
    );
    let policy = Policy {
        global: Limit { count: 1, bytes: 3 },
        reserved: [Limit { count: 0, bytes: 0 }; 2],
    };
    handle.admission_policy = Some(policy);
    let now = Instant::now();
    let peers: Vec<_> = (0..4)
        .map(|id| STPAddress {
            ip: Ipv6Addr::LOCALHOST,
            port: 40_000 + id as u16,
            magic1: CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
            key: vec![id as u8 + 1; 32],
        })
        .collect();
    for (id, address) in peers.iter().enumerate() {
        handle.peers.insert(
            address.connection_key(),
            PeerState {
                address: address.clone(),
                handshake_hash: [id as u8 + 1; 64],
                connected_at: now,
                admitted_at: now,
                outboxes: Default::default(),
                closing: false,
                inbound: true,
                tier: if id < 2 {
                    PeerTier::CurrentRoster
                } else {
                    PeerTier::Other
                },
                reconnecting: false,
            },
        );
    }
    (
        Hub {
            handle,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        },
        pump,
        peers,
        now,
    )
}
fn interval(
    hub: &mut Hub,
    peers: &[STPAddress],
    now: Instant,
    visible: &[usize],
    duplicate: Option<usize>,
) -> Option<usize> {
    let mut packets: SessionMessages = visible
        .iter()
        .map(|&id| {
            (
                peers[id].connection_key(),
                [id as u8 + 1; 64],
                vec![0x80, id as u8, 0],
            )
        })
        .collect();
    if let Some(id) = duplicate {
        packets.push_back((
            peers[id].connection_key(),
            [id as u8 + 1; 64],
            vec![0x80, id as u8, 1],
        ));
    }
    hub.route(packets);
    let pull = hub.service_with_clock(
        Consumer::Bft,
        NetworkThreadPush {
            wanted_connections: peers
                .iter()
                .enumerate()
                .map(|(id, a)| (a.clone(), [id as u8 + 1; 64]))
                .collect(),
            ..Default::default()
        },
        || now,
    );
    assert!(pull.received_unreliable_messages.len() <= 1);
    pull.received_unreliable_messages
        .front()
        .map(|(_, bytes)| usize::from(bytes[1]))
}
fn permutations(n: usize) -> Vec<Vec<usize>> {
    fn generate(prefix: Vec<usize>, n: usize, result: &mut Vec<Vec<usize>>) {
        if prefix.len() == n {
            result.push(prefix);
            return;
        }
        for p in 0..n {
            if !prefix.contains(&p) {
                let mut next = prefix.clone();
                next.push(p);
                generate(next, n, result);
            }
        }
    }
    let mut result = vec![];
    generate(vec![], n, &mut result);
    result
}
#[test]
fn route_service_matches_independent_refused_class_fifo_projection() {
    let (mut hub, _pump, peers, now) = fixture();
    let mut transitions = 0;
    let mut silent = 0;
    let mut selected_claim = 0;
    let mut target_wins = 0;
    let mut duplicate_heads = 0;
    let mut negative = [0usize; 3];
    for n in [3usize, 4] {
        let orders = permutations(n);
        for seed in 0..512u64 {
            hub.consumers = Default::default();
            hub.consumers[Consumer::Bft as usize].attached = true;
            let mut reference = Reference::new(Rule::Rotate);
            let mut mutants = [
                Reference::new(Rule::FixedClass),
                Reference::new(Rule::Forget),
                Reference::new(Rule::Pin),
            ];
            let mut random = seed + 1;
            for turn in 0..16 {
                random = random
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let order = &orders[(random >> 32) as usize % orders.len()];
                let mask = ((random >> 16) as usize & ((1 << n) - 1)) | 2; // target1 visible every interval
                let visible: Vec<_> = order
                    .iter()
                    .copied()
                    .filter(|p| mask & (1 << p) != 0)
                    .collect();
                let previous = reference.claim;
                silent += usize::from(previous.is_some_and(|p| !visible.contains(&p)));
                let expected = reference.interval(&visible);
                selected_claim += usize::from(expected.is_some() && expected == previous);
                target_wins += usize::from(expected == Some(1));
                // Same-identity later refusal must not manufacture another waiter
                // while its current head already occupies the one free place.
                let duplicate = if turn % 3 == 0 { expected } else { None };
                duplicate_heads += usize::from(duplicate.is_some());
                let actual = interval(&mut hub, &peers, now, &visible, duplicate);
                assert_eq!(
                    actual, expected,
                    "n={n}, seed={seed}, turn={turn}, offers={visible:?}"
                );
                for (i, mutant) in mutants.iter_mut().enumerate() {
                    negative[i] += usize::from(mutant.interval(&visible) != actual);
                }
                transitions += 1;
            }
        }
    }
    assert_eq!(transitions, 16_384);
    assert!(silent > 0 && selected_claim > 0 && target_wins > 0 && duplicate_heads > 0);
    assert!(
        negative.iter().all(|n| *n > 0),
        "vacuous negative controls: {negative:?}"
    );
    eprintln!(
        "refused projection transitions={transitions}, silent={silent}, claimed={selected_claim}, target={target_wins}, duplicates={duplicate_heads}, mutant mismatches={negative:?}"
    );
}
