//! Opt-in ownership of genuinely shared outbound places. Protected reservations
//! and ranked finalizer minima are not lease victims. Fairness starts at a retained
//! eligible demand; ordinary admission/source fairness remains a separate premise.
use super::capacity_plan::{CapacityError, CapacityPlan, SharedLeasePolicy};
use super::joint_dials::Class;
use super::*;

#[derive(Clone)]
struct Candidate {
    address: STPAddress,
    class: Class,
}
#[derive(Clone)]
struct Owner {
    address: STPAddress,
    deadline: Instant,
    first_connected: Option<Instant>,
    first_epoch: Option<[u8; 64]>,
}
struct Retiring {
    owner: Owner,
    class: Class,
    sent: bool,
    target: Option<ConnectionKey>,
    target_address: Option<STPAddress>,
}
#[derive(Default)]
pub(super) struct SharedLeases {
    pub(super) policy: Option<SharedLeasePolicy>,
    anchors: HashMap<ConnectionKey, Class>,
    owners: HashMap<ConnectionKey, Owner>,
    // Bounded by current native capacity owners, including protected anchors.
    // Role changes and rehandshakes do not create a new ownership lifetime.
    horizons: HashMap<ConnectionKey, (Instant, Owner)>,
    retiring: HashMap<ConnectionKey, Retiring>,
    candidates: HashMap<ConnectionKey, Candidate>,
    demanded: HashSet<Class>,
    offered: HashSet<ConnectionKey>,
    active_ordinary: Option<HashSet<ConnectionKey>>,
    active_addresses: Option<Vec<STPAddress>>,
    seed_demand: HashMap<ConnectionKey, STPAddress>,
    attempts: HashMap<ConnectionKey, STPAddress>,
    ordinary: VecDeque<ConnectionKey>,
    seeds: VecDeque<ConnectionKey>,
    claims: HashMap<ConnectionKey, bool>, // false until actual donor release
    prefer_ordinary: bool,
    last_recall: Option<Instant>,
    pub(super) granted: Vec<STPAddress>,
}
impl SharedLeases {
    fn minimum(_h: &NetworkThreadHandle, plan: CapacityPlan, class: Class) -> usize {
        match class {
            Class::Ordinary => plan.outbound.ordinary,
            Class::Seed => plan.outbound.seeds,
            Class::Finalizer => plan.outbound.finalizers,
        }
    }
    fn erase_candidate(&mut self, key: &ConnectionKey) {
        self.candidates.remove(key);
        self.ordinary.retain(|k| k != key);
        self.seeds.retain(|k| k != key);
    }
    fn queue(&mut self, address: STPAddress, class: Class) {
        if class == Class::Finalizer {
            return;
        }
        let key = address.connection_key();
        if self
            .candidates
            .get(&key)
            .is_some_and(|c| c.address == address && c.class == class)
        {
            return;
        }
        // A routing-key alias is not the same endpoint or the same FIFO claim.
        self.erase_candidate(&key);
        self.claims.remove(&key);
        self.candidates.insert(key, Candidate { address, class });
        if class == Class::Seed {
            self.seeds.push_back(key);
        } else {
            self.ordinary.push_back(key);
        }
    }
    fn sync(&mut self, h: &NetworkThreadHandle, plan: CapacityPlan, now: Instant) {
        let policy = self.policy.expect("enabled lease mode");
        let mut active: Vec<_> = h
            .peers
            .iter()
            .filter(|(_, p)| !p.inbound && !p.closing)
            .map(|(key, p)| (*key, h.dial_class(key), p.address.clone(), p.admitted_at))
            .chain(h.connecting.iter().filter_map(|(key, since)| {
                h.pending_connects
                    .iter()
                    .find(|a| a.connection_key() == *key)
                    .or_else(|| self.attempts.get(key))
                    .or_else(|| self.owners.get(key).map(|o| &o.address))
                    .or_else(|| self.seed_demand.get(key))
                    .or_else(|| self.candidates.get(key).map(|c| &c.address))
                    .map(|address| (*key, h.dial_class(key), address.clone(), *since))
            }))
            .collect();
        active.sort_by_key(|(key, _, _, since)| (*since, *key));
        active.dedup_by_key(|(key, _, _, _)| *key);
        self.horizons.retain(|key, _| {
            h.peers.contains_key(key)
                || h.connecting.contains_key(key)
                || self.retiring.contains_key(key)
        });
        for (key, _, address, since) in &active {
            let fresh_lifetime = self.horizons.get(key).is_none_or(|(admitted, owner)| {
                *admitted != *since && owner.first_connected.is_some()
            });
            if fresh_lifetime {
                self.horizons.insert(
                    *key,
                    (
                        *since,
                        Owner {
                            address: address.clone(),
                            deadline: since.checked_add(policy.lease).unwrap_or(now),
                            first_connected: None,
                            first_epoch: None,
                        },
                    ),
                );
            }
            let (admitted, history) = self.horizons.get_mut(key).expect("current lifetime");
            // Pending -> first Connected may change admitted_at; keep the grant
            // horizon and add the first real established window exactly once.
            if history.first_connected.is_none() {
                *admitted = *since;
            }
            if let Some(existing) = self.owners.get(key) {
                if !fresh_lifetime && existing.address.key == address.key {
                    *history = existing.clone();
                }
            }
            // A new full identity on the same held backend route is not a new
            // fair capacity admission. Clear identity metadata while retaining
            // the capacity lifetime's first establishment and deadline.
            if history.address.key != address.key {
                history.address = address.clone();
                history.first_epoch = h
                    .peers
                    .get(key)
                    .filter(|p| p.is_connected())
                    .map(|p| p.handshake_hash);
            }
            if let Some(peer) = h.peers.get(key).filter(|p| p.is_connected()) {
                if history.first_connected.is_none() {
                    history.first_connected = Some(peer.connected_at);
                    history.first_epoch = Some(peer.handshake_hash);
                    let window = policy
                        .service_window
                        .max(policy.min_established)
                        .max(EVICTION_GRACE);
                    history.deadline = history
                        .deadline
                        .max(peer.connected_at.checked_add(window).unwrap_or(now));
                }
            }
        }
        let ranked = h.ranked_finalizers(false, true);
        self.anchors.retain(|key, class| {
            active.iter().any(|(k, c, _, _)| k == key && c == class)
                && (*class != Class::Finalizer
                    || h.peers.get(key).is_none_or(|p| p.tier == PeerTier::Other)
                    || ranked.contains(key))
        });
        for (key, class, _, _) in &active {
            if self.retiring.contains_key(key) || self.anchors.contains_key(key) {
                continue;
            }
            if *class == Class::Finalizer
                && h.peers.get(key).is_some_and(|p| p.tier > PeerTier::Other)
                && !ranked.contains(key)
            {
                continue;
            }
            let count = self.anchors.values().filter(|c| *c == class).count();
            if count < Self::minimum(h, plan, *class) {
                self.anchors.insert(*key, *class);
            }
        }
        self.owners.retain(|key, _| {
            !self.anchors.contains_key(key) && active.iter().any(|(k, _, _, _)| k == key)
        });
        let shared = plan.outbound.flexible - plan.outbound.replacement_trials;
        for (key, _, _, _) in &active {
            if self.anchors.contains_key(key)
                || self.retiring.contains_key(key)
                || self.owners.contains_key(key)
            {
                continue;
            }
            if self.owners.len()
                + self.retiring.len()
                + self.claims.values().filter(|ready| **ready).count()
                >= shared
            {
                break;
            }
            self.owners.insert(*key, self.horizons[key].1.clone());
        }
        for (key, owner) in &mut self.owners {
            if let Some((_, history)) = self.horizons.get(key) {
                *owner = history.clone();
            }
        }
    }

