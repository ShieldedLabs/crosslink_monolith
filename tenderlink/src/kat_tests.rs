// Known-answer tests: the exact bytes of every encoding tenderlink hashes, signs or puts on the
// wire, for fixed inputs. `SliceWrite::write_to` and `to_le_bytes` take their width from the
// field's Rust type, so retyping a field changes these bytes without any other sign. Each expected
// value was recorded from the code as it stood; a mismatch means old signatures, WAL records or
// peers no longer agree with this build. Do not re-record one without knowing why it moved.
use super::*;
use zcash_primitives::bft::{TFCHash, Vote, VoteNamespace};

const KAT_HEIGHT: BftHeight64 = BftHeight64(0x0102_0304_0506_0708);
const KAT_NAMESPACE: VoteNamespace = VoteNamespace([9; 32]);

fn kat_key() -> SigningKey { SigningKey::from([7u8; 32]) }
fn kat_pub_key(key: &SigningKey) -> PubKeyID { PubKeyID(VerificationKeyBytes::from(key).into()) }

fn kat(label: &str, actual: &[u8], expected: &str) {
    assert_eq!(hex::encode(actual), expected, "{label}");
}

fn kat_roster(stakes: &[u64]) -> Vec<SortedRosterMember> {
    let mut cumulative_stake = 0;
    stakes.iter().enumerate().map(|(i, &stake)| {
        cumulative_stake += stake;
        SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([i as u8 + 1; 32]).0), key_version: 0, pub_key: PubKeyID([i as u8 + 1; 32]), stake, cumulative_stake }
    }).collect()
}

fn kat_address() -> STPAddress {
    STPAddress {
        ip:     Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0x0102, 0x0304),
        port:   13001,
        magic1: CRYPTO_MAGIC,
        key:    vec![0x44; 32],
    }
}

// The attestation hashes are computed inline in the packet loop (lib.rs, ID_HELLO and
// PEER_ATTESTATIONS handling), not by a function a test can call. These copies read the same
// fields the same way, so they pin the fields' widths, not the loop's expressions.
fn kat_id_hello_hash(handshake_hash: &[u8; 64]) -> [u8; 32] {
    HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello STP Handshake Hash").finalize().into()).hash(&handshake_hash[..])
}
fn kat_id_hello_ack_hash(handshake_hash: &[u8; 64]) -> [u8; 32] {
    HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello-Ack STP Handshake Hash").finalize().into()).hash(&handshake_hash[..])
}
fn kat_one_party_attestation_hash(issued: u64, expiry: u64, addr: &STPAddress, attestee: PubKeyID, attester: PubKeyID) -> [u8; 32] {
    let mut hasher = HashKey(blake3::Hasher::new_derive_key("Tenderlink One Party Signed Peer Attestation").finalize().into()).hasher();
    hasher.update(&issued.to_le_bytes()[..]);
    hasher.update(&expiry.to_le_bytes()[..]);
    hasher.update(&addr.ip.octets()[..]);
    hasher.update(&addr.port.to_le_bytes()[..]);
    hasher.update(&addr.magic1.to_le_bytes()[..]);
    hasher.update(&addr.key[..]);
    hasher.update(&attestee.0[..]);
    hasher.update(&attester.0[..]);
    *hasher.finalize().as_bytes()
}
fn kat_two_party_attestation_hash(attester_sig: &TMSig) -> [u8; 32] {
    HashKey(blake3::Hasher::new_derive_key("Tenderlink Two Party Signed Peer Attestation").finalize().into()).hash(&attester_sig.0[..])
}

