//! Optional single-place recovery when no configured session is visible.
//! The first eligible seed request opens an episode. Once a seed obtains
//! a reservation, protect its place across failures without further recall.
use super::{ConnectionKey, EVICTION_GRACE, Instant, NetworkThreadHandle, PeerTier};
use std::num::NonZeroUsize;
use std::time::Duration;

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Waiting,
    Reserved,
}

pub(super) struct Recovery {
    pub(super) grace: Duration,
    pub(super) lost_at: Option<Instant>,
    floor: Option<NonZeroUsize>,
    phase: Phase,
}

impl Default for Recovery {
    fn default() -> Self {
        Self {
            grace: Duration::from_secs(10),
            lost_at: None,
            floor: None,
            phase: Phase::Idle,
        }
    }
}

impl Recovery {
    pub(super) fn enabled(&self) -> bool { self.floor.is_some() }

    pub(super) fn configure(&mut self, floor: Option<NonZeroUsize>) {
        self.floor = floor;
        self.connected();
    }

    pub(super) fn connected(&mut self) {
        self.phase = Phase::Idle;
        self.lost_at = None;
    }

    pub(super) fn granted(&mut self) {
        if self.phase == Phase::Waiting {
            self.phase = Phase::Reserved;
        }
    }
}

impl NetworkThreadHandle {
    /// Return how many places to withhold from this non-seed request.
    /// A pending configured dial already occupies the shared place.
    pub(super) fn seed_holdback(&mut self, peer: ConnectionKey, now: Instant) -> usize {
        let Some(floor) = self.recovery.floor else {
            return 0;
        };
        let slots = self.limits.max_outbound_connections;
        let cap = self.limits.max_pending_connects;
        // Leave at least one pending place outside the reservation.
        if slots <= floor.get() || cap <= 1 {
            return 0;
        }
        let seed = self.configured.contains(&peer);
        if !seed && self.recovery.phase == Phase::Idle {
            return 0;
        }
        if self.connecting.keys().any(|k| self.configured.contains(k)) {
            return 0;
        }
        if !seed {
            return 1;
        }
        // Advertised finalizers have their own share. Do not displace
        // anyone in anticipation of a grant subject to that different cap.
        if self.finalizer_addresses.contains_key(&peer)
            || super::address_group(peer.ip).is_none()
            || self.recovery.phase == Phase::Reserved
            || self
                .peers
                .iter()
                .any(|(k, s)| s.is_connected() && self.configured.contains(k))
        {
            return 0;
        }
        self.recovery.phase = Phase::Waiting;
        let ordinary = |k: &ConnectionKey| {
            !self.configured.contains(k) && !self.finalizer_addresses.contains_key(k)
        };
        let live = || self.peers.iter().filter(|(_, s)| !s.inbound && !s.closing);
        let pending = self.connecting.keys().filter(|k| ordinary(k)).count();
        let used = live().count() + pending + self.shared_leases.release_counts().len();
        let requests = self.connecting.len();
        // No release needed, or one release could not suffice.
        if (requests < cap && used < slots) || requests > cap || used > slots {
            return 0;
        }
        let candidates =
            || live().filter(|(k, s)| s.is_connected() && s.tier == PeerTier::Other && ordinary(k));
        let retained = candidates().count();
        // Unsent requests have no STP command to cancel. Reclaim the
        // newest one, leaving FIFO order unchanged for every other key.
        if retained + pending > floor.get() {
            if let Some(i) = self.pending_connects.iter().rposition(|a| {
                super::address_group(a.ip).is_some() && ordinary(&a.connection_key())
            }) {
                let old = self.pending_connects.remove(i).expect("queued dial");
                self.connecting.remove(&old.connection_key());
            self.shared_leases.terminal(old.connection_key());
                self.stats.seed_queue_recalls += 1;
                return 0;
            }
        }
        // A brief loss can resolve on its own. Never delay free grants
        // or withdrawals of unsent commands. Admission grace still applies.
        if self
            .recovery
            .lost_at
            .is_some_and(|lost| now.saturating_duration_since(lost) < self.recovery.grace)
        {
            return 0;
        }
        // Only a completely occupied live table justifies closing a session.
        // Never close when a pending command alone blocks the seed.
        if requests < cap && pending == 0 && used == slots && retained > floor.get() {
            let victim = candidates()
                .filter(|(k, s)| {
                    super::address_group(k.ip).is_some()
                        && now.saturating_duration_since(s.admitted_at) >= EVICTION_GRACE
                })
                .max_by_key(|(key, s)| (s.admitted_at, **key))
                .map(|(key, _)| *key);
            if let Some(key) = victim {
                self.close_now(key);
                self.stats.evicted += 1;
                self.stats.seed_live_recalls += 1;
            }
        }
        0
    }
}
