//! Two deterministic production-loop passes with one ordered, public HELLO.
//! Only the clock and the local transport handoff are substituted; all receive,
//! engine, HostWork, checkpoint, snapshot and exchange logic is unchanged.
use super::*;
use ed25519_zebra::SigningKey;
use std::sync::Mutex;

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
        *self.image.lock().unwrap() = Some(bytes.to_vec());
        self.writes.lock().unwrap().push(bytes.to_vec());
        Ok(())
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
    received: u64,
    processed: u64,
    rejected: u64,
}

async fn scripted() -> Result {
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
        image: Arc::new(Mutex::new(None)),
        writes: Arc::new(Mutex::new(Vec::new())),
    };
    let address = super::tests::address(40_001);
    let connection = address.connection_key();
    let handshake = [7; 64];
    // The *recorded input* is the public packet and connection/session. The
    // synthetic test signing key is never saved or included in the replay.
    let hello = hello_packet(SigningKey::from([2; 32]), &handshake);
    let script = Arc::new(Mutex::new(PassReplay {
        // At the first status deadline; the HELLO is consumed before the
        // second pass offers a status to that authenticated peer.
        times: VecDeque::from([0, 100]),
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
            move |snapshot, _| {
                // Check the independently installed image *before* observing
                // the successor state, rather than comparing Engine to itself.
                let stored = durable::DurableStore::open_buffered(disk.clone(), limits).unwrap();
                let d = stored.descriptor().expect("checkpoint before host access");
                assert_eq!(
                    (d.height, d.round, d.step),
                    (snapshot.height, snapshot.round, snapshot.step)
                );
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
    assert_eq!(error.to_string(), "test pass script exhausted");
    let script = script.lock().unwrap();
    assert!(script.times.is_empty() && script.pulls.is_empty());
    let outbound: Vec<Vec<Vec<u8>>> = script.pushes.iter().map(|push| {
        push.send_unreliable.iter().map(|(_, bytes)| bytes.clone()).collect()
    }).collect();
    let statuses = script.pushes.iter().flat_map(|push| push.send_unreliable.iter())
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
    let persisted_config = durable::DurableStore::open_buffered(disk, limits).unwrap()
        .descriptor().expect("installed descriptor").config;
    let counts = metrics.snapshot();
    Result {
        access,
        image: images,
        offered,
        outbound,
        statuses,
        persisted_config,
        received: counts.received.messages,
        processed: counts.processed.messages,
        rejected: counts.rejected.messages,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_ordered_public_hello_is_accepted_on_the_next_real_receive_pass() {
    let first = scripted().await;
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
    let [status] = first.statuses.as_slice() else { panic!("exactly one status was offered") };
    assert_eq!(status.sequence, 2);
    assert_eq!(status.request, None);
    assert_eq!(status.snapshot.config, first.persisted_config);
    assert_eq!((status.snapshot.height.0, status.snapshot.round, status.snapshot.step),
               (1, 0, Step::Propose));
    assert_eq!((status.snapshot.proposal, status.snapshot.polka,
                status.snapshot.prevote_quorum, status.snapshot.justified),
               (None, None, false, false));
    assert_eq!(first.outbound.len(), 2);
    assert_eq!(first.outbound[1].iter().filter(|bytes| bytes.first() == Some(&wire::STATUS_TAG)).count(), 1);
    assert!(
        !first.image.is_empty(),
        "real durable boot never installed an image"
    );
    let again = scripted().await;
    assert_eq!(
        first, again,
        "same public pass clock/pulls must reproduce every observed image and handoff"
    );
}