/// K1: the 76 bytes a finalizer signs for a vote, nil and value, for both steps. Every stored and
/// gossiped vote signature is over these; zcash_primitives' `Vote::to_bytes`, which checks fat
/// pointers, must build the same bytes.
#[test]
fn kat_vote_sign_datas() {
    let pub_key = PubKeyID([1; 32]);
    let value_id = ValueId([2; 32]);
    for (is_precommit, no_hex, yes_hex) in [
        (false, "01010101010101010101010101010101010101010101010101010101010101010000000000000000000000000000000000000000000000000000000000000000080706050403020105000000",
                "01010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202080706050403020105000000"),
        (true,  "01010101010101010101010101010101010101010101010101010101010101010000000000000000000000000000000000000000000000000000000000000000080706050403020105000080",
                "01010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202080706050403020105000080"),
    ] {
        let [no, yes] = make_vote_sign_datas(pub_key, is_precommit, KAT_HEIGHT, 5, value_id);
        kat(&format!("vote nil precommit={is_precommit}"), &no, no_hex);
        kat(&format!("vote yes precommit={is_precommit}"), &yes, yes_hex);
        for (data, value) in [(no, TFCHash([0; 32])), (yes, TFCHash::from(value_id))] {
            let vote = Vote { validator_address: pub_key, value, height: KAT_HEIGHT, typ: is_precommit, round: 5 };
            assert_eq!(data, vote.to_bytes(), "tenderlink and zcash_primitives disagree on a vote's bytes (precommit={is_precommit})");
        }
    }
}

/// K1: a vote's signature, with and without a vote namespace, and the whole one-vote packet. A
/// changed signature means finalizers no longer verify each other's votes.
#[test]
fn kat_vote_packet() {
    let key = kat_key();
    let value_id = ValueId([2; 32]);
    let [_, yes] = make_vote_sign_datas(kat_pub_key(&key), true, KAT_HEIGHT, 5, value_id);
    kat("vote sig, nil namespace", &sign_with_namespace(&key, &yes, &VoteNamespace::NIL), "8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e08");
    kat("vote sig, namespace [9;32]", &sign_with_namespace(&key, &yes, &KAT_NAMESPACE), "fce080381c24da00084e28505a5e823b57a6567c6a25b112bac86444a3bbf3de53d117d4266c2d7f5a889a9e1c139a03a091b35abe9d1fe798fdc8206329d00e");
    kat("vote packet precommit yes", &vote_packet(&key, 3, true, KAT_HEIGHT, 5, value_id, &KAT_NAMESPACE), "89000105000000080706050403020102020202020202020202020202020202020202020202020202020202020202020300fce080381c24da00084e28505a5e823b57a6567c6a25b112bac86444a3bbf3de53d117d4266c2d7f5a889a9e1c139a03a091b35abe9d1fe798fdc8206329d00e");
    kat("vote packet prevote nil", &vote_packet(&key, 3, false, KAT_HEIGHT, 5, ValueId::NIL, &KAT_NAMESPACE), "88010005000000080706050403020100000000000000000000000000000000000000000000000000000000000000000300d0df7c78e102af88c08f6e957f0be4c0dd21623b72d52249706bb8b91e934163b2407b845a864a143406f96a8c5b74a1dc5d506e2ae82a6ff03f86ecf907bd0e");
}

/// K7: the keys every node derives its hashes from. A changed key moves every proposer choice and
/// every value id, so the network forks.
#[test]
fn kat_hash_keys() {
    let hash_keys = HashKeys::default();
    kat("HashKeys.proposer",           &hash_keys.proposer.0,           "1add6a050282ecd445a7749713a7bf5057525a0602049434038ba69203284c0f");
    kat("HashKeys.value_id",           &hash_keys.value_id.0,           "a09ebec7f1d1903199ab690d670dcfd29d0289f9307bdb97d310d9e31bfd811c");
    kat("HashKeys.connect_contention", &hash_keys.connect_contention.0, "ef07d3e2ee4a26232dc0a46c4eedcf51ddece35c054a4632d7464490bd52dce1");
    kat("HashKeys.proposal_sig",       &hash_keys.proposal_sig.0,       "a831ee3090f82e4d8c6f808816cbaa7556822907a3d39b803296089704eb40b6");
}

