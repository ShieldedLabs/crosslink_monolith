//! Known answers for the bytes BFT hashes, signs and commits to, recorded from the code as it
//! stands. Every other test of these encodings is a round trip, which a change applied to both
//! directions leaves green; these fail on any byte that moves, so a refactor that keeps the
//! representation keeps them passing, and one that does not is a consensus change.

use super::*;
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

// Tenderlink's `sign_with_namespace`, the path every vote is signed by: the namespace is appended
// to the vote bytes unless it is nil. `TMSig::verify_with_namespace` and
// `FatPointerToTFC::validate_signatures` verify against the same bytes.
fn sign_with_namespace(key: &SigningKey, data: &[u8], namespace: &VoteNamespace) -> [u8; 64] {
    if *namespace == NIL_NAMESPACE { key.sign(data).to_bytes() } else { key.sign(&[data, &namespace.0[..]].concat()).to_bytes() }
}

fn signed_fat_pointer(namespace: &VoteNamespace) -> FatPointerToTFC {
    let signatures: Vec<FatPointerSignature> = [7u8, 8]
        .iter()
        .map(|&seed| {
            let (key, pub_key) = finalizer_key_from_bytes([seed; 32]);
            let vote = Vote { validator_address: pub_key, ..vote(true, VALUE) };
            FatPointerSignature { pub_key, vote_signature: sign_with_namespace(&key, &vote.to_bytes(), namespace) }
        })
        .collect();
    FatPointerToTFC::from_parts(VALUE, HEIGHT, ROUND as u32, &signatures)
}

fn slashfork(bft_certificate_height: BftHeight64) -> SlashForkConfig {
    SlashForkConfig {
        pow_activation_height: BlockHeight64(2 * crate::transaction::STAKING_PERIOD as u64),
        bft_certificate_height,
        terminated_finalizers: vec![PubKeyID([3; 32]), PubKeyID([4; 32])],
    }
}

fn header(i: u8, fat_pointer_to_tfc: FatPointerToTFC) -> BcBlockHeader {
    BcBlockHeader {
        version: 4,
        prev_block: crate::block::BlockHash([i; 32]),
        merkle_root: [i + 1; 32],
        final_sapling_root: [i + 2; 32],
        time: 1_700_000_000 + u32::from(i),
        bits: 0x1f07_ffff,
        nonce: [i + 3; 32],
        solution: vec![i + 4; 16],
        fat_pointer_to_tfc,
    }
}

