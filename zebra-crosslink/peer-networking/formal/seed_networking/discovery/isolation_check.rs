//! Independent finite-state specification and differential checks.
//! Run: rustc --edition=2021 --test isolation_check.rs -o /tmp/isolation-check
//! Time is scaled to integer ticks; production configuration is also checked below.
//! Authentication/session binding and actual protocol verification are caller contracts:
//! this model treats their attestations as inputs, not proofs about network messages.
#[path = "../../../src/isolation.rs"]
mod implementation;
use implementation::{Config, Diagnostics, Mode, Monitor, Observation, RecoveryEvidence};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct Spec {
    time: u64,
    mode: Mode,
    entered: u64,
    warning: Option<u64>,
    boundary: u64,
    streak: u8,
    responses: BTreeMap<u64, (u64, u64)>,
}
impl Spec {
    fn new() -> Self {
        Self {
            time: 0,
            mode: Mode::Healthy,
            entered: 0,
            warning: None,
            boundary: 0,
            streak: 0,
            responses: BTreeMap::new(),
        }
    }
    // Enumerate all subsets, rather than reproducing the implementation's nested witness loops.
    fn qualified(&self) -> bool {
        let entries: Vec<_> = self.responses.values().copied().collect();
        (0usize..(1usize << entries.len())).any(|mask| {
            if mask.count_ones() != 3 {
                return false;
            }
            let selected: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, x)| *x)
                .collect();
            let groups: std::collections::BTreeSet<_> = selected.iter().map(|x| x.0).collect();
            let sources: std::collections::BTreeSet<_> = selected.iter().map(|x| x.1).collect();
            groups.len() == 3 && sources.len() >= 2
        })
    }
    fn enter(&mut self, mode: Mode) {
        if self.mode == Mode::Healthy && mode != Mode::Healthy {
            self.boundary = self.time;
            self.streak = 0;
            self.responses.clear();
        }
        self.mode = mode;
        self.entered = self.time;
    }
    fn clock(&mut self, time: u64) {
        self.time = self.time.max(time);
        let passed = (self.time - self.boundary) / 2;
        if passed == 0 {
            return;
        }
        self.streak = if passed == 1 && self.mode != Mode::Healthy && self.qualified() {
            self.streak + 1
        } else {
            0
        };
        if self.streak == 3 {
            self.enter(Mode::Healthy);
            self.warning = None;
            self.streak = 0;
        }
        self.boundary += passed * 2;
        self.responses.clear();
    }
    fn observe(&mut self, time: u64, o: Observation) {
        self.clock(time);
        match (o.live_links == 0, self.mode, o.useful_verified_links == 0) {
            (true, _, _) | (_, Mode::Degraded, true) => {
                if self.mode != Mode::Maximum {
                    self.enter(Mode::Maximum);
                }
                return;
            }
            _ => {}
        }
        if o.sustained_warning_count < 2 {
            self.warning = None
        } else {
            let start = *self.warning.get_or_insert(self.time);
            if self.mode == Mode::Healthy && self.time - start >= 2 {
                self.enter(Mode::Repair)
            }
        }
        match self.mode {
            Mode::Repair if self.time - self.entered >= 3 => self.enter(Mode::Maximum),
            Mode::Maximum
                if self.time - self.entered >= 4
                    && o.useful_verified_links > 0
                    && o.insufficient_diversity =>
            {
                self.enter(Mode::Degraded)
            }
            _ => {}
        }
    }
    fn response(&mut self, time: u64, e: RecoveryEvidence) -> bool {
        if time < self.time {
            return false;
        }
        self.clock(time);
        if !(e.authenticated && e.independently_selected && e.useful_protocol_verified)
            || !(self.boundary..=self.time).contains(&e.request_issued_ms)
            || self.responses.contains_key(&e.peer)
        {
            return false;
        }
        self.responses
            .insert(e.peer, (e.address_group, e.discovery_source));
        true
    }
    fn check(&self, d: Diagnostics) {
        assert_eq!(d.mode, self.mode, "{self:?}");
        assert_eq!(d.consecutive_recovery_windows, self.streak, "{self:?}");
        assert_eq!(d.evidence_count, self.responses.len(), "{self:?}");
        assert_eq!(d.persistent_warning, self.mode != Mode::Healthy);
        assert_eq!(
            d.discovery_interval_ms,
            match self.mode {
                Mode::Healthy => 6,
                Mode::Maximum => 2,
                _ => 3,
            }
        );
    }
}
fn config() -> Config {
    Config {
        healthy_ms: 6,
        repair_ms: 3,
        maximum_ms: 2,
        warning_sustain_ms: 2,
        escalation_ms: 3,
        maximum_dwell_ms: 4,
        window_ms: 2,
        recovery_windows: 3,
    }
}
fn obs(w: u32, live: usize, useful: usize, diversity: bool) -> Observation {
    Observation {
        sustained_warning_count: w,
        live_links: live,
        useful_verified_links: useful,
        insufficient_diversity: diversity,
        chain_progress: true,
    }
}
fn evidence(peer: u64, time: u64) -> RecoveryEvidence {
    RecoveryEvidence {
        peer,
        address_group: peer,
        discovery_source: peer % 2,
        request_issued_ms: time,
        authenticated: true,
        independently_selected: true,
        useful_protocol_verified: true,
    }
}
#[derive(Clone, Copy, Debug)]
enum Action {
    Observe(u64, Observation),
    Response(u64, RecoveryEvidence),
}
fn run(actions: &[Action]) -> Diagnostics {
    let mut spec = Spec::new();
    let mut actual = Monitor::new(config(), 0).unwrap();
    for action in actions {
        match *action {
            Action::Observe(t, o) => {
                spec.observe(t, o);
                actual.observe(t, o);
            }
            Action::Response(t, e) => assert_eq!(
                actual.record_response(t, e),
                spec.response(t, e),
                "{actions:?}"
            ),
        }
        spec.check(actual.diagnostics());
    }
    actual.diagnostics()
}
#[test]
fn bounded_observation_transition_system() {
    // Exhaust all 8^5 observation histories; each step advances one tick.
    let alphabet = [
        obs(0, 1, 1, false),
        obs(1, 1, 1, true),
        obs(2, 1, 1, true),
        obs(3, 1, 1, true),
        obs(2, 0, 0, true),
        obs(2, 1, 0, true),
        obs(2, 1, 1, false),
        obs(0, 1, 0, false),
    ];
    for mut code in 0..8usize.pow(5) {
        let mut trace = Vec::new();
        for t in 0..5 {
            trace.push(Action::Observe(t, alphabet[code % 8]));
            code /= 8;
        }
        run(&trace);
    }
}
#[test]
fn recovery_diversity_and_evidence_negative_controls() {
    // Exhaust 16 evidence classes independently in each of three windows.
    for classes in 0..16usize.pow(3) {
        let mut code = classes;
        let mut trace = vec![Action::Observe(0, obs(2, 0, 0, true))];
        for window in 0..3 {
            let class = code % 16;
            code /= 16;
            let start = window * 2;
            for peer in 0..3 {
                let mut e = evidence(peer, start);
                match class {
                    1 => e.authenticated = false,
                    2 => e.independently_selected = false,
                    3 => e.useful_protocol_verified = false, // heartbeat/session existence alone
                    4 => e.address_group = 0,
                    5 => e.discovery_source = 0,
                    6 => e.peer = 0,
                    7 => e.request_issued_ms = start + 2, // future request
                    8 if start > 0 => e.request_issued_ms = start - 1, // previous session/window response
                    9 if peer == 2 => e.authenticated = false,
                    10 if peer == 2 => e.independently_selected = false,
                    11 if peer == 2 => e.useful_protocol_verified = false,
                    12 if peer == 2 => e.address_group = 1,
                    13 if peer == 2 => e.peer = 1,
                    14 => e.request_issued_ms = start + 1,
                    _ => {}
                }
                trace.push(Action::Response(start + 1, e));
            }
            trace.push(Action::Observe(start + 2, obs(0, 3, 3, true)));
        }
        let d = run(&trace);
        if classes == 0 {
            assert_eq!(d.mode, Mode::Healthy)
        }
        // Semantic negative controls independent of the reference-state comparison.
        for rejected_class in 1..=13 {
            if classes == rejected_class * (1 + 16 + 256) {
                assert_ne!(
                    d.mode,
                    Mode::Healthy,
                    "invalid class {rejected_class} recovered"
                );
                assert_eq!(d.consecutive_recovery_windows, 0);
            }
        }
    }
}
#[test]
fn long_cadence_and_interrupted_warning_traces() {
    let trace = [
        (0, 2, 1, 1, true),
        (1, 1, 1, 1, true),
        (2, 2, 1, 1, true),
        (3, 2, 1, 1, true),
        (4, 2, 1, 1, true),
        (7, 2, 1, 1, true),
        (11, 2, 1, 1, false),
        (12, 2, 1, 0, true),
        (13, 2, 1, 1, true),
        (14, 2, 1, 1, true),
        (15, 2, 1, 0, true),
        (19, 0, 1, 1, true),
        (20, 0, 0, 0, true),
    ];
    let actions: Vec<_> = trace
        .iter()
        .map(|&(t, w, l, u, d)| Action::Observe(t, obs(w, l, u, d)))
        .collect();
    assert_eq!(run(&actions).mode, Mode::Maximum);
}
#[test]
fn missed_window_and_regressing_clock() {
    let mut trace = vec![Action::Observe(0, obs(2, 0, 0, true))];
    for start in [0, 2] {
        for p in 0..3 {
            trace.push(Action::Response(start + 1, evidence(p, start)));
        }
        trace.push(Action::Observe(start + 2, obs(0, 3, 3, true)));
    }
    for p in 0..3 {
        trace.push(Action::Response(5, evidence(p, 4)));
    }
    trace.push(Action::Observe(8, obs(0, 3, 3, true)));
    trace.push(Action::Response(7, evidence(4, 6)));
    trace.push(Action::Observe(1, obs(0, 3, 3, true)));
    let d = run(&trace);
    assert_eq!(d.mode, Mode::Degraded);
    assert_eq!(d.consecutive_recovery_windows, 0);
}
#[test]
fn approved_default_units() {
    let c = Config::default();
    assert_eq!(
        (c.healthy_ms, c.repair_ms, c.maximum_ms),
        (6000, 3000, 2000)
    );
    assert_eq!(
        (c.warning_sustain_ms, c.escalation_ms, c.maximum_dwell_ms),
        (30000, 60000, 300000)
    );
    assert_eq!((c.window_ms, c.recovery_windows), (20000, 3));
}