/// K7: who proposes each height and round. Every node must pick the same proposer, so the choice
/// cannot move between builds.
#[test]
fn kat_proposer() {
    let hash_keys = HashKeys::default();
    let distinct = kat_roster(&[1000, 2000, 3000, 4000]);
    let tied     = kat_roster(&[5000, 5000, 5000, 5000]);
    let heights_rounds = [(0u64, 0u32), (1, 0), (1, 3), (1000, 7)];
    // The hash the choice is made from, as `proposer_from_height_round` computes it inline.
    for ((h, r), expected) in heights_rounds.into_iter().zip([
        "47644f11f906c095d0899715a64bb5342d3b8c70d5aa50c6ca4169f70f50140a",
        "9cf107e58728a2bd172353855526c6e27493d4829e36ce1f17f42714e7b0331c",
        "08e2b455627d69a3e26f402d7c61a41d105d61f5c38cd996043f51b7d5f55895",
        "90adc0809bb568e0a7aad9fef1edf0c3f2fbf7710bf5a9375eb142cd6a79758e",
    ]) {
        let hash = hash_keys.proposer.hasher().update(&u64::to_le_bytes(h)).update(&u32::to_le_bytes(r)).finalize();
        kat(&format!("proposer hash h={h} r={r}"), hash.as_bytes(), expected);
    }
    let mut chosen = Vec::new();
    for (roster, cap) in [(&distinct, 100), (&tied, 100), (&distinct, 3), (&tied, 3)] {
        for (h, r) in heights_rounds {
            let i = proposer_index(&hash_keys, roster, cap, BftHeight64(h), r).unwrap();
            assert_eq!(TMState::proposer_from_height_round(&hash_keys, roster, cap, BftHeight64(h), r), (Some(i), roster[i].pub_key));
            chosen.push(i as u8);
        }
    }
    // distinct cap 100, tied cap 100, distinct cap 3, tied cap 3; four (h, r) each.
    kat("proposer indices", &chosen, "03020302010103030102020201000001");
}

/// K7: the fat pointer a decision carries: the signed vote bytes without the key, then the
/// certificate: the 16-byte signer bitmap with no length before it (positions 0 and 3, so 0x09
/// then fifteen zero bytes; derived by hand from the previous encoding's `0d 09` and twelve zero
/// bytes), and each precommit's tagged signature in roster order. zcash_primitives reads and
/// checks it as these bytes.
#[test]
fn kat_round_data_to_fat_pointer() {
    let roster = kat_roster(&[1, 1, 1, 1]);
    let proposal_id = ValueId([3; 32]);
    let mut rd = RoundData {
        height: KAT_HEIGHT, round: 5, proposal_id,
        msg_val_sigs: vec![[(ValueId::NIL, TMSig::NIL); 2]; 4],
        msg_nil_sigs: vec![[TMSig::NIL; 2]; 4],
        roster: roster.clone(),
        active_roster_max_n: 100,
        ..RoundData::EMPTY
    };
    // 0 and 3 precommit the proposal, 1 precommits another value, 2 only prevotes it.
    rd.msg_val_sigs[3][1] = (proposal_id,     TMSig([0xd3; 64]));
    rd.msg_val_sigs[0][1] = (proposal_id,     TMSig([0xd0; 64]));
    rd.msg_val_sigs[1][1] = (ValueId([4; 32]), TMSig([0xd1; 64]));
    rd.msg_val_sigs[2][0] = (proposal_id,     TMSig([0xd2; 64]));
    let fat_pointer = round_data_to_fat_pointer(&rd, &roster);
    kat("fat pointer vote bytes", &fat_pointer.vote_for_block_without_finalizer_public_key, "0303030303030303030303030303030303030303030303030303030303030303080706050403020105000080");
    assert_eq!(fat_pointer.certificate.positions().collect::<Vec<_>>(), vec![0, 3]);
    kat("fat pointer bytes", &fat_pointer.to_bytes(), "03030303030303030303030303030303030303030303030303030303030303030807060504030201050000800900000000000000000000000000000001d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d001d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3");
    let expected = FatPointerToTFC::from_parts(TFCHash::from(proposal_id), KAT_HEIGHT, 5, fat_pointer.certificate.clone());
    assert_eq!(fat_pointer.to_bytes(), expected.to_bytes(), "tenderlink and zcash_primitives disagree on a fat pointer");
    let votes = fat_pointer.votes(|i| roster.get(i).map(|m| (m.pub_key, ()))).expect("every signer is in the roster");
    assert_eq!(votes.iter().map(|(vote, _, _)| vote.validator_address).collect::<Vec<_>>(), vec![roster[0].pub_key, roster[3].pub_key]);
    for (vote, _, _) in votes {
        assert_eq!(vote.to_bytes(), make_vote_sign_datas(vote.validator_address, true, KAT_HEIGHT, 5, proposal_id)[1]);
    }
}

