//! Experimental public peer policy. The whole table is absent by default.
use serde::{Deserialize, Serialize};
use tenderlink::transport::{
    admission_plan,
    capacity_plan::{CapacityPolicy, SharedLeasePolicy},
    TransportLimits,
};

/// Experimental joint dial, admission, peer storage and recovery controls.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PublicPeerPolicy {
    /// Minimum ordinary outbound share in basis points.
    pub ordinary_basis_points: usize,
    /// Minimum finalizer share including reconnects, in basis points.
    pub finalizer_basis_points: usize,
    /// Distinct configured peer places before shared rotation.
    pub seed_reservation_cap: usize,
    /// Accept rotating opportunities without the conditional 90-second target.
    pub seed_deadline_best_effort: bool,
    /// Explicit shared-place timing and release limits. Absent by default.
    pub shared_lease: Option<SharedLeaseConfig>,
    /// Optional assumed upper bound on combined extra delay per deadline,
    /// including observation, all native release batches (also when recall concurrency
    /// is already full), service and fresh packet dispatch.
    /// If omitted, startup reports the maximum compatible delay.
    pub seed_service_and_dispatch_ms: Option<u64>,
    /// Pending command limit, applied jointly with the outbound limit.
    pub pending: usize,
    /// Write a temporary private per-session diagnostic snapshot on this host.
    /// No peer data from the snapshot is exported to metrics, logs or RPC.
    pub local_peer_diagnostics: bool,
    /// Maximum ordinary records persisted per network.
    pub records: usize,
    /// Maximum recent sources per successful peer.
    pub recent_sources: usize,
}

/// Operator-supplied parameters for rotating shared ordinary and excess-seed loans.
/// All fields are required when this table is present. These values do not prove
/// that the transport or a remote peer supplies the declared service window.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedLeaseConfig {
    /// Nominal ownership duration. Started dials and late connection service can extend retention.
    pub lease_ms: u64,
    /// Declared service budget after the first connection; useful completion needs independent evidence.
    pub service_window_ms: u64,
    /// Minimum established retention before recall, alongside the existing transport grace.
    pub min_established_ms: u64,
    /// Minimum gap between recall starts.
    pub recall_interval_ms: u64,
    /// Maximum outstanding recalls, bounded by genuine shared capacity.
    pub max_releasing: usize,
}

impl SharedLeaseConfig {
    fn policy(&self) -> SharedLeasePolicy {
        use std::time::Duration;
        SharedLeasePolicy {
            lease: Duration::from_millis(self.lease_ms),
            service_window: Duration::from_millis(self.service_window_ms),
            min_established: Duration::from_millis(self.min_established_ms),
            recall_interval: Duration::from_millis(self.recall_interval_ms),
            max_releasing: self.max_releasing,
        }
    }
}

impl Default for PublicPeerPolicy {
    fn default() -> Self {
        let shares = CapacityPolicy::default();
        Self {
            ordinary_basis_points: shares.ordinary_basis_points,
            finalizer_basis_points: shares.finalizer_basis_points,
            seed_reservation_cap: shares.seed_reservation_cap,
            seed_deadline_best_effort: false,
            shared_lease: None,
            seed_service_and_dispatch_ms: None,
            pending: TransportLimits::default().max_pending_connects,
            local_peer_diagnostics: false,
            records: 4096,
            recent_sources: 8,
        }
    }
}

impl PublicPeerPolicy {
    pub(crate) fn shared_lease_policy(&self) -> Option<SharedLeasePolicy> {
        self.shared_lease.as_ref().map(SharedLeaseConfig::policy)
    }

    pub(crate) fn shares(&self) -> CapacityPolicy {
        CapacityPolicy {
            ordinary_basis_points: self.ordinary_basis_points,
            finalizer_basis_points: self.finalizer_basis_points,
            seed_reservation_cap: self.seed_reservation_cap,
            replacement_trials: 1,
        }
    }

    pub(crate) fn admission(&self, limits: &TransportLimits) -> admission_plan::Policy {
        // Equal protected passes, followed by sharing unused capacity.
        let global = admission_plan::Limit {
            count: limits.consumer_inbox_messages,
            bytes: limits.consumer_inbox_bytes,
        };
        let protected = admission_plan::Limit {
            count: global.count / 2,
            bytes: global.bytes / 2,
        };
        admission_plan::Policy {
            global,
            reserved: [protected; 2],
        }
    }

