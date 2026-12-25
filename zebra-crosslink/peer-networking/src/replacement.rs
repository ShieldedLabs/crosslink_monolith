//! Policy for the single spare diversity trial. The owner supplies monotonic
//! time and a fresh snapshot under the same lock as any committed replacement.
//! A seat denotes one authenticated public outbound session, not an identity claim.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
/// Replacement trial timing limits.
pub struct Policy {
    /// Maximum duration of a connected replacement trial.
    pub trial: Duration,
    /// Minimum interval from a promotion to the next trial.
    pub spacing: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            trial: Duration::from_secs(30),
            spacing: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Copy, Debug)]
/// Current authenticated outbound session eligible for policy evaluation.
pub struct Seat<K> {
    /// Authenticated session identifier.
    pub session: K,
    /// Public address diversity group.
    pub group: u128,
    /// False for configured, roster, reconnecting, closing or grace-protected seats.
    pub replaceable_ordinary: bool,
    /// Verified useful contribution score; larger is better.
    pub contributions: u64,
    /// Observed reliability score; larger is better.
    pub reliability: u64,
    /// Time this session was admitted.
    pub admitted: Instant,
}

#[derive(Debug, PartialEq, Eq)]
/// Decision for the owner to apply to live sessions.
pub enum Action<K> {
    /// Keep the current trial pending.
    Wait,
    /// Release the unsuccessful or ineligible trial session.
    ReleaseTrial(K),
    /// Promote the verified trial and retire the selected incumbent.
    Promote {
        /// Verified trial session to admit.
        trial: K,
        /// Incumbent session to retire.
        retire: K,
    },
}

#[derive(Clone, Copy, Debug)]
struct Trial<K> {
    session: K,
    group: u128,
    connected: Instant,
}

#[derive(Debug)]
/// State and counters for a single replacement trial.
pub struct Trials<K> {
    policy: Policy,
    open: Option<Trial<K>>,
    last: Option<Instant>,
    /// Number of completed replacements.
    pub replacements: u64,
    /// Number of released trial sessions.
    pub released: u64,
}

impl<K: Copy + Ord> Trials<K> {
    /// Construct policy state after validating its configuration.
    pub fn new(policy: Policy) -> Option<Self> {
        if policy.trial.is_zero() || policy.spacing.is_zero() {
            return None;
        }
        Some(Self {
            policy,
            open: None,
            last: None,
            replacements: 0,
            released: 0,
        })
    }

    /// Whether the spare trial may be scheduled at this monotonic time.
    pub fn can_begin(&self, now: Instant, recovering: bool) -> bool {
        recovering
            && self.open.is_none()
            && self.last.is_none_or(|at| {
                now.checked_duration_since(at)
                    .is_some_and(|age| age >= self.policy.spacing)
            })
    }

    /// The exact current trial handshake, if present.
    pub fn current(&self) -> Option<K> {
        self.open.map(|trial| trial.session)
    }

    /// The caller has already reserved the spare place. Healthy exploration
    /// can use idle capacity but must not displace any live incumbent.
    pub fn begin(&mut self, now: Instant, session: K, group: u128, recovering: bool) -> bool {
        if !self.can_begin(now, recovering) {
            return false;
        }
        self.open = Some(Trial {
            session,
            group,
            connected: now,
        });
        true
    }

