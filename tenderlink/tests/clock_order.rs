//! Runtime tick ordering through real recovery, host polling and durable storage.
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use std::{
    future::pending,
    net::{Ipv6Addr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tenderlink::{
    BlockValue, CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, ClosureToProposeNewBlock,
    ClosureToPushDecidedBlock, ClosureToReadDecidedTip, ClosureToUpdatePeers,
    ClosureToValidateProposedBlock, HostTip, SortedRosterMember,
    engine::{
        self, AtomicBlockStore, Config, Emission, Engine, Frame, Header, Member, Message, Proposal,
        ProposalContent, Sink, Step, Target, Timeouts, Vote,
        durable::{DurableStore, Limits},
        runtime::{self, AccessEngine, HostCallbacks, RuntimeConfig, Snapshot},
    },
    stp::new_keypair_from_connect_magic1,
    transport::SharedTransport,
};
use zcash_primitives::bft::{BftBlock, BftHeight64, FatPointerToBftBlock, PubKeyID};

const PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct Disk {
    size: usize,
    image: Arc<Mutex<Option<Vec<u8>>>>,
}
impl Disk {
    fn new(config: &RuntimeConfig) -> Self {
        Self {
            size: engine::durable::image_size(limits(config)).unwrap(),
            image: Arc::new(Mutex::new(None)),
        }
    }
}
impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        self.size
    }
    fn load(&mut self, bytes: &mut [u8]) -> engine::Result<bool> {
        assert_eq!(bytes.len(), self.size);
        if let Some(image) = &*self.image.lock().unwrap() {
            bytes.copy_from_slice(image);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn replace(&mut self, bytes: &[u8]) -> engine::Result<()> {
        assert_eq!(bytes.len(), self.size);
        *self.image.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}
fn limits(config: &RuntimeConfig) -> Limits {
    Limits {
        max_members: config.max_members,
        max_body: config.max_body,
    }
}
fn key(i: u8) -> SigningKey {
    SigningKey::from([i + 20; 32])
}
fn config() -> RuntimeConfig {
    let identity =
        new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let socket = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    let transport =
        SharedTransport::new(vec![identity], port, None, (1_000_000, 512 * 1024, 8 << 20));
    // Local member 0 has quorum, but member 1 proposes at height 1 / round 0.
    let roster = [(3, 3), (1, 4)]
        .into_iter()
        .enumerate()
        .map(|(i, (stake, cumulative_stake))| SortedRosterMember {
            hot_key: tenderlink::engine::PublicKey::Ed25519(VerificationKeyBytes::from(&key(i as u8)).into()),
            key_version: 0,
            pub_key: PubKeyID(tenderlink::engine::single_key_identity(&tenderlink::engine::PublicKey::Ed25519(VerificationKeyBytes::from(&key(i as u8)).into()))),
            stake,
            cumulative_stake,
        })
        .collect();
    let mut config = RuntimeConfig::new(BftHeight64(1), roster, [11; 32], 2, transport, vec![]);
    config.max_body = 4096;
    config.rho = 10_000;
    config.timeouts = Timeouts {
        propose: 10_000,
        prevote: 200,
        precommit: 200,
        inc_propose: 90,
        inc_prevote: 30,
        inc_precommit: 60,
    };
    config.poll_interval = Duration::from_millis(10);
    config
}
fn core_config(config: &RuntimeConfig) -> Config {
    Config::crosslink(
        config.vote_namespace,
        config
            .initial_roster
            .iter()
            .map(|m| Member { identity: m.pub_key.0, hot_key: m.hot_key.clone(), key_version: m.key_version, weight: m.stake })
            .collect(),
        config.max_body,
        config.rho,
        config.timeouts,
    )
    .unwrap()
}
fn host(config: &RuntimeConfig) -> HostCallbacks {
    let tip = HostTip {
        height: zcash_primitives::bft::BftHeight64(0),
        certificate: zcash_primitives::bft::FatPointerToTFC::null(),
        next_roster: config.initial_roster.clone(),
        next_vote_namespace: zcash_primitives::bft::VoteNamespace(config.vote_namespace),
    };
    HostCallbacks {
        propose: ClosureToProposeNewBlock(Arc::new(|| Box::pin(pending()))),
        validate: ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(pending()))),
        push_decided: ClosureToPushDecidedBlock(Arc::new(|_, _| Box::pin(pending()))),
        read_tip: ClosureToReadDecidedTip(Arc::new(move |_| Some(tip.clone()))),
        update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
        votes_for: Default::default(),
        access: AccessEngine::default(),
    }
}
struct Quiet;
impl Sink for Quiet {
    fn send(&mut self, _: Target, _: Frame<'_>) {}
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: engine::Group<'_>) {}
}
fn seed_unanswered_proposal(config: &RuntimeConfig, disk: Disk) {
    let c = core_config(config);
    assert_eq!(c.proposer(BftHeight64(1), 0), 1);
    assert!(c.quorum(c.members()[0].weight));
    let storage = DurableStore::open(disk, limits(config)).unwrap();
    let mut engine = Engine::boot(storage, key(0), c.clone()).unwrap();
    engine.set_emission(Emission::Guided);
    engine.init(&c, BftHeight64(1), 0, &mut Quiet).unwrap();
    let body = BlockValue(
        BftBlock {
            version: 0,
            height: zcash_primitives::bft::BftHeight(1),
            previous_block_fat_ptr: FatPointerToBftBlock::null(),
            fat_pointer_history_root: [0; 32],
            fat_pointer_history_path: vec![],
            headers: vec![],
            slashforks: vec![],
            do_not_include_until_bc_height: zcash_primitives::bft::BlockHeight64(0),
        }
        .zcash_serialize_to_vec()
        .unwrap(),
    );
    let header = Header::sign(
        &c,
        &key(1),
        ProposalContent {
            height: BftHeight64(1),
            round: 0,
            valid_round: None,
            id: c.body_id(&body.0),
            signer: 1,
        },
    );
    engine
        .receive(
            Frame {
                message: Message::Ordinary,
                outer: None,
                proposal: Some(Proposal {
                    header: &header,
                    body: &body.0,
                }),
                groups: &[],
            },
            None,
            &mut Quiet,
        )
        .unwrap();
    assert_eq!(engine.view().unwrap().step, Step::Propose);
    assert!(engine.prevotes().iter().all(Option::is_none));
    assert!(engine.precommits().iter().all(Option::is_none));
}

#[derive(Debug)]
struct Observed {
    height: BftHeight64,
    round: u64,
    step: Step,
    own_precommit: Option<Vote>,
}
impl From<&Snapshot<'_>> for Observed {
    fn from(snapshot: &Snapshot<'_>) -> Self {
        Self {
            height: snapshot.height,
            round: snapshot.round,
            step: snapshot.step,
            own_precommit: snapshot.precommits[0].clone(),
        }
    }
}
fn executor() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}
async fn first_snapshot_after_pause(
    config: RuntimeConfig,
    disk: Disk,
    mut callbacks: HostCallbacks,
    gate: Arc<AtomicBool>,
) -> Observed {
    let (send, receive) = tokio::sync::oneshot::channel();
    let send = Mutex::new(Some(send));
    callbacks.access = AccessEngine(Arc::new(move |snapshot, _| {
        if !gate.load(Ordering::SeqCst) {
            assert_eq!(
                (snapshot.height.0, snapshot.round, snapshot.step),
                (1, 0, Step::Propose)
            );
            // Deliberately stall this test driver AFTER its first tick snapshot.
            // Production AccessEngine callbacks must not block. The pause models a
            // scheduling gap; the validation below cannot finish before it ends.
            std::thread::sleep(PAUSE);
            gate.store(true, Ordering::SeqCst);
        } else if let Some(send) = send.lock().unwrap().take() {
            let _ = send.send(Observed::from(snapshot));
        }
    }));
    let task = tokio::spawn(runtime::run(key(0), disk, config, callbacks));
    let observed = tokio::time::timeout(Duration::from_secs(5), receive).await;
    // Stop and join our driver even on timeout or a failed assertion in access.
    // Only the FIRST post-pause snapshot matters; a later timeout is legitimate.
    task.abort();
    let stopped = task.await;
    assert!(
        matches!(&stopped, Err(error) if error.is_cancelled()),
        "runtime stopped unexpectedly: {stopped:?}"
    );
    observed
        .expect("runtime did not publish the post-pause snapshot")
        .expect("runtime dropped the observation channel")
}