    pub(crate) fn record_policy(&self) -> peer_networking::records::Config {
        peer_networking::records::Config {
            max_records: self.records,
            max_sources: self.recent_sources,
            ..Default::default()
        }
    }
}

/// Conservative local scheduling allowance. Native terminal release and actual
/// dispatch remain an external AGGREGATE budget across all listed batches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeedTiming {
    initial_ms: u128,
    recurring_ms: u128,
    loan_hold_ms: u128,
    recall_pacing_ms: u128,
    release_batches: usize,
}
fn seed_timing(
    schedule: tenderlink::transport::capacity_plan::SeedSchedule,
    seed_count: usize,
    lease: Option<SharedLeasePolicy>,
) -> SeedTiming {
    let Some(lease) = lease else {
        return SeedTiming {
            initial_ms: schedule.initial_ms,
            recurring_ms: schedule.recurring_ms,
            loan_hold_ms: 0,
            recall_pacing_ms: 0,
            release_batches: 0,
        };
    };
    // Called only after policy validation (max_releasing is positive). Inherit
    // the existing started-dial/first-connect grace allowance from seed_schedule,
    // rather than claiming that its nominal 60+20 seconds measures STP release.
    let wave = TransportLimits::default().connect_timeout.as_millis();
    let first = schedule
        .initial_ms
        .saturating_sub((schedule.waves - 1) as u128 * wave);
    let loan_hold_ms = first
        .max(lease.lease.as_millis())
        .max(wave.saturating_add(lease.service_window.max(lease.min_established).as_millis()));
    // Include a residual preceding recall interval, then each later start.
    let recall_pacing_ms = (seed_count as u128).saturating_mul(lease.recall_interval.as_millis());
    SeedTiming {
        initial_ms: schedule
            .initial_ms
            .max(loan_hold_ms)
            .saturating_add(recall_pacing_ms),
        recurring_ms: schedule
            .recurring_ms
            .max(loan_hold_ms)
            .saturating_add(recall_pacing_ms),
        loan_hold_ms,
        recall_pacing_ms,
        // Already-full release capacity may need one batch before new recalls.
        // This is a count of conditional release batches, NOT their time bound.
        release_batches: 1usize.saturating_add(seed_count.div_ceil(lease.max_releasing)),
    }
}

impl super::Config {
    pub(crate) fn peer_record_path(
        &self,
        network: &zebra_chain::parameters::Network,
    ) -> std::path::PathBuf {
        self.cache_dir
            .join("public-peers")
            .join(network.directory_name())
            .join("peers-v1")
    }

