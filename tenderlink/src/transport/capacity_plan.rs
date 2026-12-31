//! Pure, opt-in capacity arithmetic. This module does not change transport defaults.
//!
//! Reservations are disjoint accounting roles: a seed that is also a finalizer
//! occupies exactly one reservation. Unused reservations may be borrowed by the
//! caller; snapshots use the reservation owner as the accounting role when
//! borrowing. Dial scheduling, recall and eligibility evidence belong to callers.

use std::collections::BTreeSet;
use std::time::Duration;

const BASIS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapacityPolicy {
    pub ordinary_basis_points: usize,
    /// Includes finalizer reconnects.
    pub finalizer_basis_points: usize,
    pub seed_reservation_cap: usize,
    /// Included in flexible capacity, never added to the total a second time.
    pub replacement_trials: usize,
}

/// Explicit opt-in timing for the genuinely shared places only. There is no
/// production default. `service_window` is a declared stage budget, not proof
/// of useful delivery. It starts at first Connected and is not renewed by
/// heartbeats, useful responses or repeated handshakes of the same ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedLeasePolicy {
    pub lease: Duration,
    pub service_window: Duration,
    pub min_established: Duration,
    pub recall_interval: Duration,
    pub max_releasing: usize,
}
impl SharedLeasePolicy {
    pub fn validate(self, plan: CapacityPlan) -> Result<(), CapacityError> {
        let shared = plan.outbound.flexible.checked_sub(plan.outbound.replacement_trials)
            .ok_or(CapacityError::InvalidSharedLease)?;
        let pending_shared = plan.pending.flexible.checked_sub(plan.pending.replacement_trials)
            .ok_or(CapacityError::InvalidSharedLease)?;
        if self.lease.is_zero() || self.service_window.is_zero()
            || self.service_window >= self.lease || self.min_established.is_zero()
            || self.min_established > self.lease || self.recall_interval.is_zero()
            || self.max_releasing == 0 || self.max_releasing > shared
            || self.max_releasing > pending_shared
        {
            return Err(CapacityError::InvalidSharedLease);
        }
        Ok(())
    }
}

