//! Durable policy records, independent of transport, authentication, and disk I/O.
//!
//! Times are caller-supplied Unix seconds. Authentication and misconduct evidence
//! verification belong to the caller; loading a record never authenticates a peer.
//! A storage adapter must bound its byte decoder before constructing `Snapshot`.
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

/// Authenticated peer identity bytes.
pub type Identity = [u8; 32];
/// Stable discovery provenance identifier.
pub type Source = [u8; 32];

#[derive(Clone, Debug)]
/// Configurable durable peer record policy.
pub struct Config {
    /// Maximum retained successful ordinary identities.
    pub max_records: usize,
    /// Maximum configured seed identities stored separately.
    pub max_seeds: usize,
    /// Maximum recent provenance sources per record.
    pub max_sources: usize,
    /// Preferred successful-peer age in seconds.
    pub preferred_age: u64,
    /// Successful-peer retention in seconds.
    pub retention: u64,
    /// Initial misconduct penalty in seconds.
    pub penalty_base: u64,
    /// Maximum misconduct penalty in seconds.
    pub penalty_cap: u64,
    /// Continuous good-behavior seconds per penalty-level decrease.
    pub good_behavior_decay: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            max_records: 4096,
            max_seeds: 1024,
            max_sources: 8,
            preferred_age: 24 * 3600,
            retention: 30 * 24 * 3600,
            penalty_base: 600,
            penalty_cap: 24 * 3600,
            good_behavior_decay: 24 * 3600,
        }
    }
}
impl Config {
    /// Validate capacity and timing relationships.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.max_records == 0
            || self.max_sources == 0
            || self.max_seeds == 0
            || self.preferred_age > self.retention
            || self.retention == 0
            || self.penalty_base == 0
            || self.penalty_base > self.penalty_cap
            || self.good_behavior_decay == 0
        {
            return Err("invalid record policy");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
/// Last authenticated session and durable policy state for one identity.
pub struct Record {
    /// Authenticated peer identity.
    pub identity: Identity,
    /// Unix seconds when an authenticated session with the peer was last seen up.
    pub last_success: u64,
    /// Endpoint observed during the last successful authentication.
    pub endpoint: SocketAddr,
    /// Public diversity group computed by the caller for that endpoint.
    /// Private/local endpoints have no public group.
    pub public_address_group: Option<u64>,
    /// Immutable first discovery source, used for source accounting.
    pub original_source: Source,
    /// Most recently observed sources, oldest first; includes no implicit trust.
    pub recent_sources: Vec<Source>,
    /// Escalation level for verified misconduct.
    pub penalty_level: u8,
    /// Unix seconds until the identity becomes eligible again.
    pub penalty_until: u64,
    /// Beginning of consecutively reported good behavior; reset on misconduct.
    #[serde(skip)]
    pub good_since: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// Versioned storage boundary containing bounded peer and seed records.
pub struct Snapshot {
    /// Storage schema version.
    pub version: u32,
    /// Successful ordinary-peer records.
    pub records: Vec<Record>,
    /// Configured seed identities.
    pub seeds: Vec<Identity>,
}

#[derive(Clone, Debug)]
/// Bounded successful-peer records and configured seed identities.
pub struct Records {
    config: Config,
    records: BTreeMap<Identity, Record>,
    seeds: BTreeSet<Identity>,
}
impl Records {
    /// Construct policy state after validating its configuration.
    pub fn new(config: Config) -> Result<Self, &'static str> {
        config.validate()?;
        Ok(Self {
            config,
            records: BTreeMap::new(),
            seeds: BTreeSet::new(),
        })
    }
    /// Return the retained record for an identity.
    pub fn get(&self, identity: &Identity) -> Option<&Record> {
        self.records.get(identity)
    }
    /// Replace the bounded seed set and remove overlap from ordinary records.
    pub fn set_seeds(
        &mut self,
        seeds: impl IntoIterator<Item = Identity>,
    ) -> Result<(), &'static str> {
        let mut result = BTreeSet::new();
        for seed in seeds {
            result.insert(seed);
            if result.len() > self.config.max_seeds {
                return Err("too many seeds");
            }
        }
        self.records
            .retain(|identity, _| !result.contains(identity));
        self.seeds = result;
        Ok(())
    }
    /// Call only following successful live authentication. Seeds are stored separately.
    pub fn authenticated_success(
        &mut self,
        identity: Identity,
        source: Source,
        endpoint: SocketAddr,
        public_address_group: Option<u64>,
        now: u64,
    ) {
        self.prune(now);
        if self.seeds.contains(&identity) {
            return;
        }
        if !self.records.contains_key(&identity) && self.records.len() >= self.config.max_records {
            self.evict_one(now);
        }
        let record = self.records.entry(identity).or_insert(Record {
            identity,
            last_success: now,
            endpoint,
            public_address_group,
            original_source: source,
            recent_sources: Vec::new(),
            penalty_level: 0,
            penalty_until: 0,
            good_since: None,
        });
        if now >= record.last_success {
            record.last_success = now;
            record.endpoint = endpoint;
            record.public_address_group = public_address_group;
        }
        Self::observe_source(record, source, self.config.max_sources);
    }
    /// Call while a session stays up after [`Self::authenticated_success`]. Returns whether the
    /// identity has a record.
    pub fn session_still_up(&mut self, identity: &Identity, now: u64) -> bool {
        let Some(record) = self.records.get_mut(identity) else {
            return false;
        };
        record.last_success = record.last_success.max(now);
        true
    }
    fn observe_source(record: &mut Record, source: Source, limit: usize) {
        record.recent_sources.retain(|s| *s != source);
        if record.recent_sources.len() == limit {
            record.recent_sources.remove(0);
        }
        record.recent_sources.push(source);
    }
    /// Gossip can update provenance of known peers, never success or retention.
    pub fn gossip_source(&mut self, identity: &Identity, source: Source) {
        if let Some(record) = self.records.get_mut(identity) {
            Self::observe_source(record, source, self.config.max_sources);
        }
    }
    /// Delete records whose authenticated success has expired.
    pub fn prune(&mut self, now: u64) {
        let retention = self.config.retention;
        self.records
            .retain(|_, r| now.saturating_sub(r.last_success) < retention);
    }
    fn evict_one(&mut self, now: u64) {
        let mut counts = BTreeMap::<Source, usize>::new();
        for r in self.records.values() {
            *counts.entry(r.original_source).or_default() += 1;
        }
        // Stale records first, then the most overrepresented original source,
        // then oldest success and identity for deterministic ties.
        let victim = self
            .records
            .values()
            .min_by_key(|r| {
                (
                    now.saturating_sub(r.last_success) <= self.config.preferred_age,
                    std::cmp::Reverse(counts[&r.original_source]),
                    r.last_success,
                    r.identity,
                )
            })
            .map(|r| r.identity);
        if let Some(id) = victim {
            self.records.remove(&id);
        }
    }
    pub(crate) fn older_hint(&self, id: &Identity, now: u64) -> bool {
        self.records
            .get(id)
            .is_some_and(|r| now.saturating_sub(r.last_success) > self.config.preferred_age)
    }

    /// Dial hints only: every returned identity requires fresh authentication.
    /// Older retained identities are eligible only during recovery.
    pub fn candidates(&self, now: u64, recovery: bool) -> Vec<Identity> {
        let mut peers: Vec<_> = self
            .records
            .values()
            .filter(|r| {
                let age = now.saturating_sub(r.last_success);
                age < self.config.retention
                    && (recovery || age <= self.config.preferred_age)
                    && now >= r.penalty_until
            })
            .collect();
        peers.sort_by_key(|r| (std::cmp::Reverse(r.last_success), r.identity));
        peers.into_iter().map(|r| r.identity).collect()
    }
    /// Prefer sources below the soft 25% ordinary-outbound cap. If none are
    /// available, return scarce-source candidates to preserve exploration.
    pub fn ordinary_candidates(
        &self,
        now: u64,
        recovery: bool,
        outbound: &[Identity],
        target: usize,
    ) -> Vec<Identity> {
        self.ordinary_candidates_excluding(now, recovery, outbound, target, &[])
    }

    /// Exclude every live identity (including inbound peers) before deciding
    /// whether under-cap sources are scarce. Only ordinary outbound identities
    /// contribute to the source share. Recovery hints follow preferred hints;
    /// an older under-cap source cannot erase all fresh scarce-source choices.
    pub fn ordinary_candidates_excluding(
        &self,
        now: u64,
        recovery: bool,
        outbound: &[Identity],
        target: usize,
        excluded: &[Identity],
    ) -> Vec<Identity> {
        let excluded: BTreeSet<_> = excluded.iter().chain(outbound).copied().collect();
        let candidates: Vec<_> = self
            .candidates(now, recovery)
            .into_iter()
            .filter(|id| !excluded.contains(id))
            .collect();
        let mut counts = BTreeMap::<Source, usize>::new();
        for id in outbound.iter().collect::<BTreeSet<_>>() {
            if let Some(r) = self.records.get(id) {
                *counts.entry(r.original_source).or_default() += 1;
            }
        }
        let cap = target.div_ceil(4);
        let choose = |older: bool| {
            let tier: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|id| self.older_hint(id, now) == older)
                .collect();
            let preferred: Vec<_> = tier
                .iter()
                .copied()
                .filter(|id| {
                    counts
                        .get(&self.records[id].original_source)
                        .copied()
                        .unwrap_or(0)
                        < cap
                })
                .collect();
            if preferred.is_empty() {
                tier
            } else {
                preferred
            }
        };
        let mut selected = choose(false);
        if recovery {
            selected.extend(choose(true));
        }
        selected
    }
    /// Caller must supply verified, attributable misconduct from this currently
    /// authenticated identity. Timeouts and other transient failures never enter
    /// this API and are intentionally absent from snapshots. Currently configured
    /// seeds are explicitly exempt from persistent penalties so their retry
    /// obligations remain eligible. Invalid data is still independently rejected.
    pub fn verified_authenticated_misconduct(&mut self, identity: &Identity, now: u64) -> bool {
        let Some(r) = self.records.get_mut(identity) else {
            return false;
        };
        r.penalty_level = r.penalty_level.saturating_add(1);
        let duration = self
            .config
            .penalty_base
            .saturating_mul(
                1u64.checked_shl(u32::from(r.penalty_level.saturating_sub(1)))
                    .unwrap_or(u64::MAX),
            )
            .min(self.config.penalty_cap);
        r.penalty_until = r.penalty_until.max(now.saturating_add(duration));
        r.good_since = None;
        true
    }
    /// Call for continuous observed authenticated good behavior. A disconnect or
    /// observation gap must call `interrupt_good_behavior` before resuming.
    pub fn authenticated_good_behavior(&mut self, identity: &Identity, now: u64) {
        if let Some(r) = self.records.get_mut(identity) {
            if now < r.penalty_until {
                return;
            }
            let start = *r.good_since.get_or_insert(now);
            let periods = now.saturating_sub(start) / self.config.good_behavior_decay;
            if periods > 0 {
                r.penalty_level = r
                    .penalty_level
                    .saturating_sub(u8::try_from(periods).unwrap_or(u8::MAX));
                r.good_since = Some(start + periods * self.config.good_behavior_decay);
            }
        }
    }
    /// End the current continuous good-behavior observation interval.
    pub fn interrupt_good_behavior(&mut self, identity: &Identity) {
        if let Some(r) = self.records.get_mut(identity) {
            r.good_since = None;
        }
    }
    /// Export retained records, clearing running observation intervals.
    pub fn snapshot(&self, now: u64) -> Snapshot {
        Snapshot {
            version: 1,
            records: self
                .records
                .values()
                .filter(|r| now.saturating_sub(r.last_success) < self.config.retention)
                .cloned()
                .map(|mut r| {
                    r.good_since = None;
                    r
                })
                .collect(),
            seeds: self.seeds.iter().copied().collect(),
        }
    }
    /// Validate and restore a bounded snapshot, clearing running observation intervals.
    pub fn restore(config: Config, snapshot: Snapshot, now: u64) -> Result<Self, &'static str> {
        let mut result = Self::new(config)?;
        if snapshot.version != 1
            || snapshot.records.len() > result.config.max_records
            || snapshot.seeds.len() > result.config.max_seeds
        {
            return Err("snapshot exceeds bounds or version");
        }
        result.set_seeds(snapshot.seeds.iter().copied())?;
        if result.seeds.len() != snapshot.seeds.len() {
            return Err("duplicate seed");
        }
        for mut r in snapshot.records {
            if r.last_success > now
                || r.recent_sources.len() > result.config.max_sources
                || r.recent_sources.iter().collect::<BTreeSet<_>>().len() != r.recent_sources.len()
                || r.penalty_until > now.saturating_add(result.config.penalty_cap)
                || (r.penalty_level == 0 && r.penalty_until > now)
                || result.seeds.contains(&r.identity)
                || result.records.contains_key(&r.identity)
            {
                return Err("invalid peer record");
            }
            r.good_since = None;
            result.records.insert(r.identity, r);
        }
        result.prune(now);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u8) -> Identity {
        [n; 32]
    }
    fn endpoint(n: u8) -> SocketAddr {
        SocketAddr::from(([8, 8, 8, n], 8233))
    }
    #[test]
    fn retention_gossip_and_recovery() {
        let mut s = Records::new(Config::default()).unwrap();
        s.authenticated_success(id(1), id(2), endpoint(1), Some(1), 1);
        s.gossip_source(&id(1), id(3));
        assert!(s.candidates(86402, false).is_empty());
        assert_eq!(s.candidates(86402, true), vec![id(1)]);
        assert_eq!(s.get(&id(1)).unwrap().last_success, 1);
        s.prune(30 * 86400 + 1);
        assert!(s.get(&id(1)).is_none());
    }
    #[test]
    fn bounded_provenance_and_separate_seeds() {
        let mut s = Records::new(Config {
            max_records: 1,
            max_sources: 2,
            ..Config::default()
        })
        .unwrap();
        s.set_seeds([id(9)]).unwrap();
        s.authenticated_success(id(9), id(1), endpoint(1), Some(1), 1);
        s.authenticated_success(id(1), id(2), endpoint(1), Some(1), 1);
        for n in 3..7 {
            s.gossip_source(&id(1), id(n));
        }
        let r = s.get(&id(1)).unwrap();
        assert_eq!(r.original_source, id(2));
        assert_eq!(r.recent_sources, vec![id(5), id(6)]);
        assert!(s.session_still_up(&id(1), 2));
        let r = s.get(&id(1)).unwrap();
        assert_eq!((r.last_success, r.original_source), (2, id(2)));
        assert_eq!(r.recent_sources, vec![id(5), id(6)]);
        assert!(!s.session_still_up(&id(9), 2), "a seed has no record");
        assert_eq!(s.snapshot(1).records.len(), 1);
        assert_eq!(s.snapshot(1).seeds, vec![id(9)]);
    }
    #[test]
    fn stale_then_overrepresented_eviction() {
        let mut s = Records::new(Config {
            max_records: 3,
            preferred_age: 10,
            ..Config::default()
        })
        .unwrap();
        s.authenticated_success(id(1), id(1), endpoint(1), Some(1), 1);
        s.authenticated_success(id(2), id(2), endpoint(1), Some(1), 19);
        s.authenticated_success(id(3), id(2), endpoint(1), Some(1), 20);
        s.authenticated_success(id(4), id(3), endpoint(1), Some(1), 21);
        assert!(s.get(&id(1)).is_none());
        s.authenticated_success(id(5), id(4), endpoint(1), Some(1), 22);
        assert!(s.get(&id(2)).is_none());
    }
    #[test]
    fn configured_seed_exception_preserves_retry_eligibility_and_ordinary_penalties() {
        let mut records = Records::new(Config::default()).unwrap();
        records.set_seeds([id(9)]).unwrap();
        records.authenticated_success(id(9), id(2), endpoint(9), Some(1), 10);
        records.authenticated_success(id(1), id(2), endpoint(1), Some(1), 10);
        // Approved exception is scoped to currently configured identities only.
        // It preserves seed retry obligations; it never accepts invalid data or
        // supplies any authentication/protocol-validation shortcut.
        assert!(!records.verified_authenticated_misconduct(&id(9), 11));
        assert!(records.verified_authenticated_misconduct(&id(1), 11));
        let restored = Records::restore(Config::default(), records.snapshot(11), 11).unwrap();
        assert!(restored.get(&id(9)).is_none());
        assert_eq!(restored.get(&id(1)).unwrap().penalty_until, 611);
    }

    #[test]
    fn seed_penalty_exception_tracks_current_configuration_not_identity_forever() {
        let mut records = Records::new(Config::default()).unwrap();
        records.authenticated_success(id(9), id(2), endpoint(9), Some(1), 10);
        assert!(records.verified_authenticated_misconduct(&id(9), 11));
        records.set_seeds([id(9)]).unwrap();
        assert!(!records.verified_authenticated_misconduct(&id(9), 12));
        assert_eq!(records.snapshot(12).seeds, vec![id(9)]);
        assert!(records.get(&id(9)).is_none());
        records.set_seeds([]).unwrap();
        // Removing configuration does not manufacture an authenticated success.
        assert!(!records.verified_authenticated_misconduct(&id(9), 13));
        records.authenticated_success(id(9), id(2), endpoint(9), Some(1), 14);
        assert!(records.verified_authenticated_misconduct(&id(9), 15));
        assert_eq!(records.get(&id(9)).unwrap().penalty_until, 615);
    }

    #[test]
    fn penalties_cap_decay_and_restart() {
        let mut s = Records::new(Config::default()).unwrap();
        s.authenticated_success(id(1), id(2), endpoint(1), Some(1), 100);
        s.verified_authenticated_misconduct(&id(1), 100);
        assert_eq!(s.get(&id(1)).unwrap().penalty_until, 700);
        s.verified_authenticated_misconduct(&id(1), 100);
        assert_eq!(s.get(&id(1)).unwrap().penalty_until, 1300);
        for _ in 0..100 {
            s.verified_authenticated_misconduct(&id(1), 100);
        }
        assert_eq!(s.get(&id(1)).unwrap().penalty_until, 86500);
        s.authenticated_good_behavior(&id(1), 200);
        let restored = Records::restore(Config::default(), s.snapshot(200), 200).unwrap();
        assert_eq!(restored.get(&id(1)).unwrap().good_since, None);
        let level = s.get(&id(1)).unwrap().penalty_level;
        s.authenticated_good_behavior(&id(1), 86500);
        s.authenticated_good_behavior(&id(1), 172900);
        assert_eq!(s.get(&id(1)).unwrap().penalty_level, level - 1);
    }
    #[test]
    fn authenticated_endpoint_survives_restart_and_gossip_cannot_refresh_it() {
        let mut s = Records::new(Config::default()).unwrap();
        s.authenticated_success(id(1), id(2), endpoint(1), Some(7), 10);
        s.gossip_source(&id(1), id(3));
        assert_eq!(s.get(&id(1)).unwrap().endpoint, endpoint(1));
        assert_eq!(s.get(&id(1)).unwrap().public_address_group, Some(7));
        assert_eq!(s.get(&id(1)).unwrap().last_success, 10);
        s.authenticated_success(id(1), id(4), endpoint(2), Some(8), 20);
        // Out-of-order observations must not replace the latest endpoint.
        s.authenticated_success(id(1), id(5), endpoint(3), Some(9), 15);
        s.authenticated_good_behavior(&id(1), 20);
        let mut snapshot = s.snapshot(20);
        // Restore ignores any serialized running observation interval.
        snapshot.records[0].good_since = Some(1);
        let restored = Records::restore(Config::default(), snapshot, 20).unwrap();
        let r = restored.get(&id(1)).unwrap();
        assert_eq!(r.endpoint, endpoint(2));
        assert_eq!(r.public_address_group, Some(8));
        assert_eq!(r.original_source, id(2));
        assert_eq!(r.last_success, 20);
        assert_eq!(r.good_since, None);
    }
    #[test]
    fn inbound_live_exclusion_precedes_source_scarcity() {
        let mut records = Records::new(Config::default()).unwrap();
        records.authenticated_success(id(1), id(7), endpoint(1), Some(1), 10);
        records.authenticated_success(id(2), id(7), endpoint(2), Some(1), 10);
        records.authenticated_success(id(3), id(8), endpoint(3), Some(1), 10);
        // Source 8's only candidate is already live inbound. Its unavailable
        // alternative must not prevent relaxing source 7's share for peer 2.
        assert_eq!(
            records.ordinary_candidates_excluding(10, false, &[id(1)], 4, &[id(1), id(3)]),
            vec![id(2)]
        );
        // Inbound occupancy never contributes to ordinary-outbound accounting.
        assert_eq!(
            records.ordinary_candidates_excluding(10, false, &[], 4, &[id(3)]),
            vec![id(1), id(2)]
        );
    }

    #[test]
    fn source_share_availability_requires_external_transport_eligibility() {
        let mut records = Records::new(Config::default()).unwrap();
        records.authenticated_success(id(1), id(7), endpoint(1), Some(1), 10);
        records.authenticated_success(id(2), id(7), endpoint(2), Some(1), 10);
        records.authenticated_success(id(3), id(8), endpoint(3), Some(2), 10);
        for now in 10..74 {
            // Remove the admission opportunity for the under-cap source: this
            // pure record policy has no observation of the transport refusal.
            assert_eq!(
                records.ordinary_candidates(now, false, &[id(1)], 4),
                vec![id(3)]
            );
            // An explicit unavailable exclusion restores the scarce-source
            // option. Runtime pending/backoff eligibility is an external premise,
            // not a per-peer progress guarantee proved by source-share selection.
            assert_eq!(
                records.ordinary_candidates_excluding(now, false, &[id(1)], 4, &[id(3)]),
                vec![id(2)]
            );
        }
    }

    #[test]
    fn recovery_sources_cannot_erase_fresh_scarce_candidates() {
        let mut records = Records::new(Config {
            preferred_age: 10,
            ..Config::default()
        })
        .unwrap();
        records.authenticated_success(id(1), id(7), endpoint(1), Some(1), 20);
        records.authenticated_success(id(2), id(7), endpoint(2), Some(1), 20);
        records.authenticated_success(id(3), id(8), endpoint(3), Some(1), 1);
        assert_eq!(
            records.ordinary_candidates_excluding(20, true, &[id(1)], 4, &[]),
            vec![id(2), id(3)]
        );
        assert_eq!(
            records.ordinary_candidates_excluding(20, false, &[id(1)], 4, &[]),
            vec![id(2)]
        );
        assert_eq!(
            records.ordinary_candidates_excluding(20, true, &[id(1)], 4, &[id(2)]),
            vec![id(3)]
        );
    }

    #[test]
    fn snapshot_validation_and_soft_cap() {
        let mut s = Records::new(Config::default()).unwrap();
        for n in 1..4 {
            s.authenticated_success(id(n), id(1), endpoint(1), Some(1), 1);
        }
        s.authenticated_success(id(4), id(2), endpoint(1), Some(1), 1);
        assert_eq!(s.ordinary_candidates(1, false, &[id(1)], 4), vec![id(4)]);
        assert_eq!(
            s.ordinary_candidates(1, false, &[id(1), id(4)], 4),
            vec![id(2), id(3)]
        );
        let mut snapshot = s.snapshot(1);
        snapshot.records.push(snapshot.records[0].clone());
        assert!(Records::restore(Config::default(), snapshot, 1).is_err());
        let mut snapshot = s.snapshot(1);
        snapshot.records[0].last_success = 2;
        assert!(Records::restore(Config::default(), snapshot, 1).is_err());
        assert!(Records::new(Config {
            max_records: 0,
            ..Config::default()
        })
        .is_err());
    }
}