/// K8: the 56-byte header each proposal chunk starts with, which the proposer signs. A valid
/// round of -1 goes out as u32::MAX. Stored chunk signatures are over these bytes.
#[test]
fn kat_proposal_chunk_header() {
    for (valid_round, expected) in [
        (-1i64, "443322111027000007000000ffffffff08070605040302010303030303030303030303030303030303030303030303030303030303030303"),
        (3,     "4433221110270000070000000300000008070605040302010303030303030303030303030303030303030303030303030303030303030303"),
    ] {
        let hdr = PacketProposalChunkHeader {
            chunk_i: 0x1122_3344, proposal_size: 0x0000_2710, round: 7, valid_round, height: KAT_HEIGHT, proposal_id: ValueId([3; 32]),
        };
        let mut buf = [0u8; 128];
        let n = hdr.write_to(&mut buf);
        assert_eq!(n, PacketProposalChunkHeader::SERIALIZED_SIZE);
        kat(&format!("chunk header valid_round={valid_round}"), &buf[..n], expected);
    }
}

/// K8: a proposal's id, and what its proposer signs per chunk and the signatures.
#[test]
fn kat_proposal_chunks() {
    let hash_keys = HashKeys::default();
    let key = kat_key();
    // Two chunks: PROPOSAL_CHUNK_DATA_SIZE (990) bytes, then 10.
    let value: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    let value_id = value_id_of(&hash_keys, &value);
    kat("value_id_of", &value_id.0, "4a6e4817981bf9ba20a8f8aa436c9a14cc49e15db482cccac6490878f98d42ba");
    assert_eq!(value_id, BlockValue(value.clone()).id_from_value(&hash_keys));
    assert_eq!(proposal_chunks_n(value.len()), 2);

    let block_value = BlockValue(value.clone());
    let chunk_0 = proposal_chunk_signed_bytes(&block_value, value_id, KAT_HEIGHT, 7, 3, 0);
    kat("chunk 0 signed bytes, header", &chunk_0[..56], "00000000e8030000070000000300000008070605040302014a6e4817981bf9ba20a8f8aa436c9a14cc49e15db482cccac6490878f98d42ba");
    assert_eq!(&chunk_0[56..], &value[..990]);
    let chunk_1 = proposal_chunk_signed_bytes(&block_value, value_id, KAT_HEIGHT, 7, 3, 1);
    kat("chunk 1 signed bytes", &chunk_1, "01000000e8030000070000000300000008070605040302014a6e4817981bf9ba20a8f8aa436c9a14cc49e15db482cccac6490878f98d42baedeeeff0f1f2f3f4f5f6");

    let sigs = proposal_chunk_sigs(&key, &value, value_id, KAT_HEIGHT, 7, 3, &KAT_NAMESPACE);
    kat("chunk 0 sig", &sigs[0].0, "514621139fd7a4bb34e7aee3a7780b1a4cc6b3cf497b49042f8c1c1b5b5e3c977e7ce1f2f6778f10b8536c33a9673b1fd6887f29384614744f2c5e72ba1b0807");
    kat("chunk 1 sig", &sigs[1].0, "118ec1c274aecc967dfa964f0af586bfbdf737582134c7e9d072ba61e6457fe72aae081e8caa1b701e213f788de0354b3c19a2e78ac96e64efa73d6b3e73a40e");
    assert_eq!(sigs[1].0, sign_with_namespace(&key, &chunk_1, &KAT_NAMESPACE));

    let packets = proposal_chunk_packets(&key, &value, value_id, KAT_HEIGHT, 7, 3, &KAT_NAMESPACE, 4);
    assert_eq!(packets.len(), 2);
    kat("chunk packet 1", &packets[1], "c708070605040302010700000001000000e8030000070000000300000008070605040302014a6e4817981bf9ba20a8f8aa436c9a14cc49e15db482cccac6490878f98d42baedeeeff0f1f2f3f4f5f6118ec1c274aecc967dfa964f0af586bfbdf737582134c7e9d072ba61e6457fe72aae081e8caa1b701e213f788de0354b3c19a2e78ac96e64efa73d6b3e73a40e");
    let head = PACKET_HEADER_SIZE + PACKET_STATUS_SIZE;
    assert_eq!(packets[0][..head], packets[1][..head]);
    assert_eq!(packets[0][head..], [&chunk_0[..], &sigs[0].0[..]].concat());
    kat("chunk packet 0, blake3", blake3::hash(&packets[0]).as_bytes(), "05fb5297d8dbfcf7813c203d17938ea74c11b38996e503c186be523ce3b63c09");
}

