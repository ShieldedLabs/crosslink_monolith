//! Default public-peer protections and explicitly scoped evidence. The STP contract authenticates a transport
//! key, never the operator or its independence from other operators.
use super::{
    recovery::{Recovery, Session},
    Peer,
};
use peer_networking::{
    isolation, record_file::CheckpointWriter, replacement::Action, PeerManager, CRYPTO_MAGIC,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tenderlink::{
    stp::{ConnectionKey, STPAddress},
    transport::{address_group, SharedTransport},
};

fn unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

mod local_report;

pub(super) struct Controller {
    report: Option<local_report::Writer>,
    monitor: Recovery,
    previous: HashMap<[u8; 64], STPAddress>,
    chosen: HashSet<[u8; 64]>,
    offers: HashMap<STPAddress, Instant>,
    writer: Option<CheckpointWriter>,
    checkpoint: Instant,
    last_time: u64,
    recovering: bool,
    last_report: Instant,
    last_progress: bool,
    promotions: u64,
    interval: Duration,
}

fn current_requested_timeouts(peer: &Peer, handshake: [u8; 64]) -> u64 {
    if peer.requested_timeout_session == Some(handshake) {
        peer.requested_timeouts
    } else {
        0
    }
}

/// Derived dial hints must not prevent networking startup. Preserve an invalid
/// or unavailable checkpoint in place and retain no disk destination on fallback.
fn initialize_records(
    manager: &mut PeerManager,
    path: Option<std::path::PathBuf>,
    policy: peer_networking::records::Config,
    wall: u64,
) -> Result<Option<CheckpointWriter>, String> {
    let Some(path) = path else {
        manager.enable_memory_records(policy, wall)?;
        return Ok(None);
    };
    let durable = (|| -> std::io::Result<CheckpointWriter> {
        let parent = path
            .parent()
            .ok_or_else(|| std::io::Error::other("record directory missing"))?;
        std::fs::create_dir_all(parent)?;
        // The worker is lazy: spawning it alone does not establish that its
        // destination is writable. Probe using a separate temporary file.
        let probe = tempfile::NamedTempFile::new_in(parent)?;
        probe.as_file().sync_all()?;
        manager.enable_records(path.clone(), policy.clone(), wall)?;
        CheckpointWriter::new(path)
    })();
    match durable {
        Ok(writer) => Ok(Some(writer)),
        Err(error) => {
            tracing::warn!(%error, "Derived peer cache unavailable; preserving checkpoint and rebuilding peer hints in memory");
            // Also clears any records successfully loaded before a worker
            // creation error, and discards the path used by shutdown flush.
            manager.enable_memory_records(policy, wall)?;
            Ok(None)
        }
    }
}

impl Controller {
    pub(super) fn start(
        manager: &mut PeerManager,
        config: &crate::config::Config,
        network: &zebra_chain::parameters::Network,
        seed_count: usize,
    ) -> Result<Option<Self>, String> {
        let Some(policy) = &config.network_public_peer_policy else {
            return Ok(None);
        };
        let now = Instant::now();
        let wall = unix();
        let writer = initialize_records(
            manager,
            (!config.ephemeral).then(|| config.peer_record_path(network)),
            policy.record_policy(),
            wall,
        )?;
        let plan = policy
            .shares()
            .resolve(
                config.network_max_stp_outbound_connections,
                policy.pending,
                seed_count,
            )
            .map_err(|e| format!("{e:?}"))?;
        manager.set_record_ordinary_target(plan.outbound.ordinary)?;
        let report = local_report::Writer::start(policy.local_peer_diagnostics)
            .map_err(|e| e.to_string())?;
        Ok(Some(Self {
            report,
            monitor: Recovery::new(now, Default::default())?,
            previous: HashMap::new(),
            chosen: HashSet::new(),
            offers: HashMap::new(),
            writer,
            checkpoint: now,
            last_time: wall,
            recovering: false,
            last_report: now,
            last_progress: false,
            promotions: 0,
            interval: Duration::from_secs(6),
        }))
    }

    pub(super) fn interval(&self) -> Duration {
        self.interval
    }
    pub(super) fn selected(&mut self, transport: &SharedTransport, addresses: &[STPAddress]) {
        let now = Instant::now();
        self.offers
            .retain(|_, at| now.saturating_duration_since(*at) < Duration::from_secs(30));
        for address in addresses {
            if address.magic1 != CRYPTO_MAGIC
                || address.key.len() != 32
                || address_group(address.ip).is_none()
            {
                continue;
            }
            if self.offers.len() < 64 {
                self.offers.entry(address.clone()).or_insert(now);
            }
            if self.monitor.can_begin_trial(now) {
                transport.try_diversity_trial(address);
            }
        }
    }

    /// A requested block only supplies evidence if verification and commit
    /// succeeded on the original handshake. See block_observation::Request.
    pub(super) fn observe(
        &mut self,
        manager: &mut PeerManager,
        transport: &SharedTransport,
        peers: &HashMap<ConnectionKey, Peer>,
        progress: bool,
    ) -> Duration {
        let snapshots = transport.recovery_sessions();
        self.observe_snapshot(
            manager,
            transport,
            peers,
            progress,
            snapshots,
            Instant::now(),
            unix(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn observe_snapshot(
        &mut self,
        manager: &mut PeerManager,
        transport: &SharedTransport,
        peers: &HashMap<ConnectionKey, Peer>,
        progress: bool,
        snapshots: Vec<tenderlink::transport::RecoverySession>,
        now: Instant,
        wall: u64,
    ) -> Duration {
        self.offers
            .retain(|_, at| now.saturating_duration_since(*at) < Duration::from_secs(30));
        let mut old = std::mem::take(&mut self.previous);
        let mut live = Vec::new();
        let mut trial = None;
        let mut contributions = Vec::new();
        let mut ordinary = Vec::new();
        for info in snapshots {
            let address = info.address;
            let Ok(identity) = <[u8; 32]>::try_from(address.key.as_slice()) else {
                continue;
            };
            if address.magic1 != CRYPTO_MAGIC {
                continue;
            }
            let Some(group) = address_group(address.ip) else {
                continue;
            };
            let handshake = info.handshake;
            if manager.record_penalized(&address, wall) {
                transport.close_observed_ordinary(&address, handshake);
                continue;
            }
            if old.remove(&handshake).is_none() {
                manager.authenticated_session_success(&address, None, wall);
                if let Some(at) = self.offers.remove(&address) {
                    if info.outbound
                        && info.accepted_dial.is_some_and(|admitted| at <= admitted && admitted <= info.connected)
                        && info.connected >= at
                        && info.connected.duration_since(at) < Duration::from_secs(30)
                    {
                        self.chosen.insert(handshake);
                    }
                }
            }
            if info.ordinary && info.outbound && !info.trial {
                ordinary.push(identity);
            }
            if info.trial {
                trial = Some(handshake);
            }
            if let Some((hash, at)) = peers
                .get(&address.connection_key())
                .and_then(|p| p.recovery_commit)
            {
                if hash == handshake {
                    contributions.push((handshake, at));
                }
            }
            let source = manager.record_source(&address).filter(|s| *s != identity);
            live.push(Session {
                session: handshake,
                identity,
                authenticated: true,
                outbound: info.outbound,
                public_group: Some(group as u64),
                original_source: source,
                independently_selected: self.chosen.contains(&handshake) && source.is_some(),
                replaceable_ordinary: info.replaceable,
                requested_timeouts: peers
                    .get(&address.connection_key())
                    .map_or(0, |p| current_requested_timeouts(p, handshake)),
                admitted: info.connected,
            });
            self.previous.insert(handshake, address);
        }
        for (session, address) in old {
            self.chosen.remove(&session);
            manager.interrupt_record_good_behavior(&address);
        }
        manager.set_ordinary_outbound(ordinary);
        self.monitor.sync_sessions(now, live);
        for (hash, at) in contributions {
            self.monitor.committed(now, hash, at);
        }
        self.last_progress |= progress;
        let diagnostics = self.monitor.tick(now, self.last_progress);
        let mode = diagnostics.isolation.mode;
        self.interval = Duration::from_millis(diagnostics.isolation.discovery_interval_ms);
        let recovering = mode != isolation::Mode::Healthy;
        if self.last_time != wall || self.recovering != recovering {
            self.recovering = recovering;
            manager.update_record_time(wall, recovering);
            self.last_time = wall;
        }
        let open = self.monitor.current_trial();
        if let Some(session) = open {
            match self.monitor.poll_trial(now, session) {
                Action::Wait => {}
                Action::Promote { trial, retire } => {
                    if transport.finish_diversity_trial(trial, Some(retire)) {
                        self.promotions = self.promotions.saturating_add(1);
                    }
                }
                Action::ReleaseTrial(t) => {
                    transport.finish_diversity_trial(t, None);
                }
            }
        }
        if let Some(session) = trial.filter(|id| Some(*id) != open) {
            if self.monitor.current_trial().is_none() && !self.monitor.begin_trial(now, session) {
                transport.finish_diversity_trial(session, None);
            }
        }
        if now.duration_since(self.last_report) >= super::SYNC_PROFILE_INTERVAL {
            tracing::info!(name:"network.public_peer_policy", isolation=?diagnostics.isolation,
                groups=diagnostics.groups, sources=diagnostics.sources, verified_trials=diagnostics.replacements,
                promotions=self.promotions, released=diagnostics.released_trials,
                resets=diagnostics.provenance_capacity_reset, capacity=?transport.connectivity());
            if let Some(report) = &self.report {
                report.submit(self.monitor.local_report(now, wall));
            }
            self.last_report = now;
            self.last_progress = false;
        }
        if now.duration_since(self.checkpoint) >= Duration::from_secs(30) {
            // Discovery passes over a peer it last had a session with too long ago, so a record has
            // to say when the session was last up, not when it began.
            for address in self.previous.values() {
                manager.authenticated_session_still_up(address, wall);
            }
            if let Some(writer) = &self.writer {
                if let Err(error) = writer.schedule(manager, wall) {
                    tracing::warn!(%error,"Peer checkpoint delayed");
                }
            }
            self.checkpoint = now;
        }
        self.interval
    }

    /// Count continuity conservatively only while fresh useful commits
    /// keep arriving. An idle connection cannot earn passive decay.
    pub(super) fn verified_progress(
        &self,
        manager: &mut PeerManager,
        session: [u8; 64],
        requested: Instant,
        previous: Option<Instant>,
    ) {
        let Some(address) = self.previous.get(&session) else {
            return;
        };
        let window = Duration::from_millis(isolation::Config::default().window_ms);
        let now = Instant::now();
        if !super::block_observation::fresh(previous, now, window) {
            manager.interrupt_record_good_behavior(address);
        }
        if super::block_observation::fresh(Some(requested), now, window) {
            manager.authenticated_record_good_behavior(address, unix());
        }
    }

    pub(super) fn penalize_impossible_chunk(
        &self,
        manager: &mut PeerManager,
        address: &STPAddress,
        handshake: [u8; 64],
    ) {
        if self.previous.get(&handshake) == Some(address) {
            manager.verified_authenticated_misconduct(address, unix());
        }
    }

    pub(super) fn shutdown(self, manager: &mut PeerManager) {
        drop(self.writer);
        if let Err(error) = manager.flush_records(unix()) {
            tracing::warn!(%error,"Final peer checkpoint failed");
        }
    }
}

#[cfg(test)]
mod tests;
