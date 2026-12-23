//! Known answers for the bytes BFT hashes, signs and commits to, recorded from the code as it
//! stands. Every other test of these encodings is a round trip, which a change applied to both
//! directions leaves green; these fail on any byte that moves, so a refactor that keeps the
//! representation keeps them passing, and one that does not is a consensus change.

use super::*;
use super::tests::{member_of, TestRoster};
use std::string::String;

const PK: PubKeyID = PubKeyID([1; 32]);
const VALUE: TFCHash = TFCHash([2; 32]);
const HEIGHT: BftHeight64 = BftHeight64(0x0102_0304_0506_0708);
const ROUND: i32 = 5;
const NIL_NAMESPACE: VoteNamespace = VoteNamespace::NIL;
const NAMESPACE: VoteNamespace = VoteNamespace([9; 32]);
const SIGNER_SEED: [u8; 32] = [7; 32];

fn vote(typ: bool, value: TFCHash) -> Vote {
    Vote { validator_address: PK, value, height: HEIGHT, typ, round: ROUND }
}

// How tenderlink signs a vote, through `bft::scheme`: the vote's bytes and its namespace, nil or not,
// under the vote context. `FatPointerToTFC::validate_signatures` verifies the same bytes.
fn sign_vote(key: &SigningKey, vote: &[u8; 76], namespace: &VoteNamespace) -> scheme::TaggedSignature {
    let signature = scheme::SecretKey::Ed25519(key.clone())
        .sign(VOTE_SIGNATURE_CONTEXT, &namespace.signed_vote_bytes(vote))
        .expect("Ed25519 signs");
    (&signature).into()
}

/// The finalizers of seeds 7 and 8 at roster positions 0 and 1 (equal stakes, so identity
/// descending: ea4a.. then 1398..), each named by its Ed25519 key, which is also its hot key.
fn roster() -> TestRoster {
    [7u8, 8]
        .iter()
        .map(|&seed| {
            let (_, pub_key) = finalizer_key_from_bytes([seed; 32]);
            (pub_key, scheme::PublicKey::Ed25519(pub_key.0))
        })
        .collect()
}

/// Both of `roster` sign, at positions 0 and 1.
fn signed_fat_pointer(namespace: &VoteNamespace) -> FatPointerToTFC {
    let signed = [7u8, 8].iter().enumerate().map(|(position, &seed)| {
        let (key, pub_key) = finalizer_key_from_bytes([seed; 32]);
        let vote = Vote { validator_address: pub_key, ..vote(true, VALUE) };
        (position, sign_vote(&key, &vote.to_bytes(), namespace))
    });
    let certificate = Certificate::from_signers(signed).expect("two increasing positions");
    FatPointerToTFC::from_parts(VALUE, HEIGHT, ROUND as u32, certificate)
}

fn slashfork(bft_certificate_height: BftHeight64) -> SlashForkConfig {
    SlashForkConfig {
        // A fixed height: the staking calendar differs between nightly and featurenet builds, and
        // these bytes must not.
        pow_activation_height: BlockHeight64(20_736),
        bft_certificate_height,
        terminated_finalizers: vec![PubKeyID([3; 32]), PubKeyID([4; 32])],
    }
}

fn header(i: u8) -> BcBlockHeader {
    BcBlockHeader {
        version: 4,
        prev_block: crate::block::BlockHash([i; 32]),
        merkle_root: [i + 1; 32],
        final_sapling_root: [i + 2; 32],
        time: 1_700_000_000 + u32::from(i),
        bits: 0x1f07_ffff,
        nonce: [i + 3; 32],
        solution: vec![i + 4; 16],
    }
}

fn block() -> TFC {
    TFC {
        version: 0,
        height: BftHeight(41),
        previous_block_fat_ptr: signed_fat_pointer(&NIL_NAMESPACE),
        fat_pointer_history_root: [0x77; 32],
        headers: vec![header(0x10), header(0x20)],
        slashforks: vec![slashfork(BftHeight64(5))],
        do_not_include_until_bc_height: BlockHeight64(0x1122_3344_5566_7788),
    }
}