/// K9: a WAL record with a prevote, a precommit and a proposal, a lock, a valid value and its
/// prevotes, checksum included. Records outlive the build that wrote them and are read back on
/// restart; one that no longer decodes leaves the finalizer free to sign twice.
#[test]
fn kat_wal_encode() {
    let value = BlockValue(vec![0xde, 0xad, 0xbe, 0xef]);
    let wal = Wal {
        height: KAT_HEIGHT,
        msgs: vec![
            WalMsg::Vote { round: 1, is_precommit: false, value_id: ValueId([4; 32]) },
            WalMsg::Vote { round: 1, is_precommit: true,  value_id: ValueId([5; 32]) },
            WalMsg::Proposal { round: 2, valid_round: 1, value: value.clone() },
        ],
        locked: (Some(value.clone()), 1),
        valid: (Some(BlockValue(vec![0x01, 0x02])), 2),
        valid_prevotes: vec![(3, TMSig([0x66; 64]))],
    };
    let bytes = wal.encode();
    kat("wal record", &bytes, "0208070605040302010300000000010000000404040404040404040404040404040404040404040404040404040404040404010100000005050505050505050505050505050505050505050505050505050505050505050202000000010000000000000004000000deadbeef010000000000000004000000deadbeef020000000000000002000000010201000300666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666666665333a8bad57af60f64220da806f23ab0");
    assert_eq!(Wal::decode(&bytes).as_ref(), Some(&wal));
    kat("empty wal record", &Wal::new(KAT_HEIGHT).encode(), "02080706050403020100000000ffffffffffffffffffffffffffffffff00005c5ca769f9953aad6626fbbf19e21ba9");
}

