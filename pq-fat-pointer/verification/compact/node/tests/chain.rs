use crosslink_compact_node::{
    BftHeight64, Block, Error, Expected, FatPointerToTFC, PubKeyID, VotingAt, VotingRoster,
};
use tenderlink::SortedRosterMember;
use zcash_primitives::bft::{FatPointerSignature, TFCHash, VoteNamespace, ZkCertificate};
use zebra_chain::{
    block::genesis::regtest_genesis_block,
    serialization::{ZcashDeserialize, ZcashSerialize},
};
use zebra_state::new_network::zkp::blincs_identity;

const HEIGHT: BftHeight64 = BftHeight64(0x0807060504030201);
fn data(n: usize) -> VotingRoster {
    let mut cumulative_stake = 0;
    let roster = (0..n)
        .map(|i| {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
            let stake = (1u64 << 37) + (n - i) as u64;
            let row = SortedRosterMember {
                pub_key: PubKeyID(id),
                stake,
                cumulative_stake,
            };
            cumulative_stake += stake;
            row
        })
        .collect();
    VotingRoster {
        roster,
        vote_namespace: VoteNamespace([0x34; 32]),
        strict_quorum: true,
    }
}
fn at(voting: &VotingRoster) -> VotingAt<'_> {
    VotingAt {
        height: HEIGHT,
        voting,
    }
}

// Distinct artificial registry entries. This deliberately cannot sign.
fn key(id: &PubKeyID) -> Option<[u8; 48]> {
    let mut full = [0x65; 48];
    full[..32].copy_from_slice(&id.0);
    Some(full)
}
fn pointer() -> FatPointerToTFC {
    let mut fp = FatPointerToTFC::from_parts(TFCHash([0x56; 32]), HEIGHT, 0x1234567, &[]);
    fp.zk = Some(ZkCertificate {
        bitmap: 3,
        r: [0x91; 32],
        r_b: [0x92; 32],
        entries: None,
        aggregate: None,
    });
    fp
}
fn block(fp: &FatPointerToTFC) -> Block {
    // Exercise the block codec, including the citation in the body. The
    // synthetic block here is a codec fixture with no chain or PoW authority.
    let mut h = (*regtest_genesis_block()).clone();
    std::sync::Arc::make_mut(&mut h.header).version = 5;
    h.fat_pointer_to_tfc = fp.clone();
    let mut encoded = Vec::new();
    h.zcash_serialize(&mut encoded).unwrap();
    let mut reader = encoded.as_slice();
    let decoded = Block::zcash_deserialize(&mut reader).unwrap();
    assert!(reader.is_empty());
    assert_eq!(decoded, h);
    decoded
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|x| format!("{x:02x}")).collect()
}
fn sign(id: PubKeyID) -> FatPointerSignature {
    FatPointerSignature {
        pub_key: id,
        vote_signature: [0x99; 64],
    }
}

#[test]
fn zebra_roundtrip_and_bytes() {
    let roster = data(3);
    let fp = pointer();
    let h = block(&fp);
    let expected = Expected::from_block(&h, at(&roster), key).unwrap();
    let (st, locked) = expected.inputs();
    assert!(locked);
    let bound = expected.bind(st).unwrap();
    let template = &fp.vote_for_block_without_finalizer_public_key;
    let identity = blincs_identity(template, &roster.vote_namespace);
    let mut committed = Vec::new();
    fp.write_committed(&mut committed).unwrap();
    assert_eq!(bound.context.vote.identity(), identity);
    assert_eq!(&st[..32], &roster.vote_namespace.0);
    assert_eq!(&st[32..76], &committed[..44]);
    assert_eq!(&st[76..78], &[3, 0]);
    assert_eq!(&st[78..80], &committed[46..48]);
    assert!(st[80..206].iter().all(|b| *b == 0));
    assert_ne!(&st[206..], &fp.zk.as_ref().unwrap().r_b);
    assert_eq!(st.as_slice(), bincode::serialize(&bound).unwrap());
    let rows: Vec<u8> = roster
        .roster
        .iter()
        .flat_map(|m| {
            key(&m.pub_key)
                .unwrap()
                .into_iter()
                .chain(m.stake.to_le_bytes())
        })
        .collect();
    assert_eq!(compact::standard_root(&rows), bound.roster);
    let fixture = format!(
        "committed\t{}\nrows\t{}\nstatement\t{}\nidentity\t{}\n",
        hex(&committed),
        hex(&rows),
        hex(st),
        hex(&identity)
    );
    if std::env::var_os("SHOW_NODE_FIXTURE").is_some() {
        print!("{fixture}");
    }
    assert_eq!(include_str!("bytes.tsv"), fixture);
}