fn block(version: u32) -> TFC {
    let v2 = version >= 2;
    TFC {
        version,
        height: BftHeight(41),
        previous_block_fat_ptr: signed_fat_pointer(&NIL_NAMESPACE),
        headers: vec![header(0x10, FatPointerToTFC::null()), header(0x20, signed_fat_pointer(&NIL_NAMESPACE))],
        slashforks: if v2 { vec![slashfork(BftHeight64(5))] } else { vec![] },
        do_not_include_until_bc_height: BlockHeight64(if v2 { 0x1122_3344_5566_7788 } else { 0 }),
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
    let template = FatPointerToTFC::from_parts(VALUE, HEIGHT, ROUND as u32, &[]).get_vote_template();
    assert_eq!(Vote { validator_address: PK, ..template }, precommit);
}

// K2: the ed25519 signatures a finalizer makes over a vote; their message must not move.
#[test]
fn kat_vote_signatures() {
    let (key, pub_key) = finalizer_key_from_bytes(SIGNER_SEED);
    assert_eq!(hex::encode(pub_key.0), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c");
    let precommit = vote(true, VALUE).to_bytes();
    let prevote = vote(false, VALUE).to_bytes();

    let nil_sig = sign_with_namespace(&key, &precommit, &NIL_NAMESPACE);
    let ns_sig = sign_with_namespace(&key, &precommit, &NAMESPACE);
    assert_eq!(hex::encode(nil_sig), "9107af48f22f762de686fd2eaa36afe5260f2d235f745376b9ff66118c3b499c423c60a45e1d8acbe017eb44763b9f9f72c7d8f10d0eb43c1903262375edcb0d");
    assert_eq!(hex::encode(ns_sig), "86f06c0aff157856784e9605e01fd3b5669998b4017b66215711801b5408bed3f484daf02ee8920fd29786e64c1e268dba7bb4050907d0659297dd692e2fb30f");
    assert_eq!(hex::encode(sign_with_namespace(&key, &prevote, &NIL_NAMESPACE)), "98cedb34bc355bb7515d011ee0bf4bb30fec1ca359368ae430da401200f2493e3b2a447fb19922abdec83adc86a5fad89b65680317e26d09121daa303f96fd0b");

    assert!(TMSig(nil_sig).verify_with_namespace(pub_key, &precommit, &NIL_NAMESPACE).is_ok());
    assert!(TMSig(nil_sig).verify(pub_key, &precommit).is_ok());
    assert!(TMSig(ns_sig).verify_with_namespace(pub_key, &precommit, &NAMESPACE).is_ok());
    assert!(TMSig(ns_sig).verify_with_namespace(pub_key, &precommit, &NIL_NAMESPACE).is_err());
    assert!(TMSig(nil_sig).verify_with_namespace(pub_key, &precommit, &NAMESPACE).is_err());
}

// K3: a slashfork's bytes are hashed into a v2 TFC and so into finalizer signatures.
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

// K4: the TFC bytes, and the keyed blake3 of them that finalizers vote on; v1 must stay
// byte-identical to the blocks already on chain, and v2 is what new blocks hash.
#[test]
fn kat_tfc_bytes_and_hash() {
    for (version, expected_bytes, expected_hash) in [
        (1, "010000002a00000002020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e00000000020000000400000010101010101010101010101010101010101010101010101010101010101010101111111111111111111111111111111111111111111111111111111111111111121212121212121212121212121212121212121212121212121212121212121210f15365ffff071f13131313131313131313131313131313131313131313131313131313131313131014141414141414141414141414141414000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f2323232323232323232323232323232323232323232323232323232323232323102424242424242424242424242424242402020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e",
            "b81bf49b76f022b2dc0f40221184345a4238d58efdeb6204e87d12f74d1e5617"),
        (2, "020000002900000002020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e00000000020000000400000010101010101010101010101010101010101010101010101010101010101010101111111111111111111111111111111111111111111111111111111111111111121212121212121212121212121212121212121212121212121212121212121210f15365ffff071f13131313131313131313131313131313131313131313131313131313131313131014141414141414141414141414141414000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f2323232323232323232323232323232323232323232323232323232323232323102424242424242424242424242424242402020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e010051000000000000050000000000000002000000030303030303030303030303030303030303030303030303030303030303030304040404040404040404040404040404040404040404040404040404040404048877665544332211",
            "1c42e960ecaa10d848daa9b15cac520cf331b74171bb95493471a1fba588dfa0"),
    ] {
        let block = block(version);
        let bytes = serialized(&block);
        assert_eq!(hex::encode(&bytes), expected_bytes);
        assert_eq!(hex::encode(block.blake3_hash().0), expected_hash);
        // The carried headers' fat pointers are not in the bytes, so they read back null.
        let mut without_pointers = block.clone();
        for header in &mut without_pointers.headers {
            header.fat_pointer_to_tfc = FatPointerToTFC::null();
        }
        assert_eq!(TFC::zcash_deserialize(&bytes[..]).expect("parses"), without_pointers);
        assert_eq!(serialized(&without_pointers), bytes);
    }
}

// K4: a PoW header's bytes, carried in TFCs, and the sha256d PoW block hash over them; the
// fat pointer sits inside the hashed bytes.
#[test]
fn kat_pow_header_bytes_and_hash() {
    let header = header(0x20, signed_fat_pointer(&NIL_NAMESPACE));
    let mut bytes = Vec::new();
    crate::block::BlockHeader::write_data(&header, &mut bytes).expect("writing to a Vec never fails");
    assert_eq!(hex::encode(&bytes), "0400000020202020202020202020202020202020202020202020202020202020202020202121212121212121212121212121212121212121212121212121212121212121222222222222222222222222222222222222222222222222222222222222222220f15365ffff071f2323232323232323232323232323232323232323232323232323232323232323102424242424242424242424242424242402020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e");
    assert_eq!(hex::encode(crate::block::BlockHash::from_header_data(&header).0), "29ba7c08173e1f28efff91b7754b533c0c0870acdd82529396061895828b7ab8");
    assert_eq!(crate::block::BlockHeader::read_data(&bytes[..]).expect("parses"), header);
}

// K5: a fat pointer is serialized into every PoW header and TFC, so its bytes are hashed by
// both chains.
#[test]
fn kat_fat_pointer_bytes() {
    let fat_pointer = signed_fat_pointer(&NIL_NAMESPACE);
    assert!(fat_pointer.validate_signatures(&NIL_NAMESPACE));
    let mut bytes = Vec::new();
    fat_pointer.zcash_serialize(&mut bytes).expect("writing to a Vec never fails");
    assert_eq!(hex::encode(&bytes), "02020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e081398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca6a9cd16de23f2c6d7055ef201cdf37c9bd940561660a47642d0a6ae9b9f00d639c0b62b4b70da184412d064b42dbe462cd409f43114686b37dd5798aa8f09f0e");
    assert_eq!(fat_pointer.to_bytes(), bytes);
    assert_eq!(hex::encode(fat_pointer.signatures[0].to_bytes()), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c8274ca5fb890503849ca265c3a85db3f22760eceb5208c5ba727b0facb5b387094eebc8305822abcf2652c142a000deb5c20c4eb0601e516a368751e2a574e08");
    assert_eq!(FatPointerToTFC::zcash_deserialize(&bytes[..]).expect("parses"), fat_pointer);

    // Under a namespace the same votes sign different bytes, so the pointer changes with it.
    let namespaced = signed_fat_pointer(&NAMESPACE);
    assert!(namespaced.validate_signatures(&NAMESPACE));
    assert!(!namespaced.validate_signatures(&NIL_NAMESPACE));
    assert_eq!(hex::encode(namespaced.to_bytes()), "02020202020202020202020202020202020202020202020202020202020202020807060504030201050000800200ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22cfce080381c24da00084e28505a5e823b57a6567c6a25b112bac86444a3bbf3de53d117d4266c2d7f5a889a9e1c139a03a091b35abe9d1fe798fdc8206329d00e1398f62c6d1a457c51ba6a4b5f3dbd2f69fca93216218dc8997e416bd17d93ca0a63df22309214e9dad749d855c17dae052695004b29266aa820e1b4e92bd5210091de9c882e7845bd29d77edda9bc09de5496f7270bb8cbd0b3d659912df70f");

    assert_eq!(hex::encode(FatPointerToTFC::null().to_bytes()), "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000");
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

// K9: a finalizer signs this message offline to release reward-bank value; a change voids every
// authorization already handed out.
#[test]
fn kat_finalizer_reward_conversion() {
    const BOND_KEY: BondKey = BondKey([5; 32]);
    const AMOUNT: u64 = 123_456_789;
    let (key, pub_key) = finalizer_key_from_bytes(SIGNER_SEED);
    assert_eq!(hex::encode(finalizer_reward_conversion_msg(&BOND_KEY, AMOUNT)), "5a636173682043726f73736c696e6b2046696e616c697a65722052657761726420436f6e76657273696f6e207631050505050505050505050505050505050505050505050505050505050505050515cd5b0700000000");
    let sig = sign_finalizer_reward_conversion(&key, &BOND_KEY, AMOUNT);
    assert_eq!(hex::encode(sig.0), "4bec76f6054badcad9fec0127b14a15e6fe1d08e01d1654d72dbe01ba4f64e73bbdd5c3bba6ecb3f1f1fe6cf1f30b4a85e0d963218d0703e54ba8e0d7b090b04");
    assert!(verify_finalizer_reward_conversion(pub_key, &BOND_KEY, AMOUNT, &sig));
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
    assert_eq!(json(&signed_fat_pointer(&NIL_NAMESPACE)), r#"{"vote_for_block_without_finalizer_public_key":[2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,8,7,6,5,4,3,2,1,5,0,0,128],"signatures":[{"pub_key":"2cd2461469ea1e42927bbebeae764795f9c52e137b50f5be0a529ce2636c4aea","vote_signature":[130,116,202,95,184,144,80,56,73,202,38,92,58,133,219,63,34,118,14,206,181,32,140,91,167,39,176,250,203,91,56,112,148,238,188,131,5,130,42,188,242,101,44,20,42,0,13,235,92,32,196,235,6,1,229,22,163,104,117,30,42,87,78,8]},{"pub_key":"ca937dd16b417e99c88d211632a9fc692fbd3d5f4b6aba517c451a6d2cf69813","vote_signature":[106,156,209,109,226,63,44,109,112,85,239,32,28,223,55,201,189,148,5,97,102,10,71,100,45,10,106,233,185,240,13,99,156,11,98,180,183,13,161,132,65,45,6,75,66,219,228,98,205,64,159,67,17,70,134,179,125,213,121,138,168,240,159,14]}]}"#);
    assert_eq!(json(&ScanBond { pk: BondKey(ascending), initial_val: 1_000_000, create_height: 20_736, create_txid: zcash_protocol::TxId::from_bytes([0xcc; 32]) }), r#"{"pk":"201f1e1d1c1b1a191817161514131211100f0e0d0c0b0a090807060504030201","initial_val":1000000,"create_height":20736,"create_txid":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}"#);
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("serializes")
}
