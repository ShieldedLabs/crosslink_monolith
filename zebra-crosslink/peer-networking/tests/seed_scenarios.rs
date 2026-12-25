//! Run TLC-derived inputs through the real seed selection and transport admission paths.
//! A successful simulated command says nothing about STP sending a fresh packet.
use std::collections::BTreeMap;
use std::net::Ipv6Addr;
use std::path::PathBuf;

use network_trace::testing::TraceProbe;
use peer_networking::{PeerManager, CRYPTO_MAGIC};
use serde::Deserialize;
use tenderlink::stp::{new_keypair_from_connect_magic1_with_seed, STPAddress};
use tenderlink::transport::simulation::SeedSimulation;

#[derive(Deserialize)]
struct Corpus {
    gap: u64,
    cases: BTreeMap<String, Case>,
}

#[derive(Deserialize)]
struct Case {
    shared: bool,
    late: bool,
    steps: Vec<(u64, String)>,
}

fn address(id: u8) -> STPAddress {
    let key = new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, [id; 32]).unwrap();
    STPAddress::from(Ipv6Addr::LOCALHOST, 40_000 + u16::from(id), &key)
}

fn poll(manager: &PeerManager, sim: &mut SeedSimulation, shared: bool, bft_first: bool) {
    if shared && bft_first {
        sim.bft();
    }
    let mut requests = Vec::new();
    manager.reconnect_seeds(sim.base_snapshot(), &mut requests);
    sim.base(requests);
    if shared && !bft_first {
        sim.bft();
    }
}

fn run(name: &str, case: &Case, gap: u64, trace: &mut String) -> Result<(), &'static str> {
    let seed = address(2);
    let probe = TraceProbe::new(&seed);
    let mut manager = PeerManager::new(address(1), vec![seed.clone()], 0);
    manager.set_seed_trace(probe.observer());
    let mut sim = SeedSimulation::new(seed.clone(), probe.observer());
    sim.authenticate();
    sim.disconnect();
    let mut since = Some(0);
    let mut paused = false;
    let mut full = false;
    let mut late = false;
    let mut steps = case.steps.iter().peekable();
    let (end, last) = case.steps.last().ok_or("missing horizon")?;
    assert_eq!(last, "End");
    for now in 0..=*end {
        // Charge time before processing any event, including a late callback or handoff.
        late |= since.is_some_and(|start| now - start > gap);
        sim.advance_to(now);
        // A command and the resulting connection can share a timestamp.
        // Observe each action before the next input changes session visibility.
        loop {
            let step = steps.next_if(|(at, _)| *at == now);
            let event = step.map_or("Service", |(_, event)| event.as_str());
            match event {
                "Full" | "Free" => {
                    full = event == "Full";
                    sim.set_full(full);
                }
                "Pause" => paused = true,
                "Resume" => paused = false,
                "Poll" | "Service" if !paused => {
                    poll(&manager, &mut sim, case.shared, now % 2 == 0)
                }
                "Service" => (),
                "Failed" => sim.fail(),
                "Callback" | "Success" => {
                    sim.authenticate();
                    since = None;
                }
                "Lost" => {
                    assert!(sim.live());
                    sim.disconnect();
                    since = Some(now);
                }
                "End" => (),
                other => panic!("{name}: unknown scenario event {other}"),
            }
            let rows = probe.take_events();
            for row in &rows {
                trace.push_str(&format!("{now}.000000000 {row}\n"));
            }
            let accepted = sim.take_commands();
            if sim.live() != since.is_none() {
                return Err("session mismatch");
            }
            if accepted.len() != rows.iter().filter(|r| *r == "HandedOff").count() {
                return Err("handoff mismatch");
            }
            if rows
                .iter()
                .any(|r| matches!(r.as_str(), "Selection 0 0" | "Selection 1 1"))
            {
                return Err("selection mismatch");
            }
            if !accepted.is_empty() {
                if accepted.len() != 1 || accepted[0] != seed || full || sim.live() {
                    return Err("unexpected command");
                }
                since = Some(now);
            }
            if step.is_none() {
                break;
            }
        }
    }
    assert!(steps.next().is_none(), "{name}: unordered inputs");
    trace.push_str(&format!("{end}.000000000 End\n"));
    if late != case.late {
        return Err("handoff deadline mismatch");
    }
    Ok(())
}

