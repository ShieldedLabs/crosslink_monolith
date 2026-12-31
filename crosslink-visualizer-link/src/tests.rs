use super::*;
use zcash_primitives::bft::{BftHeight, BftHeight64, ConflictingQuorum, FinalizerRecencyStatus, TFCHash};
use zcash_primitives::block::BlockHash;
use zcash_primitives::transaction::TxId;
use std::time::{Duration, Instant};

fn h(b: u8) -> [u8; 32] {
    let mut x = [b; 32];
    x[0] = 0xff; // a byte over 127 must survive too
    x
}

fn roundtrip<T: Serialize + for<'de> Deserialize<'de>>(v: &T) -> T {
    let bytes = encode(v).unwrap();
    decode(&bytes).unwrap()
}

fn full_response() -> ResponseFromZebra {
    let mut r = ResponseFromZebra::_0();
    r.bc_tip_height = 1234;
    r.bc_finalized_tip_height = 1200;
    r.bft_tip_height = 77;
    r.bc_blocks.push(BcBlock {
        this_hash: BlockHash(h(1)),
        parent_hash: BlockHash(h(2)),
        this_height: 1234,
        points_at_tfc: TFCHash(h(3)),
        knowledge: BcKnowledge::HeaderSeen,
        ..BcBlock::default()
    });
    r.bc_attested.push((BlockHash(h(4)), BlockHash(h(5)), 99));
    r.tfcs.push(TFC {
        this_hash: TFCHash(h(6)),
        parent_hash: TFCHash(h(7)),
        points_at_bc_block: BlockHash(h(8)),
        proving_blocks: vec![ProvingHeader { hash: BlockHash(h(9)), parent_hash: BlockHash(h(10)), utc: 3, work: 4 }],
        ..TFC::default()
    });
    r.what_block_it_is = BlockId::Bft(TFCHash(h(11)));
    r.block_inspection = BlockInspection::Pow(PowBlockInspection {
        hash: BlockHash(h(12)),
        height: Some(5),
        parent_hash: BlockHash(h(13)),
        time: 1_700_000_000,
        fat_pointer: "fp".into(),
        transactions: vec![TxInspection { hash: "ab".into(), is_coinbase: true, staking_action: Some("bond".into()) }],
        serialized_hex: "00ff".into(),
    });
    r.ironwood_pool_balance = -5;
    r.finalizer_banks.push((PubKeyID(h(14)), 1000));
    r.peer_strings.push("peer".into());
    r.node_sync = NodeSync { our_tip_height: 24, target: SyncTarget::Claimed { height: 25, why: Unproven::Asking }, heavier_fork_below: Some(26) };
    r.instr_failed.push((3, "bad".into()));
    r.pos_tip_signers.push(PubKeyID(h(15)));
    r.bc_tip_roster.push(WalletRosterMember {
        pub_key: PubKeyID(h(16)),
        voting_power: 42,
        txids: vec![StakeTxId { txid: TxId::from_bytes(h(17)), zats: 7 }],
        finalizer_address: Some(FinalizerAddress { cold_key_hash: h(18), intent_secret: [0xab; 16] }),
    });
    r.bft_recency.my_height = BftHeight64(77);
    r.bft_recency.finalizer_statuses.push((PubKeyID(h(19)), FinalizerRecencyStatus { highest_round_vote: 2, ..Default::default() }));
    // zcash_primitives reads a TFCHash with deserialize_any: the reason for MessagePack.
    r.bft_recency.conflicts.push(ConflictingQuorum {
        height: BftHeight64(70),
        stored: TFCHash(h(20)),
        other: TFCHash(h(21)),
        seen_as: "peer".into(),
        other_signers: vec![PubKeyID(h(22))],
    });
    r.blacklisted_finalizers.push(PubKeyID(h(23)));
    r.reset_blocks = true;
    r
}