    fn shared_eligible(
        &self,
        h: &NetworkThreadHandle,
        candidate: &Candidate,
        free: bool,
        now: Instant,
    ) -> bool {
        let key = candidate.address.connection_key();
        if !self.offered.contains(&key)
            || candidate.address.key.len() != 32
            || address_group(candidate.address.ip).is_none()
            || h.peers.contains_key(&key)
            || h.connecting.contains_key(&key)
            || self.retiring.contains_key(&key)
            || h.my_public_keys.iter().any(|k| *k == candidate.address.key)
        {
            return false;
        }
        if h.peers
            .values()
            .any(|p| !p.closing && p.address.key == candidate.address.key)
        {
            return false;
        }
        candidate.class == Class::Seed
            || h.shared_group_room(&candidate.address, None)
            || (!free
                && self.owners.iter().any(|(key, owner)| {
                    now >= owner.deadline
                        && h.peers.get(key).is_some_and(|p| {
                            p.is_connected() && h.shared_surplus_recall_allowed(key)
                        })
                        && h.shared_group_room(&candidate.address, Some(*key))
                }))
    }
    fn next(&self, h: &NetworkThreadHandle, free: bool, now: Instant) -> Option<ConnectionKey> {
        let (first, second) = if self.prefer_ordinary {
            (&self.ordinary, &self.seeds)
        } else {
            (&self.seeds, &self.ordinary)
        };
        first
            .iter()
            .chain(second)
            .find(|key| {
                self.candidates
                    .get(key)
                    .is_some_and(|c| self.shared_eligible(h, c, free, now))
            })
            .copied()
    }
    fn prepare(
        &mut self,
        h: &mut NetworkThreadHandle,
        requests: Vec<STPAddress>,
        now: Instant,
    ) -> Vec<STPAddress> {
        let policy = self.policy.expect("enabled lease mode");
        let plan = h
            .joint_plan(h.joint_policy.expect("validated capacity policy"))
            .expect("validated plan");
        self.sync(h, plan, now);
        self.seed_demand.retain(|key, _| h.configured.contains(key));
        self.offered = requests.iter().map(STPAddress::connection_key).collect();
        let ordinary_requested: HashSet<_> = self.active_ordinary.take().unwrap_or_else(|| {
            requests
                .iter()
                .filter(|a| h.dial_class(&a.connection_key()) == Class::Ordinary)
                .map(STPAddress::connection_key)
                .collect()
        });
        let active_addresses = self
            .active_addresses
            .take()
            .unwrap_or_else(|| requests.clone());
        self.seed_demand.retain(|key, address| {
            h.configured.contains(key) && active_addresses.contains(address)
        });
        // A last consumer withdrawal cancels only a close not handed to STP.
        // Sent controls remain owned until a real terminal event.
        let canceled: Vec<_> = self
            .retiring
            .iter()
            .filter(|(_, r)| {
                !r.sent
                    && r.target.is_some_and(|target| {
                        !active_addresses.iter().any(|a| {
                            r.target_address.as_ref().map_or_else(
                                || a.connection_key() == target,
                                |expected| a == expected,
                            )
                        })
                    })
            })
            .map(|(key, _)| *key)
            .collect();
        for key in canceled {
            let r = self.retiring.remove(&key).expect("selected recall");
            if let Some(target) = r.target {
                self.claims.remove(&target);
            }
            if let Some(peer) = h.peers.get_mut(&key) {
                peer.closing = false;
            }
            self.owners.insert(key, r.owner);
        }
        let obsolete: Vec<_> = self
            .candidates
            .iter()
            .filter(|(key, c)| {
                !active_addresses.iter().any(|a| *a == c.address)
                    || (c.class == Class::Seed && !h.configured.contains(key))
                    || (c.class == Class::Ordinary && !ordinary_requested.contains(key))
                    || h.dial_class(key) != c.class
            })
            .map(|(key, _)| *key)
            .collect();
        for key in obsolete {
            self.erase_candidate(&key);
            self.claims.remove(&key);
        }
        for address in &requests {
            let key = address.connection_key();
            let class = h.dial_class(&key);
            if class == Class::Seed
                && address.key.len() == 32
                && !h.connecting.contains_key(&key)
                && !h.peers.get(&key).is_some_and(|p| !p.closing)
            {
                self.seed_demand.insert(key, address.clone());
            }
            if address.key.len() != 32
                || h.peers.contains_key(&key)
                || h.connecting.contains_key(&key)
            {
                continue;
            }
            if class == Class::Ordinary && self.ordinary.len() >= h.limits.max_pending_connects {
                continue;
            }
            self.queue(address.clone(), class);
        }
        let seed_requests: Vec<_> = self.seed_demand.values().cloned().collect();
        for address in seed_requests {
            let key = address.connection_key();
            if !h.peers.contains_key(&key) && !h.connecting.contains_key(&key) {
                self.queue(address, h.dial_class(&key));
            }
        }
        self.demanded = requests
            .iter()
            .chain(self.seed_demand.values())
            .filter(|a| {
                !h.peers.contains_key(&a.connection_key())
                    && !h.connecting.contains_key(&a.connection_key())
                    && (h.dial_class(&a.connection_key()) != Class::Ordinary
                        || h.shared_group_room(a, None))
            })
            .map(|a| h.dial_class(&a.connection_key()))
            .collect();
        self.claims
            .retain(|key, _| self.offered.contains(key) && self.candidates.contains_key(key));
        // Reserve genuinely free shared capacity before processing earlier
        // ordinary borrowers; a successful class grant, not a poll, rotates.
        let occupied = h
            .peers
            .values()
            .filter(|p| !p.inbound && !p.closing)
            .count()
            + h.connecting.len()
            + self.retiring.len();
        let free =
            (plan.outbound.total - plan.outbound.replacement_trials).saturating_sub(occupied);
        if self.claims.is_empty() && free > 0 {
            if let Some(key) = self.next(h, true, now) {
                self.claims.insert(key, true);
            }
        }
        if self.claims.is_empty()
            && self.retiring.len() < policy.max_releasing
            && self
                .last_recall
                .is_none_or(|last| now.saturating_duration_since(last) >= policy.recall_interval)
        {
            if let Some(target) = self.next(h, false, now) {
                let victim = self
                    .owners
                    .iter()
                    .filter(|(key, owner)| {
                        h.peers.get(key).is_some_and(|p| {
                            p.is_connected() && h.shared_surplus_recall_allowed(key)
                        }) && now >= owner.deadline
                            && h.shared_group_room(&self.candidates[&target].address, Some(**key))
                    })
                    .min_by_key(|(key, owner)| (owner.deadline, **key))
                    .map(|(key, _)| *key);
                if let Some(victim) = victim {
                    let owner = self.owners.remove(&victim).expect("chosen owner");
                    self.retiring.insert(
                        victim,
                        Retiring {
                            owner,
                            class: h.dial_class(&victim),
                            sent: false,
                            target: Some(target),
                            target_address: Some(self.candidates[&target].address.clone()),
                        },
                    );
                    self.claims.insert(target, false);
                    self.last_recall = Some(now);
                    h.close_at(victim, now);
                }
            }
        }
        let mut ordered = requests;
        for (key, ready) in &self.claims {
            if *ready {
                if let Some(candidate) = self.candidates.get(key) {
                    ordered.retain(|a| a.connection_key() != *key);
                    ordered.insert(0, candidate.address.clone());
                }
            }
        }
        ordered
    }
    pub(super) fn release_counts(&self) -> Vec<(ConnectionKey, Class)> {
        self.retiring
            .iter()
            .map(|(key, retiring)| (*key, retiring.class))
            .collect()
    }
    fn used_class(&self, h: &NetworkThreadHandle, class: Class) -> usize {
        h.peers
            .iter()
            .filter(|(key, p)| !p.inbound && !p.closing && h.dial_class(key) == class)
            .count()
            + h.connecting
                .keys()
                .filter(|key| h.dial_class(key) == class)
                .count()
            + self.retiring.values().filter(|r| r.class == class).count()
    }
    pub(super) fn excess(
        &self,
        h: &NetworkThreadHandle,
        plan: CapacityPlan,
        key: ConnectionKey,
    ) -> bool {
        let class = h.dial_class(&key);
        self.used_class(h, class) >= Self::minimum(h, plan, class)
    }
    pub(super) fn gates(
        &self,
        h: &NetworkThreadHandle,
        plan: CapacityPlan,
        peer: ConnectionKey,
    ) -> bool {
        if self.retiring.contains_key(&peer) {
            return false;
        }
        let class = h.dial_class(&peer);
        if self.claims.get(&peer) == Some(&false) {
            return false;
        }
        if self.used_class(h, class) < Self::minimum(h, plan, class) {
            return true;
        }
        let occupied = h
            .peers
            .values()
            .filter(|p| !p.inbound && !p.closing)
            .count()
            + h.connecting.len()
            + self.retiring.len();
        let missing: usize = self
            .demanded
            .iter()
            .map(|c| {
                h.joint_minimum(plan, *c)
                    .saturating_sub(self.used_class(h, *c))
            })
            .sum();
        let reserved = self
            .claims
            .iter()
            .filter(|(key, ready)| **ready && **key != peer)
            .count();
        occupied + reserved + missing < plan.outbound.total - plan.outbound.replacement_trials
    }
    pub(super) fn admitted(&mut self, address: &STPAddress, excess: bool) {
        let key = address.connection_key();
        if self.claims.remove(&key) == Some(true) && excess {
            if let Some(candidate) = self.candidates.get(&key) {
                self.prefer_ordinary = candidate.class == Class::Seed;
            }
        }
        self.erase_candidate(&key);
        self.seed_demand.remove(&key);
        self.attempts.insert(key, address.clone());
        self.granted.push(address.clone());
    }
    pub(super) fn control_sent(&mut self, key: ConnectionKey) {
        if let Some(retiring) = self.retiring.get_mut(&key) {
            retiring.sent = true;
        }
    }
    pub(super) fn terminal(&mut self, key: ConnectionKey) {
        if let Some(retiring) = self.retiring.remove(&key) {
            if let Some(target) = retiring.target {
                let same_offer = retiring.target_address.as_ref().is_none_or(|address| {
                    self.candidates
                        .get(&target)
                        .is_some_and(|c| &c.address == address)
                });
                if same_offer {
                    if let Some(ready) = self.claims.get_mut(&target) {
                        *ready = true;
                    }
                }
            }
        }
        self.owners.remove(&key);
        self.horizons.remove(&key);
        self.anchors.remove(&key);
        self.attempts.remove(&key);
    }
}

