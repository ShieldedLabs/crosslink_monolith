//! Deterministic, opt-in isolation recovery policy. All times are monotonic milliseconds.
//! The caller authenticates identities, verifies protocol responses, and establishes
//! independent selection before submitting evidence. This module never suspends consensus.

/// Configurable timing policy; seed retries and gossip retain independent clocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Discovery interval in healthy mode, in milliseconds.
    pub healthy_ms: u64,
    /// Discovery interval in repair mode, in milliseconds.
    pub repair_ms: u64,
    /// Discovery interval at maximum effort, in milliseconds.
    pub maximum_ms: u64,
    /// Warning duration required to enter repair, in milliseconds.
    pub warning_sustain_ms: u64,
    /// Repair duration before escalation, in milliseconds.
    pub escalation_ms: u64,
    /// Maximum effort duration before degraded mode, in milliseconds.
    pub maximum_dwell_ms: u64,
    /// Recovery evidence window duration, in milliseconds.
    pub window_ms: u64,
    /// Consecutive independent evidence windows required for recovery.
    pub recovery_windows: u8,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            healthy_ms: 6_000,
            repair_ms: 3_000,
            maximum_ms: 2_000,
            warning_sustain_ms: 30_000,
            escalation_ms: 60_000,
            maximum_dwell_ms: 300_000,
            window_ms: 20_000,
            recovery_windows: 3,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Isolation recovery effort level.