fn assert_response_eq(a: &ResponseFromZebra, b: &ResponseFromZebra) {
    assert_eq!(a.bc_tip_height, b.bc_tip_height);
    assert_eq!(a.bc_finalized_tip_height, b.bc_finalized_tip_height);
    assert_eq!(a.bft_tip_height, b.bft_tip_height);
    assert!(a.bc_blocks == b.bc_blocks);
    assert_eq!(a.bc_attested, b.bc_attested);
    assert!(a.tfcs == b.tfcs);
    assert_eq!(a.what_block_it_is, b.what_block_it_is);
    assert_eq!(format!("{:?}", a.block_inspection), format!("{:?}", b.block_inspection));
    assert_eq!(a.ironwood_pool_balance, b.ironwood_pool_balance);
    assert_eq!(a.finalizer_banks, b.finalizer_banks);
    assert_eq!(a.peer_strings, b.peer_strings);
    assert_eq!(a.node_sync, b.node_sync);
    assert_eq!(a.instr_failed, b.instr_failed);
    assert_eq!(a.pos_tip_signers, b.pos_tip_signers);
    assert_eq!(a.bc_tip_roster, b.bc_tip_roster);
    assert_eq!(a.bft_recency, b.bft_recency);
    assert_eq!(a.blacklisted_finalizers, b.blacklisted_finalizers);
    assert_eq!(a.reset_blocks, b.reset_blocks);
    assert_eq!(a.view_mode, b.view_mode);
}

#[test]
fn viz_response_roundtrips() {
    let r = full_response();
    let back = roundtrip(&r);
    assert_response_eq(&r, &back);
    let empty = ResponseFromZebra::_0();
    assert_response_eq(&empty, &roundtrip(&empty));
}

#[test]
fn hashes_are_raw_bytes() {
    // A BcBlock is 3 hashes; written as hex they alone would take over 192 bytes.
    let b = BcBlock::default();
    assert!(encode(&b).unwrap().len() < 160, "{}", encode(&b).unwrap().len());
}

#[test]
fn viz_request_roundtrips() {
    let mut q = RequestToZebra::_0();
    q.want_to_inspect_block = BlockId::Pow(BlockHash(h(1)));
    q.bft_pause = true;
    q.load_instrs_path = "/tmp/x.zeccltf".into();
    q.bc_want_below = 10;
    let back = roundtrip(&q);
    assert_eq!(format!("{q:?}"), format!("{back:?}"));
    let none = roundtrip(&RequestToZebra::_0());
    assert_eq!(none.want_to_inspect_block, BlockId::None);
    assert_eq!(none.bft_want_height, u64::MAX);
}

#[test]
fn client_messages_roundtrip() {
    let msgs = vec![
        ClientMsg::Hello { protocol_version: PROTOCOL_VERSION },
        ClientMsg::Discover,
        ClientMsg::VizSubscribe { request: RequestToZebra::_0(), stream: 7, seq: 9 },
        ClientMsg::VizAck { stream: 7, seq: 10 },
        ClientMsg::VizUnsubscribe,
        ClientMsg::Disconnect,
        ClientMsg::Control(ControlCmd::SetBftPause(true)),
        ClientMsg::Control(ControlCmd::SetMining(false)),
        ClientMsg::Control(ControlCmd::LoadTestFormat(vec![0, 1, 2, 255])),
        ClientMsg::Control(ControlCmd::ExportChainPrefix),
        ClientMsg::Control(ControlCmd::FinalizerPubKey),
        ClientMsg::Control(ControlCmd::SignFinalizerRewardConversion {
            bond_key: zcash_primitives::bft::BondKey::from_blincs(std::array::from_fn(|i| i as u8)),
            amount_zats: 12345,
        }),
        ClientMsg::Control(ControlCmd::PrepareHotKeyCertificate { key_version: 3 }),
        ClientMsg::Control(ControlCmd::SignColdRequestWithNodeKey(vec![1; 2800])),
        ClientMsg::Control(ControlCmd::SubmitColdSigned(vec![2; 6739])),
    ];
    for (i, msg) in msgs.into_iter().enumerate() {
        let m = ToNode { id: i as u64 + 1, msg };
        let back: ToNode = roundtrip(&m);
        assert_eq!(format!("{m:?}"), format!("{back:?}"));
    }
}

