//! Experimental public outbound accounting at the local queue boundary.
//! All pending commands consume outbound room. Started native work retains
//! ownership until a terminal event or the deadline of a lost dial, and
//! accepted closes until actual terminal events.
use super::{
    ConnectionKey, EVICTION_GRACE, Instant, NetworkThreadHandle, PeerTier, address_group,
    capacity_plan::{CapacityError, CapacityPlan, CapacityPolicy},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Class {
    Ordinary,
    Finalizer,
    Seed,
}

#[derive(Default)]
struct Counts {
    total: usize,
    seeds: usize,
    finalizers: usize,
    ordinary: usize,
}

impl Counts {
    fn add(&mut self, class: Class) {
        self.total += 1;
        match class {
            Class::Ordinary => self.ordinary += 1,
            Class::Finalizer => self.finalizers += 1,
            Class::Seed => self.seeds += 1,
        }
    }
}

impl NetworkThreadHandle {
    pub(super) fn joint_plan(&self, policy: CapacityPolicy) -> Result<CapacityPlan, CapacityError> {
        let plan = policy.resolve(
            self.limits.max_outbound_connections,
            self.limits.max_pending_connects,
            self.configured.len(),
        )?;
        // Existing protection and make_room use this fixed upper limit.
        if plan.outbound.finalizers > super::finalizer_share(plan.outbound.total) {
            return Err(CapacityError::IncompatibleMinima);
        }
        Ok(plan)
    }

    // Advertised eligibility suffices for dial accounting only. It cannot
    // attest roster membership. Configured overlap owns seed capacity once;
    // actual proved finalizer service is credited independently.
    pub(super) fn dial_class(&self, key: &ConnectionKey) -> Class {
        if self.configured.contains(key) { return Class::Seed; }
        if self.finalizer_addresses.contains_key(key)
            || self
                .peers
                .get(key)
                .is_some_and(|p| p.tier > PeerTier::Other)
        {
            Class::Finalizer
        } else {
            Class::Ordinary
        }
    }

    pub(super) fn joint_minimum(&self, plan: CapacityPlan, class: Class) -> usize {
        match class {
            Class::Ordinary => plan.outbound.ordinary,
            Class::Seed => plan.outbound.seeds,
            Class::Finalizer => plan.outbound.finalizers.saturating_sub(self.peers.iter()
                .filter(|(key,p)| !p.inbound && p.is_connected() && self.configured.contains(key) && p.tier > PeerTier::Other).count()),
        }
    }

    /// Invoked after coalescing. A successful recall must guarantee that all
    /// remaining dial filters will pass. Only public seed/finalizer requests
    /// can cause recall, and both are exempt from the ordinary group filter.
    pub(super) fn joint_grant(
        &mut self,
        plan: CapacityPlan,
        peer: ConnectionKey,
        now: Instant,
    ) -> bool {
        // Only start_trial may create this marker, under the same hub lock.
        if self.trial == Some((peer, now)) {
            return true;
        }
        if self.shared_leases.policy.is_some() && !self.shared_leases.gates(self, plan, peer) { return false; }
        self.capture_shared_closing();
        let b = plan.outbound;
        let class = self.dial_class(&peer);
        let mut used = Counts::default();
        let mut pending = Counts::default();
        let mut retained = 0;
        for (key, state) in &self.peers {
            if state.inbound || state.closing || self.trial.is_some_and(|(t, _)| t == *key) {
                continue;
            }
            let role = self.dial_class(key);
            used.add(role);
            retained += usize::from(role == Class::Ordinary && state.is_connected());
        }
        for key in self.connecting.keys() {
            if self.trial.is_some_and(|(t, _)| t == *key) {
                continue;
            }
            let role = self.dial_class(key);
            pending.add(role);
            used.add(role);
        }
        for (_, class) in self.shared_leases.release_counts() { used.add(class); }
        let limit = b.total - b.replacement_trials;
        let dial_limit = plan.pending.total - b.replacement_trials;
        let flex = b.flexible - b.replacement_trials;
        let finalizer_min = self.joint_minimum(plan, Class::Finalizer);
        let inbound_seeds = self.peers.iter().filter(|(key,p)|p.inbound && p.is_connected() && self.configured.contains(key)).count();
        // Excess seeds and finalizers may compete for shared room, without
        // consuming one another's minima or ordinary service.
        let seed_extra = used.seeds.saturating_sub(b.seeds);
        let finalizer_extra = used.finalizers.saturating_sub(b.finalizers);
        let protected = match class {
            Class::Ordinary => false,
            Class::Seed => used.seeds < b.seeds,
            Class::Finalizer => used.finalizers < finalizer_min,
        };
        if class == Class::Finalizer && used.finalizers >= super::finalizer_share(b.total) {
            return false;
        }
        let pending_extra =
            pending.seeds.saturating_sub(b.seeds) + pending.finalizers.saturating_sub(b.finalizers);
        let pending_protected = match class {
            Class::Ordinary => false,
            Class::Seed => pending.seeds < b.seeds,
            Class::Finalizer => pending.finalizers < finalizer_min,
        };
        if class != Class::Ordinary
            && !pending_protected
            && pending_extra >= plan.pending.flexible - b.replacement_trials
        {
            return false;
        }
        if class != Class::Ordinary && !protected && seed_extra + finalizer_extra >= flex {
            return false;
        }
        // Latch observed seed demand across timeouts. Otherwise an ordinary
        // borrower can refill a failed place before every retry, causing
        // another established recall. Reset only on policy/configuration change.
        if class == Class::Seed && protected && address_group(peer.ip).is_some() {
            self.joint_seed_demand = self.joint_seed_demand.max((used.seeds + inbound_seeds + 1).min(b.seeds));
        }
        if class == Class::Ordinary && used.ordinary >= b.ordinary {
            let missing = self.joint_seed_demand.saturating_sub(used.seeds + inbound_seeds);
            if used.total >= limit.saturating_sub(missing)
                || pending.total >= dial_limit.saturating_sub(missing)
            {
                return false;
            }
        }
        if used.total < limit && pending.total < dial_limit {
            return true;
        }
        if !protected
            || address_group(peer.ip).is_none()
            || used.total > limit
            || pending.total > dial_limit
        {
            return false;
        }
        // Reclaim only an actual surplus. Preserve ordinary pending demand
        // up to its share if the pending budget itself is exhausted.
        if retained + pending.ordinary <= b.ordinary
            || (pending.total == dial_limit && pending.ordinary <= b.ordinary)
        {
            return false;
        }
        if let Some(i) = self.pending_connects.iter().rposition(|a| {
            !self.trial.is_some_and(|(t, _)| t == a.connection_key())
                && address_group(a.ip).is_some()
                && self.dial_class(&a.connection_key()) == Class::Ordinary
        }) {
            let old = self.pending_connects.remove(i).expect("queued dial");
            self.connecting.remove(&old.connection_key());
            self.shared_leases.terminal(old.connection_key());
            self.stats.borrowed_queue_recalls += 1;
            return true;
        }
        // A live recall cannot open pending room. Wait for started ordinary
        // dials to settle rather than displacing a useful live peer first.
        if pending.total >= dial_limit
            || pending.ordinary != 0
            || retained <= b.ordinary
            || (class == Class::Seed
                && self
                    .recovery
                    .lost_at
                    .is_some_and(|lost| now.saturating_duration_since(lost) < self.recovery.grace))
        {
            return false;
        }
        if self.shared_leases.protected_recall_pending(peer, now) { return false; }
        let victim = self
            .peers
            .iter()
            .filter(|(key, state)| {
                !self.trial.is_some_and(|(t, _)| t == **key)
                    && !state.inbound
                    && state.is_connected()
                    && address_group(key.ip).is_some()
                    && self.dial_class(key) == Class::Ordinary
                    && self.shared_leases.protected_recall_allowed(key, now)
                    && now.saturating_duration_since(state.admitted_at) >= EVICTION_GRACE
            })
            .max_by_key(|(key, state)| (state.admitted_at, **key))
            .map(|(key, _)| *key);
        let Some(victim) = victim else { return false };
        self.close_at(victim, now);
        self.stats.evicted += 1;
        self.stats.borrowed_live_recalls += 1;
        self.capture_shared_closing();
        self.shared_leases.record_protected_recall(victim, peer, now);
        false
    }
}

/// Authenticated transport observations. Keep this local to the recovery
/// controller. These values must not be emitted in aggregate diagnostics.
pub struct RecoverySession {
    pub address: super::STPAddress,
    pub handshake: [u8; 64],
    pub connected: Instant,
    pub outbound: bool,
    /// Original local admission of an accepted connect command for this exact
    /// current epoch; absent for request-only, inbound or replaced associations.
    /// This is not a socket-send receipt or proof of independent selection.
    pub accepted_dial: Option<Instant>,
    pub ordinary: bool,
    pub replaceable: bool,
    pub trial: bool,
}

impl super::SharedTransport {
    /// Snapshot directly from STP events. This excludes synthetic consumers.
    pub fn recovery_sessions(&self) -> Vec<RecoverySession> {
        let hub = super::lock(&self.0);
        let h = &hub.handle;
        let now = Instant::now();
        h.peers
            .iter()
            .filter(|(_, p)| p.is_connected())
            .map(|(key, p)| {
                let trial = h.trial.is_some_and(|(t, _)| t == *key);
                RecoverySession {
                    address: p.address.clone(),
                    handshake: p.handshake_hash,
                    connected: p.connected_at,
                    outbound: !p.inbound,
                    accepted_dial: h.outbound_admitted_at(&p.address, p.handshake_hash),
                    ordinary: h.dial_class(key) == Class::Ordinary,
                    replaceable: !trial && h.can_retire(key, now),
                    trial,
                }
            })
            .collect()
    }

    /// Use only a separately reserved place for a new public group. The
    /// request must already have passed the caller's discovery filters.
    pub fn try_diversity_trial(&self, address: &super::STPAddress) -> bool {
        if address.key.len() != 32 {
            return false;
        }
        let mut hub = super::lock(&self.0);
        let now = Instant::now();
        let key = address.connection_key();
        if hub.dial_only.is_some() || hub.redial.get(&key).is_some_and(|r| now < r.retry_at) {
            return false;
        }
        hub.handle.start_trial(address, now)
    }

    /// Recheck roles, session hashes, group improvement, deadline and
    /// protection under the transport lock. The caller supplies verification.
    /// On stale donor evidence release the trial instead of evicting a peer.
    pub fn finish_diversity_trial(&self, trial: [u8; 64], donor: Option<[u8; 64]>) -> bool {
        super::lock(&self.0)
            .handle
            .finish_trial(trial, donor, Instant::now())
    }
}

impl NetworkThreadHandle {
    fn can_retire(&self, key: &ConnectionKey, now: Instant) -> bool {
        self.dial_class(key) == Class::Ordinary
            && address_group(key.ip).is_some()
            && self.peers.get(key).is_some_and(|p| {
                !p.inbound
                    && p.is_connected()
                    && now.saturating_duration_since(p.admitted_at) >= EVICTION_GRACE
            })
    }

    pub(super) fn start_trial(&mut self, address: &super::STPAddress, now: Instant) -> bool {
        if address.key.len() != 32 || self.trial.is_some() || !self.connecting.is_empty() {
            return false;
        }
        let Some(plan) = self.joint_policy.and_then(|p| self.joint_plan(p).ok()) else {
            return false;
        };
        let key = address.connection_key();
        let Some(group) = address_group(key.ip) else {
            return false;
        };
        if plan.outbound.replacement_trials != 1
            || self.dial_class(&key) != Class::Ordinary
            || self.peers.contains_key(&key)
            || self.peers.values().any(|p| p.address.key == address.key)
        {
            return false;
        }
        let live = || self.peers.iter().filter(|(_, p)| !p.inbound && !p.closing);
        if live().count() + 1 != plan.outbound.total
            || live().any(|(k, _)| address_group(k.ip) == Some(group))
            || !live().any(|(k, _)| {
                self.can_retire(k, now)
                    && live().any(|(other, p)| {
                        k != other
                            && p.is_connected()
                            && address_group(other.ip) == address_group(k.ip)
                    })
            })
        {
            return false;
        }
        self.trial = Some((key, now));
        self.initiate(address.clone(), now);
        if !self.connecting.contains_key(&key) {
            self.trial = None;
            return false;
        }
        true
    }

    pub(super) fn finish_trial(
        &mut self,
        trial: [u8; 64],
        donor: Option<[u8; 64]>,
        now: Instant,
    ) -> bool {
        let Some((key, _)) = self.trial else {
            return false;
        };
        let Some(p) = self.peers.get(&key) else {
            return false;
        };
        if p.handshake_hash != trial || !p.is_connected() || p.inbound {
            return false;
        }
        self.trial = None;
        if self.dial_class(&key) != Class::Ordinary {
            return false;
        }
        let live = || {
            self.peers
                .iter()
                .filter(|(k, s)| **k != key && !s.inbound && s.is_connected())
        };
        let donor_key = live()
            .find(|(_, s)| Some(s.handshake_hash) == donor)
            .map(|(k, _)| *k);
        let count = |group| live().filter(|(k, _)| address_group(k.ip) == group).count();
        if let Some(old) = donor_key {
            let n = count(address_group(old.ip));
            if self.can_retire(&old, now)
                && n >= 2
                && now.saturating_duration_since(p.connected_at)
                    <= std::time::Duration::from_secs(30)
                && count(address_group(key.ip)) == 0
                && live()
                    .all(|(k, _)| address_group(k.ip).is_none() || count(address_group(k.ip)) <= n)
            {
                self.close_at(old, now);
                self.stats.evicted += 1;
                return true;
            }
        }
        self.close_at(key, now);
        false
    }
}

impl super::SharedTransport {
    /// Enforce an existing attributable identity penalty only against the
    /// observed ordinary session. Never transfer a close to its successor.
    pub fn close_observed_ordinary(&self, address: &super::STPAddress, session: [u8; 64]) -> bool {
        if address.key.len() != 32 {
            return false;
        }
        let key = address.connection_key();
        let mut hub = super::lock(&self.0);
        let h = &mut hub.handle;
        if h.joint_policy.is_none()
            || h.dial_class(&key) != Class::Ordinary
            || !h.peers.get(&key).is_some_and(|p| {
                p.is_connected() && p.handshake_hash == session && p.address == *address
            })
        {
            return false;
        }
        h.close_now(key);
        true
    }
}
