//! Fixed, isolated pass script against production `runtime::run` and its real
//! private HostWork. No peers/seeds are supplied and no packets are injected.
//! The adapter still creates a local SharedTransport: this is NOT a replay of
//! recorded clock reads or ordered transport pulls (see the pilot's limitations).
mod common;

use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tenderlink::{
    BlockValue, CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, ClosureToProposeNewBlock,
    ClosureToPushDecidedBlock, ClosureToReadDecidedTip, ClosureToUpdatePeers,
    ClosureToValidateProposedBlock, HostTip, SortedRosterMember,
    engine::{
        self, AtomicBlockStore, Step, Storage,
        durable::{DurableStore, Limits},
        runtime::{self, AccessEngine, HostCallbacks, RuntimeConfig, RuntimeMetrics},
    },
    stp::new_keypair_from_connect_magic1,
    transport::SharedTransport,
};
use zcash_primitives::bft::{BftHeight64, FatPointerToTFC, PubKeyID, VoteNamespace};

const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Clone)]
struct Disk {
    size: usize,
    image: Arc<Mutex<Option<Vec<u8>>>>,
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
}
impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        self.size
    }
    fn load(&mut self, out: &mut [u8]) -> engine::Result<bool> {
        assert_eq!(out.len(), self.size);
        if let Some(image) = &*self.image.lock().unwrap() {
            out.copy_from_slice(image);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn replace(&mut self, bytes: &[u8]) -> engine::Result<()> {
        assert_eq!(bytes.len(), self.size);
        *self.image.lock().unwrap() = Some(bytes.to_vec());
        self.writes.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

fn fixture() -> (RuntimeConfig, Disk, SigningKey) {
    // Only synthetic fixture keys; neither keys nor transport credentials are
    // serialized in observations. No advertised/dialled address or seed.
    let key = SigningKey::from([29; 32]);
    let hot = engine::PublicKey::Ed25519(VerificationKeyBytes::from(&key).into());
    let roster = vec![SortedRosterMember {
        pub_key: PubKeyID(engine::single_key_identity(&hot)),
        hot_key: hot,
        key_version: 0,
        stake: 1,
        cumulative_stake: 1,
    }];
    let identity =
        new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
    let transport = SharedTransport::new(
        vec![identity],
        common::free_port(),
        None,
        (1_000_000, 512 * 1024, 8 << 20),
    );
    let mut config = RuntimeConfig::new(BftHeight64(1), roster, [11; 32], 1, transport, vec![]);
    config.max_body = 4096;
    config.rho = 600_000;
    config.timeouts = engine::Timeouts {
        propose: 600_000,
        prevote: 600_000,
        precommit: 600_000,
        inc_propose: 3,
        inc_prevote: 1,
        inc_precommit: 2,
    };
    config.poll_interval = Duration::from_secs(60);
    config.metrics = Some(Arc::new(RuntimeMetrics::default()));
    let size = engine::durable::image_size(Limits {
        max_members: config.max_members,
        max_body: config.max_body,
    })
    .unwrap();
    let disk = Disk {
        size,
        image: Arc::new(Mutex::new(None)),
        writes: Arc::new(Mutex::new(vec![])),
    };
    (config, disk, key)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observation {
    height: u64,
    round: u64,
    step: Step,
    prevotes: usize,
    precommits: usize,
    image: Vec<u8>,
}

// A marker inside the polled future (not merely in the host callback): it
// reports that retiring the height actually dropped the outstanding work.
struct Dropped(Arc<Mutex<Vec<&'static str>>>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.lock().unwrap().push("retire acquisition");
    }
}

fn wait_pass(after: u64) {
    let start = Instant::now();
    while tenderlink::LOOP_PASSES.load(Ordering::Acquire) <= after {
        assert!(
            start.elapsed() < DEADLINE,
            "runtime did not finish its pass"
        );
        std::thread::yield_now();
    }
}

async fn script() -> (Vec<Observation>, Vec<&'static str>, Vec<Vec<u8>>) {
    let (config, disk, key) = fixture();
    let limits = Limits {
        max_members: config.max_members,
        max_body: config.max_body,
    };
    let metrics = config.metrics.as_ref().unwrap().clone();
    let roster = config.initial_roster.clone();
    let tip_height = Arc::new(AtomicU64::new(0));
    let tip_driver = tip_height.clone();
    let log = Arc::new(Mutex::new(Vec::new()));
    let (view_tx, view_rx) = mpsc::channel::<Observation>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let (second_tx, second_rx) = tokio::sync::oneshot::channel::<Option<BlockValue>>();
    let second_rx = Arc::new(Mutex::new(Some(second_rx)));
    let propose_count = Arc::new(AtomicU64::new(0));
    let callbacks = HostCallbacks {
        propose: ClosureToProposeNewBlock(Arc::new({
            let log = log.clone();
            let propose_count = propose_count.clone();
            move || {
                let generation = propose_count.fetch_add(1, Ordering::SeqCst);
                log.lock().unwrap().push(if generation == 0 {
                    "propose 1"
                } else {
                    "propose 2"
                });
                assert!(generation < 2, "unexpected repeated proposal request");
                if generation == 0 {
                    let log = log.clone();
                    Box::pin(async move {
                        let _on_drop = Dropped(log);
                        std::future::pending::<Option<BlockValue>>().await
                    })
                } else {
                    let rx = second_rx
                        .lock()
                        .unwrap()
                        .take()
                        .expect("one second request");
                    Box::pin(async move { rx.await.expect("second reply dropped") })
                }
            }
        })),
        validate: ClosureToValidateProposedBlock(Arc::new({
            let log = log.clone();
            move |_| {
                log.lock().unwrap().push("unexpected validate");
                Box::pin(async { unreachable!() })
            }
        })),
        push_decided: ClosureToPushDecidedBlock(Arc::new({
            let log = log.clone();
            move |_, _| {
                log.lock().unwrap().push("unexpected decision");
                Box::pin(async { unreachable!() })
            }
        })),
        read_tip: ClosureToReadDecidedTip(Arc::new({
            let log = log.clone();
            move |_| {
                let height = tip_height.load(Ordering::SeqCst);
                log.lock()
                    .unwrap()
                    .push(if height == 0 { "tip 0" } else { "tip 1" });
                Some(HostTip {
                    height: BftHeight64(height),
                    certificate: FatPointerToTFC::null(),
                    next_roster: roster.clone(),
                    next_vote_namespace: VoteNamespace([11; 32]),
                })
            }
        })),
        update_peers: ClosureToUpdatePeers(Arc::new({
            let log = log.clone();
            move |peers| {
                assert!(peers.is_empty(), "no scripted peers");
                log.lock().unwrap().push("update peers");
                Box::pin(async {})
            }
        })),
        votes_for: Default::default(),
        access: AccessEngine(Arc::new({
            let disk = disk.clone();
            let log = log.clone();
            move |snapshot, _| {
                // Publication checkpoint precedes this callback. Re-open the
                // independently installed image, not Engine's in-memory view.
                let image = disk.image.lock().unwrap().clone().expect("installed image");
                let persisted = DurableStore::open_buffered(disk.clone(), limits).unwrap();
                let descriptor = persisted.descriptor().expect("durable descriptor");
                assert_eq!(
                    (descriptor.height, descriptor.round, descriptor.step),
                    (snapshot.height, snapshot.round, snapshot.step)
                );
                log.lock().unwrap().push("access");
                view_tx
                    .send(Observation {
                        height: snapshot.height.0,
                        round: snapshot.round,
                        step: snapshot.step,
                        prevotes: snapshot.prevotes.iter().flatten().count(),
                        precommits: snapshot.precommits.iter().flatten().count(),
                        image,
                    })
                    .unwrap();
                release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(DEADLINE)
                    .expect("driver release");
            }
        })),
    };
    let starting_passes = tenderlink::LOOP_PASSES.load(Ordering::Acquire);
    let task = tokio::spawn(runtime::run(key, disk.clone(), config, callbacks));
    let mut observations = vec![];
    // Pass 1: boot, schedule first acquisition, poll it pending, checkpoint
    // and expose a persisted public snapshot. No timers or packets fire.
    observations.push(match view_rx.recv_timeout(DEADLINE) {
        Ok(view) => view,
        Err(error) => panic!("boot snapshot {error}; runtime: {:?}", task.await),
    });
    assert_eq!(
        (
            observations[0].height,
            observations[0].round,
            observations[0].step
        ),
        (1, 0, Step::Propose)
    );
    release_tx.send(()).unwrap();
    wait_pass(starting_passes);
    let after_first = tenderlink::LOOP_PASSES.load(Ordering::Acquire);
    // Pass 2: only the trusted host tip changes. Retire the pending callback,
    // initialize height 2, and schedule a fresh still-unanswered acquisition.
    tip_driver.store(1, Ordering::SeqCst);
    tenderlink::wake_engine();
    // The loop first publishes old-scope pending evidence before retiring
    // HostWork. This is a *separate* access call in the same production pass.
    observations.push(view_rx.recv_timeout(DEADLINE).expect("old scope snapshot"));
    assert_eq!(
        (
            observations[1].height,
            observations[1].round,
            observations[1].step
        ),
        (1, 0, Step::Propose)
    );
    assert_eq!(observations[0].image, observations[1].image);
    assert_eq!(propose_count.load(Ordering::SeqCst), 1);
    release_tx.send(()).unwrap();
    observations.push(view_rx.recv_timeout(DEADLINE).expect("new height snapshot"));
    let observed_log = log.lock().unwrap().clone();
    assert_eq!(
        (
            observations[2].height,
            observations[2].round,
            observations[2].step
        ),
        (2, 0, Step::Propose),
        "log: {observed_log:?}"
    );
    assert_eq!(propose_count.load(Ordering::SeqCst), 2);
    assert!(log.lock().unwrap().contains(&"retire acquisition"));
    release_tx.send(()).unwrap();
    wait_pass(after_first);
    let after_second = tenderlink::LOOP_PASSES.load(Ordering::Acquire);
    // Pass 3: the second callback completes with None, but must not cause
    // validation, signing or a decision; the host tip is unchanged.
    second_tx
        .send(None)
        .expect("second acquisition was retained");
    tenderlink::wake_engine();
    observations.push(
        view_rx
            .recv_timeout(DEADLINE)
            .expect("completed host snapshot"),
    );
    assert_eq!(
        (
            observations[3].height,
            observations[3].round,
            observations[3].step
        ),
        (2, 0, Step::Propose)
    );
    assert_eq!(propose_count.load(Ordering::SeqCst), 2);
    release_tx.send(()).unwrap();
    wait_pass(after_second);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let counts = metrics.snapshot();
    assert_eq!(
        counts.received.messages, 0,
        "no transport inputs in this script"
    );
    assert_eq!(
        counts.offered.bare_votes.messages, 0,
        "no peers to offer votes to"
    );
    let history = log.lock().unwrap().clone();
    assert_eq!(
        history,
        [
            "tip 0",
            "propose 1",
            "tip 0",
            "access",
            "update peers",
            "tip 1",
            "access",
            "retire acquisition",
            "propose 2",
            "tip 1",
            "access",
            "tip 1",
            "tip 1",
            "tip 1",
            "access"
        ]
    );
    assert!(
        observations
            .iter()
            .all(|view| view.prevotes == 0 && view.precommits == 0)
    );
    let images = disk.writes.lock().unwrap().clone();
    assert!(!images.is_empty(), "no durability effects");
    assert_eq!(
        images.last(),
        Some(&observations[3].image),
        "final image differs from last observed publication"
    );
    assert_ne!(
        observations[0].image, observations[2].image,
        "new height was not installed"
    );
    assert_eq!(
        observations[2].image, observations[3].image,
        "None reply must not mutate signed state"
    );
    (observations, history, images)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fixed_hostwork_script_replays_identical_public_effects() {
    let first = script().await;
    let second = script().await;
    assert_eq!(
        first, second,
        "fixed public inputs must reproduce snapshots, callbacks and installed images"
    );
}