#[test]
fn node_messages_roundtrip() {
    let disc = Discovery {
        grpc_port: 8232,
        tls_cert_der: Some(vec![0x30, 0x82, 1, 2]),
        tls_server_name: DEFAULT_TLS_SERVER_NAME.into(),
        network: "Testnet".into(),
        node_version: "2.0.0".into(),
    };
    let results = vec![
        ControlResult::Done,
        ControlResult::ChainPrefix(vec![9; 1000]),
        ControlResult::FinalizerPubKey(PubKeyID(h(1))),
        ControlResult::FinalizerRewardConversionSignature { finalizer: PubKeyID(h(2)), last_conversion: h(3), signature: vec![3; 2485] },
        ControlResult::HotKeyCertificate(vec![4; 8124]),
        ControlResult::ColdSignRequest(vec![5; 2800]),
        ControlResult::ColdSignResponse(vec![6; 6739]),
        ControlResult::Unauthorized,
        ControlResult::Failed("no".into()),
    ];
    let mut msgs = vec![
        NodeMsg::Hello { protocol_version: PROTOCOL_VERSION },
        NodeMsg::Discovery(disc.clone()),
        NodeMsg::VizUpdate(DeltaEncoder::new(5).encode(&full_response(), &[], false, Instant::now()).unwrap()),
        NodeMsg::Error("bad".into()),
    ];
    msgs.extend(results.iter().cloned().map(NodeMsg::ControlResult));
    for (i, msg) in msgs.into_iter().enumerate() {
        let bytes = encode(&FromNode { id: i as u64, msg }).unwrap();
        let back: FromNode = decode(&bytes).unwrap();
        assert_eq!(back.id, i as u64);
        match (i, back.msg) {
            (0, NodeMsg::Hello { protocol_version }) => assert_eq!(protocol_version, PROTOCOL_VERSION),
            (1, NodeMsg::Discovery(d)) => assert_eq!(d, disc),
            (2, NodeMsg::VizUpdate(u)) => {
                let mut want = full_response();
                want.reset_blocks = false; // not carried: nothing sets it since viewing went client-side
                assert_response_eq(&VizMirror::default().apply(u).unwrap(), &want);
            }
            (3, NodeMsg::Error(e)) => assert_eq!(e, "bad"),
            (i, NodeMsg::ControlResult(r)) if i >= 4 => assert_eq!(r, results[i - 4]),
            (i, _) => panic!("message {i} decoded as another variant"),
        }
    }
}

#[test]
fn garbage_and_oversize_are_errors() {
    assert!(decode::<ToNode>(&[0xc1]).is_err());
    assert!(decode::<ToNode>(&[]).is_err());
    assert!(matches!(decode::<ToNode>(&vec![0; MAX_MESSAGE_SIZE + 1]), Err(CodecError::TooLarge(_))));
    let big = ToNode { id: 1, msg: ClientMsg::Control(ControlCmd::LoadTestFormat(vec![0; MAX_MESSAGE_SIZE])) };
    assert!(matches!(encode(&big), Err(CodecError::TooLarge(_))));
}

#[test]
fn bft_height_is_transparent() {
    let mut t = TFCInspection {
        hash: TFCHash(h(1)),
        version: 1,
        height: BftHeight(3),
        previous_hash: TFCHash(h(2)),
        finalization_candidate_height: 4,
        do_not_include_until_bc_height: zcash_primitives::bft::BlockHeight64(5),
        slashforks: vec![],
        pow_headers: vec![BftPowHeaderInspection { height: 1, hash: BlockHash(h(3)) }],
    };
    t.slashforks.push(SlashForkInspection {
        pow_activation_height: zcash_primitives::bft::BlockHeight64(1),
        bft_certificate_height: BftHeight64(2),
        terminated_finalizers: vec![PubKeyID(h(4))],
    });
    let i = BlockInspection::Bft(t);
    assert_eq!(format!("{i:?}"), format!("{:?}", roundtrip(&i)));
}