#[test]
#[ignore = "requires a generated SEED_CASES file and IPv6 loopback"]
fn replay_seed_scenarios() {
    let path = PathBuf::from(std::env::var_os("SEED_CASES").expect("run scenarios/generate.py"));
    let corpus: Corpus = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let output = path.parent().unwrap().join("simulation");
    std::fs::create_dir_all(&output).unwrap();
    let only = std::env::var("SEED_CASE").ok();
    let mut count = 0;
    for (name, case) in corpus.cases {
        if only.as_ref().is_some_and(|wanted| wanted != &name) {
            continue;
        }
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let mut trace = String::from("0.000000000 Start\n");
        let result = run(&name, &case, corpus.gap, &mut trace);
        if result.is_err() || !name.starts_with("graph_") || only.is_some() {
            std::fs::write(output.join(format!("{name}.trace")), trace).unwrap();
        }
        if let Err(reason) = result {
            panic!("scenario {name}: {reason}");
        }
        count += 1;
    }
    assert!(count > 0, "no matching seed scenarios");
    std::fs::write(output.join("count"), count.to_string()).unwrap();
}

#[path = "../formal/seed_networking/models/dials.rs"]
mod dials;

#[test]
fn configured_requests_through_shared_admission() {
    // The simulated endpoint cannot send to these addresses.
    let peers = [2, 3, 4].map(|id| {
        let mut peer = address(id);
        peer.ip = std::net::Ipv4Addr::new(45, id, 1, 1).to_ipv6_mapped();
        peer
    });
    let ids = |addresses: Vec<STPAddress>| -> Vec<usize> {
        addresses
            .iter()
            .map(|a| peers.iter().position(|p| p == a).unwrap())
            .collect()
    };
    let mut observations = 0;
    let mut alternating = 0;
    let mut failed = 0;
    let mut delayed = 0;
    for pending in 1..=3 {
        for outbound in 1..=3 {
            let slots = pending.min(outbound);
            for order in [[0, 1], [1, 0]] {
                let seeds = order.map(|i| peers[i].clone());
                for flags in 0usize..32 {
                    let first_bft = flags & 1 != 0;
                    let ordinary = flags & 2 != 0;
                    let blocked = flags & 4 != 0;
                    let terminal = flags & 8 != 0;
                    let early = flags & 16 != 0;
                    let manager = PeerManager::new(address(1), seeds.to_vec(), 0);
                    let probe = TraceProbe::new(&peers[0]);
                    let mut sim = SeedSimulation::new(peers[0].clone(), probe.observer());
                    sim.configure_dials(seeds.to_vec(), pending, outbound);
                    let mut model = dials::Dials::configured(&order);
                    let mut history = Vec::new();
                    // Both consumers at t=0. Cross the 60s expiry with and
                    // without a just-prior service. A fresh reservation made
                    // at t=59 must survive the original attempt's deadline.
                    for (turn, now) in [0, 0, 1, if early { 59 } else { 60 }, 60, 61, 121]
                        .into_iter()
                        .enumerate()
                    {
                        sim.advance_to(now);
                        if turn == 3 && terminal && history.contains(&0) {
                            sim.fail();
                            model.fail(0);
                            failed += 1;
                        }
                        let full = blocked && turn < 2;
                        sim.set_full(full);
                        let bft = match turn {
                            0 => first_bft,
                            1 => !first_bft,
                            2 | 4 => false,
                            _ => true,
                        };
                        let mut requests = Vec::new();
                        if bft {
                            sim.bft();
                            requests.extend(order);
                        } else {
                            let mut actual = Vec::new();
                            if ordinary && turn < 2 {
                                actual.push(peers[2].clone());
                                requests.push(2);
                            }
                            manager.reconnect_seeds(sim.base_snapshot(), &mut actual);
                            requests.extend(order);
                            assert_eq!(ids(actual.clone()), requests);
                            sim.base(actual);
                        }
                        let expected = model.service(now, &requests, slots, full);
                        let commands = ids(sim.take_commands());
                        assert_eq!(commands, expected, "turn {turn}, flags {flags}, {model:?}");
                        assert_eq!(ids(sim.queued()), model.waiting());
                        assert_eq!(
                            sim.reservations(),
                            model
                                .reserved()
                                .iter()
                                .map(|&i| peers[i].connection_key())
                                .collect()
                        );
                        if full && !sim.queued().is_empty() {
                            delayed += 1;
                        }
                        history.extend(commands);
                        observations += 1;
                    }
                    assert!(!history.is_empty());
                    if slots == 1 && !ordinary && !terminal {
                        assert!(
                            history.len() >= 3
                                && history
                                    .iter()
                                    .zip(order.into_iter().cycle())
                                    .all(|(&i, k)| i == k)
                        );
                        alternating += 1;
                    }
                }
            }
        }
    }
    assert_eq!(observations, 4032);
    assert_eq!(alternating, 80);
    assert!(failed > 0 && delayed > 0);
}