/// K9: a votes packet body with one nil and one value vote. Peers decode votes from these bytes.
#[test]
fn kat_packet_votes() {
    let mut packet = PacketVotes { no_votes_n: 1, yes_votes_n: 1, round: 5, height: KAT_HEIGHT, value_id: ValueId([2; 32]), ..Default::default() };
    packet.votes[0] = PubKeySig { roster_i: 3,      sig: TMSig([0xaa; 64]) };
    packet.votes[1] = PubKeySig { roster_i: 0x0102, sig: TMSig([0xbb; 64]) };
    let mut buf = [0u8; 2048];
    let n = packet.write_to(&mut buf);
    kat("PacketVotes", &buf[..n], "010105000000080706050403020102020202020202020202020202020202020202020202020202020202020202020300aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa0201bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    assert_eq!(PacketVotes::read_from(&mut &buf[..n]), Some(packet));
}

/// The packet header and status block every consensus packet starts with.
#[test]
fn kat_packet_header_and_status() {
    let mut buf = [0u8; 128];
    let mut header = PacketHeader::new::<PACKET_TYPE_PROPOSAL_CHUNK>();
    header.tag |= PACKET_TAG_STATUS_FLAG;
    let mut o = header.write_to(&mut buf);
    let status = PacketStatus { height: KAT_HEIGHT, round: 5 };
    o += status.write_to(&mut buf[o..]);
    assert_eq!(o, PACKET_HEADER_SIZE + PACKET_STATUS_SIZE);
    kat("header + status", &buf[..o], "c7080706050403020105000000");
    assert_eq!(PacketStatus::read_from(&mut &buf[PACKET_HEADER_SIZE..o]), Some(status));
}

/// The HAVE a test sends to ask a node for everything, less its clock-derived sequence number. A
/// HAVE names its own height and round, so it carries no status.
#[test]
fn kat_status_packet_needing_everything() {
    let seq_o = PACKET_HEADER_SIZE;
    for (roster_n, expected) in [
        (4usize, "8a000000000000000008070605040302010500000004000000"),
        (300,    "8a000000000000000008070605040302010500000000010000"),
    ] {
        let mut packet = status_packet_needing_everything(KAT_HEIGHT, 5, roster_n);
        assert_eq!(packet.len(), PACKET_HEADER_SIZE + HAVE_FIXED_SIZE);
        assert_ne!(u64::from_le_bytes(packet[seq_o..seq_o + 8].try_into().unwrap()), 0);
        packet[seq_o..seq_o + 8].fill(0);
        kat(&format!("status_packet_needing_everything roster_n={roster_n}"), &packet, expected);
    }
}

/// A HAVE's fixed part and one round of it, with a partial chunk bitmap, nil votes and one value.
#[test]
fn kat_have_round() {
    let mut buf = [0u8; 512];
    let mut o = write_have_fixed(0x1112_1314_1516_1718, KAT_HEIGHT, 5, 4, 1, &mut buf);
    let mut have = HaveRound::empty(3);
    have.set_chunk(ValueId([3; 32]), 5, 0);
    have.set_chunk(ValueId([3; 32]), 5, 2);
    have.set_vote(0, ValueId::NIL, 1);
    have.set_vote(0, ValueId([4; 32]), 0);
    have.set_vote(0, ValueId([4; 32]), 2);
    have.set_vote(1, ValueId([4; 32]), 3);
    o += have.write_to(4, &mut buf[o..]);
    kat("HAVE", &buf[..o], "181716151413121108070605040302010500000004000100030000000303030303030303030303030303030303030303030303030303030303030303050002000502000104040404040404040404040404040404040404040404040404040404040404040508");
}

/// K13: an STP address as it is attested and relayed: ip, then port and magic1 in one u64, then
/// the key.
#[test]
fn kat_stp_address() {
    let mut buf = [0u8; 128];
    let n = kat_address().write_to(&mut buf);
    assert_eq!(n, STP_ADDRESS_SERIALIZED_SIZE);
    kat("STPAddress", &buf[..n], "20010db8000000000000000001020304c932f9f0a6ac1aa94444444444444444444444444444444444444444444444444444444444444444");
}

/// K13: the ID_HELLO a finalizer sends, and the hashes ID_HELLO and ID_HELLO_ACK sign. A peer that
/// signs other bytes fails ID verification and is disconnected.
#[test]
fn kat_id_hello() {
    let key = kat_key();
    let handshake_hash = [0x5a; 64];
    kat("ID_HELLO hash",     &kat_id_hello_hash(&handshake_hash),     "f667f0e651ed395011acf122722432374d11c272ec1829c367381112ddef4e5f");
    kat("ID_HELLO_ACK hash", &kat_id_hello_ack_hash(&handshake_hash), "bf5c6d19b8d544d6ebd23ae43fe814bc5f0bdbe13bc8813d472102c7da57e60f");
    let packet = id_hello_packet(&key, &handshake_hash);
    kat("id_hello_packet", &packet, "81ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c7edc9302cf6e3a10199ffad4307d692b52827d5f572f9c66a9682ace434dd5101f800b97a6c94794812bb7993a921a14f5e7beedae6c6ef440001c973a11fb0a");
    let verification = PacketIdVerification::read_from(&mut &packet[PACKET_HEADER_SIZE..]).unwrap();
    assert_eq!(verification.pk, kat_pub_key(&key));
    assert!(verification.sig.verify(verification.pk, &kat_id_hello_hash(&handshake_hash)).is_ok());

    let ack = PacketIdVerification { pk: kat_pub_key(&key), sig: TMSig(key.sign(&kat_id_hello_ack_hash(&handshake_hash)).to_bytes()) };
    let mut buf = [0u8; 128];
    let n = ack.write_to(&mut buf);
    kat("PacketIdVerification ack", &buf[..n], "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8c9b9463172c892961caf137a11cdb0a13eda2cc4467866878712adc104634e75a77328720a229515ed3d62609f1bc5d73885526130a62063c24261fcc0b2a03");
}

/// K13: an ID attestation and the peer attestation built from it, with both parties' hashes and
/// signatures. Peers gossip these and check every signature in them.
#[test]
fn kat_attestations() {
    let attester = kat_key();
    let attestee = SigningKey::from([8u8; 32]);
    let (attester_pk, attestee_pk) = (kat_pub_key(&attester), kat_pub_key(&attestee));
    let addr = kat_address();
    let issued: u64 = 1_790_000_000;
    let expiry = issued + 24 * 60 * 60;

    let one_party = kat_one_party_attestation_hash(issued, expiry, &addr, attestee_pk, attester_pk);
    kat("one-party attestation hash", &one_party, "3e8661b504d421975492b0373f3f0c779505d6bc1a0a3e1e5efe56be8980aaef");
    let attester_sig = TMSig(attester.sign(&one_party).to_bytes());
    let two_party = kat_two_party_attestation_hash(&attester_sig);
    kat("two-party attestation hash", &two_party, "341e21f07a2b6bee937f23ae4226397b999b6bb9896af1609f83a008a7813212");
    let attestee_sig = TMSig(attestee.sign(&two_party).to_bytes());

    let id_attestation = PacketIdAttestation { issued, expiry, addr: addr.clone(), sig: attester_sig };
    let mut buf = [0u8; 512];
    let n = id_attestation.write_to(&mut buf);
    kat("PacketIdAttestation", &buf[..n], "20010db8000000000000000001020304c932f9f0a6ac1aa94444444444444444444444444444444444444444444444444444444444444444803bb16a00000000008db26a00000000266c84f164edbe15d97c31a8e8d1c73f530e052d60bfd56a033de70d14b05c876767207abc2ffac6d8654b0b8d3bf8c81ff85635695c7cb8c87925877276ed0a");
    assert_eq!(PacketIdAttestation::read_from(&mut &buf[..n]), Some(id_attestation));

    let peer_attestation = PeerAttestation {
        stp_address: addr, issued, expiry, attester_bft_pk: attester_pk, attestee_bft_pk: attestee_pk, attester_sig, attestee_sig,
    };
    let n = peer_attestation.write_to(&mut buf);
    assert_eq!(n, PEER_ATTESTATION_SERIALIZED_SIZE);
    kat("PeerAttestation", &buf[..n], "20010db8000000000000000001020304c932f9f0a6ac1aa94444444444444444444444444444444444444444444444444444444444444444803bb16a00000000008db26a00000000ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca266c84f164edbe15d97c31a8e8d1c73f530e052d60bfd56a033de70d14b05c876767207abc2ffac6d8654b0b8d3bf8c81ff85635695c7cb8c87925877276ed0a462d69e367a3710a06b789d992b7e05c11a256a0555552f86ddfea1753a1589c2afe57705a18488663ad575d3e1483d9e384b901a4fa6858e1d433c84dd5580f");
    assert_eq!(PeerAttestation::read_from(&mut &buf[..n]), Some(peer_attestation));
}
