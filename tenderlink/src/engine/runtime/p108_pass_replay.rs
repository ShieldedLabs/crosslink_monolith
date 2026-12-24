//! Two deterministic production-loop passes with one ordered, public HELLO.
//! Only the clock and the local transport handoff are substituted; all receive,
//! engine, HostWork, checkpoint, snapshot and exchange logic is unchanged.
use super::*;
use crate::engine::Descriptor;
use ed25519_zebra::SigningKey;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug)]
enum Failure {
    RetainOld,
    InstallNew,
}

#[derive(Clone)]
struct Disk {
    size: usize,
    image: Arc<Mutex<Option<Vec<u8>>>>,
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
    attempts: Arc<Mutex<Vec<Vec<u8>>>>,
    fail_next: Arc<Mutex<Option<Failure>>>,
}
impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        self.size
    }
    fn load(&mut self, out: &mut [u8]) -> super::super::Result<bool> {
        assert_eq!(out.len(), self.size);
        if let Some(image) = &*self.image.lock().unwrap() {
            out.copy_from_slice(image);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn replace(&mut self, bytes: &[u8]) -> super::super::Result<()> {
        assert_eq!(bytes.len(), self.size);
        self.attempts.lock().unwrap().push(bytes.to_vec());
        let failure = self.fail_next.lock().unwrap().take();
        if !matches!(failure, Some(Failure::RetainOld)) {
            *self.image.lock().unwrap() = Some(bytes.to_vec());
            self.writes.lock().unwrap().push(bytes.to_vec());
        }
        if failure.is_some() {
            Err(Error::Storage)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Result {
    // These are independent public observations at AccessEngine, not core
    // snapshots reconstructed from the replay's private Engine instance.
    access: Vec<(u64, u64, Step, u64, u64, u64, usize)>,
    image: Vec<Vec<u8>>,
    offered: Vec<(usize, usize, usize, usize, usize)>,
    outbound: Vec<Vec<Vec<u8>>>,
    statuses: Vec<wire::WireStatus>,
    persisted_config: Id,
    start: Option<Descriptor>,
    error: String,
    before: Vec<u8>,
    writes_before: usize,
    attempts: Vec<Vec<u8>>,
    reopened: Vec<u8>,
    received: u64,
    processed: u64,
    rejected: u64,
}

async fn scripted(
    failure: Option<Failure>,
    pass_times: [u64; 2],
    initial_image: Option<Vec<u8>>,
) -> Result {
    let (mut config, key) = super::tests::fixture();
    config.poll_interval = Duration::from_millis(1);
    config.metrics = Some(Arc::new(RuntimeMetrics::default()));
    let metrics = config.metrics.as_ref().unwrap().clone();
    let limits = durable::Limits {
        max_members: config.max_members,
        max_body: config.max_body,
    };
    let disk = Disk {
        size: durable::image_size(limits).unwrap(),
        image: Arc::new(Mutex::new(initial_image)),
        writes: Arc::new(Mutex::new(Vec::new())),
        attempts: Arc::new(Mutex::new(Vec::new())),
        fail_next: Arc::new(Mutex::new(None)),
    };
    // Decode the *physical* image independently before the real runtime
    // reopens it. A fresh backend/clock/pull script is made for each run.
    let start = durable::DurableStore::open_buffered(disk.clone(), limits)
        .unwrap()
        .descriptor()
        .cloned();
    let first_image = Arc::new(Mutex::new(None));
    let address = super::tests::address(40_001);
    let connection = address.connection_key();
    let handshake = [7; 64];
    // The *recorded input* is the public packet and connection/session. The
    // synthetic test signing key is never saved or included in the replay.
    let hello = hello_packet(SigningKey::from([2; 32]), &handshake);
    let script = Arc::new(Mutex::new(PassReplay {
        // At the first status deadline; the HELLO is consumed before the
        // second pass offers a status to that authenticated peer.
        times: VecDeque::from(pass_times),
        pulls: VecDeque::from([
            NetworkThreadPull {
                current_connections: vec![(address.clone(), handshake)],
                received_unreliable_messages: VecDeque::from([(connection, hello)]),
            },
            NetworkThreadPull {
                current_connections: vec![(address, handshake)],
                received_unreliable_messages: VecDeque::new(),
            },
        ]),
        pushes: Vec::new(),
    }));
    config.replay = Some(script.clone());
    let roster = config.initial_roster.clone();
    let namespace = config.vote_namespace;
    let access = Arc::new(Mutex::new(Vec::new()));
    let host = HostCallbacks {
        propose: ClosureToProposeNewBlock(Arc::new(|| Box::pin(std::future::pending()))),
        validate: ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(std::future::pending()))),
        push_decided: ClosureToPushDecidedBlock(Arc::new(|_, _| Box::pin(std::future::pending()))),
        read_tip: ClosureToReadDecidedTip(Arc::new(move |_| {
            Some(HostTip {
                height: BftHeight64(0),
                certificate: zcash_primitives::bft::FatPointerToTFC::null(),
                next_roster: roster.clone(),
                next_vote_namespace: zcash_primitives::bft::VoteNamespace(namespace),
            })
        })),
        update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
        votes_for: VotesFor::default(),
        access: AccessEngine(Arc::new({
            let access = access.clone();
            let script = script.clone();
            let disk = disk.clone();
            let metrics = metrics.clone();
            let first_image = first_image.clone();
            move |snapshot, _| {
                // Check the independently installed image *before* observing
                // the successor state, rather than comparing Engine to itself.
                let stored = durable::DurableStore::open_buffered(disk.clone(), limits).unwrap();
                let d = stored.descriptor().expect("checkpoint before host access");
                assert_eq!(
                    (d.height, d.round, d.step),
                    (snapshot.height, snapshot.round, snapshot.step)
                );
                if first_image.lock().unwrap().is_none() {
                    let old = disk
                        .image
                        .lock()
                        .unwrap()
                        .clone()
                        .expect("old installed image");
                    let prior_writes = disk.writes.lock().unwrap().len();
                    *first_image.lock().unwrap() = Some((old, prior_writes));
                    // After the first checkpoint, arm precisely the next
                    // physical replace. A clean first exchange must not use it.
                    *disk.fail_next.lock().unwrap() = failure;
                }
                let counts = metrics.snapshot();
                access.lock().unwrap().push((
                    snapshot.height.0,
                    snapshot.round,
                    snapshot.step,
                    counts.received.messages,
                    counts.processed.messages,
                    counts.rejected.messages,
                    script.lock().unwrap().pushes.len(),
                ));
            }
        })),
    };
    let error = tokio::time::timeout(Duration::from_secs(5), run(key, disk.clone(), config, host))
        .await
        .expect("two complete runtime passes")
        .expect_err("script must terminate on exhaustion");
    let error = error.to_string();
    let script = script.lock().unwrap();
    assert!(script.times.is_empty());
    assert_eq!(script.pulls.len(), usize::from(failure.is_some()));
    let outbound: Vec<Vec<Vec<u8>>> = script
        .pushes
        .iter()
        .map(|push| {
            push.send_unreliable
                .iter()
                .map(|(_, bytes)| bytes.clone())
                .collect()
        })
        .collect();
    let statuses = script
        .pushes
        .iter()
        .flat_map(|push| push.send_unreliable.iter())
        .filter(|(_, bytes)| bytes.first() == Some(&wire::STATUS_TAG))
        .map(|(_, bytes)| wire::decode_status(bytes).expect("outgoing status decodes"))
        .collect();
    let offered = script
        .pushes
        .iter()
        .map(|push| {
            assert!(push.initiate_connections.is_empty(), "no real dials");
            (
                push.wanted_connections.len(),
                push.send_unreliable.len(),
                push.send_bulk.len(),
                push.send_bft_live.len(),
                push.send_unreliable
                    .iter()
                    .filter(|(_, packet)| packet.first() == Some(&wire::STATUS_TAG))
                    .count(),
            )
        })
        .collect();
    let access = access.lock().unwrap().clone();
    let images = disk.writes.lock().unwrap().clone();
    let attempted = disk.attempts.lock().unwrap().clone();
    let reopened = disk.image.lock().unwrap().clone().unwrap();
    let persisted_config = durable::DurableStore::open_buffered(disk, limits)
        .unwrap()
        .descriptor()
        .expect("installed descriptor")
        .config;
    let (before, writes_before) = first_image.lock().unwrap().clone().unwrap();
    let counts = metrics.snapshot();
    Result {
        access,
        image: images,
        offered,
        outbound,
        statuses,
        persisted_config,
        start,
        error,
        before,
        writes_before,
        attempts: attempted,
        reopened,
        received: counts.received.messages,
        processed: counts.processed.messages,
        rejected: counts.rejected.messages,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_ordered_public_hello_is_accepted_on_the_next_real_receive_pass() {
    let first = scripted(None, [0, 100], None).await;
    assert_eq!(first.error, "test pass script exhausted");
    assert_eq!(
        first.access,
        [
            (1, 0, Step::Propose, 0, 0, 0, 0),
            (1, 0, Step::Propose, 1, 1, 0, 1),
        ]
    );
    assert_eq!((first.received, first.processed, first.rejected), (1, 1, 0));
    assert_eq!(first.offered.len(), 2);
    assert_eq!(first.offered[0], (0, 0, 0, 0, 0));
    assert_eq!(first.offered[1].0, 1, "the accepted session is retained");
    assert_eq!(
        first.offered[1].4, 1,
        "a status is offered only after the HELLO is accepted"
    );
    let [status] = first.statuses.as_slice() else {
        panic!("exactly one status was offered")
    };
    assert_eq!(status.sequence, 2);
    assert_eq!(status.request, None);
    assert_eq!(status.snapshot.config, first.persisted_config);
    assert_eq!(
        (
            status.snapshot.height.0,
            status.snapshot.round,
            status.snapshot.step
        ),
        (1, 0, Step::Propose)
    );
    assert_eq!(
        (
            status.snapshot.proposal,
            status.snapshot.polka,
            status.snapshot.prevote_quorum,
            status.snapshot.justified
        ),
        (None, None, false, false)
    );
    assert_eq!(first.outbound.len(), 2);
    assert_eq!(
        first.outbound[1]
            .iter()
            .filter(|bytes| bytes.first() == Some(&wire::STATUS_TAG))
            .count(),
        1
    );
    assert!(
        !first.image.is_empty(),
        "real durable boot never installed an image"
    );
    let again = scripted(None, [0, 100], None).await;
    assert_eq!(
        first, again,
        "same public pass clock/pulls must reproduce every observed image and handoff"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_second_pass_reopens_retained_or_installed_image_without_publication() {
    // The first pass at 0 installs the boot image. At 1_000, the real loop
    // consumes elapsed progress and reaches its due checkpoint before taking
    // the queued HELLO. No test calls Engine::checkpoint or HostWork itself.
    let before_due = scripted(None, [0, 999], None).await;
    assert_eq!(
        before_due.attempts.len(),
        before_due.writes_before,
        "the 999 ms pass should leave countdown dirt buffered"
    );
    let success = scripted(None, [0, 1_000], None).await;
    assert_eq!(success.error, "test pass script exhausted");
    assert_eq!(success.access.len(), 2);
    assert_eq!(
        (success.received, success.processed, success.rejected),
        (1, 1, 0)
    );
    assert_eq!(success.offered.len(), 2);
    assert_eq!(
        success.statuses.len(),
        1,
        "successful pass publishes the second status"
    );
    assert_eq!(success.attempts, success.image);
    let next = success.writes_before;
    assert!(
        success.attempts.len() > next,
        "second pass must attempt a physical write"
    );
    assert_ne!(
        success.before, success.attempts[next],
        "failure must cut a changed image"
    );
    for failure in [Failure::RetainOld, Failure::InstallNew] {
        let failed = scripted(Some(failure), [0, 1_000], None).await;
        assert_eq!(failed.error, "tenderlink: Storage", "{failure:?}");
        assert_eq!(
            failed.access.len(),
            1,
            "no access after failed fence: {failure:?}"
        );
        assert_eq!(
            failed.offered.len(),
            1,
            "no outgoing handoff after failure: {failure:?}"
        );
        assert!(
            failed.statuses.is_empty(),
            "no later publication: {failure:?}"
        );
        assert_eq!(failed.received, 1, "first pass already pulled the HELLO");
        assert_eq!(failed.processed, 0, "failed checkpoint precedes receive");
        assert_eq!(failed.writes_before, next);
        assert_eq!(failed.before, success.before);
        assert_eq!(failed.attempts.len(), next + 1, "no retry after error");
        assert_eq!(failed.attempts[..next], success.attempts[..next]);
        assert_eq!(
            failed.attempts[next], success.attempts[next],
            "same successor attempted as an independent successful run"
        );
        let expected = match failure {
            Failure::RetainOld => &success.before,
            Failure::InstallNew => &success.attempts[next],
        };
        assert_eq!(
            &failed.reopened, expected,
            "reopened physical bytes: {failure:?}"
        );
        assert_eq!(
            failed.image.last(),
            Some(expected),
            "last installed bytes: {failure:?}"
        );
        assert_eq!(failed.persisted_config, success.persisted_config);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_after_both_backend_error_outcomes_matches_each_clean_image_control() {
    // Derive TWO independent clean controls from physical successful writes.
    // The old image was installed before the 1,000-ms pass; the newer image
    // is the first checkpoint write of that pass (not necessarily its last).
    let success = scripted(None, [0, 1_000], None).await;
    assert_eq!(success.error, "test pass script exhausted");
    let old = success.before.clone();
    let new = success.attempts[success.writes_before].clone();
    assert_ne!(old, new, "elapsed countdown was physically committed");

    let mut recovered_descriptors = Vec::new();
    for (failure, clean_image) in [(Failure::RetainOld, old), (Failure::InstallNew, new)] {
        let failed = scripted(Some(failure), [0, 1_000], None).await;
        assert_eq!(failed.error, "tenderlink: Storage");
        assert_eq!(failed.reopened, clean_image, "surviving image: {failure:?}");
        // These are distinct fresh Runtime/HostWork/transport/host instances;
        // each control starts from independently successful physical bytes.
        // Compare WITHIN each image case, never across different countdowns.
        let recovered = scripted(None, [0, 100], Some(failed.reopened)).await;
        let clean = scripted(None, [0, 100], Some(clean_image)).await;
        assert_eq!(
            recovered, clean,
            "restarted public snapshots, ordered handoffs and images: {failure:?}"
        );
        assert_eq!(recovered.error, "test pass script exhausted");
        let saved = recovered
            .start
            .as_ref()
            .expect("restart loads an existing image");
        recovered_descriptors.push(saved.clone());
        let [first, second] = recovered.access.as_slice() else {
            panic!("exactly two access snapshots after restart: {failure:?}")
        };
        assert_eq!(
            (first.0, first.1, first.2),
            (saved.height.0, saved.round, saved.step),
            "recovered public state vs decoded pre-restart image: {failure:?}"
        );
        assert_eq!((first.3, first.4, first.5, first.6), (0, 0, 0, 0));
        assert_eq!((second.3, second.4, second.5, second.6), (1, 1, 0, 1));
        assert_eq!(
            (recovered.received, recovered.processed, recovered.rejected),
            (1, 1, 0)
        );
        assert_eq!(recovered.offered.len(), 2);
        assert_eq!(
            recovered.statuses.len(),
            1,
            "one ordered status after accepted HELLO: {failure:?}"
        );
        assert_eq!(recovered.statuses[0].snapshot.config, saved.config);
        assert_eq!(recovered.persisted_config, saved.config);
    }
    let [old, new] = recovered_descriptors.as_slice() else {
        unreachable!()
    };
    assert!(
        old.timers != new.timers
            || old.height_remaining != new.height_remaining
            || old.grid_remaining != new.grid_remaining,
        "old and new checkpoints must differ in persisted progress"
    );
}
