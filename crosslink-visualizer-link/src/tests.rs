use super::*;
use zcash_primitives::bft::{BftHeight, BftHeight64, ConflictingQuorum, FinalizerRecencyStatus, TFCHash, TMSig};
use zcash_primitives::block::BlockHash;
use zcash_primitives::transaction::TxId;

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
    r.instr_failed.push((3, "bad".into()));
    r.pos_tip_signers.push(PubKeyID(h(15)));
    r.bc_tip_roster.push(WalletRosterMember {
        pub_key: PubKeyID(h(16)),
        voting_power: 42,
        txids: vec![StakeTxId { txid: TxId::from_bytes(h(17)), zats: 7 }],
        finalizer_address: Some(FinalizerAddress { pub_key: PubKeyID(h(18)), sig: TMSig([0xab; 64]) }),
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
        ClientMsg::Viz(RequestToZebra::_0()),
        ClientMsg::Control(ControlCmd::SetBftPause(true)),
        ClientMsg::Control(ControlCmd::SetMining(false)),
        ClientMsg::Control(ControlCmd::LoadTestFormat(vec![0, 1, 2, 255])),
        ClientMsg::Control(ControlCmd::ExportChainPrefix),
        ClientMsg::Control(ControlCmd::FinalizerPubKey),
        ClientMsg::Control(ControlCmd::SignFinalizerRewardConversion { bond_key: h(5), amount_zats: 12345 }),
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
        ControlResult::FinalizerRewardConversionSignature { finalizer: PubKeyID(h(2)), signature: [7; 64] },
        ControlResult::Unauthorized,
        ControlResult::Failed("no".into()),
    ];
    let mut msgs = vec![
        NodeMsg::Hello { protocol_version: PROTOCOL_VERSION },
        NodeMsg::Discovery(disc.clone()),
        NodeMsg::Viz(full_response()),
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
            (2, NodeMsg::Viz(r)) => assert_response_eq(&r, &full_response()),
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