fn serialized(block: &TFC) -> Vec<u8> {
    block.zcash_serialize_to_vec().expect("writing to a Vec never fails")
}

// K1: votes are signed over these 76 bytes; a change forks BFT and voids every stored signature.
#[test]
fn kat_vote_bytes() {
    let prevote = vote(false, VALUE);
    let precommit = vote(true, VALUE);
    assert_eq!(hex::encode(prevote.to_bytes()), "01010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202080706050403020105000000");
    assert_eq!(hex::encode(precommit.to_bytes()), "01010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202080706050403020105000080");
    assert_eq!(hex::encode(vote(false, TFCHash([0; 32])).to_bytes()), "01010101010101010101010101010101010101010101010101010101010101010000000000000000000000000000000000000000000000000000000000000000080706050403020105000000");
    assert_eq!(hex::encode(vote(true, TFCHash([0; 32])).to_bytes()), "01010101010101010101010101010101010101010101010101010101010101010000000000000000000000000000000000000000000000000000000000000000080706050403020105000080");
    for v in [prevote, precommit.clone()] {
        assert_eq!(Vote::from_bytes(&v.to_bytes()), v);
    }

    // A fat pointer carries the precommit less its signer, so its template is those same bytes.
    let template = FatPointerToTFC::from_parts(VALUE, HEIGHT, ROUND as u32, Certificate::EMPTY).get_vote_template();
    assert_eq!(Vote { validator_address: PK, ..template }, precommit);
}

