//! Deterministic seed tests. Exercise the production hub without a dispatcher or a
//! running STP pump. Command acceptance and terminal events are controlled separately.
use super::*;
use crate::stp::MAGIC2_APP_CROSSLINK;
use shielded_transport_pigeon::pump::{ConnectFailure, DisconnectReason};
use std::net::Ipv6Addr;

#[derive(Default)]
pub(super) struct Control {
    full: bool,
    accepted: Vec<STPAddress>,
}

impl Control {
    pub(super) fn try_connect(&mut self, address: &STPAddress) -> bool {
        if self.full {
            return false;
        }
        self.accepted.push(address.clone());
        true
    }
}

/// One observed seed, a virtual clock and two independent consumer snapshots.
pub struct SeedSimulation {
    hub: Hub,
    _pump: Pump,
    seed: STPAddress,
    bft_seeds: Vec<STPAddress>,
    origin: Instant,
    now: Instant,
    dial_at: u64,
    snapshots: [Vec<(STPAddress, [u8; 64])>; Consumer::COUNT],
    generation: u8,
}

impl SeedSimulation {
    /// A dormant endpoint binds only ephemeral loopback. No packet is sent.
    pub fn new(seed: STPAddress, observer: network_trace::SeedTrace) -> Self {
        let local = crate::new_keypair_from_connect_magic1_with_seed(seed.magic1, [1; 32]).unwrap();
        let (mut handle, pump) = NetworkThreadHandle::new_unstarted_on(
            vec![local],
            0,
            None,
            (1_000_000, 512 * 1024, 8 << 20),
            TransportLimits {
                rings: RingConfig {
                    send: 8,
                    control: 1,
                    receive: 8,
                },
                ..Default::default()
            },
            Some(Ipv6Addr::LOCALHOST.into()),
        );
        handle.simulated = Some(Control::default());
        handle.seed_trace = Some(observer);
        let mut hub = Hub {
            handle,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        };
        for consumer in &mut hub.consumers {
            consumer.attached = true;
        }
        let origin = Instant::now();
        Self {
            hub,
            _pump: pump,
            bft_seeds: vec![seed.clone()],
            seed,
            origin,
            now: origin,
            dial_at: 0,
            snapshots: Default::default(),
            generation: 0,
        }
    }

    /// Set the synthetic capacity and configured keys before servicing either consumer.
    pub fn configure_dials(&mut self, seeds: Vec<STPAddress>, pending: usize, outbound: usize) {
        let handle = &mut self.hub.handle;
        assert!(handle.connecting.is_empty() && handle.peers.is_empty());
        handle.configured = seeds.iter().map(STPAddress::connection_key).collect();
        handle.limits.max_pending_connects = pending;
        handle.limits.max_outbound_connections = outbound;
        self.bft_seeds = seeds;
    }

    /// Enable the opt-in live joint policy with simulated roster eligibility.
    pub fn configure_joint(&mut self, finalizers: &[STPAddress]) {
        let policy = capacity_plan::CapacityPolicy::default();
        self.hub
            .handle
            .joint_plan(policy)
            .expect("compatible simulated limits");
        self.hub.handle.joint_policy = Some(policy);
        self.hub.handle.set_finalizers(
            &[],
            finalizers
                .iter()
                .map(|a| (a.connection_key(), PeerTier::CurrentRoster))
                .collect(),
        );
    }
    /// Rotate the shared places too, as a node does. Call after `configure_joint`.
    pub fn configure_leases(&mut self, policy: capacity_plan::SharedLeasePolicy) {
        let handle = &mut self.hub.handle;
        let joint = handle.joint_policy.expect("the joint policy comes first");
        policy
            .validate(handle.joint_plan(joint).expect("compatible simulated limits"))
            .expect("valid lease policy");
        handle.shared_leases.policy = Some(policy);
    }
    /// Inject authentication without claiming any wire I/O.
    pub fn authenticate_peer(&mut self, address: STPAddress) {
        self.generation = self.generation.wrapping_add(1);
        self.inject(Event::Connected {
            peer: address.connection_key(),
            address,
            handshake_hash: [self.generation; 64],
            magic2: MAGIC2_APP_CROSSLINK,
        });
    }
    /// Inject an independent terminal failure event.
    pub fn fail_peer(&mut self, address: STPAddress) {
        self.inject(Event::ConnectFailed {
            address,
            reason: ConnectFailure::TimedOut,
        });
    }

    /// Set the opt-in ordinary floor before the first simulated service.
    pub fn configure_recovery(&mut self, floor: std::num::NonZeroUsize) {
        let handle = &mut self.hub.handle;
        assert!(handle.connecting.is_empty() && handle.peers.is_empty());
        handle.recovery.configure(Some(floor));
    }

    /// Local reservations include commands already handed to the simulated endpoint.
    pub fn reservations(&self) -> HashSet<ConnectionKey> {
        self.hub.handle.connecting.keys().copied().collect()
    }

    /// FIFO commands still awaiting endpoint acceptance.
    pub fn queued(&self) -> Vec<STPAddress> {
        self.hub.handle.pending_connects.iter().cloned().collect()
    }

    pub fn advance_to(&mut self, seconds: u64) {
        let next = self.origin + Duration::from_secs(seconds);
        assert!(next >= self.now);
        self.now = next;
    }

    pub fn set_full(&mut self, full: bool) {
        self.hub.handle.simulated.as_mut().unwrap().full = full;
    }

    /// The simulated endpoint is an independent witness for the HandedOff trace hook.
    pub fn take_commands(&mut self) -> Vec<STPAddress> {
        std::mem::take(&mut self.hub.handle.simulated.as_mut().unwrap().accepted)
    }

    pub fn live(&self) -> bool {
        self.hub.handle.is_connected(self.seed.connection_key())
    }

    fn inject(&mut self, event: Event) {
        self.hub
            .handle
            .handle_event(event, &mut SessionMessages::new(), self.now);
    }

    pub fn authenticate(&mut self) {
        self.generation += 1;
        self.inject(Event::Connected {
            peer: self.seed.connection_key(),
            address: self.seed.clone(),
            handshake_hash: [self.generation; 64],
            magic2: MAGIC2_APP_CROSSLINK,
        });
    }

    pub fn disconnect(&mut self) {
        self.inject(Event::Disconnected {
            peer: self.seed.connection_key(),
            reason: DisconnectReason::TimedOut,
        });
    }

    pub fn fail(&mut self) {
        self.inject(Event::ConnectFailed {
            address: self.seed.clone(),
            reason: ConnectFailure::TimedOut,
        });
    }

    pub fn base_snapshot(&self) -> &[(STPAddress, [u8; 64])] {
        &self.snapshots[Consumer::Base as usize]
    }

    pub fn base(&mut self, requests: Vec<STPAddress>) {
        self.service(Consumer::Base, requests);
    }

    pub fn bft(&mut self) {
        self.service(Consumer::Bft, Vec::new());
    }

    fn service(&mut self, consumer: Consumer, requests: Vec<STPAddress>) {
        let snapshot = &mut self.snapshots[consumer as usize];
        let mut push = NetworkThreadPush {
            wanted_connections: std::mem::take(snapshot),
            initiate_connections: requests,
            ..Default::default()
        };
        if consumer == Consumer::Bft {
            crate::engine::runtime::request_missing_seeds(
                &self.bft_seeds,
                &mut push,
                &mut self.dial_at,
                (self.now - self.origin).as_millis().try_into().unwrap(),
            )
            .unwrap();
        }
        *snapshot = self
            .hub
            .service_with_clock(consumer, push, || self.now)
            .current_connections;
    }
}