impl NetworkThreadHandle {
    pub(super) fn prepare_shared_requests(
        &mut self,
        requests: Vec<STPAddress>,
        now: Instant,
    ) -> Vec<STPAddress> {
        if self.shared_leases.policy.is_none() {
            return requests;
        }
        self.capture_shared_closing();
        let mut state = std::mem::take(&mut self.shared_leases);
        let ordered = state.prepare(self, requests, now);
        self.shared_leases = state;
        ordered
    }
    pub(super) fn shared_group_room(
        &self,
        address: &STPAddress,
        retiring: Option<ConnectionKey>,
    ) -> bool {
        let key = address.connection_key();
        if self.dial_class(&key) != Class::Ordinary {
            return true;
        }
        let Some(group) = address_group(address.ip) else {
            return false;
        };
        let protected = self.protected(false);
        let in_group = self
            .peers
            .iter()
            .filter(|(_, p)| !p.inbound && !p.closing)
            .map(|(key, _)| key)
            .chain(self.connecting.keys())
            .filter(|k| {
                Some(**k) != retiring
                    && address_group(k.ip) == Some(group)
                    && !protected.contains(k)
                    && self.dial_class(k) == Class::Ordinary
            })
            .count();
        in_group < super::group_share(self.limits.max_outbound_connections)
    }
}
impl SharedTransport {
    /// Enable only with explicit operator timing. Requires joint accounting and
    /// a quiescent configuration boundary; active policies are idempotent only.
    pub fn set_shared_lease_policy(
        &self,
        policy: Option<SharedLeasePolicy>,
    ) -> Result<(), CapacityError> {
        let mut hub = lock(&self.0);
        if hub.handle.shared_leases.policy == policy {
            return Ok(());
        }
        if !hub.handle.peers.is_empty()
            || !hub.handle.connecting.is_empty()
            || !hub.handle.shared_leases.retiring.is_empty()
        {
            return Err(CapacityError::SharedLeaseBusy);
        }
        if let Some(policy) = policy {
            let capacity = hub
                .handle
                .joint_policy
                .ok_or(CapacityError::SharedLeaseNeedsCapacity)?;
            policy.validate(hub.handle.joint_plan(capacity)?)?;
            if [
                policy.lease,
                policy.service_window,
                policy.min_established,
                policy.recall_interval,
            ]
            .iter()
            .any(|d| Instant::now().checked_add(*d).is_none())
            {
                return Err(CapacityError::InvalidSharedLease);
            }
        }
        for state in &mut hub.consumers {
            state.shared_intents.clear();
        }
        hub.handle.shared_leases = SharedLeases {
            policy,
            ..Default::default()
        };
        Ok(())
    }
}

