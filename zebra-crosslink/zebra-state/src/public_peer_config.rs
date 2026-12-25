//! Experimental public peer policy. The whole table is absent by default.
use serde::{Deserialize, Serialize};
use tenderlink::transport::{admission_plan, capacity_plan::CapacityPolicy, TransportLimits};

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
    /// Pending command limit, applied jointly with the outbound limit.
    pub pending: usize,
    /// Maximum ordinary records persisted per network.
    pub records: usize,
    /// Maximum recent sources per successful peer.
    pub recent_sources: usize,
}

impl Default for PublicPeerPolicy {
    fn default() -> Self {
        let shares = CapacityPolicy::default();
        Self {
            ordinary_basis_points: shares.ordinary_basis_points,
            finalizer_basis_points: shares.finalizer_basis_points,
            seed_reservation_cap: shares.seed_reservation_cap,
            pending: TransportLimits::default().max_pending_connects,
            records: 4096,
            recent_sources: 8,
        }
    }
}

impl PublicPeerPolicy {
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
                Skipped(_) => continue,
            };
            if address.key.len() != 32 {
                return Err("configured STP peer requires a full key".into());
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
        if plan.outbound.finalizers > outbound.div_ceil(2) {
            return Err("finalizer minimum exceeds transport protection".into());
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