#[test]
fn pins_all_fields_and_preserves_submitted_bitmap() {
    let state = data(3);
    let fp = pointer();
    let locked = Expected::from_pointer(&fp, at(&state), key).unwrap();
    let free = Expected::for_vote(
        &fp.vote_for_block_without_finalizer_public_key,
        at(&state),
        key,
    )
    .unwrap();
    let (s, _) = locked.inputs();
    assert!(free.bind(s).is_ok());
    for i in 0..238 {
        let mut other = *s;
        other[i] ^= 1;
        assert_eq!(locked.bind(&other), Err(Error::WrongContext));
        assert_eq!(
            compact::matches_expected(free.inputs().0, false, &other),
            (78..206).contains(&i)
        );
        assert!(free.bind(&other).is_err() || (78..206).contains(&i));
    }
    assert!(free.bind(&s[1..]).is_err());
    let mut longer = s.to_vec();
    longer.push(0);
    assert!(locked.bind(&longer).is_err());
    let mut changed = *s;
    changed[78] = 5;
    assert_eq!(free.bind(&changed).unwrap().context.bitmap[0], 5);
    assert_eq!(locked.bind(&changed), Err(Error::WrongContext));
    changed[78] = 8;
    assert_eq!(free.bind(&changed), Err(Error::InvalidBitmap));
    let mut old = block(&fp);
    std::sync::Arc::make_mut(&mut old.header).version = 4;
    assert_eq!(
        Expected::from_block(&old, at(&state), key).unwrap_err(),
        Error::UnsupportedCertificate
    );
}

#[test]
fn signer_lists_map_to_roster_order_and_never_override_the_block() {
    let state = data(1024);
    let mut fp = pointer();
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::UnsupportedCertificate
    );
    fp.signatures = vec![
        sign(state.roster[1023].pub_key),
        sign(state.roster[1].pub_key),
    ];
    assert!(Expected::from_pointer(&fp, at(&state), key).is_err());
    fp.zk = None;
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::OutOfOrderSigner
    );
    fp.signatures.reverse();
    let context = Expected::from_block(&block(&fp), at(&state), key).unwrap();
    let (wire, locked) = context.inputs();
    assert!(locked);
    assert_eq!(wire[78], 2);
    assert_eq!(wire[205], 128);
    assert_eq!(context.bind(wire).unwrap().context.seats, 1024);
    // Context binding alone has no quorum or signature authority.
    fp.signatures.push(fp.signatures[0].clone());
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::DuplicateSigner
    );
    fp.signatures = vec![sign(PubKeyID([0xff; 32]))];
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::UnknownSigner
    );
    fp.signatures.clear();
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::InvalidBitmap
    );
}

#[test]
fn rejects_unavailable_and_malformed_snapshots() {
    let mut state = data(3);
    let fp = pointer();
    let other = VotingAt {
        height: BftHeight64(77),
        voting: &state,
    };
    assert_eq!(
        Expected::from_pointer(&fp, other, key).unwrap_err(),
        Error::WrongSnapshot
    );
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), |_| None).unwrap_err(),
        Error::MissingKey
    );
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), |_| Some([1; 48])).unwrap_err(),
        Error::InvalidRoster
    );
    for n in [0, 1025] {
        assert_eq!(
            Expected::from_pointer(&fp, at(&data(n)), key).unwrap_err(),
            Error::UnsupportedRoster
        );
    }
    let mut changed = pointer();
    changed.zk.as_mut().unwrap().bitmap = 8;
    assert_eq!(
        Expected::from_pointer(&changed, at(&state), key).unwrap_err(),
        Error::InvalidBitmap
    );
    changed.vote_for_block_without_finalizer_public_key[43] &= 0x7f;
    assert_eq!(
        Expected::from_pointer(&changed, at(&state), key).unwrap_err(),
        Error::InvalidVote
    );
    state.strict_quorum = false;
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::UnsupportedQuorumRule
    );
    state.strict_quorum = true;
    state.roster[1].stake = 0;
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::InvalidRoster
    );
    state.roster[1].stake = u64::MAX;
    assert!(Expected::from_pointer(&fp, at(&state), key).is_ok());
    state.roster[1].pub_key = state.roster[0].pub_key;
    assert_eq!(
        Expected::from_pointer(&fp, at(&state), key).unwrap_err(),
        Error::InvalidRoster
    );
}