    /// Check local storage before launching the synchronous networking worker.
    /// The worker reopens the file with the actual configured seed identities.
    pub fn check_public_peer_storage(
        &self,
        network: &zebra_chain::parameters::Network,
    ) -> std::io::Result<()> {
        let Some(policy) = &self.network_public_peer_policy else {
            return Ok(());
        };
        if self.ephemeral {
            return Ok(());
        }
        let path = self.peer_record_path(network);
        std::fs::create_dir_all(path.parent().expect("record directory"))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        match peer_networking::record_file::load(&path, policy.record_policy(), &[], now) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(std::io::Error::new(
                e.kind(),
                format!("{}: {e}", path.display()),
            )),
        }
    }

    /// Reject incompatible experimental minima before the network starts.
    pub fn validate_public_peer_policy(&self) -> Result<(), String> {
        let Some(policy) = &self.network_public_peer_policy else {
            return Ok(());
        };
        if self.network_seed_recovery_min_ordinary.is_some() {
            return Err("select either joint public peer policy or one-place seed recovery".into());
        }
        if policy.ordinary_basis_points == 0
            || policy.finalizer_basis_points == 0
            || policy.seed_reservation_cap == 0
            || policy.records > 4096
        {
            return Err(
                "public peer policy requires positive shares and at most 4096 records".into(),
            );
        }
        policy.record_policy().validate()?;
        let mut seeds = std::collections::HashMap::new();
        let mut identities = std::collections::HashSet::new();
        for entry in &self.network_initial_peers {
            use peer_networking::InitialPeer::*;
            let address = match peer_networking::initial_peer(entry) {
                Dial(a) | Updated(a) => a,
                Skipped(reason) => return Err(format!("invalid configured seed: {reason}")),
            };
            if address.key.len() != 32 {
                return Err("configured STP peer requires a full key".into());
            }
            if !policy.seed_deadline_best_effort
                && tenderlink::transport::address_group(address.ip).is_none()
            {
                return Err("conditional seed recall requires a public address group for every seed. Use public seeds or explicitly set seed_deadline_best_effort = true".into());
            }
            let key = address.connection_key();
            if let Some(old) = seeds.insert(key, address.key.clone()) {
                if old != address.key {
                    return Err("ambiguous configured transport key".into());
                }
            } else if !identities.insert(address.key) {
                return Err(
                    "joint reservations require one endpoint per configured identity".into(),
                );
            }
        }
        if seeds.len() > policy.record_policy().max_seeds {
            return Err("too many configured seed identities for peer records".into());
        }
        let outbound = self.network_max_stp_outbound_connections;
        let plan = policy
            .shares()
            .resolve(outbound, policy.pending, seeds.len())
            .map_err(|e| format!("invalid public peer capacity: {e:?}"))?;
        if let Some(lease) = policy.shared_lease_policy() {
            lease
                .validate(plan)
                .map_err(|error| format!("invalid shared lease policy: {error:?}"))?;
        } else if policy.seed_deadline_best_effort
            && seeds.len() > plan.outbound.seeds.min(plan.pending.seeds)
        {
            return Err("best-effort excess seeds require explicit shared_lease parameters for recurring shared opportunities; increase protected seed capacity or reduce the seed count to omit this table".into());
        }
        if plan.outbound.finalizers > outbound.div_ceil(2) {
            return Err("finalizer minimum exceeds transport protection".into());
        }
        if policy.seed_service_and_dispatch_ms == Some(0) {
            return Err("seed_service_and_dispatch_ms must include positive service and fresh dispatch time".into());
        }
        if let Some(schedule) = plan.seed_schedule(std::time::Duration::from_secs(
            self.network_seed_recall_grace_secs,
        )) {
            const DEADLINE_MS: u128 = 90_000;
            let timing = seed_timing(schedule, seeds.len(), policy.shared_lease_policy());
            let remaining = DEADLINE_MS.saturating_sub(timing.initial_ms.max(timing.recurring_ms));
            let assumed = policy
                .seed_service_and_dispatch_ms
                .map(u128::from)
                .unwrap_or(remaining);
            if policy.seed_deadline_best_effort {
                tracing::warn!(
                    seeds = seeds.len(),
                    protected = schedule.protected,
                    "Best-effort seed rotation selected. No 90-second fresh packet target"
                );
            } else if remaining == 0 || assumed > remaining {
                return Err(format!(
                    "90-second fresh packet target infeasible for {} configured seeds with {} protected places (initial {} ms, recurring {} ms, {} ms left for service and dispatch). Increase seed_reservation_cap and capacity, reduce seed count or explicitly set seed_deadline_best_effort = true",
                    seeds.len(),
                    schedule.protected,
                    timing.initial_ms,
                    timing.recurring_ms,
                    remaining
                ));
            } else {
                tracing::info!(seeds = seeds.len(), protected = schedule.protected,
                    waves = schedule.waves, initial_ms = %timing.initial_ms,
                    recurring_ms = %timing.recurring_ms, loan_hold_ms = %timing.loan_hold_ms,
                    recall_pacing_ms = %timing.recall_pacing_ms,
                    shared_release_batches = timing.release_batches, external_aggregate_ms = %assumed,
                    "Conditional seed target requires continued eligibility and an aggregate external bound covering all native release batches, observation, service and fresh packet dispatch. Nominal loan/first-connect allowance is not a measured STP guarantee");
            }
        }
        Ok(())
    }
}

#[test]
fn incompatible_joint_capacity_is_rejected_before_dialing() {
    let mut c = super::Config::default();
    assert!(c.network_public_peer_policy.is_none());
    c.network_public_peer_policy = Some(PublicPeerPolicy::default());
    assert!(c.validate_public_peer_policy().is_ok());
    c.network_public_peer_policy.as_mut().unwrap().pending = 8;
    assert!(c.validate_public_peer_policy().is_err());
    c.network_public_peer_policy = Some(PublicPeerPolicy::default());
    c.network_seed_recovery_min_ordinary = std::num::NonZeroUsize::new(1);
    assert!(c.validate_public_peer_policy().is_err());
}