#[cfg(test)]
#[path = "../formal/seed_networking/discovery/durable.rs"]
mod durable;

#[test]
fn durable_history_matches_independent_view() {
    use durable::Event::*;
    let alphabet = [
        Success(0),
        Success(1),
        Hearsay(2),
        VerifiedFault,
        Restart,
        Timeout,
    ];
    let config = Config {
        retention: 4,
        preferred_age: 1,
        max_sources: 2,
        penalty_base: 2,
        penalty_cap: 5,
        ..Config::default()
    };
    let peer = [7; 32];
    let endpoint = "45.1.2.3:1234".parse().unwrap();
    let mut coverage = [0; 6];
    for mut code in 0..alphabet.len().pow(6) {
        let mut records = Records::new(config.clone()).unwrap();
        let mut events = Vec::new();
        for now in 0..6 {
            let event = alphabet[code % alphabet.len()];
            code /= alphabet.len();
            events.push(event);
            records.prune(now);
            match event {
                Success(s) => records.authenticated_success(peer, [s; 32], endpoint, Some(1), now),
                Hearsay(s) => records.gossip_source(&peer, [s; 32]),
                VerifiedFault => {
                    records.verified_authenticated_misconduct(&peer, now);
                }
                Restart => {
                    records = Records::restore(config.clone(), records.snapshot(now), now).unwrap();
                }
                Timeout => records.interrupt_good_behavior(&peer),
            }
        }
        let normal = records.candidates(5, false);
        let recovery = records.candidates(5, true);
        let actual = records.get(&peer).map(|r| durable::View {
            last: r.last_success as usize,
            first_source: r.original_source[0],
            recent: r.recent_sources.iter().map(|s| s[0]).collect(),
            faults: r.penalty_level as usize,
            eligible_at: r.penalty_until as usize,
            normal: normal == [peer],
            recovery: recovery == [peer],
        });
        let expected = durable::view(&events);
        assert_eq!(actual, expected, "{events:?}");
        if let Some(v) = expected {
            coverage[0] += usize::from(v.normal);
            coverage[1] += usize::from(v.recovery && !v.normal);
            coverage[2] += usize::from(!v.recovery);
            coverage[3] += usize::from(v.faults >= 3);
            coverage[4] += usize::from(!v.recent.contains(&v.first_source));
        } else {
            assert!(normal.is_empty() && recovery.is_empty());
            coverage[5] += 1;
        }
    }
    assert!(coverage.iter().all(|&n| n > 0), "{coverage:?}");
}