pub enum Mode {
    /// Normal discovery effort.
    Healthy,
    /// Increased discovery effort after sustained warnings.
    Repair,
    /// Maximum bounded discovery effort.
    Maximum,
    /// Persistent isolation warning after maximum effort.
    Degraded,
}
/// Aggregate observations. Chain progress is diagnostic, never recovery evidence.
#[derive(Clone, Copy, Debug, Default)]
pub struct Observation {
    /// Number of sustained isolation warning signals.
    pub sustained_warning_count: u32,
    /// Number of links providing useful verified responses.
    pub useful_verified_links: usize,
    /// Number of live peer links.
    pub live_links: usize,
    /// Whether observed peer diversity is insufficient.
    pub insufficient_diversity: bool,
    /// Whether chain progress has been observed.
    pub chain_progress: bool,
}
/// One fresh response to a request issued within the current recovery window.
/// IDs are stable, caller-assigned opaque identifiers, not network-controlled hashes.
#[derive(Clone, Copy, Debug)]
pub struct RecoveryEvidence {
    /// Stable caller-assigned peer identifier.
    pub peer: u64,
    /// Public address diversity group identifier.
    pub address_group: u64,
    /// Independent discovery source identifier.
    pub discovery_source: u64,
    /// Monotonic request issuance time in milliseconds.
    pub request_issued_ms: u64,
    /// Whether the response session is authenticated.
    pub authenticated: bool,
    /// Whether the peer was selected independently.
    pub independently_selected: bool,
    /// Whether a useful response passed protocol verification.
    pub useful_protocol_verified: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Current recovery state and observations for operators.
pub struct Diagnostics {
    /// Current isolation recovery mode.
    pub mode: Mode,
    /// Current discovery interval in milliseconds.
    pub discovery_interval_ms: u64,
    /// Whether warning conditions persist.
    pub persistent_warning: bool,
    /// Number of consecutive qualifying recovery windows.
    pub consecutive_recovery_windows: u8,
    /// Number of retained responses in this window.
    pub evidence_count: usize,
    /// Whether this window exceeded its evidence bound.
    pub evidence_overflow: bool,
    /// Number of links providing useful verified responses.
    pub useful_verified_links: usize,
    /// Number of live peer links.
    pub live_links: usize,
    /// Whether observed peer diversity is insufficient.
    pub insufficient_diversity: bool,
    /// Whether chain progress has been observed.
    pub chain_progress: bool,
}
const MAX_EVIDENCE: usize = 64;
#[derive(Debug)]
/// Deterministic isolation recovery state machine.
pub struct Monitor {
    config: Config,
    now: u64,
    mode: Mode,
    entered: u64,
    warning_since: Option<u64>,
    window_start: u64,
    consecutive: u8,
    evidence: Vec<RecoveryEvidence>,
    overflow: bool,
    observation: Observation,
}
impl Monitor {
    /// Construct policy state after validating its configuration.
    pub fn new(config: Config, now_ms: u64) -> Result<Self, &'static str> {
        if config.maximum_ms == 0
            || config.maximum_ms > config.repair_ms
            || config.repair_ms > config.healthy_ms
            || config.window_ms == 0
            || config.recovery_windows == 0
            || config.warning_sustain_ms == 0
            || config.escalation_ms == 0
            || config.maximum_dwell_ms == 0
        {
            return Err("invalid isolation timing configuration");
        }
        Ok(Self {
            config,
            now: now_ms,
            mode: Mode::Healthy,
            entered: now_ms,
            warning_since: None,
            window_start: now_ms,
            consecutive: 0,
            evidence: Vec::with_capacity(MAX_EVIDENCE),
            overflow: false,
            observation: Observation::default(),
        })
    }
    fn set_mode(&mut self, mode: Mode) {
        if self.mode == Mode::Healthy && mode != Mode::Healthy {
            self.window_start = self.now;
            self.evidence.clear();
            self.overflow = false;
            self.consecutive = 0;
        }
        self.mode = mode;
        self.entered = self.now;
    }
    fn witness(&self) -> bool {
        for (i, a) in self.evidence.iter().enumerate() {
            for (j, b) in self.evidence.iter().enumerate().skip(i + 1) {
                if a.peer == b.peer || a.address_group == b.address_group {
                    continue;
                }
                for c in self.evidence.iter().skip(j + 1) {
                    if c.peer != a.peer
                        && c.peer != b.peer
                        && c.address_group != a.address_group
                        && c.address_group != b.address_group
                        && (a.discovery_source != b.discovery_source
                            || a.discovery_source != c.discovery_source)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
    fn advance(&mut self, now_ms: u64) {
        // Regressing clocks cannot manufacture time or fresh evidence.
        self.now = self.now.max(now_ms);
        let elapsed = self.now - self.window_start;
        if elapsed < self.config.window_ms {
            return;
        }
        let windows = elapsed / self.config.window_ms;
        self.consecutive = if windows == 1 && self.mode != Mode::Healthy && self.witness() {
            self.consecutive.saturating_add(1)
        } else {
            0
        };
        if self.consecutive >= self.config.recovery_windows {
            self.set_mode(Mode::Healthy);
            self.warning_since = None;
            self.consecutive = 0;
        }
        // Unobserved intervening windows have no evidence and break consecutiveness.
        if windows > 1 {
            self.consecutive = 0;
        }
        self.window_start += windows * self.config.window_ms;
        self.evidence.clear();
        self.overflow = false;
    }
    /// Call on timer ticks even when no observations change.
    pub fn observe(&mut self, now_ms: u64, observation: Observation) -> Diagnostics {
        self.advance(now_ms);
        self.observation = observation;
        if observation.live_links == 0
            || (self.mode == Mode::Degraded && observation.useful_verified_links == 0)
        {
            if self.mode != Mode::Maximum {
                self.set_mode(Mode::Maximum);
            }
        } else {
            if observation.sustained_warning_count >= 2 {
                let since = *self.warning_since.get_or_insert(self.now);
                if self.mode == Mode::Healthy && self.now - since >= self.config.warning_sustain_ms
                {
                    self.set_mode(Mode::Repair);
                }
            } else {
                self.warning_since = None;
            }
            if self.mode == Mode::Repair && self.now - self.entered >= self.config.escalation_ms {
                self.set_mode(Mode::Maximum);
            } else if self.mode == Mode::Maximum
                && self.now - self.entered >= self.config.maximum_dwell_ms
                && observation.useful_verified_links > 0
                && observation.insufficient_diversity
            {
                self.set_mode(Mode::Degraded);
            }
        }
        self.diagnostics()
    }
    /// Returns false for rejected evidence or a full bounded evidence buffer.
    pub fn record_response(&mut self, now_ms: u64, evidence: RecoveryEvidence) -> bool {
        if now_ms < self.now {
            return false;
        }
        self.advance(now_ms);
        if !evidence.authenticated
            || !evidence.independently_selected
            || !evidence.useful_protocol_verified
            || evidence.request_issued_ms < self.window_start
            || evidence.request_issued_ms > self.now
        {
            return false;
        }
        // Keep each identity's first verified response in this window.
        if self.evidence.iter().any(|old| old.peer == evidence.peer) {
            return false;
        }
        if self.evidence.len() == MAX_EVIDENCE {
            self.overflow = true;
            return false;
        }
        self.evidence.push(evidence);
        true
    }
    /// Return current recovery state and observation counters.
    pub fn diagnostics(&self) -> Diagnostics {
        Diagnostics {
            mode: self.mode,
            discovery_interval_ms: match self.mode {
                Mode::Healthy => self.config.healthy_ms,
                Mode::Repair | Mode::Degraded => self.config.repair_ms,
                Mode::Maximum => self.config.maximum_ms,
            },
            persistent_warning: self.mode != Mode::Healthy,
            consecutive_recovery_windows: self.consecutive,
            evidence_count: self.evidence.len(),
            evidence_overflow: self.overflow,
            useful_verified_links: self.observation.useful_verified_links,
            live_links: self.observation.live_links,
            insufficient_diversity: self.observation.insufficient_diversity,
            chain_progress: self.observation.chain_progress,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn observation(warnings: u32, links: usize) -> Observation {
        Observation {
            sustained_warning_count: warnings,
            useful_verified_links: links,
            live_links: links,
            insufficient_diversity: true,
            chain_progress: true,
        }
    }
    fn monitor() -> Monitor {
        Monitor::new(Config::default(), 0).unwrap()
    }
    fn evidence(peer: u64, group: u64, source: u64, time: u64) -> RecoveryEvidence {
        RecoveryEvidence {
            peer,
            address_group: group,
            discovery_source: source,
            request_issued_ms: time,
            authenticated: true,
            independently_selected: true,
            useful_protocol_verified: true,
        }
    }
    #[test]
    fn sustained_warning_and_escalation() {
        let mut m = monitor();
        assert_eq!(m.observe(0, observation(2, 1)).mode, Mode::Healthy);
        assert_eq!(m.observe(29_999, observation(2, 1)).mode, Mode::Healthy);
        assert_eq!(m.observe(30_000, observation(2, 1)).mode, Mode::Repair);
        assert_eq!(m.observe(89_999, observation(2, 1)).mode, Mode::Repair);
        assert_eq!(m.observe(90_000, observation(2, 1)).mode, Mode::Maximum);
        assert_eq!(m.observe(390_000, observation(2, 1)).mode, Mode::Degraded);
        assert_eq!(m.observe(390_001, observation(2, 0)).mode, Mode::Maximum);
    }
    #[test]
    fn warnings_must_be_multiple_and_continuous() {
        let mut m = monitor();
        m.observe(0, observation(2, 1));
        m.observe(29_000, observation(1, 1));
        m.observe(30_000, observation(2, 1));
        assert_eq!(m.observe(59_999, observation(2, 1)).mode, Mode::Healthy);
        assert_eq!(m.observe(60_000, observation(2, 1)).mode, Mode::Repair);
    }
    #[test]
    fn three_fresh_joint_windows_recover() {
        let mut m = monitor();
        m.observe(0, observation(2, 0));
        for window in 0..3 {
            let start = window * 20_000;
            for peer in 0..3 {
                assert!(m.record_response(start + 1, evidence(peer, peer, peer % 2, start)));
            }
            let mode = m.observe(start + 20_000, observation(0, 3)).mode;
            assert_eq!(
                mode,
                if window == 2 {
                    Mode::Healthy
                } else {
                    Mode::Maximum
                }
            );
        }
    }
    #[test]
    fn stale_unverified_and_duplicate_evidence_cannot_recover() {
        let mut m = monitor();
        m.observe(0, observation(2, 0));
        assert!(m.record_response(1, evidence(0, 0, 0, 0)));
        assert!(!m.record_response(2, evidence(0, 1, 1, 1)));
        let mut heartbeat = evidence(1, 1, 1, 1);
        heartbeat.useful_protocol_verified = false;
        assert!(!m.record_response(2, heartbeat));
        m.observe(20_000, observation(0, 1));
        assert!(!m.record_response(20_001, evidence(2, 2, 1, 0)));
        assert_eq!(m.diagnostics().consecutive_recovery_windows, 0);
    }
    #[test]
    fn marginal_diversity_is_insufficient() {
        let mut m = monitor();
        m.observe(0, observation(2, 0));
        // Three groups and two sources exist, but every valid triple uses source zero.
        for e in [
            evidence(1, 1, 0, 0),
            evidence(2, 2, 0, 0),
            evidence(3, 3, 0, 0),
            evidence(1, 4, 1, 0),
        ] {
            m.record_response(1, e);
        }
        assert_eq!(
            m.observe(20_000, observation(0, 3))
                .consecutive_recovery_windows,
            0
        );
    }
    #[test]
    fn missing_windows_break_recovery_and_buffer_is_bounded() {
        let mut m = monitor();
        m.observe(0, observation(2, 0));
        for peer in 0..100 {
            m.record_response(1, evidence(peer, peer, peer % 2, 0));
        }
        assert_eq!(m.diagnostics().evidence_count, MAX_EVIDENCE);
        assert!(m.diagnostics().evidence_overflow);
        assert_eq!(
            m.observe(40_000, observation(0, 3))
                .consecutive_recovery_windows,
            0
        );
        assert_eq!(m.diagnostics().mode, Mode::Maximum);
    }
    #[test]
    fn gap_cannot_complete_recovery_after_two_good_windows() {
        let mut m = monitor();
        m.observe(0, observation(2, 0));
        for start in [0, 20_000] {
            for peer in 0..3 {
                m.record_response(start + 1, evidence(peer, peer, peer % 2, start));
            }
            m.observe(start + 20_000, observation(0, 3));
        }
        assert_eq!(m.diagnostics().consecutive_recovery_windows, 2);
        for peer in 0..3 {
            m.record_response(40_001, evidence(peer, peer, peer % 2, 40_000));
        }
        assert_eq!(m.observe(80_000, observation(0, 3)).mode, Mode::Maximum);
        assert_eq!(m.diagnostics().consecutive_recovery_windows, 0);
    }
    #[test]
    fn cadence_is_configurable_and_chain_progress_is_separate() {
        let mut config = Config::default();
        config.healthy_ms = 9_000;
        config.repair_ms = 4_000;
        config.maximum_ms = 1_000;
        let mut m = Monitor::new(config, 0).unwrap();
        assert_eq!(m.observe(0, observation(2, 1)).discovery_interval_ms, 9_000);
        assert_eq!(
            m.observe(30_000, observation(2, 1)).discovery_interval_ms,
            4_000
        );
        let d = m.observe(90_000, observation(2, 1));
        assert_eq!(d.discovery_interval_ms, 1_000);
        assert!(d.chain_progress);
        assert!(d.persistent_warning);
        assert_eq!(d.consecutive_recovery_windows, 0);
    }
    #[test]
    fn live_unverified_links_do_not_immediately_trigger_maximum() {
        let mut m = monitor();
        let mut obs = observation(0, 0);
        obs.live_links = 1;
        assert_eq!(m.observe(0, obs).mode, Mode::Healthy);
        obs.sustained_warning_count = 2;
        m.observe(1, obs);
        assert_eq!(m.observe(30_001, obs).mode, Mode::Repair);
        assert_eq!(m.observe(90_001, obs).mode, Mode::Maximum);
        // Without useful links, the five-minute downgrade is disallowed.
        assert_eq!(m.observe(390_001, obs).mode, Mode::Maximum);
        obs.useful_verified_links = 1;
        obs.insufficient_diversity = false;
        assert_eq!(m.observe(390_002, obs).mode, Mode::Maximum);
        obs.insufficient_diversity = true;
        assert_eq!(m.observe(390_003, obs).mode, Mode::Degraded);
        obs.useful_verified_links = 0;
        assert_eq!(m.observe(390_004, obs).mode, Mode::Maximum);
    }
    #[test]
    fn healthy_evidence_is_cleared_when_recovery_starts() {
        let mut m = monitor();
        m.observe(0, observation(2, 3));
        // Healthy evidence from the partial window cannot count toward repair.
        for peer in 0..3 {
            m.record_response(29_999, evidence(peer, peer, peer % 2, 29_999));
        }
        assert_eq!(m.observe(30_000, observation(2, 3)).mode, Mode::Repair);
        assert_eq!(m.diagnostics().evidence_count, 0);
        assert!(!m.record_response(30_001, evidence(9, 9, 1, 29_999)));
        for peer in 0..3 {
            m.record_response(30_001, evidence(peer, peer, peer % 2, 30_000));
        }
        assert_eq!(
            m.observe(49_999, observation(0, 3))
                .consecutive_recovery_windows,
            0
        );
        assert_eq!(
            m.observe(50_000, observation(0, 3))
                .consecutive_recovery_windows,
            1
        );
    }
    #[test]
    fn escalation_keeps_current_recovery_evidence() {
        let mut m = monitor();
        m.observe(0, observation(2, 1));
        m.observe(30_000, observation(2, 1));
        m.observe(80_000, observation(2, 1));
        // This window starts at 70 seconds and ends at escalation, 90 seconds.
        for peer in 0..3 {
            m.record_response(89_999, evidence(peer, peer, peer % 2, 89_999));
        }
        let d = m.observe(90_000, observation(2, 3));
        assert_eq!(d.mode, Mode::Maximum);
        assert_eq!(d.consecutive_recovery_windows, 1);
    }
    #[test]
    fn invalid_configuration_and_clock_regression() {
        let mut c = Config::default();
        c.window_ms = 0;
        assert!(Monitor::new(c, 0).is_err());
        let mut m = monitor();
        m.observe(100, observation(0, 1));
        assert!(!m.record_response(99, evidence(1, 1, 1, 99)));
        assert_eq!(m.observe(0, observation(0, 1)).mode, Mode::Healthy);
    }
}