#[test]
fn invalid_public_checkpoint_is_reported_before_startup_and_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = super::Config::default();
    config.ephemeral = false;
    config.cache_dir = dir.path().to_owned();
    config.network_public_peer_policy = Some(PublicPeerPolicy::default());
    let network = zebra_chain::parameters::Network::Mainnet;
    config.check_public_peer_storage(&network).unwrap();
    let path = config.peer_record_path(&network);
    std::fs::write(&path, b"incomplete").unwrap();
    assert!(config.check_public_peer_storage(&network).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"incomplete");
    config.ephemeral = true;
    config.check_public_peer_storage(&network).unwrap();
}

#[cfg(test)]
fn public_config(count: u8) -> super::Config {
    use tenderlink::stp::{new_keypair_from_connect_magic1_with_seed, STPAddress};
    let mut config = super::Config::default();
    config.network_public_peer_policy = Some(PublicPeerPolicy::default());
    config.network_max_stp_outbound_connections = 32;
    config.network_initial_peers = (1..=count)
        .map(|i| {
            let key =
                new_keypair_from_connect_magic1_with_seed(peer_networking::CRYPTO_MAGIC, [i; 32])
                    .unwrap();
            let ip = std::net::Ipv4Addr::new(45, i, 1, 1).to_ipv6_mapped();
            format!("{:?}", STPAddress::from(ip, 14000, &key))
        })
        .collect();
    config
}

#[test]
fn four_places_do_not_silently_downgrade_five_seeds() {
    let mut config = public_config(4);
    config.validate_public_peer_policy().unwrap();
    config
        .network_initial_peers
        .push(config.network_initial_peers[0].clone());
    config.validate_public_peer_policy().unwrap();
    config = public_config(5);
    let err = config.validate_public_peer_policy().unwrap_err();
    assert!(
        err.contains("5 configured seeds")
            && err.contains("120000")
            && err.contains("seed_deadline_best_effort")
    );
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_reservation_cap = 5;
    config.validate_public_peer_policy().unwrap();
    config = public_config(5);
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_deadline_best_effort = true;
    assert!(config
        .validate_public_peer_policy()
        .unwrap_err()
        .contains("shared_lease"));
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .shared_lease = Some(lease_fixture());
    config.validate_public_peer_policy().unwrap();
    config.network_public_peer_policy.as_mut().unwrap().pending = 28;
    assert!(config.validate_public_peer_policy().is_err());
}

#[test]
fn eight_reserved_seeds_preserve_both_percentage_floors_and_trial() {
    let mut config = public_config(8);
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_reservation_cap = 8;
    for total in 32..36 {
        config.network_max_stp_outbound_connections = total;
        assert!(config.validate_public_peer_policy().is_err());
    }
    config.network_max_stp_outbound_connections = 36;
    config.validate_public_peer_policy().unwrap();
    config.network_public_peer_policy.as_mut().unwrap().pending = 35;
    assert!(config.validate_public_peer_policy().is_err());
}

#[test]
fn started_loan_and_dispatch_consume_the_first_deadline() {
    let mut config = public_config(4);
    for (grace, delay, fits) in [
        (10, 10000, true),
        (10, 10001, false),
        (85, 5000, true),
        (85, 5001, false),
        (90, 1, false),
        (u64::MAX, u64::MAX, false),
    ] {
        config.network_seed_recall_grace_secs = grace;
        config
            .network_public_peer_policy
            .as_mut()
            .unwrap()
            .seed_service_and_dispatch_ms = Some(delay);
        assert_eq!(config.validate_public_peer_policy().is_ok(), fits);
    }
}

#[test]
fn malformed_or_exempt_seed_cannot_be_counted_as_protected() {
    let mut config = public_config(1);
    config.network_initial_peers[0] =
        config.network_initial_peers[0].replace("45.1.1.1", "127.0.0.1");
    assert!(config.validate_public_peer_policy().is_err());
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_deadline_best_effort = true;
    config.validate_public_peer_policy().unwrap();
    config.network_initial_peers.push("invalid".into());
    assert!(config.validate_public_peer_policy().is_err());
}

