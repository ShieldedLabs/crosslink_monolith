//! Experimental public outbound accounting at the local queue boundary.
//! All pending commands also consume outbound room. A terminal event or
//! local expiry ends that accounting, without attesting to STP internals.
use super::{
    ConnectionKey, EVICTION_GRACE, Instant, NetworkThreadHandle, PeerTier, address_group,
    capacity_plan::{CapacityError, CapacityPlan, CapacityPolicy},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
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
    // attest roster membership. Count an overlap once, as a finalizer.
    fn dial_class(&self, key: &ConnectionKey) -> Class {
        if self.finalizer_addresses.contains_key(key)
            || self
                .peers
                .get(key)
                .is_some_and(|p| p.tier > PeerTier::Other)
        {
            Class::Finalizer
        } else if self.configured.contains(key) {
            Class::Seed
        } else {
            Class::Ordinary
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
        let b = plan.outbound;
        let class = self.dial_class(&peer);
        let mut used = Counts::default();
        let mut pending = Counts::default();
        let mut retained = 0;
        for (key, state) in &self.peers {
            if state.inbound || state.closing {
                continue;
            }
            let role = self.dial_class(key);
            used.add(role);
            retained += usize::from(role == Class::Ordinary && state.is_connected());
        }
        for key in self.connecting.keys() {
            let role = self.dial_class(key);
            pending.add(role);
            used.add(role);
        }
        let limit = b.total - b.replacement_trials;
        let dial_limit = plan.pending.total - b.replacement_trials;
        let flex = b.flexible - b.replacement_trials;
        // Excess seeds and finalizers may compete for shared room, without
        // consuming one another's minima or ordinary service.
        let seed_extra = used.seeds.saturating_sub(b.seeds);
        let finalizer_extra = used.finalizers.saturating_sub(b.finalizers);
        let protected = match class {
            Class::Ordinary => false,
            Class::Seed => used.seeds < b.seeds,
            Class::Finalizer => used.finalizers < b.finalizers,
        };
        if class == Class::Finalizer && used.finalizers >= super::finalizer_share(b.total) {
            return false;
        }
        let pending_extra =
            pending.seeds.saturating_sub(b.seeds) + pending.finalizers.saturating_sub(b.finalizers);
        let pending_protected = match class {
            Class::Ordinary => false,
            Class::Seed => pending.seeds < b.seeds,
            Class::Finalizer => pending.finalizers < b.finalizers,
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
            self.joint_seed_demand = self.joint_seed_demand.max(used.seeds + 1);
        }
        if class == Class::Ordinary && used.ordinary >= b.ordinary {
            let missing = self.joint_seed_demand.saturating_sub(used.seeds);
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
            address_group(a.ip).is_some() && self.dial_class(&a.connection_key()) == Class::Ordinary
        }) {
            let old = self.pending_connects.remove(i).expect("queued dial");
            self.connecting.remove(&old.connection_key());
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
        let victim = self
            .peers
            .iter()
            .filter(|(key, state)| {
                !state.inbound
                    && state.is_connected()
                    && address_group(key.ip).is_some()
                    && self.dial_class(key) == Class::Ordinary
                    && now.saturating_duration_since(state.admitted_at) >= EVICTION_GRACE
            })
            .max_by_key(|(key, state)| (state.admitted_at, **key))
            .map(|(key, _)| *key);
        let Some(victim) = victim else { return false };
        self.close_at(victim, now);
        self.stats.evicted += 1;
        self.stats.borrowed_live_recalls += 1;
        true
    }
}