impl Default for CapacityPolicy {
    fn default() -> Self {
        Self {
            ordinary_basis_points: 2_500,
            finalizer_basis_points: 5_000,
            seed_reservation_cap: 4,
            replacement_trials: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub total: usize,
    pub ordinary: usize,
    pub finalizers: usize,
    pub seeds: usize,
    pub flexible: usize,
    pub replacement_trials: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapacityPlan {
    pub outbound: Budget,
    pub pending: Budget,
    pub distinct_seeds: usize,
}

/// Provisioning only. No elapsed-time or STP release guarantee is implied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeedSchedule {
    pub protected: usize,
    pub waves: usize,
    pub initial_ms: u128,
    pub recurring_ms: u128,
}

impl CapacityPlan {
    /// Assume one cohort of already-started loans. A late success can require
    /// connection grace AFTER local dial expiry time. Seed-loss grace starts
    /// at observation, in parallel. Continued eligibility and timely release
    /// are external obligations. No flexible slot is assumed available.
    pub fn seed_schedule(self, loss_grace: std::time::Duration) -> Option<SeedSchedule> {
        let protected = self.pending.seeds.min(self.outbound.seeds);
        if protected == 0 || self.distinct_seeds == 0 {
            return None;
        }
        let waves = self.distinct_seeds.div_ceil(protected);
        let wave = super::TransportLimits::default().connect_timeout.as_millis();
        let first = (wave + super::EVICTION_GRACE.as_millis())
            .max(loss_grace.as_millis())
            .max(super::REDIAL_BACKOFF_MAX.as_millis());
        Some(SeedSchedule {
            protected,
            waves,
            initial_ms: first + (waves - 1) as u128 * wave,
            recurring_ms: waves as u128 * wave,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityError {
    InvalidFraction,
    IncompatibleMinima,
    DuplicateIdentity,
    IneligibleRole,
    DuplicateSeed,
    SeedOutOfRange,
    RoleCountMismatch,
    InvalidSharedLease,
    SharedLeaseBusy,
    SharedLeaseNeedsCapacity,
}

impl CapacityPolicy {
    /// Derive reservations from outbound capacity and protect the same counts
    /// within the independent pending limit. Fractions round upward so a configured
    /// minimum is never silently weakened for a small limit. Seed count must
    /// already be deduplicated by configured seed identity.
    pub fn resolve(
        self,
        outbound_limit: usize,
        pending_limit: usize,
        distinct_seeds: usize,
    ) -> Result<CapacityPlan, CapacityError> {
        if self.ordinary_basis_points > BASIS || self.finalizer_basis_points > BASIS {
            return Err(CapacityError::InvalidFraction);
        }
        let seeds = distinct_seeds.min(self.seed_reservation_cap);
        let outbound = self.budget(outbound_limit, seeds)?;
        let minimum =
            outbound.ordinary + outbound.finalizers + outbound.seeds + outbound.replacement_trials;
        if pending_limit < minimum {
            return Err(CapacityError::IncompatibleMinima);
        }
        let pending = Budget {
            total: pending_limit,
            flexible: pending_limit - outbound.ordinary - outbound.finalizers - outbound.seeds,
            ..outbound
        };
        Ok(CapacityPlan {
            outbound,
            pending,
            distinct_seeds,
        })
    }

    fn budget(self, total: usize, seeds: usize) -> Result<Budget, CapacityError> {
        // Quotient/remainder avoids multiplication overflow, including usize::MAX.
        let fraction =
            |points: usize| (total / BASIS) * points + ((total % BASIS) * points).div_ceil(BASIS);
        let ordinary = fraction(self.ordinary_basis_points);
        let finalizers = fraction(self.finalizer_basis_points);
        let reserved = ordinary
            .checked_add(finalizers)
            .and_then(|n| n.checked_add(seeds))
            .and_then(|n| n.checked_add(self.replacement_trials))
            .ok_or(CapacityError::IncompatibleMinima)?;
        if reserved > total {
            return Err(CapacityError::IncompatibleMinima);
        }
        Ok(Budget {
            total,
            ordinary,
            finalizers,
            seeds,
            flexible: total - ordinary - finalizers - seeds,
            replacement_trials: self.replacement_trials,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Ordinary,
    Finalizer,
    Seed(usize),
    Flexible,
    ReplacementTrial,
}

/// One unique peer assigned one accounting role, despite overlapping eligibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub identity: u64,
    pub role: Role,
    pub ordinary_eligible: bool,
    pub finalizer_eligible: bool,
    pub configured_seed: Option<usize>,
}

impl CapacityPlan {
    /// Validate a snapshot: live outbound and pending dials share outbound room.
    /// Every pending dial occupies pending room too, with one accounting role.
    /// Unused reservations need not have a peer yet. Flexible slots exclude trials.
    pub fn validate_assignments(
        &self,
        outbound: &[Assignment],
        pending: &[Assignment],
    ) -> Result<(), CapacityError> {
        let mut identities = BTreeSet::new();
        for peer in outbound.iter().chain(pending) {
            if !identities.insert(peer.identity) {
                return Err(CapacityError::DuplicateIdentity);
            }
        }
        self.validate_budget(self.pending, pending)?;
        let combined: Vec<_> = outbound.iter().chain(pending).copied().collect();
        self.validate_budget(self.outbound, &combined)
    }

    fn validate_budget(&self, budget: Budget, peers: &[Assignment]) -> Result<(), CapacityError> {
        let mut counts = [0usize; 5];
        let mut seeds = BTreeSet::new();
        for peer in peers {
            let index = match peer.role {
                Role::Ordinary if peer.ordinary_eligible => 0,
                Role::Finalizer if peer.finalizer_eligible => 1,
                Role::Seed(seed) => {
                    if seed >= self.distinct_seeds {
                        return Err(CapacityError::SeedOutOfRange);
                    }
                    if peer.configured_seed != Some(seed) {
                        return Err(CapacityError::IneligibleRole);
                    }
                    if !seeds.insert(seed) {
                        return Err(CapacityError::DuplicateSeed);
                    }
                    2
                }
                Role::Flexible => 3,
                Role::ReplacementTrial => 4,
                _ => return Err(CapacityError::IneligibleRole),
            };
            counts[index] += 1;
        }
        let expected = [
            budget.ordinary,
            budget.finalizers,
            budget.seeds,
            budget.flexible - budget.replacement_trials,
            budget.replacement_trials,
        ];
        if peers.len() > budget.total
            || counts
                .iter()
                .zip(expected)
                .any(|(actual, limit)| *actual > limit)
        {
            return Err(CapacityError::RoleCountMismatch);
        }
        Ok(())
    }

    /// Select a rotating window from a caller's stable, deduplicated seed list.
    /// Excess seeds remain eligible for shared flexible capacity.
    pub fn seed_window(&self, round: usize, pending: bool) -> Vec<usize> {
        let count = if pending {
            self.pending.seeds
        } else {
            self.outbound.seeds
        };
        if self.distinct_seeds == 0 {
            return Vec::new();
        }
        let start = round % self.distinct_seeds;
        (0..count)
            .map(|offset| {
                // Overflow-free modular addition.
                if offset >= self.distinct_seeds - start {
                    offset - (self.distinct_seeds - start)
                } else {
                    start + offset
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignments(budget: Budget, start: u64) -> Vec<Assignment> {
        let mut roles = Vec::new();
        roles.extend(std::iter::repeat_n(Role::Ordinary, budget.ordinary));
        roles.extend(std::iter::repeat_n(Role::Finalizer, budget.finalizers));
        roles.extend((0..budget.seeds).map(Role::Seed));
        roles.extend(std::iter::repeat_n(
            Role::Flexible,
            budget.flexible - budget.replacement_trials,
        ));
        roles.extend(std::iter::repeat_n(
            Role::ReplacementTrial,
            budget.replacement_trials,
        ));
        roles
            .into_iter()
            .enumerate()
            .map(|(i, role)| Assignment {
                identity: start + i as u64,
                role,
                ordinary_eligible: true,
                finalizer_eligible: true,
                configured_seed: if let Role::Seed(n) = role {
                    Some(n)
                } else {
                    None
                },
            })
            .collect()
    }

    #[test]
    fn compare_seed_schedule_to_individual_service_slots() {
        use std::time::Duration;
        // Independently assign every seed to the earliest reusable slot.
        for count in 1..=32 {
            for cap in 1..=7 {
                let plan = CapacityPolicy { seed_reservation_cap: cap, ..Default::default() }
                    .resolve(32, 32, count).unwrap();
                for grace in [0, 10, 80, 90, 120] {
                    let s = plan.seed_schedule(Duration::from_secs(grace)).unwrap();
                    let finish = |first: u64| {
                        let mut slots = vec![first; cap];
                        let mut last = 0;
                        for _ in 0..count {
                            let slot = slots.iter_mut().min().unwrap();
                            last = *slot;
                            *slot += 60;
                        }
                        u128::from(last) * 1000
                    };
                    assert_eq!(s.initial_ms, finish(grace.max(80)));
                    assert_eq!(s.recurring_ms, finish(60));
                }
            }
        }
    }

    #[test]
    fn approved_defaults() {
        let p = CapacityPolicy::default().resolve(32, 32, 8).unwrap();
        assert_eq!(
            p.outbound,
            Budget {
                total: 32,
                ordinary: 8,
                finalizers: 16,
                seeds: 4,
                flexible: 4,
                replacement_trials: 1
            }
        );
        assert_eq!(p.outbound, p.pending);
        let larger_pending = CapacityPolicy::default().resolve(32, 256, 4).unwrap();
        assert_eq!(larger_pending.pending.ordinary, 8);
        assert_eq!(larger_pending.pending.finalizers, 16);
        assert_eq!(larger_pending.pending.flexible, 228);
        assert_eq!(p.seed_window(7, false), vec![7, 0, 1, 2]);
        assert_eq!(p.seed_window(usize::MAX, false).len(), 4);
    }

    #[test]
    fn narrower_pending_budget_also_preserves_trial_room() {
        let plan = CapacityPolicy::default().resolve(32, 29, 4).unwrap();
        let peers = assignments(plan.outbound, 0);
        // The 29th pending seat is reserved for a trial, even when the
        // outbound dimension has space for more flexible assignments.
        assert_eq!(plan.validate_assignments(&[], &peers[..28]), Ok(()));
        assert_eq!(
            plan.validate_assignments(&[], &peers[..29]),
            Err(CapacityError::RoleCountMismatch)
        );
    }

    #[test]
    fn exhaustive_small_budgets() {
        for total in 0..=64 {
            for seeds in 0..=8 {
                for ordinary in [0, 2500, 5000, 10000] {
                    for finalizers in [0, 2500, 5000, 10000] {
                        for trial in 0..=2 {
                            let policy = CapacityPolicy {
                                ordinary_basis_points: ordinary,
                                finalizer_basis_points: finalizers,
                                seed_reservation_cap: 4,
                                replacement_trials: trial,
                            };
                            let min_o = (total * ordinary).div_ceil(BASIS);
                            let min_f = (total * finalizers).div_ceil(BASIS);
                            let fits = min_o + min_f + seeds.min(4) + trial <= total;
                            let result = policy.resolve(total, total, seeds);
                            assert_eq!(result.is_ok(), fits);
                            if let Ok(plan) = result {
                                let b = plan.outbound;
                                assert_eq!(b.ordinary + b.finalizers + b.seeds + b.flexible, total);
                                assert!(b.flexible >= trial);
                                let a = assignments(b, 0);
                                let split = a.len() / 2;
                                assert_eq!(
                                    plan.validate_assignments(&a[..split], &a[split..]),
                                    Ok(())
                                );
                                for round in 0..=seeds * 2 {
                                    let window = plan.seed_window(round, false);
                                    assert_eq!(window.len(), b.seeds);
                                    assert_eq!(
                                        window.iter().collect::<BTreeSet<_>>().len(),
                                        b.seeds
                                    );
                                    assert!(window.iter().all(|n| *n < seeds));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn independently_rejects_pending_minima_and_bad_fractions() {
        assert_eq!(
            CapacityPolicy::default().resolve(32, 8, 4),
            Err(CapacityError::IncompatibleMinima)
        );
        assert_eq!(
            CapacityPolicy {
                ordinary_basis_points: 10001,
                ..CapacityPolicy::default()
            }
            .resolve(32, 32, 0),
            Err(CapacityError::InvalidFraction)
        );
    }

    #[test]
    fn exhaustive_independent_pending_limits() {
        for outbound in 0..=64 {
            for seeds in 0..=8 {
                let base = CapacityPolicy::default().resolve(outbound, 256, seeds);
                for pending in 0..=64 {
                    let result = CapacityPolicy::default().resolve(outbound, pending, seeds);
                    let fits = base
                        .as_ref()
                        .map(|p| {
                            pending
                                >= p.outbound.total - p.outbound.flexible
                                    + p.outbound.replacement_trials
                        })
                        .unwrap_or(false);
                    assert_eq!(result.is_ok(), fits);
                    if let Ok(p) = result {
                        assert_eq!(p.outbound.ordinary, p.pending.ordinary);
                        assert_eq!(p.outbound.finalizers, p.pending.finalizers);
                        assert_eq!(p.outbound.seeds, p.pending.seeds);
                        assert_eq!(p.pending.total, pending);
                    }
                }
            }
        }
    }

    #[test]
    fn extreme_arithmetic_does_not_overflow() {
        let p = CapacityPolicy {
            ordinary_basis_points: 10000,
            finalizer_basis_points: 0,
            seed_reservation_cap: 0,
            replacement_trials: 0,
        };
        assert_eq!(
            p.resolve(usize::MAX, usize::MAX, 0)
                .unwrap()
                .outbound
                .ordinary,
            usize::MAX
        );
        assert_eq!(
            CapacityPolicy {
                finalizer_basis_points: 10000,
                ..p
            }
            .resolve(usize::MAX, usize::MAX, 0),
            Err(CapacityError::IncompatibleMinima)
        );
    }

    #[test]
    fn combined_snapshot_counts_started_dials_once() {
        let plan = CapacityPolicy::default().resolve(32, 256, 4).unwrap();
        let all = assignments(plan.outbound, 0);
        // 8 ordinary + 16 finalizers + 4 seeds + 4 flexible (including trial).
        assert_eq!(plan.validate_assignments(&all[..25], &all[25..]), Ok(()));
        assert_eq!(plan.validate_assignments(&[], &all), Ok(()));
        let mut duplicate_seed = all[24];
        duplicate_seed.identity = 100;
        assert_eq!(
            plan.validate_assignments(&all[..25], &[duplicate_seed]),
            Err(CapacityError::DuplicateSeed)
        );
        let extra = Assignment {
            identity: 100,
            role: Role::Flexible,
            ordinary_eligible: true,
            finalizer_eligible: false,
            configured_seed: None,
        };
        assert_eq!(
            plan.validate_assignments(&all, &[extra]),
            Err(CapacityError::RoleCountMismatch)
        );
    }

    #[test]
    fn overlapping_eligibility_never_double_counts() {
        let plan = CapacityPolicy::default().resolve(32, 32, 4).unwrap();
        let good = assignments(plan.outbound, 0);
        let pending = Vec::new();
        assert_eq!(plan.validate_assignments(&good, &pending), Ok(()));
        let mut bad = good.clone();
        bad[0].identity = bad[1].identity;
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::DuplicateIdentity)
        );
        let bad = vec![good[0]];
        assert_eq!(
            plan.validate_assignments(&good, &bad),
            Err(CapacityError::DuplicateIdentity)
        );
        let mut bad = good.clone();
        bad[0].ordinary_eligible = false;
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::IneligibleRole)
        );
        let mut bad = good.clone();
        bad[8].finalizer_eligible = false;
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::IneligibleRole)
        );
        let mut bad = good.clone();
        bad[25].role = Role::Seed(0);
        bad[25].configured_seed = Some(0);
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::DuplicateSeed)
        );
        let mut bad = good.clone();
        bad[24].role = Role::Seed(4);
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::SeedOutOfRange)
        );
        let mut bad = good.clone();
        bad[24].configured_seed = None;
        assert_eq!(
            plan.validate_assignments(&bad, &pending),
            Err(CapacityError::IneligibleRole)
        );
        assert_eq!(plan.validate_assignments(&good[..31], &pending), Ok(()));
    }
}