#[cfg(test)]
fn lease_fixture() -> SharedLeaseConfig {
    // Finite test inputs. Production has no shared lease timing defaults.
    SharedLeaseConfig {
        lease_ms: 30_000,
        service_window_ms: 3_000,
        min_established_ms: 20_000,
        recall_interval_ms: 1_000,
        max_releasing: 1,
    }
}

#[test]
fn shared_lease_requires_complete_explicit_parameters_and_real_shared_room() {
    let policy: PublicPeerPolicy = toml::from_str("").unwrap();
    assert!(policy.shared_lease.is_none());
    assert!(toml::from_str::<PublicPeerPolicy>("[shared_lease]\nlease_ms=30000\n").is_err());
    let mut config = public_config(7);
    let policy = config.network_public_peer_policy.as_mut().unwrap();
    policy.seed_deadline_best_effort = true;
    policy.shared_lease = Some(lease_fixture());
    config.validate_public_peer_policy().unwrap();
    for field in 0..5 {
        let mut invalid = config.clone();
        let lease = invalid
            .network_public_peer_policy
            .as_mut()
            .unwrap()
            .shared_lease
            .as_mut()
            .unwrap();
        match field {
            0 => lease.lease_ms = 0,
            1 => lease.service_window_ms = lease.lease_ms,
            2 => lease.min_established_ms = lease.lease_ms + 1,
            3 => lease.recall_interval_ms = 0,
            _ => lease.max_releasing = 4,
        }
        assert!(invalid
            .validate_public_peer_policy()
            .unwrap_err()
            .contains("shared lease"));
    }
    config.network_max_stp_outbound_connections = 25;
    config.network_public_peer_policy.as_mut().unwrap().pending = 25;
    assert!(config.validate_public_peer_policy().is_err());
}

#[test]
fn strict_seed_deadline_includes_shared_recall_pacing_loan_hold_and_release_batches() {
    let mut config = public_config(4);
    let policy = config.network_public_peer_policy.as_mut().unwrap();
    policy.shared_lease = Some(lease_fixture());
    policy.seed_service_and_dispatch_ms = Some(6_000);
    config.validate_public_peer_policy().unwrap();
    let policy = config.network_public_peer_policy.as_ref().unwrap();
    let plan = policy.shares().resolve(32, policy.pending, 4).unwrap();
    let schedule = plan
        .seed_schedule(std::time::Duration::from_secs(
            config.network_seed_recall_grace_secs,
        ))
        .unwrap();
    let timing = seed_timing(schedule, 4, policy.shared_lease_policy());
    assert_eq!(
        (
            timing.initial_ms,
            timing.recurring_ms,
            timing.loan_hold_ms,
            timing.recall_pacing_ms,
            timing.release_batches
        ),
        (84_000, 84_000, 80_000, 4_000, 5)
    );
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_service_and_dispatch_ms = Some(6_001);
    assert!(config.validate_public_peer_policy().is_err());
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_service_and_dispatch_ms = None;
    config.validate_public_peer_policy().unwrap(); // reports six-second aggregate maximum, no measured promise
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .shared_lease
        .as_mut()
        .unwrap()
        .recall_interval_ms = 120_000;
    let error = config.validate_public_peer_policy().unwrap_err();
    assert!(error.contains("560000"));
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_deadline_best_effort = true;
    config.validate_public_peer_policy().unwrap();
    config
        .network_public_peer_policy
        .as_mut()
        .unwrap()
        .seed_deadline_best_effort = false;
    for field in 0..3 {
        let mut bad = config.clone();
        let lease = bad
            .network_public_peer_policy
            .as_mut()
            .unwrap()
            .shared_lease
            .as_mut()
            .unwrap();
        lease.recall_interval_ms = 1_000;
        lease.lease_ms = 120_000;
        match field {
            0 => {}
            1 => lease.service_window_ms = 100_000,
            _ => lease.min_established_ms = 100_000,
        }
        assert!(bad.validate_public_peer_policy().is_err());
    }
    let mut concurrent = lease_fixture().policy();
    concurrent.max_releasing = 3;
    concurrent.validate(plan).unwrap();
    let batched = seed_timing(schedule, 4, Some(concurrent));
    assert_eq!(batched.release_batches, 3);
    assert_eq!((batched.initial_ms, batched.recurring_ms), (84_000, 84_000));
}