#[test]
fn silent_cohorts_match_joint_provisioning_bound() {
    // With no terminal events, all reservations from one pass expire together.
    // Observe three full rotations, including gaps spanning the end of the list.
    let peers: Vec<_> = (2..=8)
        .map(|id| {
            let mut peer = address(id);
            peer.ip = std::net::Ipv4Addr::new(45, id, 1, 1).to_ipv6_mapped();
            peer
        })
        .collect();
    let mut outcomes = [0; 3];
    for n in 1..=6usize {
        let seeds = peers[..n].to_vec();
        let manager = PeerManager::new(address(1), seeds.clone(), 0);
        for pending in 1..=4usize {
            for outbound in 1..=4usize {
                for ordinary in 0..=1usize {
                    let places = (pending.min(outbound) - ordinary).min(n);
                    for pass in [7u64, 30, 45, 46] {
                        let period = 60u64.div_ceil(pass) * pass;
                        let probe = TraceProbe::new(&peers[0]);
                        let mut sim = SeedSimulation::new(peers[0].clone(), probe.observer());
                        sim.configure_dials(seeds.clone(), pending, outbound);
                        let mut seen = vec![Vec::new(); n];
                        for now in (0..=3 * n as u64 * period).step_by(pass as usize) {
                            sim.advance_to(now);
                            let mut requests = peers[n..n + ordinary].to_vec();
                            manager.reconnect_seeds(sim.base_snapshot(), &mut requests);
                            assert_eq!(requests.len(), n + ordinary);
                            sim.base(requests);
                            let commands = sim.take_commands();
                            let wave = now % period == 0;
                            assert_eq!(commands.len(), if wave { places + ordinary } else { 0 });
                            assert!(sim.queued().is_empty());
                            assert_eq!(sim.reservations().len(), places + ordinary);
                            if !wave {
                                continue;
                            }
                            assert_eq!(&commands[..ordinary], &peers[n..n + ordinary]);
                            for (j, command) in commands[ordinary..].iter().enumerate() {
                                let index = (now as usize / period as usize * places + j) % n;
                                assert_eq!(command, &seeds[index]);
                                seen[index].push(now);
                            }
                        }
                        if places == 0 {
                            assert!(seen.iter().all(Vec::is_empty));
                            outcomes[0] += 1;
                            continue;
                        }
                        assert!(seen.iter().all(|times| times.len() >= 3));
                        let worst = seen
                            .iter()
                            .flat_map(|times| times.windows(2))
                            .map(|pair| pair[1] - pair[0])
                            .max()
                            .unwrap();
                        assert_eq!(worst, n.div_ceil(places) as u64 * period);
                        outcomes[if worst <= 90 { 1 } else { 2 }] += 1;
                    }
                }
            }
        }
    }
    eprintln!("no seed grants, within 90s, over 90s: {outcomes:?}");
    assert_eq!(outcomes.iter().sum::<usize>(), 768);
    assert!(outcomes.iter().all(|&count| count > 0));
}