// Before #521 a recovered body was Indeterminate and its first validity answer
// could arrive after a scheduling gap; this file then checked that the gap was
// not charged to the precommit timer that answer armed. Validity now has two
// answers and an unanswered check does not survive a restart: the recovered
// body reads as "no" and the node votes nil at once, before any gap, without
// waiting on the host.
#[test]
fn recovered_unanswered_body_is_no_without_waiting_for_validation() {
    executor().block_on(async {
        let config = config();
        let disk = Disk::new(&config);
        seed_unanswered_proposal(&config, disk.clone());
        let mut callbacks = host(&config);
        // The host never answers; the nil votes must not depend on it.
        callbacks.validate = ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(pending())));
        let (send, receive) = tokio::sync::oneshot::channel();
        let send = Mutex::new(Some(send));
        callbacks.access = AccessEngine(Arc::new(move |snapshot, _| {
            if let Some(send) = send.lock().unwrap().take() {
                let _ = send.send(Observed::from(snapshot));
            }
        }));
        let task = tokio::spawn(runtime::run(key(0), disk, config, callbacks));
        let observed = tokio::time::timeout(Duration::from_secs(5), receive).await;
        task.abort();
        let _ = task.await;
        let observed = observed.expect("first snapshot").expect("channel");
        assert_eq!(
            (observed.height.0, observed.round, observed.step),
            (1, 0, Step::Precommit),
            "a recovered unanswered body is \"no\": nil PV, then nil PC on our own quorum: {observed:?}"
        );
        let vote = observed.own_precommit.expect("local nil PC");
        assert_eq!((vote.content.height.0, vote.content.round, vote.content.signer), (1, 0, 0));
        assert_eq!(vote.content.id, None);
    });
}

#[test]
fn elapsed_gap_is_consumed_in_full_by_already_active_timers() {
    executor().block_on(async {
        let mut config = config();
        config.timeouts.propose = 200;
        let disk = Disk::new(&config);
        let callbacks = host(&config);
        let gate = Arc::new(AtomicBool::new(false));
        let observed = first_snapshot_after_pause(config, disk, callbacks, gate).await;
        assert_eq!(observed.height.0, 1);
        // The 500ms gap spans TP=200ms and then TPC=200ms. Consuming just
        // one expiry, capping at one poll interval, or dropping it cannot pass.
        assert!(
            observed.round >= 1,
            "the complete elapsed interval must drive the existing state: {observed:?}"
        );
    });
}
