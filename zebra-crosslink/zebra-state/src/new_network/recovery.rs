//! Opt-in bridge from authenticated live sessions to recovery policy. The owner
//! supplies verified commit observations and independently established provenance.
//! Local request times are not wire transmission or response-causality evidence.
use peer_networking::{
    isolation::{self, Monitor, Observation, RecoveryEvidence},
    replacement::{self, Trials},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// A current authenticated session. Unknown or private provenance cannot recover.
#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub session: [u8; 64],
    pub identity: [u8; 32],
    pub authenticated: bool,
    pub outbound: bool,
    pub public_group: Option<u64>,
    pub original_source: Option<[u8; 32]>,
    pub independently_selected: bool,
    pub replaceable_ordinary: bool,
    pub requested_timeouts: u64,
    pub admitted: Instant,
}
#[derive(Debug)]
struct Live {
    session: Session,
    latest: Option<Instant>,
    contributions: u64,
}

/// Aggregate only: no peer identifiers are exposed in the default diagnostic.
#[derive(Debug)]
pub(crate) struct Diagnostics {
    pub isolation: isolation::Diagnostics,
    pub groups: usize,
    pub sources: usize,
    pub replacements: u64,
    pub released_trials: u64,
    pub provenance_capacity_reset: u64,
}

pub(crate) struct Recovery {
    origin: Instant,
    config: isolation::Config,
    monitor: Monitor,
    trials: Trials<[u8; 64]>,
    live: BTreeMap<[u8; 64], Live>,
    identities: BTreeMap<[u8; 32], u64>,
    sources: BTreeMap<[u8; 32], u64>,
    resets: u64,
}
impl Recovery {
    pub(crate) fn new(now: Instant, config: isolation::Config) -> Result<Self, &'static str> {
        Ok(Self {
            origin: now,
            config,
            monitor: Monitor::new(config, 0)?,
            trials: Trials::new(replacement::Policy::default()).ok_or("invalid trial policy")?,
            live: BTreeMap::new(),
            identities: BTreeMap::new(),
            sources: BTreeMap::new(),
            resets: 0,
        })
    }
    fn millis(&self, now: Instant) -> Option<u64> {
        u64::try_from(now.checked_duration_since(self.origin)?.as_millis()).ok()
    }
    /// Replace the authoritative session snapshot. Evidence is never copied to a
    /// replacement handshake, even when its identity and endpoint are unchanged.
    pub(crate) fn sync_sessions(&mut self, now: Instant, sessions: Vec<Session>) {
        let Some(ms) = self.millis(now) else { return };
        // Bound process-local provenance interning. Resetting loses evidence
        // conservatively rather than reusing identifiers within an old window.
        if self.identities.len().saturating_add(sessions.len()) > 4096
            || self.sources.len().saturating_add(sessions.len()) > 4096
        {
            self.monitor = Monitor::new(self.config, ms).expect("validated config");
            self.identities.clear();
            self.sources.clear();
            self.resets = self.resets.saturating_add(1);
        }
        let mut old = std::mem::take(&mut self.live);
        for session in sessions.into_iter().take(4096) {
            if !session.authenticated || session.admitted > now {
                continue;
            }
            let next = self.identities.len() as u64;
            self.identities.entry(session.identity).or_insert(next);
            if let Some(source) = session.original_source {
                let next = self.sources.len() as u64;
                self.sources.entry(source).or_insert(next);
            }
            let retained = old.remove(&session.session).filter(|v| {
                v.session.identity == session.identity && v.session.admitted == session.admitted
            });
            let (latest, contributions) = retained
                .map(|v| (v.latest, v.contributions))
                .unwrap_or((None, 0));
            self.live.insert(
                session.session,
                Live {
                    session,
                    latest,
                    contributions,
                },
            );
        }
    }
    /// Invoke only for a successfully protocol-verified, untrusted requested
    /// block committed in this exact current handshake. Synthetic work is excluded
    /// by the caller's existing Request boundary. Repeated timestamps are ignored.
    pub(crate) fn committed(
        &mut self,
        now: Instant,
        session: [u8; 64],
        request_at: Instant,
    ) -> bool {
        let Some(ms) = self.millis(now) else {
            return false;
        };
        let Some(request_ms) = self.millis(request_at) else {
            return false;
        };
        let Some(live) = self.live.get_mut(&session) else {
            return false;
        };
        if request_at < live.session.admitted
            || request_at > now
            || live.latest.is_some_and(|at| request_at <= at)
        {
            return false;
        }
        live.latest = Some(request_at);
        live.contributions = live.contributions.saturating_add(1);
        let s = &live.session;
        let (Some(group), Some(source)) = (s.public_group, s.original_source) else {
            return false;
        };
        self.monitor.record_response(
            ms,
            RecoveryEvidence {
                peer: self.identities[&s.identity],
                address_group: group,
                discovery_source: self.sources[&source],
                request_issued_ms: request_ms,
                authenticated: true,
                independently_selected: s.independently_selected,
                useful_protocol_verified: true,
            },
        )
    }
    pub(crate) fn tick(&mut self, now: Instant, chain_progress: bool) -> Diagnostics {
        let window = Duration::from_millis(self.config.window_ms);
        let fresh: Vec<_> = self
            .live
            .values()
            .filter(|v| {
                v.latest
                    .and_then(|at| now.checked_duration_since(at))
                    .is_some_and(|age| age < window)
            })
            .collect();
        // Diversity warnings describe the live topology; an idle node at tip
        // need not manufacture block downloads merely to remain healthy.
        let groups: BTreeSet<_> = self
            .live
            .values()
            .filter_map(|v| v.session.public_group)
            .collect();
        let sources: BTreeSet<_> = self
            .live
            .values()
            .filter_map(|v| v.session.original_source)
            .collect();
        let identities: BTreeSet<_> = self.live.values().map(|v| v.session.identity).collect();
        let insufficient = groups.len() < 3 || sources.len() < 2 || identities.len() < 3;
        // Treat too few keys and too few groups as one topology warning.
        let warnings = u32::from(groups.len() < 3 || identities.len() < 3)
            + u32::from(sources.len() < 2)
            + u32::from(fresh.is_empty());
        if let Some(ms) = self.millis(now) {
            self.monitor.observe(
                ms,
                Observation {
                    sustained_warning_count: warnings,
                    useful_verified_links: fresh.len(),
                    live_links: self.live.len(),
                    insufficient_diversity: insufficient,
                    chain_progress,
                },
            );
        }
        Diagnostics {
            isolation: self.monitor.diagnostics(),
            groups: groups.len(),
            sources: sources.len(),
            replacements: self.trials.replacements,
            released_trials: self.trials.released,
            provenance_capacity_reset: self.resets,
        }
    }
    /// Called only when private, host-local diagnostics are explicitly enabled.
    /// Omit endpoint, handshake bytes, message contents and source identities.
    pub(super) fn local_report(&self, now: Instant, wall: u64) -> String {
        use std::fmt::Write;
        let mut report = format!("unix_seconds={wall}\nidentity group outbound known_source selected trial commits request_timeouts last_committed_request_age_ms\n");
        for live in self.live.values() {
            let s = &live.session;
            for byte in s.identity {
                write!(report, "{byte:02x}").unwrap();
            }
            let age = live
                .latest
                .and_then(|at| now.checked_duration_since(at))
                .map(|age| age.as_millis().to_string())
                .unwrap_or_else(|| "-".into());
            writeln!(
                report,
                " {} {} {} {} {} {} {} {}",
                s.public_group
                    .map(|g| g.to_string())
                    .unwrap_or_else(|| "-".into()),
                s.outbound,
                s.original_source.is_some(),
                s.independently_selected,
                self.current_trial() == Some(s.session),
                live.contributions,
                s.requested_timeouts,
                age
            )
            .unwrap();
        }
        report
    }

    pub(crate) fn current_trial(&self) -> Option<[u8; 64]> {
        self.trials.current()
    }
    pub(crate) fn can_begin_trial(&self, now: Instant) -> bool {
        self.trials
            .can_begin(now, self.monitor.diagnostics().persistent_warning)
    }
    pub(crate) fn begin_trial(&mut self, now: Instant, session: [u8; 64]) -> bool {
        let Some(live) = self.live.get(&session) else {
            return false;
        };
        if !live.session.outbound {
            return false;
        }
        let Some(group) = live.session.public_group else {
            return false;
        };
        if !self.can_begin_trial(now) {
            return false;
        }
        self.trials.begin(
            live.session.admitted,
            session,
            u128::from(group),
            self.monitor.diagnostics().persistent_warning,
        )
    }
    /// Apply returned retire/release actions atomically with the caller's snapshot.
    pub(crate) fn poll_trial(
        &mut self,
        now: Instant,
        session: [u8; 64],
    ) -> replacement::Action<[u8; 64]> {
        let trial = self.live.get(&session);
        let verified = trial
            .filter(|v| {
                v.latest
                    .is_some_and(|at| at >= v.session.admitted && at <= now)
            })
            .map(|_| session);
        let seats: Vec<_> = self
            .live
            .values()
            .filter(|v| v.session.session != session && v.session.outbound)
            .filter_map(|v| {
                Some(replacement::Seat {
                    session: v.session.session,
                    group: u128::from(v.session.public_group?),
                    replaceable_ordinary: v.session.replaceable_ordinary,
                    contributions: v.contributions,
                    // Local expiries do not witness an actual wire send or
                    // remote failure. Reliability remains neutral until such
                    // evidence exists; verified contributions and age still rank.
                    reliability: 0,
                    admitted: v.session.admitted,
                })
            })
            .collect();
        self.trials.poll(
            now,
            self.monitor.diagnostics().persistent_warning,
            trial.map(|_| session),
            verified,
            &seats,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(id: u8, at: Instant) -> Session {
        Session {
            session: [id; 64],
            identity: [id; 32],
            authenticated: true,
            outbound: true,
            public_group: Some(u64::from(id)),
            original_source: Some([id % 2; 32]),
            independently_selected: true,
            replaceable_ordinary: true,
            requested_timeouts: 0,
            admitted: at,
        }
    }
    #[test]
    fn verified_windows_recover_but_repeats_and_restart_do_not() {
        let at = Instant::now();
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        r.tick(at, false); // no sessions: maximum effort
        r.sync_sessions(at, (1..=3).map(|id| session(id, at)).collect());
        for window in 0..3 {
            let request = at + Duration::from_secs(window * 20);
            for id in 1..=3 {
                assert!(r.committed(request, [id; 64], request));
                assert!(!r.committed(request, [id; 64], request));
            }
            let d = r.tick(request + Duration::from_secs(20), true);
            assert_eq!(
                d.isolation.mode,
                if window == 2 {
                    isolation::Mode::Healthy
                } else {
                    isolation::Mode::Maximum
                }
            );
        }
        let mut restarted = Recovery::new(at, isolation::Config::default()).unwrap();
        restarted.sync_sessions(at, (1..=3).map(|id| session(id, at)).collect());
        assert_eq!(restarted.tick(at, false).isolation.useful_verified_links, 0);
    }
    #[test]
    fn handshake_replacement_unknown_provenance_and_preconnect_work_are_rejected() {
        let at = Instant::now();
        let later = at + Duration::from_secs(1);
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        r.tick(at, false);
        let mut s = session(1, later);
        s.original_source = None;
        r.sync_sessions(later, vec![s.clone()]);
        assert!(!r.committed(later, [1; 64], at));
        assert!(!r.committed(later, [1; 64], later));
        assert_eq!(r.tick(later, false).isolation.evidence_count, 0);
        s.session = [2; 64];
        s.admitted = later;
        r.sync_sessions(later, vec![s]);
        assert!(!r.committed(later, [1; 64], later));
        assert_eq!(r.tick(later, false).isolation.useful_verified_links, 0);
    }
    #[test]
    fn repeated_identity_in_multiple_groups_is_one_topology_warning() {
        let at = Instant::now();
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        let mut duplicate = session(3, at);
        duplicate.identity = [1; 32];
        r.sync_sessions(at, vec![session(1, at), session(2, at), duplicate]);
        assert_eq!(r.tick(at, false).isolation.mode, isolation::Mode::Healthy);
        // With no useful responses the second warning must persist for 30s.
        assert_eq!(
            r.tick(at + Duration::from_secs(30), false).isolation.mode,
            isolation::Mode::Repair
        );
    }
    #[test]
    fn diverse_connected_timeout_demand_is_currently_only_one_warning() {
        let at = Instant::now();
        let mut recovery = Recovery::new(at, isolation::Config::default()).unwrap();
        for (round, seconds) in [0, 30, 90, 390].into_iter().enumerate() {
            let now = at + Duration::from_secs(seconds);
            let sessions = (1..=3)
                .map(|id| {
                    let mut value = session(id, at);
                    value.requested_timeouts = round as u64 + 1;
                    value
                })
                .collect();
            recovery.sync_sessions(now, sessions);
            let diagnostic = recovery.tick(now, false);
            assert_eq!(diagnostic.groups, 3);
            assert_eq!(diagnostic.sources, 2);
            assert!(!diagnostic.isolation.chain_progress);
            assert_eq!(diagnostic.isolation.useful_verified_links, 0);
            assert!(recovery
                .live
                .values()
                .all(|live| live.session.requested_timeouts > 0));
            // Negative opportunity control: repeated real-request timeout input
            // currently contributes no second warning. This records the policy
            // gap; it does not approve staying healthy under outstanding demand.
            assert_eq!(diagnostic.isolation.mode, isolation::Mode::Healthy);
        }
    }

    #[test]
    fn idle_diverse_topology_stays_healthy_and_inbound_cannot_donate() {
        let at = Instant::now();
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        r.sync_sessions(at, (1..=3).map(|id| session(id, at)).collect());
        for secs in [0, 30, 90, 390] {
            let d = r.tick(at + Duration::from_secs(secs), false);
            assert_eq!(d.isolation.mode, isolation::Mode::Healthy);
            assert_eq!(d.isolation.useful_verified_links, 0);
        }
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        r.tick(at, false);
        let mut a = session(1, at);
        a.public_group = Some(1);
        let mut b = session(2, at);
        b.public_group = Some(1);
        b.outbound = false;
        r.sync_sessions(at, vec![a, b, session(3, at)]);
        assert!(r.begin_trial(at, [3; 64]));
        r.committed(at, [3; 64], at);
        assert_eq!(
            r.poll_trial(at, [3; 64]),
            replacement::Action::ReleaseTrial([3; 64])
        );
    }
    #[test]
    fn unwitnessed_local_timeouts_cannot_choose_replacement_victim() {
        let at = Instant::now();
        let now = at + Duration::from_secs(2);
        for (a_timeouts, b_timeouts, b_contributes, expected) in [
            (0, 0, false, 2),
            (100, 0, false, 2),
            (0, 100, false, 2),
            (0, 100, true, 1),
        ] {
            let mut recovery = Recovery::new(at, isolation::Config::default()).unwrap();
            recovery.tick(at, false);
            let mut a = session(1, at);
            a.public_group = Some(1);
            a.requested_timeouts = a_timeouts;
            let mut b = session(2, at + Duration::from_secs(1));
            b.public_group = Some(1);
            b.requested_timeouts = b_timeouts;
            let mut trial = session(3, now);
            trial.public_group = Some(2);
            recovery.sync_sessions(now, vec![a, b, trial]);
            if b_contributes {
                assert!(recovery.committed(now, [2; 64], now));
            }
            assert!(recovery.begin_trial(now, [3; 64]));
            assert!(recovery.committed(now, [3; 64], now));
            assert_eq!(
                recovery.poll_trial(now, [3; 64]),
                replacement::Action::Promote {
                    trial: [3; 64],
                    retire: [expected; 64],
                }
            );
        }
    }

    #[test]
    fn trial_requires_response_since_exact_connection_and_current_donor() {
        let at = Instant::now();
        let mut r = Recovery::new(at, isolation::Config::default()).unwrap();
        r.tick(at, false);
        let mut a = session(1, at);
        a.public_group = Some(1);
        let mut b = session(2, at);
        b.public_group = Some(1);
        let c = session(3, at);
        r.sync_sessions(at, vec![a, b, c]);
        assert!(r.can_begin_trial(at));
        assert!(r.begin_trial(at, [3; 64]));
        assert_eq!(r.current_trial(), Some([3; 64]));
        assert_eq!(r.poll_trial(at, [3; 64]), replacement::Action::Wait);
        r.committed(at, [3; 64], at);
        assert!(matches!(
            r.poll_trial(at, [3; 64]),
            replacement::Action::Promote { .. }
        ));
        assert!(!r.can_begin_trial(at + Duration::from_secs(59)));
        assert!(r.can_begin_trial(at + Duration::from_secs(60)));
    }
}