// ---- the pushed feed (delta.rs) ----

/// A tiny deterministic generator (xorshift), so the simulations need no dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// A node's chains as the responder would serve them: best chain, side blocks, TFCs.
struct Chain {
    /// best chain: hash id per height
    best: Vec<u32>,
    side: Vec<(u32, u64)>, // (hash id, height) of blocks that left the best chain
    fin: u64,
    tfcs: u64,
    next_id: u32,
    mempool: u64,
}

fn hash_of(id: u32) -> [u8; 32] {
    let mut x = [0u8; 32];
    x[..4].copy_from_slice(&id.to_le_bytes());
    x[31] = 0xee;
    x
}

impl Chain {
    fn new() -> Self {
        let mut c = Chain { best: Vec::new(), side: Vec::new(), fin: 0, tfcs: 0, next_id: 1, mempool: 0 };
        for _ in 0..40 {
            c.grow();
        }
        c
    }
    fn grow(&mut self) {
        self.best.push(self.next_id);
        self.next_id += 1;
    }
    fn reorg(&mut self, depth: usize, new_len: usize) {
        let keep = self.best.len().saturating_sub(depth).max(self.fin as usize + 1);
        for (h, id) in self.best.drain(keep..).enumerate() {
            self.side.push((id, (keep + h) as u64));
        }
        for _ in 0..new_len {
            self.grow();
        }
    }
    fn tip(&self) -> u64 {
        self.best.len() as u64 - 1
    }
    /// What the responder serves: the window [lo..tip] of the best chain, side blocks, the TFCs
    /// near the tip, and the scalar parts.
    fn snapshot(&self, lo: u64) -> ResponseFromZebra {
        let mut r = ResponseFromZebra::_0();
        r.bc_tip_height = self.tip();
        r.bc_finalized_tip_height = self.fin;
        r.bft_tip_height = self.tfcs;

        let lo = lo.min(self.tip());
        for h in lo..=self.tip() {
            let id = self.best[h as usize];
            r.bc_blocks.push(BcBlock {
                this_hash: BlockHash(hash_of(id)),
                parent_hash: BlockHash(hash_of(if h == 0 { 0 } else { self.best[h as usize - 1] })),
                this_height: h,
                is_best_chain: true,
                is_finalized: h <= self.fin,
                knowledge: BcKnowledge::FullBlock,
                pointed_at_by_bft_height: if h == self.fin { self.tfcs } else { u64::MAX },
                ..BcBlock::default()
            });
        }
        for &(id, h) in &self.side {
            if h + 30 > self.tip() {
                r.bc_blocks.push(BcBlock {
                    this_hash: BlockHash(hash_of(id)),
                    this_height: h,
                    knowledge: BcKnowledge::FullBlock,
                    ..BcBlock::default()
                });
            }
        }
        for t in self.tfcs.saturating_sub(8)..=self.tfcs {
            r.tfcs.push(TFC {
                this_hash: TFCHash(hash_of(1_000_000 + t as u32)),
                this_height: t,
                points_at_bc_height: if t + 2 < self.tfcs { t } else { 0 }, // resolves late
                ..TFC::default()
            });
        }
        r.mempool_tx_strings = (0..self.mempool % 3).map(|i| format!("tx{i}")).collect();
        r.bft_recency.my_height = zcash_primitives::bft::BftHeight64(self.tfcs);
        r
    }
}

/// The client's merged picture: each item's newest encoding by key, plus the scalars.
#[derive(Default)]
struct View {
    items: std::collections::HashMap<ItemKeyT, Vec<u8>>,
    scalars: Vec<u8>,
}
type ItemKeyT = (u8, [u8; 32]);

fn scalars_of(r: &ResponseFromZebra) -> Vec<u8> {
    let mut s = r.clone_scalars();
    s.what_block_it_is = BlockId::None;
    s.block_inspection = BlockInspection::None;
    encode(&s).unwrap()
}