#[test]
fn discovery_requests_and_actual_grants_have_different_budgets() {
    use peer_networking::{address_bucket, MAX_RECENT_BUCKETS};
    use rand::{rngs::StdRng, SeedableRng};
    use std::time::{Duration, Instant};

    let public = |id| {
        let mut peer = address(id);
        peer.ip = std::net::Ipv4Addr::new(45, id, 1, 1).to_ipv6_mapped();
        peer
    };
    let (local, seed, relay, fresh, first) =
        (public(1), public(2), public(3), public(4), public(5));
    let bucket = |a: &STPAddress| address_bucket(19, a) & (MAX_RECENT_BUCKETS - 1);
    let second = (6..=255)
        .map(public)
        .find(|a| bucket(a) != bucket(&first))
        .unwrap();
    let mut sender = PeerManager::new(relay.clone(), vec![], 20);
    sender.mark_recent(fresh.clone(), 0);
    let mut rng = StdRng::seed_from_u64(346);
    let mut packets = Vec::new();
    sender.gossip(&[(local.clone(), [1; 64])], &mut rng, &mut packets);
    assert_eq!(packets.len(), 1);
    let packet = &packets[0].1;
    let start = Instant::now();
    for recent in [1, 2] {
        for slots in [2, 4] {
            let mut manager = PeerManager::new(local.clone(), vec![seed.clone()], 19);
            for a in [&first, &second].into_iter().take(recent) {
                manager.mark_recent(a.clone(), 0);
            }
            assert!(matches!(
                manager.receive_discovery(
                    packet[0],
                    &packet[1..],
                    &relay,
                    &[(relay.clone(), [2; 64])],
                    &mut rng
                ),
                Some(Ok(None))
            ));
            let probe = TraceProbe::new(&seed);
            let mut sim = SeedSimulation::new(seed.clone(), probe.observer());
            sim.configure_dials(vec![seed.clone()], slots, slots);
            let mut grants = Vec::new();
            let mut offered = 0;
            // Ten selections before the first 60s reservation can expire.
            for pass in 0..10 {
                let seconds = pass * 6;
                sim.advance_to(seconds);
                let mut requests = Vec::new();
                manager.reconnect_seeds(sim.base_snapshot(), &mut requests);
                manager.select_peers(
                    start + Duration::from_secs(seconds),
                    sim.base_snapshot(),
                    &mut rng,
                    &mut requests,
                    &mut Vec::new(),
                );
                assert_eq!(requests.len(), 3);
                assert_eq!(requests[0], seed);
                offered += usize::from(requests.contains(&fresh));
                sim.base(requests);
                grants.extend(sim.take_commands());
                assert!(sim.queued().is_empty());
            }
            assert_eq!(offered, if recent == 1 { 10 } else { 5 });
            assert_eq!(grants[0], seed);
            assert_eq!(grants.len(), slots.min(recent + 2));
            assert_eq!(grants.contains(&fresh), slots == 4);
            assert_eq!(sim.reservations().len(), grants.len());
        }
    }
}

#[test]
fn recovery_claim_is_shared_across_both_consumers() {
    let [seed, first, last] = [2, 3, 4].map(|id| {
        let mut peer = address(id);
        peer.ip = std::net::Ipv4Addr::new(45, id, 1, 1).to_ipv6_mapped();
        peer
    });
    let ordinary = vec![first.clone(), last.clone()];
    let manager = PeerManager::new(address(1), vec![seed.clone()], 0);
    for enabled in [false, true] {
        for queued in [false, true] {
            for bft_first in [false, true] {
                let probe = TraceProbe::new(&seed);
                let mut sim = SeedSimulation::new(seed.clone(), probe.observer());
                sim.configure_dials(vec![seed.clone()], 2, 2);
                if enabled {
                    sim.configure_recovery(std::num::NonZeroUsize::new(1).unwrap());
                }
                sim.set_full(queued);
                sim.base(ordinary.clone());
                assert_eq!(sim.reservations().len(), 2);
                poll(&manager, &mut sim, true, bft_first);
                let recall = enabled && queued;
                let replacement = vec![first.clone(), seed.clone()];
                let expected = if recall { &replacement } else { &ordinary };
                if queued {
                    assert_eq!(&sim.queued(), expected);
                    assert!(sim.take_commands().is_empty());
                }
                sim.set_full(false);
                sim.advance_to(1);
                poll(&manager, &mut sim, true, !bft_first);
                assert_eq!(&sim.take_commands(), expected);
                assert!(sim.queued().is_empty());
                // The same ordinary requests arrive first on expiry. Waiting
                // or spent, the shared claim protects one reservation.
                sim.advance_to(60);
                sim.base(ordinary.clone());
                poll(&manager, &mut sim, true, bft_first);
                assert_eq!(
                    &sim.take_commands(),
                    if enabled { &replacement } else { &ordinary }
                );
                assert_eq!(sim.reservations().len(), 2);
                let rows = probe.take_events();
                let expected_count = usize::from(recall) + usize::from(enabled);
                for kind in ["Queued", "HandedOff"] {
                    assert_eq!(
                        rows.iter().filter(|r| r.as_str() == kind).count(),
                        expected_count
                    );
                }
            }
        }
    }
}