    /// `live` must be the current trial session. `verified` identifies a fresh,
    /// useful response verified in that session, never a heartbeat or stored tip.
    /// The boundary is inclusive. Poll without evidence at the deadline only
    /// after processing all events timestamped at that boundary.
    pub fn poll(
        &mut self,
        now: Instant,
        recovering: bool,
        live: Option<K>,
        verified: Option<K>,
        incumbents: &[Seat<K>],
    ) -> Action<K> {
        let Some(trial) = self.open else {
            return Action::Wait;
        };
        let age = now.saturating_duration_since(trial.connected);
        if recovering
            && live == Some(trial.session)
            && now >= trial.connected
            && age <= self.policy.trial
        {
            if verified == Some(trial.session) {
                // Only swap for an unrepresented group. Recompute eligibility
                // here so protection changes during a trial take effect.
                if !incumbents
                    .iter()
                    .any(|p| p.group == trial.group || p.session == trial.session)
                {
                    let count = |g| incumbents.iter().filter(|p| p.group == g).count();
                    let largest = incumbents.iter().map(|p| count(p.group)).max().unwrap_or(0);
                    let donor = incumbents
                        .iter()
                        .filter(|p| {
                            p.replaceable_ordinary && largest > 1 && count(p.group) == largest
                        })
                        .min_by_key(|p| {
                            (
                                p.contributions,
                                p.reliability,
                                std::cmp::Reverse(p.admitted),
                                p.session,
                            )
                        });
                    if let Some(donor) = donor {
                        self.open = None;
                        self.last = Some(now);
                        self.replacements = self.replacements.saturating_add(1);
                        return Action::Promote {
                            trial: trial.session,
                            retire: donor.session,
                        };
                    }
                }
            } else if age < self.policy.trial {
                return Action::Wait;
            }
        }
        self.open = None;
        self.released = self.released.saturating_add(1);
        Action::ReleaseTrial(trial.session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn donor_order_preserves_useful_reliable_and_long_lived_peers() {
        let at = Instant::now();
        let now = at + Duration::from_secs(1);
        let mut seats = [0, 1, 2, 3].map(|session| Seat {
            session,
            group: 1,
            replaceable_ordinary: true,
            contributions: u64::from(session == 0),
            reliability: u64::from(session == 1),
            admitted: if session == 3 { now } else { at },
        });
        for retire in [3, 2, 1, 0] {
            let mut t = Trials::new(Policy::default()).unwrap();
            assert!(t.begin(now, 9, 2, true));
            assert_eq!(
                t.poll(now, true, Some(9), Some(9), &seats),
                Action::Promote { trial: 9, retire }
            );
            seats[retire].replaceable_ordinary = false;
        }
    }

    #[test]
    fn trial_needs_joint_fresh_evidence_and_a_current_donor() {
        let at = Instant::now();
        let mut counts = [0; 3];
        for flags in 0..128 {
            let mut t = Trials::new(Policy::default()).unwrap();
            assert!(!t.begin(at, 9, 3, false));
            assert!(t.begin(at, 9, 3, true));
            assert!(!t.begin(at, 10, 4, true));
            let mut seats = [0, 1, 2].map(|i| Seat {
                session: i,
                group: if i == 2 { 2 } else { 1 },
                replaceable_ordinary: i == 1,
                contributions: 1,
                reliability: 1,
                admitted: at,
            });
            if flags & 1 != 0 {
                seats[1].replaceable_ordinary = false;
            }
            if flags & 2 != 0 {
                seats[2].group = 3;
            }
            if flags & 4 != 0 {
                seats[0].group = 4;
            }
            let live = if flags & 8 == 0 { 9 } else { 10 };
            let proof = if flags & 16 == 0 { 9 } else { 10 };
            let recovering = flags & 32 == 0;
            let age = if flags & 64 == 0 { 30 } else { 31 };
            let now = at + Duration::from_secs(age);
            let result = t.poll(now, recovering, Some(live), Some(proof), &seats);
            if flags == 0 {
                assert_eq!(
                    result,
                    Action::Promote {
                        trial: 9,
                        retire: 1
                    }
                );
                assert!(!t.begin(now + Duration::from_secs(59), 10, 4, true));
                assert!(t.begin(now + Duration::from_secs(60), 10, 4, true));
                counts[0] += 1;
            } else {
                assert_eq!(result, Action::ReleaseTrial(9));
                assert_eq!(t.poll(now, true, Some(9), Some(9), &seats), Action::Wait);
                counts[1] += 1;
            }
        }
        let mut t = Trials::new(Policy::default()).unwrap();
        assert!(t.begin(at, 9, 3, true));
        assert_eq!(t.poll(at, true, Some(9), None, &[]), Action::Wait);
        counts[2] += 1;
        assert_eq!(counts, [1, 127, 1]);
    }
}