impl View {
    fn merge(&mut self, r: &ResponseFromZebra) {
        let mut seen = std::collections::HashSet::new();
        for b in &r.bc_blocks {
            if seen.insert((0, b.this_hash.0)) {
                self.items.insert((0, b.this_hash.0), encode(b).unwrap());
            }
        }
        for t in &r.tfcs {
            self.items.insert((1, t.this_hash.0), encode(t).unwrap());
        }
        self.scalars = scalars_of(r);
    }
    /// Whether every item of `snapshot` is held as `snapshot` has it (first occurrence wins).
    fn covers(&self, snapshot: &ResponseFromZebra) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for b in &snapshot.bc_blocks {
            if seen.insert(b.this_hash.0) && self.items.get(&(0, b.this_hash.0)) != Some(&encode(b).unwrap()) {
                return Err(format!("block at height {} differs", b.this_height));
            }
        }
        for t in &snapshot.tfcs {
            if self.items.get(&(1, t.this_hash.0)) != Some(&encode(t).unwrap()) {
                return Err(format!("TFC {} differs", t.this_height));
            }
        }
        if self.scalars != scalars_of(snapshot) {
            return Err("scalars differ".into());
        }
        Ok(())
    }
}

/// A sequence of chain changes, encoded as deltas and delivered over a lossy, reordering link
/// with lossy acknowledgements: after every update the client applies, its picture is exactly
/// that update's snapshot, the same as a fresh full snapshot would give.
#[test]
fn deltas_merge_to_the_full_snapshot_over_a_lossy_link() {
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut chain = Chain::new();
        let mut enc = DeltaEncoder::new(seed);
        let mut mirror = VizMirror::default();
        let mut view = View::default();
        let mut snapshots: std::collections::HashMap<u64, ResponseFromZebra> = std::collections::HashMap::new();
        let mut in_flight: Vec<VizUpdate> = Vec::new();
        let mut acks: Vec<(u64, u64)> = Vec::new();
        let now = Instant::now();
        let mut applied_n = 0;
        let mut delta_bytes = 0;
        let mut full_bytes = 0;
        for step in 0..300 {
            match rng.next() % 10 {
                0..=3 => chain.grow(),
                4 => chain.fin = (chain.fin + 1 + rng.next() % 3).min(chain.tip().saturating_sub(2)),
                5 => chain.tfcs += 1,
                6 if rng.chance(30) => chain.reorg(1 + (rng.next() % 4) as usize, 1 + (rng.next() % 5) as usize),
                7 => chain.mempool += 1,
                _ => {}
            }
            // the window as the responder computes it: from what the client acknowledged
            let lo = match enc.acked_holds() {
                Some(ClientHolds { bc_tip_height: tip, bc_finalized_tip_height: fin, .. }) => (if fin > 0 { tip.min(fin) } else { tip }).min(chain.fin),
                None => chain.tip().saturating_sub(30),
            };
            let snapshot = chain.snapshot(lo);
            if let Some(update) = enc.encode(&snapshot, &[], step % 50 == 0, now) {
                let bytes = encode(&update).unwrap().len();
                delta_bytes += bytes;
                full_bytes += encode(&chain.snapshot(chain.tip().saturating_sub(30))).unwrap().len();
                enc.note_sent(update.seq, bytes, now);
                snapshots.insert(update.seq, snapshot);
                if !rng.chance(20) {
                    in_flight.push(update);
                }
            }
            // deliver some, in any order
            while !in_flight.is_empty() && rng.chance(60) {
                let i = (rng.next() as usize) % in_flight.len();
                let update = roundtrip(&in_flight.swap_remove(i));
                let seq = update.seq;
                if let Some(response) = mirror.apply(update) {
                    view.merge(&response);
                    view.covers(&snapshots[&seq]).unwrap_or_else(|e| panic!("seed {seed} step {step} seq {seq}: {e}"));
                    applied_n += 1;
                }
                if !rng.chance(30) {
                    acks.push(mirror.position());
                }
            }
            while !acks.is_empty() && rng.chance(50) {
                let i = (rng.next() as usize) % acks.len();
                let (stream, seq) = acks.swap_remove(i);
                enc.on_ack(stream, seq);
            }
        }
        // a clean finish: the newest picture arrives
        let snapshot = chain.snapshot(0);
        let update = enc.encode(&snapshot, &[], true, now).unwrap();
        view.merge(&mirror.apply(roundtrip(&update)).expect("the newest update applies"));
        view.covers(&snapshot).unwrap();
        assert!(applied_n > 20, "seed {seed}: only {applied_n} updates applied");
        assert!(delta_bytes * 3 < full_bytes, "seed {seed}: deltas {delta_bytes} B vs snapshots {full_bytes} B");
    }
}