impl SharedLeases {
    pub(super) fn is_retiring(&self, key: &ConnectionKey) -> bool {
        self.retiring.contains_key(key)
    }
    pub(super) fn control_was_sent(&self, key: &ConnectionKey) -> bool {
        self.retiring.get(key).is_some_and(|r| r.sent)
    }
    pub(super) fn protected_recall_pending(&self, target: ConnectionKey, now: Instant) -> bool {
        self.retiring.values().any(|r| r.target == Some(target))
            || self.policy.is_some_and(|p| {
                self.retiring.len() >= p.max_releasing
                    || self
                        .last_recall
                        .is_some_and(|at| now.saturating_duration_since(at) < p.recall_interval)
            })
    }
    pub(super) fn record_protected_recall(
        &mut self,
        donor: ConnectionKey,
        target: ConnectionKey,
        now: Instant,
    ) {
        if let Some(retiring) = self.retiring.get_mut(&donor) {
            retiring.target = Some(target);
        }
        self.last_recall = Some(now);
    }
    pub(super) fn protected_recall_allowed(&self, key: &ConnectionKey, now: Instant) -> bool {
        !self.retiring.contains_key(key) && self.owners.get(key).is_none_or(|o| now >= o.deadline)
    }
}
impl NetworkThreadHandle {
    // New ordinary offers must fit now or after a real shared owner's
    // eventual release. Ignore its age: an eligible one-shot may wait for the
    // existing service window. Later group churn never evicts retained intents.
    fn shared_retention_group_eligible(&self, address: &STPAddress) -> bool {
        self.shared_group_room(address, None)
            || self.shared_leases.owners.keys().any(|key| {
                self.shared_surplus_recall_allowed(key)
                    && self.shared_group_room(address, Some(*key))
            })
    }
    fn shared_identity_owned(&self, identity: &[u8]) -> bool {
        self.peers.values().any(|p| p.address.key == identity)
            || self
                .shared_leases
                .retiring
                .values()
                .any(|r| r.owner.address.key == identity)
            || self.connecting.keys().any(|key| {
                self.pending_connects
                    .iter()
                    .find(|a| a.connection_key() == *key)
                    .or_else(|| self.shared_leases.attempts.get(key))
                    .or_else(|| {
                        self.shared_leases
                            .horizons
                            .get(key)
                            .map(|(_, h)| &h.address)
                    })
                    .is_some_and(|a| a.key == identity)
            })
    }
    fn shared_surplus_recall_allowed(&self, key: &ConnectionKey) -> bool {
        self.peers
            .get(key)
            .is_none_or(|p| p.tier == PeerTier::Other)
            || !self.ranked_finalizers(false, true).contains(key)
    }
    pub(super) fn confirmed_capacity(&self) -> bool {
        self.joint_policy.is_some()
            || self.recovery.enabled()
            || !self.shared_leases.retiring.is_empty()
    }
    pub(super) fn capture_shared_closing(&mut self) {
        if !self.confirmed_capacity() {
            return;
        }
        let mut state = std::mem::take(&mut self.shared_leases);
        let rescued: Vec<_> = state
            .retiring
            .iter()
            .filter(|(key, r)| {
                !r.sent && r.target.is_some() && !self.shared_surplus_recall_allowed(key)
            })
            .map(|(key, _)| *key)
            .collect();
        for key in rescued {
            let retiring = state.retiring.remove(&key).expect("chosen retirement");
            if let Some(target) = retiring.target {
                state.claims.remove(&target);
            }
            if let Some(peer) = self.peers.get_mut(&key) {
                peer.closing = false;
            }
            state.owners.insert(key, retiring.owner);
        }
        for (key, peer) in &self.peers {
            if !peer.closing || peer.inbound || state.retiring.contains_key(key) {
                continue;
            }
            let owner = state.owners.remove(key).unwrap_or_else(|| Owner {
                address: peer.address.clone(),
                deadline: peer.connected_at,
                first_connected: Some(peer.connected_at),
                first_epoch: Some(peer.handshake_hash),
            });
            state.retiring.insert(
                *key,
                Retiring {
                    owner,
                    class: self.dial_class(key),
                    sent: false,
                    target: None,
                    target_address: None,
                },
            );
        }
        self.shared_leases = state;
    }
}