// K2: the tagged Ed25519 signatures a finalizer makes over a vote; their message must not move.
#[test]
fn kat_vote_signatures() {
    let (key, pub_key) = finalizer_key_from_bytes(SIGNER_SEED);
    assert_eq!(hex::encode(pub_key.0), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c");
    let precommit = vote(true, VALUE).to_bytes();
    let prevote = vote(false, VALUE).to_bytes();

    let nil_sig = sign_vote(&key, &precommit, &NIL_NAMESPACE);
    let ns_sig = sign_vote(&key, &precommit, &NAMESPACE);
    assert_eq!(hex::encode(nil_sig.as_bytes()), "018438818ffc954d0ac39507c88017cb8b5427cea5f85d5d9fbdab1dce00810ac8ff11bcfa5ab6da5d63ed8a862cc976c6391f426c156f886782ae506ad1816309");
    assert_eq!(hex::encode(ns_sig.as_bytes()), "01e2951e3369bfe6e7b298bc49571174c8b1dcc7700984fb50e2187d79646ab2a32a2884cfa9e79fd1da23c7961c567bc7f4cbef6854a6f54892fa724605e08103");
    assert_eq!(hex::encode(sign_vote(&key, &prevote, &NIL_NAMESPACE).as_bytes()), "017c51885fc45e5204575940b0b43764cbf39ec67434cb16ce0aa3bad76ccbaab70009c5fa295fb0546be9252dd74e2fd00f7004efe4e69dbd599e30e6cb54670f");

    let public = scheme::PublicKey::Ed25519(pub_key.0);
    let verifies = |namespace: &VoteNamespace, signature: &scheme::TaggedSignature| {
        public.verify_tagged(VOTE_SIGNATURE_CONTEXT, &namespace.signed_vote_bytes(&precommit), signature.as_bytes())
    };
    assert!(verifies(&NIL_NAMESPACE, &nil_sig));
    assert!(verifies(&NAMESPACE, &ns_sig));
    assert!(!verifies(&NIL_NAMESPACE, &ns_sig));
    assert!(!verifies(&NAMESPACE, &nil_sig));
}

// K2, derived without the code under test: K2's namespaced precommit signature is plain Ed25519
// over `0 || len(context) || context || message` (FIPS 205's context encoding, which
// `bft::scheme` uses for Ed25519), the message being K1's precommit bytes then the namespace. The
// vote bytes, context and namespace are written out here, and ed25519_zebra signs them, so this
// holds K2 to the encoding rather than to whatever the code recorded.
#[test]
fn kat_vote_signature_derived_independently() {
    let precommit = hex::decode("01010101010101010101010101010101010101010101010101010101010101010202020202020202020202020202020202020202020202020202020202020202080706050403020105000080").unwrap();
    let context: &[u8] = b"Crosslink/BFT/vote/v1";
    let mut signed = vec![0u8, u8::try_from(context.len()).unwrap()];
    signed.extend_from_slice(context);
    signed.extend_from_slice(&precommit);
    signed.extend_from_slice(&[9; 32]);
    let key = SigningKey::from([7u8; 32]);
    let mut tagged = vec![1u8];
    tagged.extend_from_slice(&<[u8; 64]>::from(key.sign(&signed)));
    assert_eq!(hex::encode(&tagged), "01e2951e3369bfe6e7b298bc49571174c8b1dcc7700984fb50e2187d79646ab2a32a2884cfa9e79fd1da23c7961c567bc7f4cbef6854a6f54892fa724605e08103");
    let precommit: [u8; 76] = precommit.try_into().unwrap();
    assert_eq!(precommit, vote(true, VALUE).to_bytes());
    assert_eq!(sign_vote(&key, &precommit, &NAMESPACE).as_bytes(), &tagged[..]);
}

// K3: a slashfork's bytes are hashed into a TFC and so into finalizer signatures.
#[test]
fn kat_slashfork_bytes() {
    for (rule, expected) in [
        (slashfork(BftHeight64(5)), "005100000000000005000000000000000200000003030303030303030303030303030303030303030303030303030303030303030404040404040404040404040404040404040404040404040404040404040404"),
        (slashfork(SlashForkConfig::NEVER), "0051000000000000ffffffffffffffff0200000003030303030303030303030303030303030303030303030303030303030303030404040404040404040404040404040404040404040404040404040404040404"),
    ] {
        let mut bytes = Vec::new();
        rule.zcash_serialize(&mut bytes).expect("writing to a Vec never fails");
        assert_eq!(hex::encode(&bytes), expected);
        assert_eq!(SlashForkConfig::zcash_deserialize(&bytes[..]).expect("parses"), rule);
    }
}

/// The predecessor history's root is the last 32 bytes, so it is under the hash finalizers sign.
#[test]
fn tfc_ends_with_the_predecessor_history_root() {
    let mut tfc = block();
    let mut expected = serialized(&tfc);
    let root_at = expected.len() - 32;
    assert_eq!(expected[root_at..], tfc.fat_pointer_history_root);
    assert!(TFC::zcash_deserialize(&expected[..expected.len() - 1]).is_err());
    let before = tfc.blake3_hash();
    tfc.fat_pointer_history_root = [11; 32];
    expected[root_at..].copy_from_slice(&[11; 32]);
    assert_eq!(serialized(&tfc), expected);
    assert_eq!(TFC::zcash_deserialize(&expected[..]).unwrap(), tfc);
    assert_ne!(before, tfc.blake3_hash());
}

// K4: the TFC bytes, and the keyed blake3 of them that finalizers vote on. The
// bytes of the parent pointer's signer-bitmap certificate were derived from the previous
// encoding's by hand (each signer's 32-byte identity dropped, the 2-byte count replaced by the
// bitmap; then the bitmap's length byte `02` dropped and the bitmap `03 00` padded with zeros
// to 16 bytes); the hashes over them were recorded from the code.
#[test]
fn kat_tfc_bytes_and_hash() {
    let block = block();
    let bytes = serialized(&block);
    assert_eq!(hex::encode(&bytes), "000000002900000002020202020202020202020202020202020202020202020202020202020202020807060504030201050000800300000000000000000000000000000001ce7a660982dd743965eed8c4ef3f686decccd6a017944f7d224ca49dc4722681f3c4daf5baeffacf72d45ea7bd6635101fe70dd68b8f748f1a47f6133f3c790d017be383befc13e6fb2b5a78ffd9298eae88d0e033cc8259bbe27e7bd135effb7bd7e1978cff7311a0d51d11f0ebddf73c36dad363afd147d1b15479f346702f0300000000020000000400000010101010101010101010101010101010101010101010101010101010101010101111111111111111111111111111111111111111111111111111111111111111121212121212121212121212121212121212121212121212121212121212121210f15365ffff071f131313131313131313131313131313131313131313131313131313131313131310141414141414141414141414141414140400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f232323232323232323232323232323232323232323232323232323232323232310242424242424242424242424242424240100510000000000000500000000000000020000000303030303030303030303030303030303030303030303030303030303030303040404040404040404040404040404040404040404040404040404040404040488776655443322117777777777777777777777777777777777777777777777777777777777777777");
    assert_eq!(hex::encode(block.blake3_hash().0), "18e2c6c5719c31487f062075c9ebcaba41a968b689e22ebea53eb989289e572f");
    assert_eq!(TFC::zcash_deserialize(&bytes[..]).expect("parses"), block);
}

// K4: a PoW header's bytes, exactly the sha256d input; the bytes a block starts with, which add
// its fat pointer (`bft_info`, then the signer bitmap and the signatures); and the PoW block hash.
#[test]
fn kat_pow_header_bytes_and_hash() {
    let pointer = signed_fat_pointer(&NIL_NAMESPACE);
    let header = header(0x20);
    let mut bytes = Vec::new();
    crate::block::BlockHeader::write_data(&header, &mut bytes).expect("writing to a Vec never fails");
    assert_eq!(hex::encode(&bytes), "0400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f23232323232323232323232323232323232323232323232323232323232323231024242424242424242424242424242424");
    let mut block_prefix = bytes.clone();
    pointer.zcash_serialize(&mut block_prefix).expect("writing to a Vec never fails");
    assert_eq!(hex::encode(&block_prefix), "0400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f2323232323232323232323232323232323232323232323232323232323232323102424242424242424242424242424242402020202020202020202020202020202020202020202020202020202020202020807060504030201050000800300000000000000000000000000000001ce7a660982dd743965eed8c4ef3f686decccd6a017944f7d224ca49dc4722681f3c4daf5baeffacf72d45ea7bd6635101fe70dd68b8f748f1a47f6133f3c790d017be383befc13e6fb2b5a78ffd9298eae88d0e033cc8259bbe27e7bd135effb7bd7e1978cff7311a0d51d11f0ebddf73c36dad363afd147d1b15479f346702f03");
    assert_eq!(hex::encode(crate::block::BlockHash::from_header_data(&header).0), "07765c97aae1d5aef36b655fcfb11ec4df0d98015c9a0535ecef5081f0d36357");
    assert_eq!(crate::block::BlockHeader::read_data(&bytes[..]).expect("parses"), header);
}

// K5: A block citation and a TFC predecessor share the same encoding.
#[test]
fn kat_fat_pointer_bytes() {
    let fat_pointer = signed_fat_pointer(&NIL_NAMESPACE);
    assert!(fat_pointer.validate_signatures_with(&NIL_NAMESPACE, member_of(&roster())));
    let mut bytes = Vec::new();
    fat_pointer.zcash_serialize(&mut bytes).expect("writing to a Vec never fails");
    assert_eq!(hex::encode(&bytes), "02020202020202020202020202020202020202020202020202020202020202020807060504030201050000800300000000000000000000000000000001ce7a660982dd743965eed8c4ef3f686decccd6a017944f7d224ca49dc4722681f3c4daf5baeffacf72d45ea7bd6635101fe70dd68b8f748f1a47f6133f3c790d017be383befc13e6fb2b5a78ffd9298eae88d0e033cc8259bbe27e7bd135effb7bd7e1978cff7311a0d51d11f0ebddf73c36dad363afd147d1b15479f346702f03");
    assert_eq!(fat_pointer.to_bytes(), bytes);
    // The certificate: the 16-byte bitmap with no length before it, 0b11 (positions 0 and 1) in
    // its first byte, then the two tagged signatures with no identity before them.
    assert_eq!(hex::encode(&fat_pointer.certificate.to_bytes()[..16]), "03000000000000000000000000000000");
    assert_eq!(hex::encode(fat_pointer.certificate.signatures()[0].as_bytes()), "01ce7a660982dd743965eed8c4ef3f686decccd6a017944f7d224ca49dc4722681f3c4daf5baeffacf72d45ea7bd6635101fe70dd68b8f748f1a47f6133f3c790d");
    assert_eq!(FatPointerToTFC::zcash_deserialize(&bytes[..]).expect("parses"), fat_pointer);

    // Under a namespace the same votes sign different bytes, so the pointer changes with it.
    let namespaced = signed_fat_pointer(&NAMESPACE);
    assert!(namespaced.validate_signatures_with(&NAMESPACE, member_of(&roster())));
    assert!(!namespaced.validate_signatures_with(&NIL_NAMESPACE, member_of(&roster())));
    assert_eq!(hex::encode(namespaced.to_bytes()), "02020202020202020202020202020202020202020202020202020202020202020807060504030201050000800300000000000000000000000000000001fd6ff0c4e3fe8af6f845cbf29d268bcbfac9275a0849cb569a7b7069b7522006a9da70b5959b799a1e966b914980157b9f3e3de14da28d8eb77eec57915c4c0a015786487c79f28f861ec8347c503f70c4513834a4c54aac6a5f6ab0dee67746b809bcfdedc3f6734adf24e26c95bd78bbd1aa795909ab6f32357dd836375cab08");

    // The null pointer: 44 zero bytes of bft_info, then the all-zero 16-byte bitmap and no
    // signatures.
    assert_eq!(hex::encode(FatPointerToTFC::null().to_bytes()), "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000");
}

// K7: the blake3 keys BFT hashes under; a changed key moves every block hash and proposer choice.
#[test]
fn kat_hash_keys() {
    let keys = HashKeys::default();
    assert_eq!(hex::encode(keys.proposer.0), "1add6a050282ecd445a7749713a7bf5057525a0602049434038ba69203284c0f");
    assert_eq!(hex::encode(keys.value_id.0), "a09ebec7f1d1903199ab690d670dcfd29d0289f9307bdb97d310d9e31bfd811c");
    assert_eq!(hex::encode(keys.connect_contention.0), "ef07d3e2ee4a26232dc0a46c4eedcf51ddece35c054a4632d7464490bd52dce1");
    assert_eq!(hex::encode(keys.proposal_sig.0), "a831ee3090f82e4d8c6f808816cbaa7556822907a3d39b803296089704eb40b6");
}

// K9: a finalizer's hot key signs this message offline to release reward-bank value; a change
// voids every authorization already handed out.
#[test]
fn kat_finalizer_reward_conversion() {
    const CHAIN: [u8; 32] = [6; 32];
    const FINALIZER: PubKeyID = PubKeyID([4; 32]);
    const BOND_KEY: BondKey = BondKey([5; 32]);
    const AMOUNT: u64 = 123_456_789;
    // By hand: the chain id, the identity, the bond key, then 123,456,789 = 0x075bcd15, LE.
    assert_eq!(hex::encode(finalizer_reward_conversion_msg(&CHAIN, FINALIZER, &BOND_KEY, AMOUNT)), "06060606060606060606060606060606060606060606060606060606060606060404040404040404040404040404040404040404040404040404040404040404050505050505050505050505050505050505050505050505050505050505050515cd5b0700000000");
    let key = scheme::SecretKey::derive(scheme::Scheme::MlDsa44Ed25519, &SIGNER_SEED, 0).unwrap();
    let sig = sign_finalizer_reward_conversion(&key, &CHAIN, FINALIZER, &BOND_KEY, AMOUNT).unwrap();
    assert_eq!(sig.as_bytes().len(), 1 + scheme::HYBRID_SIGNATURE_BYTES);
    // Recorded from the code: the hybrid signs deterministically.
    assert_eq!(hex::encode(scheme::hash(sig.as_bytes())), "9ec98a08998e7f25f298d868fe278a4861d7ca038d8c250eafd45e6cabdd6486");
    assert!(verify_finalizer_reward_conversion(&key.public_key(), &CHAIN, FINALIZER, &BOND_KEY, AMOUNT, &sig));
    assert!(!verify_finalizer_reward_conversion(&key.public_key(), &CHAIN, FINALIZER, &BOND_KEY, AMOUNT + 1, &sig));
    assert!(!verify_finalizer_reward_conversion(&key.public_key(), &[7; 32], FINALIZER, &BOND_KEY, AMOUNT, &sig));
    assert!(!verify_finalizer_reward_conversion(&key.public_key(), &CHAIN, PubKeyID([3; 32]), &BOND_KEY, AMOUNT, &sig));
    let other = scheme::SecretKey::derive(scheme::Scheme::MlDsa44Ed25519, &SIGNER_SEED, 1).unwrap();
    assert!(!verify_finalizer_reward_conversion(&other.public_key(), &CHAIN, FINALIZER, &BOND_KEY, AMOUNT, &sig));
}

// K11: the JSON RPC clients, the GUI and stored test fixtures read; a change breaks them silently.
#[test]
fn kat_bft_json() {
    let mut ascending = [0u8; 32];
    for (i, b) in ascending.iter_mut().enumerate() {
        *b = i as u8 + 1;
    }
    assert_eq!(json(&PubKeyID(ascending)), r#""201f1e1d1c1b1a191817161514131211100f0e0d0c0b0a090807060504030201""#);
    assert_eq!(json(&VALUE), r#""0202020202020202020202020202020202020202020202020202020202020202""#);
    assert_eq!(json(&slashfork(BftHeight64(5))), r#"{"pow_activation_height":20736,"bft_certificate_height":5,"terminated_finalizers":["0303030303030303030303030303030303030303030303030303030303030303","0404040404040404040404040404040404040404040404040404040404040404"]}"#);
    assert_eq!(json(&signed_fat_pointer(&NIL_NAMESPACE)), r#"{"vote_for_block_without_finalizer_public_key":[2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,8,7,6,5,4,3,2,1,5,0,0,128],"certificate":{"signers":"03000000000000000000000000000000","signatures":[[1,235,216,165,79,154,173,9,86,116,208,210,63,42,208,14,172,88,222,55,101,97,48,204,190,78,247,229,161,13,174,236,75,133,175,152,215,85,61,73,112,185,243,168,238,29,54,188,131,191,121,223,107,86,204,195,44,186,91,97,229,221,124,204,12],[1,163,203,202,55,198,238,152,15,95,150,54,32,89,109,244,244,63,205,167,179,102,191,34,142,17,232,98,146,7,53,52,157,89,255,50,94,62,92,180,53,79,29,214,248,44,157,38,186,105,103,98,24,1,194,13,109,46,104,164,78,242,212,98,4]]}}"#);
    assert_eq!(json(&ScanBond { pk: BondKey(ascending), initial_val: 1_000_000, create_height: 20_736, create_txid: zcash_protocol::TxId::from_bytes([0xcc; 32]) }), r#"{"pk":"201f1e1d1c1b1a191817161514131211100f0e0d0c0b0a090807060504030201","initial_val":1000000,"create_height":20736,"create_txid":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}"#);
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("serializes")
}