fn block_heights(update: &VizUpdate) -> Vec<(u64, bool)> {
    update.bc_blocks.iter().map(|b| (b.this_height, b.is_best_chain)).collect()
}

/// A reorganization sends the new branch from the fork point, and the old branch's blocks again
/// with their changed flags; nothing below the fork.
#[test]
fn reorg_sends_from_the_fork_point() {
    let now = Instant::now();
    let mut chain = Chain::new(); // heights 0..=39
    chain.fin = 30;
    let mut enc = DeltaEncoder::new(1);
    let mut mirror = VizMirror::default();
    let first = enc.encode(&chain.snapshot(0), &[], false, now).unwrap();
    assert_eq!(first.base, 0);
    assert_eq!(first.bc_blocks.len(), 40);
    mirror.apply(first).unwrap();
    let (stream, seq) = mirror.position();
    assert!(enc.on_ack(stream, seq));
    let holds = enc.acked_holds().unwrap();
    assert_eq!((holds.bc_tip_height, holds.bc_tip_hash, holds.bc_finalized_tip_height), (39, Some(hash_of(chain.best[39])), 30));
    // nothing changed: nothing to send, unless asked to
    assert!(enc.encode(&chain.snapshot(30), &[], false, now).is_none());
    let keepalive = enc.encode(&chain.snapshot(30), &[], true, now).unwrap();
    assert!(keepalive.bc_blocks.is_empty() && keepalive.tfcs.is_empty() && keepalive.parts.is_empty());
    assert_eq!(keepalive.base, seq);
    // fork at 36: 37..=39 leave the best chain, a new branch 37..=40 replaces them
    chain.reorg(3, 4);
    let update = enc.encode(&chain.snapshot(30), &[], false, now).unwrap();
    assert_eq!(update.base, seq);
    let mut got = block_heights(&update);
    got.sort();
    assert_eq!(got, vec![(37, false), (37, true), (38, false), (38, true), (39, false), (39, true), (40, true)]);
    let response = mirror.apply(update).unwrap();
    assert_eq!(response.bc_tip_height, 40);
    assert_eq!(response.bc_finalized_tip_height, 30, "scalars are filled in from what is held");
}

/// A client the node knows nothing of, or one on another stream, gets a full snapshot.
#[test]
fn unknown_client_state_gets_a_full_snapshot() {
    let now = Instant::now();
    let chain = Chain::new();
    let mut enc = DeltaEncoder::new(1);
    let full = enc.encode(&chain.snapshot(0), &[], false, now).unwrap();
    // not acknowledged yet: the next update is full again
    let again = enc.encode(&chain.snapshot(0), &[], false, now).unwrap();
    assert_eq!((again.base, again.bc_blocks.len()), (0, 40));
    assert!(enc.on_ack(1, full.seq));
    assert!(enc.encode(&chain.snapshot(0), &[], false, now).is_none());
    // an acknowledgement of another stream: the client holds something else
    assert!(!enc.on_ack(99, 3));
    let reset = enc.encode(&chain.snapshot(0), &[], false, now).unwrap();
    assert_eq!((reset.base, reset.bc_blocks.len()), (0, 40));
    // a stale acknowledgement from before the reset changes nothing
    assert!(!enc.on_ack(1, full.seq));
    // a client that holds the old stream drops nothing it needs: base 0 applies over anything
    let mut mirror = VizMirror::default();
    assert!(mirror.apply(full.clone()).is_some());
    assert!(mirror.apply(full).is_none(), "an update applies once");
    assert!(mirror.apply(reset).is_some());
}