/// An ordinary dial waits for a place at most this many leases: long enough for one lent just
/// before to be recalled, and short enough that dials nobody can grant do not fill the queue.
const WAITING_DIAL_LEASES: u32 = 2;

/// Opaque one-shot dial intent. A stale handle or earlier intent cannot
/// withdraw a new intent at the same endpoint. Tokens are local observations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedRequestToken {
    consumer: Consumer,
    generation: u64,
    serial: u64,
    key: ConnectionKey,
}
#[derive(Clone)]
pub(super) struct Intent {
    token: SharedRequestToken,
    address: STPAddress,
    issued_class: Class,
    since: Instant,
}
impl Hub {
    pub(super) fn retain_shared_intents(
        &mut self,
        me: Consumer,
        requests: Vec<STPAddress>,
        now: Instant,
    ) -> Vec<STPAddress> {
        let Some(policy) = self.handle.shared_leases.policy else {
            return requests;
        };
        // Refresh real owner roles before eligibility admission. This neither
        // recalls a peer nor treats global fullness/young leases as unavailable.
        if let Some(plan) = self
            .handle
            .joint_policy
            .and_then(|p| self.handle.joint_plan(p).ok())
        {
            let mut ledger = std::mem::take(&mut self.handle.shared_leases);
            ledger.sync(&self.handle, plan, now);
            self.handle.shared_leases = ledger;
        }
        // A withdrawn role is not a new ordinary discovery request. Prune
        // before admitting more registry entries, including on other consumers.
        let longest_wait = policy.lease.saturating_mul(WAITING_DIAL_LEASES);
        for state in &mut self.consumers {
            state.shared_intents.retain(|key, intent| {
                intent.issued_class == self.handle.dial_class(key)
                    && (intent.issued_class != Class::Ordinary
                        || now.saturating_duration_since(intent.since) < longest_wait)
            });
        }
        let state = &mut self.consumers[me as usize];
        for address in requests {
            let key = address.connection_key();
            if address.key.len() != 32
                || self.handle.my_public_keys.iter().any(|k| *k == address.key)
                || (self.handle.dial_class(&key) == Class::Ordinary
                    && super::address_group(address.ip).is_none())
                || self.handle.connecting.contains_key(&key)
                || self.handle.peers.get(&key).is_some_and(|p| !p.closing)
            {
                continue;
            }
            if state
                .shared_intents
                .get(&key)
                .is_some_and(|i| i.address == address)
            {
                continue;
            }
            if self.handle.dial_class(&key) == Class::Ordinary
                && (!self.handle.shared_retention_group_eligible(&address)
                    || self.handle.shared_identity_owned(&address.key))
            {
                continue;
            }
            if !state.shared_intents.contains_key(&key)
                && self.handle.dial_class(&key) == Class::Ordinary
                && state
                    .shared_intents
                    .keys()
                    .filter(|k| self.handle.dial_class(k) == Class::Ordinary)
                    .count()
                    >= self.handle.limits.max_pending_connects
            {
                continue;
            }
            let Some(serial) = state.shared_serial.checked_add(1) else {
                continue;
            };
            state.shared_serial = serial;
            state.shared_intents.insert(
                key,
                Intent {
                    token: SharedRequestToken {
                        consumer: me,
                        generation: state.generation,
                        serial,
                        key,
                    },
                    issued_class: self.handle.dial_class(&key),
                    address,
                    since: now,
                },
            );
        }
        // Oldest first: whoever picks an address must not pick its place in the queue.
        let mut waiting: Vec<_> = self
            .consumers
            .iter()
            .filter(|s| s.attached)
            .flat_map(|s| s.shared_intents.values())
            .collect();
        waiting.sort_by_key(|i| (i.since, i.token.serial, i.token.key));
        let mut seen = HashSet::new();
        let union: Vec<STPAddress> = waiting
            .into_iter()
            .filter(|i| seen.insert(&i.address))
            .map(|i| i.address.clone())
            .collect();
        self.handle.shared_leases.active_addresses = Some(union.clone());
        self.handle.shared_leases.active_ordinary = Some(
            union
                .iter()
                .filter(|a| self.handle.dial_class(&a.connection_key()) == Class::Ordinary)
                .map(STPAddress::connection_key)
                .collect(),
        );
        union
    }
    pub(super) fn consume_shared_intents(&mut self) {
        for granted in std::mem::take(&mut self.handle.shared_leases.granted) {
            for consumer in &mut self.consumers {
                let key = granted.connection_key();
                if consumer
                    .shared_intents
                    .get(&key)
                    .is_some_and(|i| i.address == granted)
                {
                    consumer.shared_intents.remove(&key);
                }
            }
        }
    }
}
impl ConsumerHandle {
    /// Local pending one-shot requests, bounded by existing pending capacity.
    /// Admission to this list is not wire handoff. Another consumer can own a
    /// coalesced intent too; withdrawing one token does not withdraw the other.
    pub fn shared_pending_requests(&self) -> Vec<(SharedRequestToken, STPAddress)> {
        let hub = lock(&self.hub);
        let state = &hub.consumers[self.consumer as usize];
        if state.generation != self.generation {
            return Vec::new();
        }
        state
            .shared_intents
            .values()
            .map(|i| (i.token, i.address.clone()))
            .collect()
    }
    pub fn withdraw_shared_request(&self, token: SharedRequestToken) -> bool {
        let mut hub = lock(&self.hub);
        let state = &mut hub.consumers[self.consumer as usize];
        if state.generation != self.generation
            || token.consumer != self.consumer
            || token.generation != self.generation
            || !state
                .shared_intents
                .get(&token.key)
                .is_some_and(|i| i.token == token)
        {
            return false;
        }
        state.shared_intents.remove(&token.key);
        true
    }
}