/// The inspection part is sent when asked for again, even unchanged.
#[test]
fn forced_inspection_is_resent() {
    let now = Instant::now();
    let mut r = full_response();
    let mut enc = DeltaEncoder::new(1);
    let first = enc.encode(&r, &[], false, now).unwrap();
    enc.on_ack(1, first.seq);
    r.reset_blocks = false;
    assert!(enc.encode(&r, &[], false, now).is_none());
    let forced = enc.encode(&r, &[INSPECTION_KEY], false, now).unwrap();
    assert!(matches!(forced.parts.as_slice(), [VizPart::Inspection(BlockId::Bft(_), BlockInspection::Pow(_))]));
}

/// A burst of changes goes out as one update, then nothing until the minimum interval passes;
/// a full in-flight budget holds updates back; an idle subscription only refreshes and keeps alive.
#[test]
fn pacer_coalesces_bursts() {
    let t0 = Instant::now();
    let mut pacer = PushPacer::new();
    assert_eq!(pacer.next(t0, 0), PushStep::Snapshot { always: true });
    pacer.did_read(t0, true);
    let mut sends = 0;
    let mut t = t0;
    for i in 0..10 {
        // ten changes within 50 ms
        t = t0 + Duration::from_millis(5 * i);
        pacer.mark_dirty();
        if let PushStep::Snapshot { .. } = pacer.next(t, 0) {
            sends += 1;
            pacer.did_read(t, true);
        }
    }
    assert_eq!(sends, 0, "nothing within the minimum interval");
    assert_eq!(pacer.next(t, 0), PushStep::WaitUntil(t0 + VIZ_MIN_INTERVAL));
    let gate = t0 + VIZ_MIN_INTERVAL;
    assert_eq!(pacer.next(gate, 0), PushStep::Snapshot { always: false });
    assert!(matches!(pacer.next(gate, VIZ_IN_FLIGHT_BUDGET), PushStep::WaitUntil(_)), "budget full");
    pacer.did_read(gate, true);
    // idle: wait for the refresh
    assert_eq!(pacer.next(gate, 0), PushStep::WaitUntil(gate + VIZ_REFRESH));
    pacer.did_read(gate + VIZ_REFRESH, false);
    // keepalive once VIZ_KEEPALIVE passes with nothing sent
    let late = gate + VIZ_KEEPALIVE;
    assert_eq!(pacer.next(late, 0), PushStep::Snapshot { always: true });
}

/// Undelivered responses folded together keep every block once, the newer version.
#[test]
fn absorb_keeps_newest_versions() {
    let mut older = ResponseFromZebra::_0();
    older.bc_blocks.push(BcBlock { this_hash: BlockHash(hash_of(1)), this_height: 1, ..BcBlock::default() });
    older.bc_blocks.push(BcBlock { this_hash: BlockHash(hash_of(2)), this_height: 2, ..BcBlock::default() });
    older.what_block_it_is = BlockId::Pow(BlockHash(hash_of(1)));
    let mut newer = ResponseFromZebra::_0();
    newer.bc_tip_height = 9;
    newer.bc_blocks.push(BcBlock { this_hash: BlockHash(hash_of(2)), this_height: 2, is_finalized: true, ..BcBlock::default() });
    older.absorb(newer);
    assert_eq!(older.bc_tip_height, 9);
    assert_eq!(older.bc_blocks.len(), 2);
    assert!(older.bc_blocks[1].is_finalized);
    assert_eq!(older.what_block_it_is, BlockId::Pow(BlockHash(hash_of(1))));
}