/// A local eligibility snapshot, not reachability or an authentication result.
/// Matching is deliberately by the backend's truncated routing key: a
/// collision is conservatively unavailable, not identified as the same peer.
#[derive(Clone, Debug, Default)]
pub struct DialAvailabilitySnapshot {
    blocked: HashSet<ConnectionKey>,
}
impl DialAvailabilitySnapshot {
    pub fn known_dial_unavailable(&self, address: &STPAddress) -> bool {
        self.blocked.contains(&address.connection_key())
    }
}
impl SharedTransport {
    /// Snapshot before candidate selection. Full global capacity and waiting
    /// shared leases do not exclude a candidate; they need fair admission.
    pub fn dial_availability(&self, now: Instant) -> DialAvailabilitySnapshot {
        let hub = lock(&self.0);
        let blocked = hub
            .handle
            .peers
            .keys()
            .chain(hub.handle.connecting.keys())
            .copied()
            .chain(
                hub.handle
                    .shared_leases
                    .release_counts()
                    .into_iter()
                    .map(|(key, _)| key),
            )
            .chain(
                hub.redial
                    .iter()
                    .filter(|(_, state)| now < state.retry_at)
                    .map(|(key, _)| *key),
            )
            .collect();
        DialAvailabilitySnapshot { blocked }
    }
}

#[cfg(test)]
#[path = "shared_lease_tests.rs"]
mod tests;
