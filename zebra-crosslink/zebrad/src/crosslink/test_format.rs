use super::*;

use static_assertions::*;
use std::{io::Write, mem::align_of, mem::size_of};
use zebra_chain::serialization::{ZcashDeserialize, ZcashSerialize, SerializationError};
use zebra_chain::transaction::{Transaction, UnminedTx, UnminedTxId};
use zerocopy::*;
use zerocopy_derive::*;

use zcash_primitives::bft::*;
/// The step an `EXPECT_BFT_STEP` names.
pub use tenderlink::engine::Step as BftStep;
/// For writers of expectations that turn on the quorum.
pub use tenderlink::decision_threshold;

/// The engine as the harness reads it: where it is, and what it signs under there.
#[derive(Clone, Debug)]
pub struct BftView {
    pub height: BftHeight64,
    pub round: u32,
    pub step: tenderlink::engine::Step,
    pub roster: Vec<tenderlink::SortedRosterMember>,
    pub engine: tenderlink::engine::runtime::EngineView,
}

fn engine_view() -> Option<BftView> {
    let engine = tenderlink::engine::runtime::engine_view()?;
    // u64 to u32: a chain round has 31 bits.
    Some(BftView { height: engine.height, round: engine.round as u32, step: engine.step, roster: engine.roster.clone(), engine })
}

pub struct TFCAndFatPointerToItWrap(pub TFCAndFatPointerToIt);
impl ZcashDeserialize for TFCAndFatPointerToItWrap {
    fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, SerializationError> { // SerializationError> {
        Ok(Self(TFCAndFatPointerToIt::zcash_deserialize(&mut reader)?))
    }
}
impl ZcashSerialize for TFCAndFatPointerToItWrap {
    fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        self.0.zcash_serialize(&mut writer)?;
        Ok(())
    }
}


#[repr(C)]
#[derive(Immutable, KnownLayout, IntoBytes, FromBytes)]
pub struct TFHdr {
    pub magic: [u8; 8],
    pub instrs_o: u64,
    pub instrs_n: u32,
    pub instr_size: u32, // used as stride
}

#[repr(C)]
#[derive(Clone, Copy, Immutable, IntoBytes, FromBytes)]
pub struct TFSlice {
    pub o: u64,
    pub size: u64,
}

impl TFSlice {
    pub fn as_val(self) -> [u64; 2] {
        [self.o, self.size]
    }

    pub fn as_byte_slice_in(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.o as usize..(self.o + self.size) as usize]
    }
}

impl From<&[u64; 2]> for TFSlice {
    fn from(val: &[u64; 2]) -> TFSlice {
        TFSlice {
            o: val[0],
            size: val[1],
        }
    }
}

type TFInstrKind = u32;

#[repr(C)]
#[derive(Clone, Copy, Immutable, IntoBytes, FromBytes)]
pub struct TFInstr {
    pub kind: TFInstrKind,
    pub flags: u32,
    pub data: TFSlice,
    pub val: [u64; 2],
}

/// A value an EXPECT_* instruction should not check.
pub const TEST_STAKE_IGNORED: u64 = u64::MAX;

/// Bond status codes for EXPECT_BOND, as the state reports them, plus one for "no such bond".
pub const TF_BOND_ACTIVE: u64 = 0;
pub const TF_BOND_UNBONDING: u64 = 1;
pub const TF_BOND_ABSENT: u64 = 255;

/// BFT_RECV_VOTE bits, above the finalizer index in `val[0]`.
pub const TF_BFT_PRECOMMIT: u64 = 1 << 32;
pub const TF_BFT_NIL: u64 = 1 << 33;
pub const TF_BFT_FOR_NODE_PROPOSAL: u64 = 1 << 34;
pub const TF_BFT_WRONG_NAMESPACE: u64 = 1 << 35;
/// A vote for the value of the proposal BFT_RECV_PROPOSAL last delivered at the vote's height and
/// round, as the harness sent it: with TF_BFT_ON_NODE_TIP that value is known only at run time.
pub const TF_BFT_FOR_DELIVERED_PROPOSAL: u64 = 1 << 36;
/// A vote co-signed by the synthetic finalizer's hot key one version above the one its roster
/// entry names, as a finalizer co-signs while it rotates.
pub const TF_BFT_COSIGN_NEXT: u64 = 1 << 37;
/// EXPECT_BFT_PROPOSER's name for the node itself.
pub const TF_BFT_THE_NODE: u64 = u64::MAX;
/// EXPECT_BFT_STEP's step for any step.
pub const TF_BFT_ANY_STEP: u64 = 0xff;
/// The fixture name of the node's own finalizer key, unless a test's node config names a secret.
pub const TEST_NODE_FINALIZER_SEED: &str = "crosslink test node finalizer";

/// The seed synthetic finalizer `k` derives its key from, with [test_finalizer_key].
pub fn synthetic_finalizer_seed(k: u64) -> String {
    format!("crosslink test finalizer {k}")
}

/// The finalizer secret a test fixture named `seed` stands for: the BLAKE3 hash of the name.
pub fn test_finalizer_secret(seed: &[u8]) -> [u8; 32] {
    *blake3::hash(seed).as_bytes()
}

/// The Ed25519 key of the test fixture named `seed`, derived from [test_finalizer_secret] by
/// [finalizer_key_from_node_secret]. Tests use it for bond keys and other plain Ed25519 keys; a
/// finalizer's identity and hot key are [test_finalizer_keys]'.
pub fn test_finalizer_key(seed: &[u8]) -> (ed25519_zebra::SigningKey, PubKeyID) {
    finalizer_key_from_node_secret(&test_finalizer_secret(seed))
}

/// How many bytes of a proposal's value each bit of a `BFT_RECV_PROPOSAL`'s chunk mask covers.
pub const TF_PROPOSAL_CHUNK_SIZE: usize = 990;

/// The chain test fixtures' identities and certificates are on: regtest's, whose genesis block
/// every scenario starts from.
pub fn test_chain_id() -> [u8; 32] {
    static CHAIN_ID: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    *CHAIN_ID.get_or_init(|| zebra_chain::block::genesis::regtest_genesis_block().hash().0)
}

/// The per-signature randomness test fixtures' cold keys sign with in place of fresh randomness,
/// so a scene's certificates, and so its blocks, are the same bytes in every run.
const TEST_COLD_SIGNATURE_RANDOMNESS: [u8; 32] = [0x7c; 32];

/// The certificate `cold` signs for the identity of `intent_commitment` on the chain `chain_id`,
/// naming `hot_key` as version `key_version`, with [TEST_COLD_SIGNATURE_RANDOMNESS]
/// (`ColdSecretKey::sign_with_randomness`): as a cold key signs one, but the same bytes each run.
pub fn test_cold_certificate(
    chain_id: [u8; 32],
    key_version: u64,
    hot_key: zcash_primitives::bft::scheme::PublicKey,
    cold: &zcash_primitives::bft::scheme::ColdSecretKey,
    intent_commitment: [u8; 32],
) -> zcash_primitives::bft::hot_key::HotKeyCertificate {
    use zcash_primitives::bft::hot_key::{HotKeyCertificate, CONTEXT};
    let cold_key = cold.public_key();
    let signed = HotKeyCertificate::bytes_to_sign(&chain_id, key_version, &hot_key, &cold_key, &intent_commitment);
    let cold_signature = cold.sign_with_randomness(&TEST_COLD_SIGNATURE_RANDOMNESS, CONTEXT, &signed).expect("the context fits");
    HotKeyCertificate { chain_id, key_version, hot_key, cold_key, intent_commitment, cold_signature }
}

/// The certificate `keys` sign for their hot key of `key_version` on their chain, as
/// `NodeFinalizerKeys::certify` signs it but with [test_cold_certificate]'s fixed randomness. Kept
/// once signed, in the process and in the temporary directory: signing with given randomness
/// builds BLINCS's small-cache signer first, and a scene certifies every fixture it bonds to.
pub fn test_certify(keys: &zebra_state::new_network::bft::NodeFinalizerKeys, key_version: u64) -> zcash_primitives::bft::hot_key::HotKeyCertificate {
    type Key = ([u8; 32], [u8; 32], u64, Vec<u8>);
    static CERTIFICATES: Mutex<Vec<(Key, zcash_primitives::bft::hot_key::HotKeyCertificate)>> = Mutex::new(Vec::new());
    let hot_key = keys.hot_keys.public_key(key_version).expect("fixture keys derive every version");
    let key = (keys.identity().0, keys.chain_id, key_version, hot_key.to_bytes());
    if let Some((_, held)) = CERTIFICATES.lock().unwrap().iter().find(|(held, _)| *held == key) {
        return held.clone();
    }
    let cold_key = keys.cold_signer.key().public_key();
    let wanted = |held: &zcash_primitives::bft::hot_key::HotKeyCertificate| {
        held.chain_id == keys.chain_id
            && held.key_version == key_version
            && held.hot_key == hot_key
            && held.cold_key == cold_key
            && held.intent_commitment == keys.cold_identity.intent_commitment
            && held.check(&keys.chain_id).is_ok()
    };
    // Kept on disk too, by everything the certificate signs and by how it is signed: nextest runs
    // each test in a process of its own, and a fixture's first signature with given randomness
    // builds BLINCS's small-cache signer (about a second), so each test signed its fixtures again.
    // A kept certificate is taken only if it certifies this key and its cold signature verifies;
    // any signature verifies, so the file's name also holds the randomness and the `blincs`
    // signer the lockfile resolves (`CROSSLINK_BLINCS_SOURCE`, from the build script), and a
    // change to either signs again instead of taking bytes a clean machine would not make.
    let path = {
        let mut material = cold_key.to_bytes();
        material.extend_from_slice(&key.0);
        material.extend_from_slice(&key.1);
        material.extend_from_slice(&key_version.to_le_bytes());
        material.extend_from_slice(&key.3);
        material.extend_from_slice(&TEST_COLD_SIGNATURE_RANDOMNESS);
        material.extend_from_slice(env!("CROSSLINK_BLINCS_SOURCE").as_bytes());
        let mut name = [0u8; 32];
        zcash_primitives::bft::scheme::derive("Crosslink test certificate file", &material, &mut name);
        std::env::temp_dir().join("crosslink-test-certificates").join(format!("{}.cert", hex::encode(name)))
    };
    let kept = std::fs::read(&path).ok().and_then(|bytes| zcash_primitives::bft::hot_key::HotKeyCertificate::from_bytes(&bytes)).filter(wanted);
    let certificate = kept.unwrap_or_else(|| {
        let certificate = test_cold_certificate(keys.chain_id, key_version, hot_key, keys.cold_signer.key(), keys.cold_identity.intent_commitment);
        keep_test_file(&path, &certificate.to_bytes());
        certificate
    });
    CERTIFICATES.lock().unwrap().push((key, certificate.clone()));
    certificate
}

/// The keys `secret` derives on the chain `chain_id`, kept for each once derived: deriving an identity grinds its intent secret (about a fifth of a second) and
/// generates a cold key ([test_cold_key]), and tests ask for a fixture's identity many times.
fn cached_finalizer_keys(secret: &[u8; 32], chain_id: [u8; 32]) -> zebra_state::new_network::bft::NodeFinalizerKeys {
    type Key = ([u8; 32], [u8; 32]);
    static KEYS: Mutex<Vec<(Key, zebra_state::new_network::bft::NodeFinalizerKeys)>> = Mutex::new(Vec::new());
    let key = (*secret, chain_id);
    if let Some((_, held)) = KEYS.lock().unwrap().iter().find(|(held, _)| *held == key) {
        return held.clone();
    }
    // Derived outside the lock, so fixtures derive in parallel; a race derives one twice, alike.
    // Fixtures sign with `test_certify`; a node made from them would keep its salt here.
    let salt = std::env::temp_dir().join("crosslink-test-blincs.salt");
    let derived = zebra_state::new_network::bft::NodeFinalizerKeys::from_cold_key(
        secret,
        test_cold_key(&zcash_primitives::bft::hot_key::node_cold_seed(secret)),
        chain_id,
        salt,
        fixture_intent_counter(secret, chain_id),
    );
    let mut keys = KEYS.lock().unwrap();
    if !keys.iter().any(|(held, _)| *held == key) {
        keys.push((key, derived.clone()));
    }
    derived
}

/// The cold key of `cold_seed`, its public key kept in the temporary directory once generated, so
/// the key is made without BLINCS's signing cache (`ColdSecretKey::from_cold_seed_and_public_key`):
/// nextest runs each test in a process of its own, and a scene names some 65 fixtures, whose keys
/// took most of a second of every core to generate in each test. The kept key's file is named by
/// the cold seed and by the public key of the all-zero seed, generated once per process, so a
/// change to key generation names other files; a kept key that is still wrong fails the first
/// signature, which checks it.
fn test_cold_key(cold_seed: &[u8; 32]) -> zcash_primitives::bft::scheme::ColdSecretKey {
    use zcash_primitives::bft::scheme::{ColdPublicKey, ColdSecretKey};
    static CANARY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let canary = CANARY.get_or_init(|| ColdSecretKey::from_cold_seed(&[0; 32]).public_key().to_bytes());
    let path = {
        let mut name = [0u8; 32];
        zcash_primitives::bft::scheme::derive("Crosslink test cold key file", &[&cold_seed[..], canary].concat(), &mut name);
        std::env::temp_dir().join("crosslink-test-cold-keys").join(format!("{}.key", hex::encode(name)))
    };
    if let Some(public_key) = std::fs::read(&path).ok().and_then(|bytes| ColdPublicKey::from_bytes(&bytes)) {
        return ColdSecretKey::from_cold_seed_and_public_key(cold_seed, &public_key);
    }
    let cold_key = ColdSecretKey::from_cold_seed(cold_seed);
    keep_test_file(&path, &cold_key.public_key().to_bytes());
    cold_key
}

/// Writes `bytes` to `path` whole under another name, then renames it, so a test process reading
/// it never sees part of it. A file that cannot be written is not kept.
fn keep_test_file(path: &std::path::Path, bytes: &[u8]) {
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, bytes))
        .and_then(|()| std::fs::rename(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
}

/// The intent counter a fixture's grind found on [test_chain_id], if kept in
/// [FIXTURE_INTENT_COUNTERS]: an identity's stamp costs about 2^20 hashes once per cold key and
/// chain, and a scene names some 65 fixtures, so test processes take the counter instead of
/// grinding again. A kept counter whose candidate fails the stamp (the derivation changed) is
/// ground again. The check is one candidate's stamp, not that no earlier one passes, so a stale
/// entry is caught all but about once in 2^20; the table is printed from fresh grinds.
pub fn fixture_intent_counter(secret: &[u8; 32], chain_id: [u8; 32]) -> Option<u64> {
    if chain_id != test_chain_id() {
        return None;
    }
    FIXTURE_INTENT_COUNTERS.iter().find(|(prefix, _)| secret.starts_with(prefix)).map(|&(_, counter)| counter)
}

/// The intent counters of the fixtures every scene uses (synthetic finalizers, the node and the
/// named fixtures) on [test_chain_id], by the first 8 bytes of each fixture's secret. Printed by
/// the ignored test `crosslink_print_fixture_intent_counters`.
const FIXTURE_INTENT_COUNTERS: &[([u8; 8], u64)] = &[
    ([38, 45, 73, 56, 66, 106, 80, 217], 1847347),
    ([236, 83, 0, 141, 138, 183, 150, 132], 232603),
    ([91, 32, 127, 25, 94, 174, 5, 210], 2212410),
    ([254, 0, 208, 157, 4, 88, 153, 83], 757203),
    ([219, 228, 80, 105, 238, 97, 240, 103], 594692),
    ([43, 197, 244, 37, 17, 63, 90, 16], 1543883),
    ([104, 131, 72, 177, 197, 173, 207, 96], 2085907),
    ([136, 17, 106, 95, 10, 51, 202, 142], 809950),
    ([194, 241, 237, 216, 119, 214, 12, 21], 329245),
    ([206, 18, 157, 162, 153, 201, 91, 142], 2481923),
    ([120, 176, 11, 59, 188, 248, 227, 161], 288052),
    ([207, 62, 69, 148, 170, 228, 183, 119], 2730684),
    ([168, 147, 86, 42, 194, 183, 254, 173], 2458411),
    ([112, 203, 195, 142, 32, 98, 236, 245], 1536798),
    ([144, 15, 201, 81, 47, 181, 181, 185], 3606469),
    ([215, 109, 157, 196, 229, 158, 164, 126], 1104864),
    ([198, 169, 238, 100, 185, 10, 157, 61], 1638146),
    ([195, 192, 78, 144, 115, 43, 172, 34], 2201297),
    ([115, 117, 231, 31, 157, 179, 197, 143], 2407052),
    ([61, 254, 14, 142, 190, 241, 252, 3], 133478),
    ([85, 174, 246, 134, 98, 255, 190, 102], 880332),
    ([67, 244, 78, 100, 117, 72, 147, 44], 669942),
    ([162, 147, 229, 71, 209, 240, 26, 247], 498487),
    ([44, 99, 134, 225, 153, 231, 50, 247], 463045),
    ([125, 199, 88, 6, 3, 0, 98, 209], 1324),
    ([210, 163, 69, 104, 232, 13, 238, 24], 982558),
    ([167, 58, 169, 14, 176, 158, 207, 80], 774771),
    ([173, 194, 117, 4, 35, 238, 95, 115], 1137737),
    ([13, 58, 248, 23, 19, 61, 197, 159], 3051745),
    ([39, 158, 5, 221, 194, 225, 43, 36], 15039),
    ([98, 15, 43, 174, 104, 25, 12, 151], 1173157),
    ([174, 52, 48, 133, 148, 116, 189, 45], 167260),
    ([118, 143, 197, 162, 151, 105, 111, 254], 1500015),
    ([62, 199, 65, 230, 162, 85, 148, 166], 3071325),
    ([224, 100, 121, 20, 156, 185, 100, 203], 1933460),
    ([253, 78, 92, 108, 117, 98, 94, 189], 2025860),
    ([209, 102, 2, 75, 114, 12, 1, 224], 138815),
    ([71, 50, 117, 57, 20, 21, 113, 11], 853918),
    ([161, 185, 172, 162, 100, 12, 161, 60], 1735752),
    ([86, 25, 57, 228, 94, 151, 229, 45], 81420),
    ([9, 184, 102, 178, 78, 243, 95, 119], 1078773),
    ([182, 4, 56, 155, 233, 154, 105, 240], 1386236),
    ([163, 193, 204, 34, 84, 29, 51, 2], 842329),
    ([58, 20, 217, 166, 237, 153, 224, 198], 4888),
    ([252, 146, 216, 49, 16, 171, 215, 224], 994455),
    ([225, 86, 19, 189, 14, 122, 212, 138], 2559328),
    ([92, 165, 152, 43, 206, 197, 25, 173], 1172153),
    ([114, 65, 2, 132, 225, 134, 162, 71], 273385),
    ([93, 54, 20, 93, 112, 242, 158, 179], 1411986),
    ([67, 232, 153, 202, 163, 249, 190, 138], 5731048),
    ([96, 46, 185, 247, 187, 239, 172, 81], 1864281),
    ([155, 84, 158, 39, 8, 114, 144, 178], 4386344),
    ([113, 5, 43, 31, 120, 7, 13, 184], 324381),
    ([69, 202, 4, 245, 173, 108, 205, 231], 891141),
    ([81, 212, 178, 73, 0, 206, 251, 236], 564401),
    ([244, 1, 249, 64, 170, 143, 5, 168], 1174334),
    ([53, 64, 191, 193, 247, 118, 193, 22], 557849),
    ([211, 126, 78, 142, 54, 101, 106, 6], 2862336),
    ([125, 48, 172, 89, 47, 49, 93, 175], 227504),
    ([27, 85, 201, 98, 62, 210, 74, 164], 1245199),
    ([166, 181, 237, 206, 85, 24, 26, 197], 1355219),
    ([104, 219, 10, 215, 114, 93, 247, 131], 1140969),
    ([125, 191, 141, 191, 68, 156, 18, 194], 2272847),
    ([221, 191, 205, 17, 167, 57, 26, 32], 758074),
    ([127, 176, 177, 39, 205, 87, 182, 76], 210804),
    ([108, 223, 130, 27, 48, 17, 122, 50], 1066139),
    ([229, 140, 25, 192, 42, 174, 62, 5], 586762),
    ([252, 100, 238, 113, 248, 224, 4, 57], 545599),
    ([46, 192, 48, 242, 86, 201, 202, 207], 12042),
    ([23, 196, 94, 195, 124, 208, 82, 188], 3172036),
];

/// The secrets of the fixtures [FIXTURE_INTENT_COUNTERS] keeps counters for.
pub fn kept_fixture_secrets() -> Vec<[u8; 32]> {
    let mut secrets: Vec<[u8; 32]> = (0..SYNTHETIC_FINALIZERS_MAX_N).map(|k| test_finalizer_secret(synthetic_finalizer_seed(k.into()).as_bytes())).collect();
    secrets.push(test_finalizer_secret(TEST_NODE_FINALIZER_SEED.as_bytes()));
    for seed in [&b"staking-target"[..], b"some_pub_key", b"power-of-10-target", b"hot-key finalizer", b"conversion-finalizer"] {
        secrets.push(test_finalizer_secret(seed));
    }
    secrets
}

/// The finalizer keys of the test fixture named `seed` on [test_chain_id]: derived from
/// [test_finalizer_secret] as a node derives its own, so version 0 is the hot key it signs with
/// once [test_finalizer_certificate] is published.
pub fn test_finalizer_keys(seed: &[u8]) -> zebra_state::new_network::bft::NodeFinalizerKeys {
    test_finalizer_keys_on(seed, test_chain_id())
}

/// [test_finalizer_keys] on the chain `chain_id`, where the fixture has another identity.
pub fn test_finalizer_keys_on(seed: &[u8], chain_id: [u8; 32]) -> zebra_state::new_network::bft::NodeFinalizerKeys {
    cached_finalizer_keys(&test_finalizer_secret(seed), chain_id)
}

/// The identity of the test fixture named `seed`.
pub fn test_finalizer_identity(seed: &[u8]) -> PubKeyID {
    test_finalizer_keys(seed).identity()
}

/// The finalizer address stake is bonded to the test fixture named `seed` through, on
/// [test_chain_id].
pub fn test_finalizer_address(seed: &[u8]) -> FinalizerAddress {
    FinalizerAddress::of(&test_finalizer_keys(seed).cold_identity)
}

/// The certificate of the test fixture named `seed`'s version-0 hot key on [test_chain_id]:
/// published, it seats the fixture's stake.
pub fn test_finalizer_certificate(seed: &[u8]) -> zcash_primitives::bft::hot_key::HotKeyCertificate {
    test_certify(&test_finalizer_keys(seed), 0)
}

/// The test fixture named `seed`'s version-0 hot key, which signs its votes. Kept once derived: a
/// BLINCS key builds its signer for its first signature, which takes longer than signing.
pub fn test_finalizer_hot_key(seed: &[u8]) -> &'static zcash_primitives::bft::scheme::SecretKey {
    static KEYS: Mutex<Vec<([u8; 32], &'static zcash_primitives::bft::scheme::SecretKey)>> = Mutex::new(Vec::new());
    let seed = zcash_primitives::bft::hot_key::node_hot_key_seed(&test_finalizer_secret(seed));
    let mut keys = KEYS.lock().unwrap();
    if let Some((_, held)) = keys.iter().find(|(held, _)| *held == seed) {
        return held;
    }
    let key = zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &seed, 0)
        .expect("a hot key derives from any seed");
    let key: &'static _ = Box::leak(Box::new(key));
    keys.push((seed, key));
    key
}

/// The keys a node derives from `secret` on [test_chain_id] (`NodeFinalizerKeys::from_secret`),
/// kept once derived: the harness asks for the node's identity at every vote it records.
pub fn test_node_finalizer_keys(secret: &[u8; 32]) -> zebra_state::new_network::bft::NodeFinalizerKeys {
    cached_finalizer_keys(secret, test_chain_id())
}

/// The id tenderlink gives a proposal of `value`.
pub fn bft_value_id(value: &[u8]) -> [u8; 32] {
    zcash_primitives::bft::tfc_body_id(value).0
}

/// The active roster `members` (finalizer key, stake) make, by the node's own roster ordering:
/// the identities a certificate's signer bitmap names by position. For writing a scenario that
/// has to know the roster before the node runs.
pub fn bft_roster(members: &[([u8; 32], u64)], active_roster_max_n: usize) -> Vec<PubKeyID> {
    // The order follows from stakes and identities alone, so every member names one stand-in hot
    // key: a roster seats only members that name a usable one.
    static STAND_IN: std::sync::OnceLock<zcash_primitives::bft::scheme::PublicKey> = std::sync::OnceLock::new();
    let stand_in = STAND_IN.get_or_init(|| {
        zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &[0; 32], 0)
            .expect("a hot key derives from any seed")
            .public_key()
    });
    let members: Vec<zcash_primitives::transaction::RosterMember> = members
        .iter()
        .map(|&(pub_key, voting_power)| zcash_primitives::transaction::RosterMember {
            pub_key: PubKeyID(pub_key),
            voting_power,
            hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key: stand_in.clone() }),
            ..Default::default()
        })
        .collect();
    let roster = zebra_state::new_network::bft::tenderlink_roster_for(&members, &Default::default());
    let n = tenderlink::active_roster_len(&roster, active_roster_max_n);
    roster[..n].iter().map(|member| member.pub_key).collect()
}

/// The finalizer that proposes at `height` and `round` when the roster is `members` (finalizer
/// key, stake), by the node's own roster ordering and proposer choice. For writing a scenario
/// that has to know who proposes before the node runs.
pub fn bft_proposer(members: &[([u8; 32], u64)], active_roster_max_n: usize, height: u64, round: u32) -> Option<[u8; 32]> {
    let roster = bft_roster(members, active_roster_max_n);
    let n = roster.len() as u64;
    if n == 0 {
        return None;
    }
    // As `tenderlink::engine::Config::proposer` rotates.
    Some(roster[((height % n + u64::from(round) % n) % n) as usize].0)
}

/// The identity of synthetic finalizer `k`.
pub fn synthetic_finalizer_identity(k: u64) -> [u8; 32] {
    derive_synthetic_finalizers();
    test_finalizer_identity(synthetic_finalizer_seed(k).as_bytes()).0
}

/// Derives the keys of synthetic finalizers 0 to [SYNTHETIC_FINALIZERS_MAX_N] on every core, the
/// first time one is asked for: a scene names them all, and each costs a BLINCS key generation.
fn derive_synthetic_finalizers() {
    static DERIVED: std::sync::Once = std::sync::Once::new();
    DERIVED.call_once(|| {
        let next = std::sync::atomic::AtomicU16::new(0);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if k >= SYNTHETIC_FINALIZERS_MAX_N {
                        break;
                    }
                    test_finalizer_keys(synthetic_finalizer_seed(k.into()).as_bytes());
                });
            }
        });
    });
}

/// `height << 32 | round`, as the BFT instructions take them.
pub const fn bft_height_round(height: u64, round: u32) -> u64 {
    height << 32 | round as u64
}

static TF_INSTR_KIND_STRS: [&str; TFInstr::COUNT as usize] = {
    let mut strs = [""; TFInstr::COUNT as usize];
    strs[TFInstr::LOAD_POW as usize] = "LOAD_POW";
    strs[TFInstr::LOAD_POS as usize] = "LOAD_POS";
    strs[TFInstr::SET_PARAMS as usize] = "SET_PARAMS";
    strs[TFInstr::EXPECT_POW_CHAIN_LENGTH as usize] = "EXPECT_POW_CHAIN_LENGTH";
    strs[TFInstr::EXPECT_POS_CHAIN_LENGTH as usize] = "EXPECT_POS_CHAIN_LENGTH";
    strs[TFInstr::EXPECT_POW_BLOCK_FINALITY as usize] = "EXPECT_POW_BLOCK_FINALITY";
    strs[TFInstr::ROSTER_FORCE_INCLUDE as usize] = "ROSTER_FORCE_INCLUDE";
    strs[TFInstr::EXPECT_ROSTER_INCLUDES as usize] = "EXPECT_ROSTER_INCLUDES";
    strs[TFInstr::EXPECT_REJECTION_REASON as usize] = "EXPECT_REJECTION_REASON";
    strs[TFInstr::EXPECT_NODE_ALIVE as usize] = "EXPECT_NODE_ALIVE";
    strs[TFInstr::SUBMIT_TX as usize] = "SUBMIT_TX";
    strs[TFInstr::EXPECT_MEMPOOL_CONTAINS as usize] = "EXPECT_MEMPOOL_CONTAINS";
    strs[TFInstr::EXPECT_MEMPOOL_ABSENT as usize] = "EXPECT_MEMPOOL_ABSENT";
    strs[TFInstr::EXPECT_MEMPOOL_REJECTED as usize] = "EXPECT_MEMPOOL_REJECTED";
    strs[TFInstr::EXPECT_BOND as usize] = "EXPECT_BOND";
    strs[TFInstr::EXPECT_FINALIZER_BANK as usize] = "EXPECT_FINALIZER_BANK";
    strs[TFInstr::EXPECT_POOL_TOTALS as usize] = "EXPECT_POOL_TOTALS";
    strs[TFInstr::RECV_STP_PACKET as usize] = "RECV_STP_PACKET";
    strs[TFInstr::EXPECT_STP_PACKET as usize] = "EXPECT_STP_PACKET";
    strs[TFInstr::EXPECT_POW_TIP as usize] = "EXPECT_POW_TIP";
    strs[TFInstr::EXPECT_FINALIZED_TIP as usize] = "EXPECT_FINALIZED_TIP";
    strs[TFInstr::FIN_WATCH as usize] = "FIN_WATCH";
    strs[TFInstr::CHECK_POS as usize] = "CHECK_POS";
    strs[TFInstr::SET_TIME as usize] = "SET_TIME";
    strs[TFInstr::CALL_RPC as usize] = "CALL_RPC";
    strs[TFInstr::HTTP_NOTIFY as usize] = "HTTP_NOTIFY";
    strs[TFInstr::NATIVE_BFT_REQUEST as usize] = "NATIVE_BFT_REQUEST";
    strs[TFInstr::NATIVE_REPAIR as usize] = "NATIVE_REPAIR";
    strs[TFInstr::EXPECT_STAKING_REPLAY_MATCHES as usize] = "EXPECT_STAKING_REPLAY_MATCHES";
    strs[TFInstr::BFT_RECV_PACKET as usize] = "BFT_RECV_PACKET";
    strs[TFInstr::BFT_RECV_VOTE as usize] = "BFT_RECV_VOTE";
    strs[TFInstr::BFT_RECV_PROPOSAL as usize] = "BFT_RECV_PROPOSAL";
    strs[TFInstr::ADVANCE_TIME as usize] = "ADVANCE_TIME";
    strs[TFInstr::EXPECT_BFT_STEP as usize] = "EXPECT_BFT_STEP";
    strs[TFInstr::EXPECT_BFT_SENT as usize] = "EXPECT_BFT_SENT";
    strs[TFInstr::EXPECT_BFT_PROPOSER as usize] = "EXPECT_BFT_PROPOSER";
    strs[TFInstr::EXPECT_PROPOSAL_SNAPSHOT as usize] = "EXPECT_PROPOSAL_SNAPSHOT";
    strs[TFInstr::EXPECT_BFT_DROPPED as usize] = "EXPECT_BFT_DROPPED";
    strs[TFInstr::CLOCK_STEP_DURING as usize] = "CLOCK_STEP_DURING";
    strs[TFInstr::MEMPOOL_LAG as usize] = "MEMPOOL_LAG";
    strs[TFInstr::BFT_PUSH_CANDIDATE as usize] = "BFT_PUSH_CANDIDATE";
    strs[TFInstr::BFT_FAIL_DECISION_WRITES as usize] = "BFT_FAIL_DECISION_WRITES";
    strs[TFInstr::EXPECT_BFT_CONFLICTS as usize] = "EXPECT_BFT_CONFLICTS";
    strs[TFInstr::RESTART as usize] = "RESTART";
    strs[TFInstr::EXPECT_BFT_RESTORES as usize] = "EXPECT_BFT_RESTORES";
    strs[TFInstr::EXPECT_BFT_COSIGNED as usize] = "EXPECT_BFT_COSIGNED";
    strs[TFInstr::EXPECT_BFT_EVIDENCE as usize] = "EXPECT_BFT_EVIDENCE";

    let mut retired_i = 0;
    while retired_i < TFInstr::RETIRED.len() {
        strs[TFInstr::RETIRED[retired_i] as usize] = "<retired>";
        retired_i += 1;
    }

    const_assert!(TFInstr::COUNT == 52);
    strs
};

impl TFInstr {
    // NOTE: we want to deal with unknown values at the *application* layer, not the
    // (de)serialization layer.
    // TODO: there may be a crate that makes an enum feasible here

    /// A PoW block (the data, serialized) reaching the node through the doorway in `val[1]`:
    /// - `TF_POW_DIRECT`: the ingest queue submitblock and the miner use. Accepted, rejected or
    ///   pending (SHOULD_DEFER) as the node answers.
    /// - `TF_POW_STP_PEER`: served by synthetic STP peer `val[0]` the way a real peer serves one:
    ///   it advertises the block in a STATUS, waits for the node's BLOCK_REQ, and answers with
    ///   BLOCK_CHUNK packets from the requested offset. Judged as the direct doorway, and rejected
    ///   too when the node kills the peer or never asks for the block. The STATUS names the
    ///   block's hash and height, so the bytes must parse to a block with a coinbase height.
    /// - `TF_POW_STP_CLAIMED`: as `TF_POW_STP_PEER`, but the STATUS advertises the block the
    ///   data's first 68 bytes claim (its hash, its parent's hash and its height, a little-endian
    ///   u32), and the chunks carry the bytes after them, whatever they are: the way a peer that
    ///   lies or corrupts what it serves would. The outcome is the node's for the claimed hash.
    /// - `TF_POW_TEMPLATE`: no data; the node builds the block from its own getblocktemplate
    ///   response, as its miner does, and submits it directly. Also rejected when no template or
    ///   block could be made. A non-zero `val[0]` names a slot that remembers the block's hash,
    ///   for instructions that take a slot in place of a hash.
    /// - `TF_POW_CHECK`: only the node's header and body checks, run at once with the current
    ///   time taken to be `val[0]` (UNIX seconds). Nothing is queued or stored, so it covers the
    ///   rules a block can break by itself (its timestamp against the clock, its merkle root, its
    ///   coinbase), not the ones that need its ancestors. The message says which stage refused.
    pub const LOAD_POW: TFInstrKind = 0;
    /// A decided BFT height, force-fed as tenderlink would have decided it. The data is the
    /// block and its fat pointer; `val` is 0. An older file follows them with the proposer's chunk
    /// signatures, 64 bytes each, and keeps a valid round in `val[0]`: both are read past and
    /// ignored. Trailing bytes that are not whole signatures do not parse.
    pub const LOAD_POS: TFInstrKind = 1;
    pub const SET_PARAMS: TFInstrKind = 2;
    pub const EXPECT_POW_CHAIN_LENGTH: TFInstrKind = 3;
    /// `val[0]` is the applied TFC count. Optional data names the exact last applied TFC.
    pub const EXPECT_POS_CHAIN_LENGTH: TFInstrKind = 4;
    pub const EXPECT_POW_BLOCK_FINALITY: TFInstrKind = 5;
    pub const ROSTER_FORCE_INCLUDE: TFInstrKind = 6;
    pub const EXPECT_ROSTER_INCLUDES: TFInstrKind = 7;
    /// The previous instruction was rejected, and its reason contains this instruction's data
    /// (UTF-8). `SHOULD_FAIL` alone passes on any rejection, which is how a test passes for the
    /// wrong reason; this pins which rejection it was.
    pub const EXPECT_REJECTION_REASON: TFInstrKind = 8;
    /// The node still answers: the state service returns its tip within a bound, and
    /// re-submitting the tip block through the ingest path answers `Known`.
    pub const EXPECT_NODE_ALIVE: TFInstrKind = 9;
    /// A transaction (the data, serialized) reaching the mempool through the doorway in
    /// `val[1]`, judged by the mempool's verdict through every doorway: accepted once it is
    /// resident (or mined), rejected once it is in the rejected set or could not be delivered.
    /// - `TF_TX_LOCAL`: submitted locally, the doorway the wallet and RPC use; the message is
    ///   the mempool's rejection reason when rejected.
    /// - `TF_TX_WIRE`: a `tx` wire message from synthetic peer `val[0]`, framed and decoded with
    ///   the peer codec and routed through the inbound service exactly as a connection routes an
    ///   unsolicited message.
    /// - `TF_TX_STP_PEER`: relayed over STP by synthetic peer `val[0]`: the peer lists it
    ///   (TX_STATUS) and answers the node's TX_REQ for it with a TX. Also rejected when the node
    ///   kills the peer or never asks.
    pub const SUBMIT_TX: TFInstrKind = 11;
    /// The transaction (the data) becomes resident in the mempool within a bound. Fails early if
    /// it is rejected instead.
    pub const EXPECT_MEMPOOL_CONTAINS: TFInstrKind = 12;
    /// The transaction (the data) is not resident in the mempool, or stops being so within a
    /// bound: after it is mined, or evicted as a conflict. It holds at once for a transaction the
    /// mempool never had, so follow an EXPECT_MEMPOOL_CONTAINS with it to check an eviction.
    pub const EXPECT_MEMPOOL_ABSENT: TFInstrKind = 13;
    /// The transaction (the data) is in the mempool's rejected set within a bound.
    pub const EXPECT_MEMPOOL_REJECTED: TFInstrKind = 14;
    /// The bond whose key is the data has status `val[1]` (a `TF_BOND_*` code, `TF_BOND_ABSENT`
    /// for none) and amount `val[0]` in zatoshis, at the best chain tip. `TEST_STAKE_IGNORED`
    /// skips either.
    pub const EXPECT_BOND: TFInstrKind = 15;
    /// The reward bank of the finalizer whose public key is the data holds `val[0]` zatoshis.
    pub const EXPECT_FINALIZER_BANK: TFInstrKind = 16;
    /// The best chain tip's staking pools: the data is delegated, undelegated and finalizer rewards,
    /// three little-endian u64 zatoshi amounts, each skipped when `TEST_STAKE_IGNORED`.
    pub const EXPECT_POOL_TOTALS: TFInstrKind = 17;
    /// An STP application packet (the data, type byte first) arriving from synthetic peer
    /// `val[0]`. Fails when the node kills the peer for it; any other handling passes. With
    /// `TF_STP_NOT_ASKED` in `val[1]`, also fails when the node asks the peer for a block within
    /// the passes the instruction waits.
    pub const RECV_STP_PACKET: TFInstrKind = 19;
    /// The best chain's tip is the block whose hash is the data, or, with no data, the block
    /// remembered in slot `val[0]`. Says which of two equally long branches the node is on.
    pub const EXPECT_POW_TIP: TFInstrKind = 21;
    /// `fin`, the finalized tip, is the block named as for EXPECT_POW_TIP. With no data and
    /// slot 0, nothing is finalized yet.
    pub const EXPECT_FINALIZED_TIP: TFInstrKind = 22;
    /// Whether the PoS block in the data (a LOAD_POS payload) is valid on the node's current BFT
    /// chain: the check a proposal gets, answered at once, with nothing stored or decided. A Fail
    /// whose reason may pass later (a PoW block it needs is missing, BFT dropped, ...) is pending,
    /// as for SHOULD_DEFER; a Fail with no such reason is rejected.
    pub const CHECK_POS: TFInstrKind = 24;
    /// The node's clock reads `val[0]` (UNIX seconds) from now on, and does not advance; 0
    /// returns it to the real clock. Covers the clock reads that go through zebra_debug_time
    /// (header timestamp rules, template times), not the node's real-time timers.
    pub const SET_TIME: TFInstrKind = 25;
    /// Calls the node's RPC method named in the data, with the JSON params after it (the data
    /// is `method`, a newline, then the params array or object), through the same method table
    /// the RPC server serves. Accepted when the call returns a result, rejected when it returns
    /// an error or refuses a block proposal (`getblocktemplate`); the message carries the JSON
    /// either way, so EXPECT_REJECTION_REASON can pin an error, such as a method that no longer
    /// exists.
    pub const CALL_RPC: TFInstrKind = 26;
    /// Every bond and finalizer bank the node holds at its best tip is what replaying the best
    /// chain's staking actions and rewards from genesis gives, with the node's own slashfork
    /// schedule and slash window. Catches state the node accumulated that the chain does not
    /// imply, such as a reward paid twice.
    /// Optional data pins a snapshot hash. With `val[0] = 0`, check the complete
    /// finalized inventory. With `val[0] = 1`, check the best tip's known
    /// active bonds and positive voting powers through the state service.
    pub const EXPECT_STAKING_REPLAY_MATCHES: TFInstrKind = 27;

    // BFT rounds. The node's own BFT engine runs once BFT starts (a FromChain bootstrap in
    // SET_PARAMS, with the node's finalizer bonded). Synthetic finalizer `k` holds the key from
    // `synthetic_finalizer_seed(k)` and is connected to the engine on first use, after the
    // transport. Heights and rounds are packed into one value as `height << 32 | round`.
    // Signatures use the vote namespace of the engine's height at its last tick.

    /// A tenderlink packet (the data, header first) arriving from synthetic finalizer `val[0]`.
    /// Fails when the node disconnects the peer for it; any other handling passes.
    pub const BFT_RECV_PACKET: TFInstrKind = 28;
    /// A prevote or precommit by synthetic finalizer `val[0] & 0xffff` at `val[1]`, for the
    /// value id in the data. The `TF_BFT_*` bits of `val[0]` make it a precommit, a nil vote, a
    /// vote for the proposal the node sent at that height and round, or one signed under the
    /// wrong namespace. Fails when the finalizer is not on the engine's roster or the node
    /// disconnects it.
    pub const BFT_RECV_VOTE: TFInstrKind = 29;
    /// The proposal in the data, chunked and signed by synthetic finalizer `val[0] & 0xffff` at
    /// `val[1]`, with valid round `((val[0] >> 16) & 0xffff) - 1`. A non-zero `val[0] >> 32` is a
    /// mask of the chunks to send; zero sends all. Whether it counts is the node's call: it only
    /// takes a proposal from that round's proposer.
    pub const BFT_RECV_PROPOSAL: TFInstrKind = 30;
    /// Moves the clock BFT steps and ticks run on forward by `val[0]` milliseconds. In a test
    /// that clock never follows real time, so nothing else moves it. Every synthetic finalizer
    /// first sends the node a status that needs everything at the engine's height and round, and
    /// the instruction returns once the engine has acted on the new time and everything it sent
    /// is recorded. With SHOULD_FAIL, that the engine does not catch up: it is waiting on the
    /// node, as it does on a decision the node has parked (shown at once, by the node's status) or
    /// otherwise not answered (shown by no pass within the bound).
    pub const ADVANCE_TIME: TFInstrKind = 31;
    /// The engine is at height `val[0]`, round `val[1] >> 8`, step `val[1] & 0xff` (0 propose,
    /// 1 prevote, 2 precommit, 0xff any).
    pub const EXPECT_BFT_STEP: TFInstrKind = 32;
    /// The node has sent, since the test began, its own vote or proposal of kind `val[0]` (0
    /// prevote, 1 precommit, 2 proposal) at `val[1]`, for the value id in the data.
    /// A prevote or precommit can name the node's delivered proposal via TF_BFT_FOR_NODE_PROPOSAL.
    /// With no data or proposal flag, expect no vote id or a proposal of any value.
    /// With SHOULD_FAIL, expect no matching send.
    pub const EXPECT_BFT_SENT: TFInstrKind = 33;
    /// The proposer at `val[1]` is synthetic finalizer `val[0]`, or the node when `val[0]` is
    /// `TF_BFT_THE_NODE`.
    pub const EXPECT_BFT_PROPOSER: TFInstrKind = 34;
    /// The node has stopped taking part in BFT (`val[0]` 1) or has not (0), and its database
    /// records it the same way: with the data a block hash, the record names that block.
    pub const EXPECT_BFT_DROPPED: TFInstrKind = 35;
    /// Kinds folded into LOAD_POW and SUBMIT_TX as doorways: RECV_TX (10), RECV_POW (18),
    /// MINE_FROM_TEMPLATE (20), CHECK_POW (23) and RECV_TX_STP (36). Never reused, so an old file
    /// holding one fails to parse rather than meaning something else.
    pub const RETIRED: [TFInstrKind; 5] = [10, 18, 20, 23, 36];
    /// During the next instruction, once the sync loop has finished `val[1]` ticks since it began,
    /// moves the node's clock forward `val[0]` milliseconds, while that instruction is still at
    /// work: a timer can run out in the middle of a delivery, as real time lets it, at a point the
    /// file picks rather than the machine. Nothing while the BFT engine runs, whose rounds run on
    /// that clock and which only ADVANCE_TIME moves.
    pub const CLOCK_STEP_DURING: TFInstrKind = 37;
    /// The mempool is not shown the tips the next `val[0]` instructions that can move the tip leave
    /// (see `mempool_follow_tip`), so it reads them only when its own callers call it, and may see
    /// several blocks at once and reset, as a node's mempool does.
    pub const MEMPOOL_LAG: TFInstrKind = 38;
    /// A decided block and its certificate (a `LOAD_POS` payload; `val` unused), handed to the node as its own tenderlink hands over a decision it reached:
    /// checked and stored as tenderlink's own. Nothing answers it, so it passes once the sync
    /// thread has taken it; what became of it is for the instructions after it to check. Fails
    /// when there is no sync thread to take it.
    pub const BFT_PUSH_CANDIDATE: TFInstrKind = 39;
    /// The node's next `val[0]` writes of a decision's row fail, as a full or failing disk would
    /// fail them; no data. Passes once set.
    pub const BFT_FAIL_DECISION_WRITES: TFInstrKind = 40;
    /// Restarts the node: the instructions after it run in a new process, on the same state, with
    /// the same identity (see # Restarts). With `val[0]` bit 0 clear the node exits once the sync
    /// loop has settled; set, it aborts at once, as a crash does. Both keep what the database
    /// committed, unless bit 1 ([`TF_RESTART_WIPE_STATE`]) deletes the state; bit 3
    /// ([`TF_RESTART_DROP_SIGNING_IMAGE`]) deletes tenderlink's signing image. Either keeps the seed.
    /// The non-finalized blocks are kept too, as their backup holds them, except with `val[1]` n
    /// above 0, when those at height n and above are lost, as from a backup that had not caught up.
    /// Data, if any, is a zebrad.toml fragment like the leading SET_PARAMS's node config, which the
    /// lives after it run with in place of the file's, as a node restarted on a new release does.
    pub const RESTART: TFInstrKind = 41;
    /// The node has reported exactly `val[0]` distinct conflicting BFT quorums (another block
    /// with a valid certificate at a height it decided); no data.
    pub const EXPECT_BFT_CONFLICTS: TFInstrKind = 42;
    /// The node has restored its stored BFT chain exactly `val[0]` times since it started (this
    /// life, after a RESTART), and tenderlink is held back catching up (`val[1]` 1) or is not (0);
    /// `val[1]` `TF_BFT_HELD_ANY` does not look. Read once the sync loop has settled.
    pub const EXPECT_BFT_RESTORES: TFInstrKind = 43;
    /// The node has sent, since the test began, its own vote or proposal of kind `val[0]` (as
    /// EXPECT_BFT_SENT's) at `val[1]`, of any value, carrying a co-signature by its hot key of the
    /// version in the data (a little-endian u64). With SHOULD_FAIL, that it has sent no such
    /// thing with that co-signature; pair it with an EXPECT_BFT_SENT to show it sent one at all.
    pub const EXPECT_BFT_COSIGNED: TFInstrKind = 44;
    /// The node's BFT engine has kept exactly `val[0]` bundles of evidence of equivocation (two
    /// different votes one identity signed at one height, round and step); no data. With `val[1]`
    /// 1 ([`TF_BFT_EVIDENCE_LOGGED`]), the node's evidence log holds exactly `val[0]` lines
    /// instead, whatever the engine holds in memory.
    pub const EXPECT_BFT_EVIDENCE: TFInstrKind = 45;
    /// Ask the host to propose. Data is the expected snapshot hash, empty for refusal.
    pub const EXPECT_PROPOSAL_SNAPSHOT: TFInstrKind = 46;
    /// Subscribe while fin is unset (0), check that no update is pending (1),
    /// or consume an update naming the block hash in data (2).
    pub const FIN_WATCH: TFInstrKind = 47;
    /// Consume this synthetic peer's queued output. Exactly one packet of the data's
    /// type byte must equal the complete data bytes; other packet types are ignored.
    /// Observe immediately after RECV_STP_PACKET, which clears earlier output and
    /// settles the receive loop. This does not observe STP authentication or sockets.
    pub const EXPECT_STP_PACKET: TFInstrKind = 48;
    /// Start an authenticated HTTP notification (0), require it to remain pending (1),
    /// or require its exact final response (2). Data is the requested hash;
    /// val[1] selects a block (0, including legacy files) or transaction (1).
    pub const HTTP_NOTIFY: TFInstrKind = 49;
    /// Request one archived decision through an authenticated native STP session.
    /// val[0] is the height, and data is the complete expected reply packet.
    pub const NATIVE_BFT_REQUEST: TFInstrKind = 50;
    /// Coordinate native repair: lagging readiness (0), target wait (1),
    /// sender service barrier (2), native peer after reopen (3), seal (4),
    /// sender hold before append (5), or receiver continuation readiness (6).
    /// val[1] is the exact chain length; data is the expected TFC tip.
    pub const NATIVE_REPAIR: TFInstrKind = 51;
    pub const COUNT: TFInstrKind = 52;

    pub fn str_from_kind(kind: TFInstrKind) -> &'static str {
        let kind = kind as usize;
        if kind < TF_INSTR_KIND_STRS.len() {
            TF_INSTR_KIND_STRS[kind]
        } else {
            "<unknown>"
        }
    }

    pub fn string_from_instr(bytes: &[u8], instr: &TFInstr) -> String {
        let mut str = Self::str_from_kind(instr.kind).to_string();
        str += " (";

        match tf_read_instr(&bytes, instr) {
            // Malformed blocks are what rejection tests load, so describing one must not panic:
            // this runs in the panic hook and in the GUI's file viewer.
            Some(TestInstr::LoadPoW(block)) => {
                let height = match block.coinbase_height() {
                    Some(height) => height.0.to_string(),
                    None => "no height".to_string(),
                };
                str += &format!("{} - {}, parent: {}", height, block.hash(), block.header.previous_block_hash)
            }
            Some(TestInstr::BftPushCandidate { block, .. }) => str += &format!("{} at BFT height {}", block.blake3_hash(), block.height),
            Some(TestInstr::BftFailDecisionWrites { count }) => str += &format!("the next {count} decision row write(s)"),
            Some(TestInstr::LoadPoS { block, .. }) => {
                match (block.headers.first(), block.headers.last()) {
                    (Some(first), Some(last)) => {
                        str += &format!(
                            "{}, snapshot: {}, hdrs: [{} .. {}]",
                            block.blake3_hash(),
                            block.snapshot_block_hash(),
                            BlockHash::from_header_data(first),
                            BlockHash::from_header_data(last)
                        )
                    }
                    _ => str += &format!("{}, no headers", block.blake3_hash()),
                }
            }
            Some(TestInstr::SetParams(params)) => {
                str += &format!(
                    "{} {:?}, roster {}",
                    params.bc_confirmation_depth_sigma, params.bootstrap, params.active_roster_max_n
                )
            }
            Some(TestInstr::ExpectPoWChainLength(h)) => str += &h.to_string(),
            Some(TestInstr::ExpectPoSChainLength(h, tip)) => {
                str += &h.to_string();
                if let Some(tip) = tip {
                    str += &format!(", tip {tip}");
                }
            }
            Some(TestInstr::ExpectPoWBlockFinality(hash, f)) => {
                str += &format!("{} => {:?}", hash, f)
            }
            Some(TestInstr::ExpectRosterIncludes(pub_key, stake)) => {
                str += &format!("{} => {}", PubKeyID(pub_key), stake)
            }
            Some(TestInstr::RosterForceInclude(pub_key, stake)) => {
                str += &format!("{} => {}", PubKeyID(pub_key), stake)
            }
            Some(TestInstr::ExpectRejectionReason(reason)) => str += &format!("{reason:?}"),
            Some(TestInstr::ExpectNodeAlive) => {}
            Some(TestInstr::RecvTx { tx, peer }) => str += &format!("{} via wire peer {peer}", tx.hash()),
            Some(TestInstr::SubmitTx(tx))
            | Some(TestInstr::ExpectMempoolContains(tx))
            | Some(TestInstr::ExpectMempoolAbsent(tx))
            | Some(TestInstr::ExpectMempoolRejected(tx)) => str += &tx.hash().to_string(),
            Some(TestInstr::ExpectBond(key, status, amount)) => {
                str += &format!("{} status {status} amount {amount}", BondKey(key))
            }
            Some(TestInstr::ExpectFinalizerBank(pub_key, amount)) => {
                str += &format!("{} => {amount}", PubKeyID(pub_key))
            }
            Some(TestInstr::ExpectPoolTotals(pools)) => str += &format!("{pools:?}"),
            Some(TestInstr::RecvPoW { block, peer, claim: Some(claim) }) => {
                str += &format!("{} bytes claimed as {} @ {} via STP peer {peer}", block.len(), claim.hash, claim.height)
            }
            Some(TestInstr::RecvPoW { block, peer, claim: None }) => {
                str += &match Block::zcash_deserialize_with_signatures(&block[..]) {
                    Ok(parsed) => format!("{} via STP peer {peer}", parsed.hash()),
                    Err(_) => format!("{} unparseable bytes via STP peer {peer}", block.len()),
                }
            }
            Some(TestInstr::MineFromTemplate { slot }) => {
                str += "from the node's template";
                if slot != 0 {
                    str += &format!(", into slot {slot}")
                }
            }
            Some(TestInstr::CheckPoW { block, now }) => str += &format!("{}, checks only, at time {now}", block.hash()),
            Some(TestInstr::CheckPoS(block)) => str += &block.blake3_hash().to_string(),
            Some(TestInstr::SetTime(unix_time)) => str += &unix_time.to_string(),
            Some(TestInstr::CallRpc { method, params }) => str += &format!("{method} {params}"),
            Some(TestInstr::HttpNotify { action, target }) => str += &format!("{action} {target}"),
            Some(TestInstr::NativeBftRequest { height, expected }) => str += &format!("{height} {} bytes", expected.len()),
            Some(TestInstr::NativeRepair { action, length, tip }) => str += &format!("{action} {length} {tip}"),
            Some(TestInstr::ExpectStakingReplayMatches(snapshot)) => match snapshot {
                Some(StakingSnapshot::Finalized(hash)) => str += &hash.to_string(),
                Some(StakingSnapshot::BestTip(hash)) => str += &format!("best tip {hash}"),
                None => {}
            },
            Some(TestInstr::BftRecvPacket { packet, finalizer }) => {
                str += &format!("{} bytes from finalizer {finalizer}", packet.len())
            }
            Some(TestInstr::BftRecvVote { finalizer, bits, height, round, value_id }) => {
                str += &format!(
                    "{} by finalizer {finalizer} at {height}.{round} for {}{}",
                    if bits & TF_BFT_PRECOMMIT != 0 { "precommit" } else { "prevote" },
                    if bits & TF_BFT_NIL != 0 {
                        "nil".to_string()
                    } else if bits & TF_BFT_FOR_NODE_PROPOSAL != 0 {
                        "the node's proposal".to_string()
                    } else {
                        value_id.map_or("nil".to_string(), |v| stored_hex32(&v))
                    },
                    if bits & TF_BFT_WRONG_NAMESPACE != 0 { ", wrong namespace" } else { "" },
                )
            }
            Some(TestInstr::BftRecvProposal { finalizer, height, round, valid_round, chunk_mask, value }) => {
                str += &format!(
                    "{} by finalizer {finalizer} at {height}.{round}, valid round {valid_round}, chunks {}",
                    stored_hex32(&bft_value_id(&value)),
                    if chunk_mask == 0 { "all".to_string() } else { format!("{chunk_mask:#x}") },
                )
            }
            Some(TestInstr::AdvanceTime { millis }) => str += &format!("{millis} ms"),
            Some(TestInstr::ExpectBftStep { height, round, step }) => str += &format!("{height}.{round} step {step}"),
            Some(TestInstr::ExpectBftSent { kind, height, round, value_id, for_node_proposal }) => {
                let subject = if for_node_proposal {
                    "the node's proposal".to_string()
                } else {
                    value_id.map_or("none".to_string(), |v| stored_hex32(&v))
                };
                str += &format!("kind {kind} at {height}.{round} for {subject}")
            }
            Some(TestInstr::ExpectBftProposer { finalizer, height, round }) => {
                str += &format!("finalizer {finalizer} at {height}.{round}")
            }
            Some(TestInstr::ExpectPoWTip { hash, slot }) | Some(TestInstr::ExpectFinalizedTip { hash, slot }) => {
                str += &match hash {
                    Some(hash) => hash.to_string(),
                    None if slot != 0 => format!("slot {slot}"),
                    None => "none".to_string(),
                }
            }
            Some(TestInstr::FinWatch(action)) => match action {
                FinWatch::Subscribe => str += "subscribe",
                FinWatch::Unchanged => str += "unchanged",
                FinWatch::Changed(hash) => str += &format!("changed {hash}"),
            },
            Some(TestInstr::RecvStpPacket { packet, peer, not_asked }) => {
                str += &format!("type {:?}, {} bytes from peer {peer}", packet.first(), packet.len());
                if not_asked {
                    str += ", not asked for a block";
                }
            }
            Some(TestInstr::ExpectStpPacket { packet, peer }) => {
                str += &format!("type {:?}, {} exact bytes to peer {peer}", packet.first(), packet.len())
            }
            Some(TestInstr::RecvTxStp { tx, peer }) => str += &format!("{} via STP peer {peer}", tx.hash()),
            Some(TestInstr::ClockStepDuring { millis, ticks }) => str += &format!("{millis} ms after {ticks} tick(s)"),
            Some(TestInstr::MempoolLag { tips }) => str += &format!("{tips} tip(s)"),
            Some(TestInstr::Restart { abort, wipe_state, drop_signing_image, lose_from, node_config }) => {
                str += if abort { "abort" } else { "exit" };
                if wipe_state {
                    str += ", deleting the state";
                }
                if drop_signing_image {
                    str += ", deleting the signing image";
                }
                if let Some(height) = lose_from {
                    str += &format!(", losing non-finalized blocks from {height}");
                }
                if let Some(node_config) = node_config {
                    str += &format!(", coming back with a node config of {} bytes", node_config.len());
                }
            }
            Some(TestInstr::ExpectBftRestores { restores, held }) => {
                str += &format!("{restores} restore(s), held {}", held.map_or("any".to_string(), |held| held.to_string()))
            }
            Some(TestInstr::ExpectBftCosigned { kind, height, round, key_version }) => {
                str += &format!("kind {kind} at {height}.{round}, co-signed with v{key_version}")
            }
            Some(TestInstr::ExpectBftConflicts { count }) => str += &format!("{count}"),
            Some(TestInstr::ExpectBftEvidence { count, logged }) => str += &format!("{count}{}", if logged { " logged" } else { "" }),
            Some(TestInstr::ExpectProposalSnapshot(hash)) => {
                str += &hash.map_or_else(|| "-".to_string(), |h| h.to_string());
            }
            Some(TestInstr::ExpectBftDropped { dropped, hash }) => {
                str += &format!("{dropped}");
                if let Some(hash) = hash {
                    str += &format!(" over {hash}");
                }
            }
            None => {}
        }

        str += ")";

        if instr.flags != 0 {
            str += " [";
            if (instr.flags & SHOULD_FAIL) != 0 {
                str += " SHOULD_FAIL";
            }
            if (instr.flags & SHOULD_DEFER) != 0 {
                str += " SHOULD_DEFER";
            }
            if (instr.flags & ANY_OUTCOME) != 0 {
                str += " ANY_OUTCOME";
            }
            str += " ]";
        }

        str
    }

    pub fn data_slice<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        self.data.as_byte_slice_in(bytes)
    }
}

/// LOAD_POW's doorways, in `val[1]`.
pub const TF_POW_DIRECT: u64 = 0;
pub const TF_POW_STP_PEER: u64 = 1;
pub const TF_POW_TEMPLATE: u64 = 2;
pub const TF_POW_CHECK: u64 = 3;
pub const TF_POW_STP_CLAIMED: u64 = 4;

/// `TFInstr::RECV_STP_PACKET`'s `val[1]`: the node must not ask the peer for a block.
pub const TF_STP_NOT_ASKED: u64 = 1;

/// What a synthetic STP peer advertises for the bytes it serves under `TF_POW_STP_CLAIMED`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StpClaim {
    pub hash: ZebBlockHash,
    pub parent: ZebBlockHash,
    pub height: u32,
}

impl StpClaim {
    /// How many bytes of a `TF_POW_STP_CLAIMED` instruction's data the claim takes.
    pub const SIZE: usize = 32 + 32 + 4;

    /// The claim of an honest peer that has `block`.
    pub fn of(block: &Block) -> Option<StpClaim> {
        Some(StpClaim { hash: block.hash(), parent: block.header.previous_block_hash, height: block.coinbase_height()?.0 })
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.hash.0);
        out.extend_from_slice(&self.parent.0);
        out.extend_from_slice(&self.height.to_le_bytes());
    }

    /// The claim, and the bytes served under it.
    fn read(data: &[u8]) -> Option<(StpClaim, &[u8])> {
        if data.len() < Self::SIZE {
            return None;
        }
        let hash = ZebBlockHash(data[..32].try_into().ok()?);
        let parent = ZebBlockHash(data[32..64].try_into().ok()?);
        let height = u32::from_le_bytes(data[64..68].try_into().ok()?);
        Some((StpClaim { hash, parent, height }, &data[Self::SIZE..]))
    }
}

/// EXPECT_BFT_RESTORES's `val[1]` when it does not look at whether tenderlink is held.
pub const TF_BFT_HELD_ANY: u64 = 2;

/// SUBMIT_TX's doorways, in `val[1]`.
pub const TF_TX_LOCAL: u64 = 0;
pub const TF_TX_WIRE: u64 = 1;
pub const TF_TX_STP_PEER: u64 = 2;

// Flags
pub const SHOULD_FAIL: u32 = 1 << 0;

/// RESTART's `val[0]` bit for a restart that deletes the state, beside bit 0 for an abort.
pub const TF_RESTART_WIPE_STATE: u64 = 1 << 1;
/// EXPECT_BFT_EVIDENCE's `val[1]` for a count of the node's evidence log, not of what its engine holds.
pub const TF_BFT_EVIDENCE_LOGGED: u64 = 1;
// RESTART's `val[0]` bit 2 is retired: it put the node's tenderlink WAL back in its state. A file
// that sets it does not parse.
/// RESTART's `val[0]` bit for a restart that deletes tenderlink's signing image and its journal, beside
/// the seed, keeping the seed and the state: a finalizer that comes back with its decided chain and
/// no record of what it signed.
pub const TF_RESTART_DROP_SIGNING_IMAGE: u64 = 1 << 3;
/// The block is held pending (an unknown parent, or a wait on BFT) rather than accepted or
/// rejected. Overrides SHOULD_FAIL.
pub const SHOULD_DEFER: u32 = 1 << 1;
/// Any verdict passes: for an action whose outcome the writer cannot know, such as a fuzzed
/// block. What it does not cover is the node giving no verdict at all, which still fails, as do
/// the expectations that follow. Overrides SHOULD_FAIL and SHOULD_DEFER.
pub const ANY_OUTCOME: u32 = 1 << 2;
/// BFT_RECV_PROPOSAL only: the proposal's parent is the node's decided tip, put in place of the
/// one the value names before it is signed. A writer that let the node's own proposal be decided
/// cannot name that block, whose certificate holds the precommits the node gathered.
pub const TF_BFT_ON_NODE_TIP: u32 = 1 << 3;
/// BFT_RECV_PROPOSAL only: the synthetic finalizer co-signs its header with its next hot-key
/// version, as `TF_BFT_COSIGN_NEXT` does for a vote.
pub const TF_BFT_PROPOSAL_COSIGN_NEXT: u32 = 1 << 4;

pub struct TF {
    pub instrs: Vec<TFInstr>,
    pub data: Vec<u8>,
}

pub const TF_NOT_YET_FINALIZED: u64 = 0;
pub const TF_FINALIZED: u64 = 1;
pub const TF_CANT_BE_FINALIZED: u64 = 2;

pub fn finality_from_val(val: &[u64; 2]) -> Option<TFLBlockFinality> {
    if (val[0] == 0) {
        None
    } else {
        match (val[1]) {
            test_format::TF_NOT_YET_FINALIZED => Some(TFLBlockFinality::NotYetFinalized),
            test_format::TF_FINALIZED => Some(TFLBlockFinality::Finalized),
            test_format::TF_CANT_BE_FINALIZED => Some(TFLBlockFinality::CantBeFinalized),
            _ => panic!("unexpected finality value"),
        }
    }
}

pub fn val_from_finality(val: Option<TFLBlockFinality>) -> [u64; 2] {
    match (val) {
        Some(TFLBlockFinality::NotYetFinalized) => [1u64, test_format::TF_NOT_YET_FINALIZED],
        Some(TFLBlockFinality::Finalized) => [1u64, test_format::TF_FINALIZED],
        Some(TFLBlockFinality::CantBeFinalized) => [1u64, test_format::TF_CANT_BE_FINALIZED],
        None => [0u64; 2],
    }
}

/// How [`read_instrs`] runs a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadOptions {
    /// The instructions before this index submit their PoW blocks through
    /// [`zebra_state::new_network::submit_trusted_block_to_new_network`]: the blocks' proofs,
    /// signatures and scripts are not checked. 0 trusts none. Set only for a chain prefix the
    /// operator has marked trusted (see `chain_prefix`).
    pub trusted_before: usize,
    /// Race mode: a run of PoW and transaction deliveries (LOAD_POW and SUBMIT_TX, through any
    /// doorway) is sent all at once, without waiting for each verdict, which is not checked; every
    /// other instruction first waits for the run to finish, then runs as usual. The deliveries race
    /// each other and the node's pipelines, and the expectations after them check where it settled.
    /// EXPECT_REJECTION_REASON, which reads the instruction before it, is skipped.
    pub race: bool,
    /// The file is a chain prefix being imported (`chain_prefix`): every TFC it carries past the
    /// genesis is admitted on its certificate (`force_feed_tfc`).
    pub importing_prefix: bool,
    /// Wait for a block verdict. Large test-only finalization batches can take longer
    /// than the normal per-instruction wait in a debug build.
    pub verdict_wait: Duration,
}

impl ReadOptions {
    /// Every check runs.
    pub const UNTRUSTED: ReadOptions = ReadOptions { trusted_before: 0, race: false, importing_prefix: false, verdict_wait: NODE_ANSWER_WAIT };
}

impl Default for ReadOptions {
    fn default() -> Self { Self::UNTRUSTED }
}

/// The file magic this build writes. Version 1 always writes the staking calendar in SET_PARAMS
/// and may follow it with a node config fragment; version 0 files are still read.

pub const TF_MAGIC: &[u8; 8] = b"ZECCLTF1";
const TF_MAGIC_V0: &[u8; 8] = b"ZECCLTF0";

/// 1 for a current file, 0 for one from before the format was versioned.
fn file_version(bytes: &[u8]) -> u8 {
    if bytes.starts_with(TF_MAGIC_V0) {
        0
    } else {
        1
    }
}

impl TF {
    pub fn new(params: &ZcashCrosslinkParameters) -> TF {
        Self::new_with_node_config(params, "")
    }

    /// Also sets parts of the node's config: `node_config` is a zebrad.toml fragment, of which
    /// the harness takes the `[network]` parameters (on regtest, under the Crosslink parameters
    /// given here), the `[state]` slashfork schedule, and `[state] network_checkpoint`.
    pub fn new_with_node_config(params: &ZcashCrosslinkParameters, node_config: &str) -> TF {
        let mut tf = TF {
            instrs: Vec::new(),
            data: Vec::new(),
        };

        // Enforce that every parameter is written: adding a member fails to compile here.
        let ZcashCrosslinkParameters {
            bc_confirmation_depth_sigma,
            bootstrap,
            // Read back from the bootstrap (`BftBootstrap::finality_wait`).
            finality_wait: _,
            staking,
            active_roster_max_n,
        } = *params;
        let cap = u64::try_from(active_roster_max_n).expect("a roster cap fits in a u64");
        tf.push_instr_ex(
            TFInstr::SET_PARAMS,
            0,
            &params_to_bytes(bootstrap, staking, node_config),
            [bc_confirmation_depth_sigma, cap],
        );

        tf
    }

    pub fn push_serialize<Z: ZcashSerialize>(&mut self, z: &Z) -> TFSlice {
        let bgn = (size_of::<TFHdr>() + self.data.len()) as u64;
        z.zcash_serialize(&mut self.data);
        let end = (size_of::<TFHdr>() + self.data.len()) as u64;

        TFSlice {
            o: bgn,
            size: end - bgn,
        }
    }

    pub fn push_data(&mut self, bytes: &[u8]) -> TFSlice {
        let result = TFSlice {
            o: (size_of::<TFHdr>() + self.data.len()) as u64,
            size: bytes.len() as u64,
        };
        self.data.write_all(bytes);
        result
    }

    pub fn push_instr_ex(&mut self, kind: TFInstrKind, flags: u32, data: &[u8], val: [u64; 2]) {
        let data = self.push_data(data);
        self.instrs.push(TFInstr {
            kind,
            flags,
            data,
            val,
        });
    }

    pub fn push_instr(&mut self, kind: TFInstrKind, data: &[u8]) {
        self.push_instr_ex(kind, 0, data, [0; 2])
    }

    pub fn push_instr_val(&mut self, kind: TFInstrKind, val: [u64; 2]) {
        self.push_instr_ex(kind, 0, &[0; 0], val)
    }

    pub fn push_instr_serialize_ex<Z: ZcashSerialize>(
        &mut self,
        kind: TFInstrKind,
        flags: u32,
        data: &Z,
        val: [u64; 2],
    ) {
        let data = self.push_serialize(data);
        self.instrs.push(TFInstr {
            kind,
            flags,
            data,
            val,
        });
    }

    pub fn push_instr_serialize<Z: ZcashSerialize>(&mut self, kind: TFInstrKind, data: &Z) {
        self.push_instr_serialize_ex(kind, 0, data, [0; 2])
    }

    pub fn push_instr_load_pow(&mut self, data: &Block, flags: u32) {
        self.push_block(data, flags, [0, TF_POW_DIRECT])
    }
    /// The block and its certificate's signatures.
    fn push_block(&mut self, block: &Block, flags: u32, val: [u64; 2]) {
        let bytes = block.zcash_serialize_with_signatures().expect("a test file's block has its signatures");
        self.push_instr_ex(TFInstr::LOAD_POW, flags, &bytes, val)
    }
    pub fn push_instr_load_pow_bytes(&mut self, data: &[u8], flags: u32) {
        self.push_instr_ex(TFInstr::LOAD_POW, flags, data, [0, TF_POW_DIRECT])
    }

    /// A decided block and its fat pointer.
    pub fn push_instr_load_pos(&mut self, data: &TFCAndFatPointerToItWrap, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::LOAD_POS, flags, data, [0, 0])
    }
    pub fn push_instr_load_pos_bytes(&mut self, data: &[u8], flags: u32) {
        self.push_instr_ex(TFInstr::LOAD_POS, flags, data, [0; 2])
    }

    /// `BFT_FAIL_DECISION_WRITES`: the node's next `count` decision row writes fail.
    pub fn push_instr_bft_fail_decision_writes(&mut self, count: u64, flags: u32) {
        self.push_instr_ex(TFInstr::BFT_FAIL_DECISION_WRITES, flags, &[0; 0], [count, 0])
    }

    /// `BFT_PUSH_CANDIDATE`: `data` handed over as the node's own tenderlink hands a decision.
    pub fn push_instr_bft_push_candidate(&mut self, data: &TFCAndFatPointerToItWrap, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::BFT_PUSH_CANDIDATE, flags, data, [0, 0])
    }

    pub fn push_instr_expect_pow_chain_length(&mut self, length: usize, flags: u32) {
        self.push_instr_ex(
            TFInstr::EXPECT_POW_CHAIN_LENGTH,
            flags,
            &[0; 0],
            [length as u64, 0],
        )
    }

    pub fn push_instr_expect_pos_chain_length(&mut self, length: usize, flags: u32) {
        self.push_instr_ex(
            TFInstr::EXPECT_POS_CHAIN_LENGTH,
            flags,
            &[0; 0],
            [length as u64, 0],
        )
    }

    pub fn push_instr_expect_pos_chain_tip(&mut self, length: usize, tip: TFCHash, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_POS_CHAIN_LENGTH, flags, &tip.0, [length as u64, 0])
    }

    pub fn push_instr_expect_pow_block_finality(
        &mut self,
        pow_hash: &ZebBlockHash,
        finality: Option<TFLBlockFinality>,
        flags: u32,
    ) {
        self.push_instr_ex(
            TFInstr::EXPECT_POW_BLOCK_FINALITY,
            flags,
            &pow_hash.0,
            test_format::val_from_finality(finality),
        )
    }

    pub fn push_instr_roster_force_include(&mut self, pub_key: [u8; 32], stake: u64, flags: u32) {
        self.push_instr_ex(TFInstr::ROSTER_FORCE_INCLUDE, flags, &pub_key, [stake, 0])
    }

    pub fn push_instr_expect_roster_includes(&mut self, pub_key: [u8; 32], stake: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_ROSTER_INCLUDES, flags, &pub_key, [stake, 0])
    }

    pub fn push_instr_expect_rejection_reason(&mut self, reason: &str, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_REJECTION_REASON, flags, reason.as_bytes(), [0; 2])
    }

    pub fn push_instr_expect_node_alive(&mut self, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_NODE_ALIVE, flags, &[0; 0], [0; 2])
    }

    /// `tx` in a `tx` wire message from synthetic peer `peer`.
    pub fn push_instr_recv_tx_wire(&mut self, tx: &Transaction, peer: u64, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::SUBMIT_TX, flags, tx, [peer, TF_TX_WIRE])
    }

    pub fn push_instr_submit_tx(&mut self, tx: &Transaction, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::SUBMIT_TX, flags, tx, [0, TF_TX_LOCAL])
    }

    pub fn push_instr_expect_mempool_contains(&mut self, tx: &Transaction, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::EXPECT_MEMPOOL_CONTAINS, flags, tx, [0; 2])
    }

    pub fn push_instr_expect_mempool_absent(&mut self, tx: &Transaction, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::EXPECT_MEMPOOL_ABSENT, flags, tx, [0; 2])
    }

    pub fn push_instr_expect_mempool_rejected(&mut self, tx: &Transaction, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::EXPECT_MEMPOOL_REJECTED, flags, tx, [0; 2])
    }

    /// `status` is a `TF_BOND_*` code; either argument may be `TEST_STAKE_IGNORED`.
    pub fn push_instr_expect_bond(&mut self, bond_key: [u8; 32], status: u64, amount: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BOND, flags, &bond_key, [amount, status])
    }

    pub fn push_instr_expect_finalizer_bank(&mut self, pub_key: [u8; 32], amount: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_FINALIZER_BANK, flags, &pub_key, [amount, 0])
    }

    /// Delegated, undelegated and finalizer rewards pool totals; any may be `TEST_STAKE_IGNORED`.
    pub fn push_instr_expect_pool_totals(&mut self, delegated: u64, undelegated: u64, finalizer_rewards: u64, flags: u32) {
        let mut data = Vec::with_capacity(24);
        for amount in [delegated, undelegated, finalizer_rewards] {
            data.extend_from_slice(&amount.to_le_bytes());
        }
        self.push_instr_ex(TFInstr::EXPECT_POOL_TOTALS, flags, &data, [0; 2])
    }

    /// A block served over the STP block-sync exchange by synthetic peer `peer`.
    pub fn push_instr_recv_pow(&mut self, block: &Block, peer: u64, flags: u32) {
        self.push_block(block, flags, [peer, TF_POW_STP_PEER])
    }

    /// Block bytes served as-is, for encodings `Block` would not produce.
    pub fn push_instr_recv_pow_bytes(&mut self, block: &[u8], peer: u64, flags: u32) {
        self.push_instr_ex(TFInstr::LOAD_POW, flags, block, [peer, TF_POW_STP_PEER])
    }

    /// `bytes`, whatever they are, served by synthetic peer `peer` as the block `claim` names.
    pub fn push_instr_recv_pow_claimed(&mut self, claim: StpClaim, bytes: &[u8], peer: u64, flags: u32) {
        let mut data = Vec::with_capacity(StpClaim::SIZE + bytes.len());
        claim.write(&mut data);
        data.extend_from_slice(bytes);
        self.push_instr_ex(TFInstr::LOAD_POW, flags, &data, [peer, TF_POW_STP_CLAIMED])
    }

    pub fn push_instr_recv_stp_packet(&mut self, packet: &[u8], peer: u64, flags: u32) {
        self.push_instr_ex(TFInstr::RECV_STP_PACKET, flags, packet, [peer, 0])
    }

    /// Assert one exact reply of this packet type in the peer's queued output.
    pub fn push_instr_expect_stp_packet(&mut self, packet: &[u8], peer: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_STP_PACKET, flags, packet, [peer, 0])
    }

    /// Start (0), inspect pending (1), or finish (2) an authenticated notification.
    pub fn push_instr_http_notify(&mut self, action: u64, target: HttpNotificationTarget) {
        let (kind, hash) = match target {
            HttpNotificationTarget::Block(hash) => (0, hash.0),
            HttpNotificationTarget::Transaction(hash) => (1, hash.0),
        };
        self.push_instr_ex(TFInstr::HTTP_NOTIFY, 0, &hash, [action, kind])
    }

    /// As `push_instr_recv_stp_packet`, and the node must not ask the peer for a block after it.
    pub fn push_instr_recv_stp_packet_not_asked(&mut self, packet: &[u8], peer: u64, flags: u32) {
        self.push_instr_ex(TFInstr::RECV_STP_PACKET, flags, packet, [peer, TF_STP_NOT_ASKED])
    }

    pub fn push_instr_recv_tx_stp(&mut self, tx: &Transaction, peer: u64, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::SUBMIT_TX, flags, tx, [peer, TF_TX_STP_PEER])
    }

    pub fn push_instr_mine_from_template(&mut self, flags: u32) {
        self.push_instr_ex(TFInstr::LOAD_POW, flags, &[0; 0], [0, TF_POW_TEMPLATE])
    }

    /// As push_instr_mine_from_template, remembering the mined block's hash in `slot` (non-zero).
    pub fn push_instr_mine_from_template_into(&mut self, slot: u64, flags: u32) {
        self.push_instr_ex(TFInstr::LOAD_POW, flags, &[0; 0], [slot, TF_POW_TEMPLATE])
    }

    pub fn push_instr_expect_pow_tip(&mut self, hash: &ZebBlockHash, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_POW_TIP, flags, &hash.0, [0; 2])
    }

    pub fn push_instr_expect_pow_tip_slot(&mut self, slot: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_POW_TIP, flags, &[0; 0], [slot, 0])
    }

    /// `None` expects that nothing is finalized yet.
    pub fn push_instr_expect_finalized_tip(&mut self, hash: Option<&ZebBlockHash>, flags: u32) {
        match hash {
            Some(hash) => self.push_instr_ex(TFInstr::EXPECT_FINALIZED_TIP, flags, &hash.0, [0; 2]),
            None => self.push_instr_ex(TFInstr::EXPECT_FINALIZED_TIP, flags, &[0; 0], [0; 2]),
        }
    }

    pub fn push_instr_expect_finalized_tip_slot(&mut self, slot: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_FINALIZED_TIP, flags, &[0; 0], [slot, 0])
    }

    pub fn push_instr_subscribe_fin_watch(&mut self) {
        self.push_instr_ex(TFInstr::FIN_WATCH, 0, &[], [0, 0])
    }

    pub fn push_instr_check_fin_watch(&mut self, changed_to: Option<&ZebBlockHash>) {
        let data = changed_to.map_or(&[][..], |hash| &hash.0[..]);
        self.push_instr_ex(TFInstr::FIN_WATCH, 0, data, [1 + u64::from(changed_to.is_some()), 0])
    }

    /// The header and body checks on `block`, taking the current time to be `now_unix_time`.
    pub fn push_instr_check_pow(&mut self, block: &Block, now_unix_time: u64, flags: u32) {
        self.push_block(block, flags, [now_unix_time, TF_POW_CHECK])
    }

    /// Whether the node would accept this PoS block as a proposal now, without storing it.
    pub fn push_instr_check_pos(&mut self, data: &TFCAndFatPointerToItWrap, flags: u32) {
        self.push_instr_serialize_ex(TFInstr::CHECK_POS, flags, data, [0; 2])
    }

    /// The node's clock reads `unix_time` until set again; 0 returns it to the real clock.
    /// `params` is the JSON params array or object, e.g. `[]` or `["abc", 1]`.
    pub fn push_instr_call_rpc(&mut self, method: &str, params: &str, flags: u32) {
        let data = format!("{method}\n{params}");
        self.push_instr_ex(TFInstr::CALL_RPC, flags, data.as_bytes(), [0; 2])
    }

    pub fn push_instr_expect_staking_replay_matches(&mut self, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_STAKING_REPLAY_MATCHES, flags, &[0; 0], [0; 2])
    }

    pub fn push_instr_expect_finalized_snapshot_staking(&mut self, snapshot: ZebBlockHash, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_STAKING_REPLAY_MATCHES, flags, &snapshot.0, [0; 2])
    }

    pub fn push_instr_expect_best_tip_staking(&mut self, snapshot: ZebBlockHash) {
        self.push_instr_ex(TFInstr::EXPECT_STAKING_REPLAY_MATCHES, 0, &snapshot.0, [1, 0])
    }

    pub fn push_instr_set_time(&mut self, unix_time: u64, flags: u32) {
        self.push_instr_ex(TFInstr::SET_TIME, flags, &[0; 0], [unix_time, 0])
    }

    pub fn push_instr_bft_recv_packet(&mut self, finalizer: u64, packet: &[u8], flags: u32) {
        self.push_instr_ex(TFInstr::BFT_RECV_PACKET, flags, packet, [finalizer, 0])
    }

    /// `value_id` is ignored with TF_BFT_NIL or TF_BFT_FOR_NODE_PROPOSAL in `bits`.
    pub fn push_instr_bft_recv_vote(&mut self, finalizer: u16, bits: u64, height: u64, round: u32, value_id: &[u8; 32], flags: u32) {
        let data: &[u8] = if bits & (TF_BFT_NIL | TF_BFT_FOR_NODE_PROPOSAL) != 0 { &[] } else { value_id };
        self.push_instr_ex(TFInstr::BFT_RECV_VOTE, flags, data, [u64::from(finalizer) | bits, bft_height_round(height, round)])
    }

    /// `chunk_mask` has a bit for each [`TF_PROPOSAL_CHUNK_SIZE`] bytes of `value`; 0 sends every chunk; `valid_round` is -1 for none.
    pub fn push_instr_bft_recv_proposal(&mut self, finalizer: u16, height: u64, round: u32, valid_round: i64, chunk_mask: u32, value: &[u8], flags: u32) {
        let valid_round = u64::try_from(valid_round + 1).unwrap_or(0) & 0xffff;
        let val0 = u64::from(finalizer) | valid_round << 16 | u64::from(chunk_mask) << 32;
        self.push_instr_ex(TFInstr::BFT_RECV_PROPOSAL, flags, value, [val0, bft_height_round(height, round)])
    }

    pub fn push_instr_advance_time(&mut self, millis: u64, flags: u32) {
        self.push_instr_ex(TFInstr::ADVANCE_TIME, flags, &[0; 0], [millis, 0])
    }

    /// `step` is `None` for any step.
    pub fn push_instr_expect_bft_step(&mut self, height: u64, round: u32, step: Option<BftStep>, flags: u32) {
        let step = match step {
            Some(BftStep::Propose) => 0,
            Some(BftStep::Prevote) => 1,
            Some(BftStep::Precommit) => 2,
            Some(BftStep::PreRound | BftStep::Decided) => panic!("the format has no code for {step:?}"),
            None => TF_BFT_ANY_STEP,
        };
        self.push_instr_ex(TFInstr::EXPECT_BFT_STEP, flags, &[0; 0], [height, u64::from(round) << 8 | step])
    }

    /// `kind` 0 prevote, 1 precommit, 2 proposal. `None` is a nil vote or any proposal.
    pub fn push_instr_expect_bft_sent(&mut self, kind: u64, height: u64, round: u32, value_id: Option<&[u8; 32]>, flags: u32) {
        let data: &[u8] = match value_id { Some(value_id) => value_id, None => &[] };
        self.push_instr_ex(TFInstr::EXPECT_BFT_SENT, flags, data, [kind, bft_height_round(height, round)])
    }

    /// Expect the node's outbound vote to name the actual proposal it sent for this round.
    pub fn push_instr_expect_bft_vote_for_own_proposal(&mut self, kind: u64, height: u64, round: u32, flags: u32) {
        assert!(kind < 2, "only prevote and precommit name a proposal");
        self.push_instr_expect_bft_sent(kind | TF_BFT_FOR_NODE_PROPOSAL, height, round, None, flags);
    }

    /// `finalizer` is a synthetic finalizer's index, or TF_BFT_THE_NODE.
    pub fn push_instr_expect_bft_proposer(&mut self, finalizer: u64, height: u64, round: u32, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BFT_PROPOSER, flags, &[0; 0], [finalizer, bft_height_round(height, round)])
    }

    pub fn push_instr_clock_step_during(&mut self, millis: u64, ticks: u64) {
        self.push_instr_ex(TFInstr::CLOCK_STEP_DURING, 0, &[0; 0], [millis, ticks])
    }

    /// `kind` as `push_instr_expect_bft_sent`'s; the node's own, co-signed with its hot key of
    /// `key_version`.
    pub fn push_instr_expect_bft_cosigned(&mut self, kind: u64, height: u64, round: u32, key_version: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BFT_COSIGNED, flags, &key_version.to_le_bytes(), [kind, bft_height_round(height, round)])
    }

    /// `held`: whether tenderlink must be held back catching up; `None` does not look.
    pub fn push_instr_expect_bft_restores(&mut self, restores: u32, held: Option<bool>, flags: u32) {
        let held = held.map_or(TF_BFT_HELD_ANY, u64::from);
        self.push_instr_ex(TFInstr::EXPECT_BFT_RESTORES, flags, &[0; 0], [u64::from(restores), held])
    }

    /// `abort`: the node aborts, as a crash does, rather than exiting once the sync loop settles.
    pub fn push_instr_restart(&mut self, abort: bool) {
        self.push_instr_ex(TFInstr::RESTART, 0, &[0; 0], [u64::from(abort), 0])
    }

    /// As `push_instr_restart`, the node coming back with its state deleted and its seed kept, as
    /// an operator who deletes the state to resync leaves it.
    pub fn push_instr_restart_wiping_state(&mut self, abort: bool) {
        self.push_instr_ex(TFInstr::RESTART, 0, &[0; 0], [u64::from(abort) | TF_RESTART_WIPE_STATE, 0])
    }

    /// As `push_instr_restart`, the node coming back with tenderlink's signing image deleted and its seed
    /// and state kept: a finalizer with a decided chain and no record of what it signed.
    pub fn push_instr_restart_dropping_signing_image(&mut self, abort: bool) {
        self.push_instr_ex(TFInstr::RESTART, 0, &[0; 0], [u64::from(abort) | TF_RESTART_DROP_SIGNING_IMAGE, 0])
    }

    /// As `push_instr_restart`, losing the non-finalized blocks at `lose_from` and above.
    pub fn push_instr_restart_losing(&mut self, abort: bool, lose_from: u32) {
        assert!(lose_from > 0, "the genesis block is always finalized");
        self.push_instr_ex(TFInstr::RESTART, 0, &[0; 0], [u64::from(abort), u64::from(lose_from)])
    }

    /// As `push_instr_restart`, the node coming back with `node_config` in place of the file's (see
    /// [`TF::new_with_node_config`]).
    pub fn push_instr_restart_with_config(&mut self, abort: bool, node_config: &str) {
        assert!(!node_config.is_empty(), "an empty node config is a restart without one");
        self.push_instr_ex(TFInstr::RESTART, 0, node_config.as_bytes(), [u64::from(abort), 0])
    }

    pub fn push_instr_mempool_lag(&mut self, tips: u64) {
        self.push_instr_ex(TFInstr::MEMPOOL_LAG, 0, &[0; 0], [tips, 0])
    }

    /// `hash`, when given, is the block the dropped-BFT record must name.
    /// `EXPECT_BFT_CONFLICTS`: the node has reported exactly `count` distinct conflicting quorums.
    pub fn push_instr_expect_bft_conflicts(&mut self, count: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BFT_CONFLICTS, flags, &[0; 0], [count, 0])
    }

    pub fn push_instr_expect_bft_evidence(&mut self, count: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BFT_EVIDENCE, flags, &[0; 0], [count, 0])
    }

    /// `EXPECT_BFT_EVIDENCE` of the node's evidence log, which outlives a restart.
    pub fn push_instr_expect_bft_evidence_logged(&mut self, count: u64, flags: u32) {
        self.push_instr_ex(TFInstr::EXPECT_BFT_EVIDENCE, flags, &[0; 0], [count, TF_BFT_EVIDENCE_LOGGED])
    }

    pub fn push_instr_expect_proposal_snapshot(&mut self, hash: Option<&ZebBlockHash>, flags: u32) {
        let data = hash.map_or(&[][..], |hash| &hash.0[..]);
        self.push_instr_ex(TFInstr::EXPECT_PROPOSAL_SNAPSHOT, flags, data, [0; 2])
    }

    pub fn push_instr_expect_bft_dropped(&mut self, dropped: bool, hash: Option<&ZebBlockHash>, flags: u32) {
        let data = hash.map_or(&[][..], |hash| &hash.0[..]);
        self.push_instr_ex(TFInstr::EXPECT_BFT_DROPPED, flags, data, [u64::from(dropped), 0])
    }

    /// A block the node must reject for `reason`, and must survive rejecting: the load, the
    /// reason check, and the liveness check, as three instructions.
    pub fn push_instr_load_pow_rejected(&mut self, block: &Block, reason: &str) {
        self.push_instr_load_pow(block, SHOULD_FAIL);
        self.push_instr_expect_rejection_reason(reason, 0);
        self.push_instr_expect_node_alive(0);
    }

    fn is_a_power_of_2(v: usize) -> bool {
        v != 0 && ((v & (v - 1)) == 0)
    }

    fn align_up(v: usize, mut align: usize) -> usize {
        assert!(Self::is_a_power_of_2(align));
        align -= 1;
        (v + align) & !align
    }

    pub fn write<W: std::io::Write>(&self, writer: &mut W) -> bool {
        let instrs_o_unaligned = size_of::<TFHdr>() + self.data.len();
        let instrs_o = Self::align_up(instrs_o_unaligned, align_of::<TFInstr>());
        let hdr = TFHdr {
            magic: *TF_MAGIC,
            instrs_o: instrs_o as u64,
            instrs_n: self.instrs.len() as u32,
            instr_size: size_of::<TFInstr>() as u32,
        };
        writer
            .write_all(hdr.as_bytes())
            .expect("writing shouldn't fail");
        writer
            .write_all(&self.data)
            .expect("writing shouldn't fail");

        if instrs_o > instrs_o_unaligned {
            const ALIGN_0S: [u8; align_of::<TFInstr>()] = [0u8; align_of::<TFInstr>()];
            let align_size = instrs_o - instrs_o_unaligned;
            let align_bytes = &ALIGN_0S[..align_size];
            writer.write_all(align_bytes);
        }
        writer
            .write_all(self.instrs.as_bytes())
            .expect("writing shouldn't fail");

        true
    }

    pub fn write_to_file(&self, path: &std::path::Path) -> bool {
        if let Ok(mut file) = std::fs::File::create(path) {
            self.write(&mut file)
        } else {
            false
        }
    }

    pub fn write_to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes);
        bytes
    }

    // Simple version, all in one go... for large files we'll want to break this up; get hdr &
    // get/stream instrs, then read data as needed
    /// Every offset and length in the file is checked here, so nothing that later slices the
    /// file can index out of bounds: the GUI opens arbitrary files, and a panic there aborts the
    /// running node.
    pub fn read_from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let tf_hdr = match TFHdr::ref_from_prefix(bytes) {
            Ok((hdr, _)) => hdr,
            Err(err) => return Err(err.to_string()),
        };
        if &tf_hdr.magic != TF_MAGIC && &tf_hdr.magic != TF_MAGIC_V0 {
            return Err(format!("not a crosslink test file: magic {:?}", tf_hdr.magic));
        }
        if tf_hdr.instr_size as usize != size_of::<TFInstr>() {
            return Err(format!(
                "instruction size is {} bytes, this build reads {}",
                tf_hdr.instr_size,
                size_of::<TFInstr>()
            ));
        }
        let instrs_o = match usize::try_from(tf_hdr.instrs_o) {
            Ok(o) if o >= size_of::<TFHdr>() && o <= bytes.len() => o,
            _ => return Err(format!("instructions start at {}, outside the file", tf_hdr.instrs_o)),
        };

        let read_instrs = <[TFInstr]>::ref_from_prefix_with_elems(&bytes[instrs_o..], tf_hdr.instrs_n as usize);

        let instrs = match read_instrs {
            Ok((instrs, _)) => instrs,
            Err(err) => return Err(err.to_string()),
        };
        for (instr_i, instr) in instrs.iter().enumerate() {
            let in_file = instr.data.o.checked_add(instr.data.size).is_some_and(|end| end <= bytes.len() as u64);
            if !in_file {
                return Err(format!("instruction {instr_i}'s data runs past the end of the file"));
            }
        }

        let data = &bytes[size_of::<TFHdr>()..instrs_o];

        // TODO: just use slices, don't copy to vectors
        let tf = TF {
            instrs: instrs.to_vec(),
            data: data.to_vec(),
        };

        Ok(tf)
    }

    pub fn read_from_file(path: &std::path::Path) -> Result<(Vec<u8>, Self), String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => return Err(err.to_string()),
        };

        Self::read_from_bytes(&bytes).map(|tf| (bytes, tf))
    }
}

// TODO: macro for a stringified condition
fn test_check(flags: u32, condition: bool, message: &str) {
    let holds = flags & ANY_OUTCOME != 0 || condition == ((flags & SHOULD_FAIL) == 0);
    test_check_outcome(condition, holds, message);
}

/// Records an instruction's outcome. `accepted` is what EXPECT_REJECTION_REASON reads back;
/// `holds` is whether that outcome is the one the instruction's flags expected.
fn test_check_outcome(accepted: bool, holds: bool, message: &str) {
    *TEST_LAST_CHECK.lock().unwrap() = Some((accepted, message.to_string()));

    if !holds {
        let test_instr_i = *TEST_INSTR_C.lock().unwrap();
        TEST_FAILED_INSTR_IDXS.lock().unwrap().push((test_instr_i, message.to_string()));

        match *TEST_CHECK_ASSERT.lock().unwrap() {
            0 => {},
            1 => error!("test check did not hold, message:\n{}", message),
            _ => panic!("test check did not hold (and TEST_CHECK_ASSERT enabled), message:\n{}", message),
        }
    }
}

/// A delivered block meets its instruction's expectation: accepted by default, rejected under
/// SHOULD_FAIL, held pending under SHOULD_DEFER. An `Err` (no verdict came back) meets none of
/// them, so a node that stopped answering cannot pass for one that rejected.
fn check_ingest(flags: u32, label: &str, outcome: Result<zebra_state::new_network::IngestOutcome, String>) {
    use zebra_state::new_network::IngestOutcome;
    let any = flags & ANY_OUTCOME != 0;
    let expect_pending = any || flags & SHOULD_DEFER != 0;
    let expect_rejected = any || (!expect_pending && flags & SHOULD_FAIL != 0);
    let expect_accepted = any || (!expect_pending && !expect_rejected);
    let (accepted, holds, message) = match outcome {
        Ok(IngestOutcome::Committed(_)) => (true, expect_accepted, format!("{label}accepted: PoW ingest ok")),
        Ok(IngestOutcome::Known { .. }) => (true, expect_accepted, format!("{label}accepted: PoW already known")),
        Ok(IngestOutcome::Failed { reason, .. }) => (false, expect_rejected, format!("{label}rejected: {reason}")),
        Ok(IngestOutcome::Pending { reason }) => (false, expect_pending, format!("{label}pending: {reason}")),
        Err(reason) => (false, false, format!("{label}no verdict: {reason}")),
    };
    test_check_outcome(accepted, holds, &message);
}

use crate::crosslink::*;

/// Parameters for scenarios that feed TFCs in directly, which is every scenario that is not
/// testing the bootstrap itself: the prototype's, with the fields those scenes are built around
/// set here. A file with no `SET_PARAMS` is read as `PROTOTYPE_PARAMETERS`, not these.
pub const HARNESS_PARAMETERS: ZcashCrosslinkParameters = ZcashCrosslinkParameters {
    bootstrap: BftBootstrap::Supplied,
    finality_wait: zebra_state::MAX_BLOCK_REORG_HEIGHT,
    // Sigma is pinned here rather than inherited from `PROTOTYPE_PARAMETERS`. The
    // scenes in the test suite are hand-built at specific heights: a TFC carries exactly
    // sigma headers. Inheriting sigma would
    // silently invalidate every one of those scenes the moment the network parameter moved,
    // which is not what changing a network parameter should mean. The rules under test do not
    // depend on sigma's value; the live network's value is exercised on a testnet, not here.
    bc_confirmation_depth_sigma: 3,
    // Pinned for the same reason as sigma: the staking scenes are built at heights chosen for
    // this calendar. A scenario that wants a short one uses `short_staking`.
    staking: PROTOTYPE_STAKING,
    ..PROTOTYPE_PARAMETERS
};

/// The shortest staking calendar a scenario on `params` can use and still mean what it would on
/// a real network, for
/// `ZcashCrosslinkParameters { staking: short_staking(&params), ..params }`.
///
/// `StakingParameters::is_valid` is only what consensus needs to run. This adds what a scenario
/// needs to stay realistic:
/// - a day window of 3, so a test can act first inside, last inside and first outside it;
/// - an action delay one past the window, with room left in the period, so a withdrawal can
///   land early or late in a later window;
/// - a period at least `2 * (sigma + FINALITY_LIVENESS_ALLOWANCE + 1)`, so roster and stake
///   changes turn over slower than finality can reflect them, as they do in the prototype calendar.
///
/// A scenario that needs more, such as an edge further into the window, sets its own calendar.
///
/// With `CROSSLINK_TEST_MODE=conformance` this returns the prototype calendar instead, so every
/// scenario written against it also runs at real-network values. That run is the check on
/// anything the short calendar's margins miss, which is why scenarios derive their heights from
/// the calendar rather than hard-coding them.
pub fn short_staking(params: &ZcashCrosslinkParameters) -> StakingParameters {
    if conformance_mode() {
        return PROTOTYPE_STAKING;
    }
    short_calendar(params)
}

/// Whether this run is a conformance run (`CROSSLINK_TEST_MODE=conformance`): real-network
/// calendar values, generated fresh.
pub fn conformance_mode() -> bool {
    std::env::var("CROSSLINK_TEST_MODE").is_ok_and(|mode| mode == "conformance")
}

fn short_calendar(params: &ZcashCrosslinkParameters) -> StakingParameters {
    let day_window = 3;
    let action_delay = day_window + 1;
    let finality_gap = params.bc_confirmation_depth_sigma + FINALITY_LIVENESS_ALLOWANCE;
    let finality_floor = u32::try_from(2 * (finality_gap + 1)).expect("sigma is a small test value");
    let staking = StakingParameters {
        period: finality_floor.max(day_window + action_delay),
        day_window,
        action_delay,
    };
    assert!(staking.is_valid(), "short_staking built an invalid calendar: {staking:?}");
    staking
}

// `SET_PARAMS` carries sigma in `val[0]`, and in its data the bootstrap followed by the staking
// calendar (period, day window, action delay, each a little-endian u32). The calendar is written
// only when it isn't the prototype's, and data that ends after the bootstrap is read as the
// prototype calendar, so files from before the calendar was a parameter, and every file that
// keeps the prototype calendar, stay byte-identical.
// `val[1]` is the active roster cap, always written. Files from before the cap was a parameter
// hold 0 there, read as the prototype's cap. Long before that it carried the Book's `L`, which
// Zebra Crosslink does not have; no file in the test data still does.

const TF_BOOTSTRAP_SUPPLIED: u8 = 0;
const TF_BOOTSTRAP_FROM_CHAIN: u8 = 1;

/// The calendar is always written: a file that leaves it out means whatever the prototype
/// calendar is when it is read, and that changed under every stored file once (00565513).
fn params_to_bytes(bootstrap: BftBootstrap, staking: StakingParameters, node_config: &str) -> Vec<u8> {
    let mut bytes = match bootstrap {
        BftBootstrap::Supplied => vec![TF_BOOTSTRAP_SUPPLIED],
        BftBootstrap::FromChain { activation_height, roster_offset, finality_offset } => {
            let mut bytes = vec![TF_BOOTSTRAP_FROM_CHAIN];
            for height in [activation_height, activation_height + roster_offset, activation_height + finality_offset] {
                bytes.extend_from_slice(&height.to_le_bytes());
            }
            bytes
        }
    };
    for value in [staking.period, staking.day_window, staking.action_delay] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(node_config.as_bytes());
    bytes
}

/// The SET_PARAMS payload of a file of `version`: bootstrap, calendar, node config fragment.
fn params_from_bytes(bytes: &[u8], version: u8) -> Option<(BftBootstrap, StakingParameters, String)> {
    if version == 0 {
        let (bootstrap, staking) = params_from_bytes_v0(bytes)?;
        return Some((bootstrap, staking, String::new()));
    }
    let (bootstrap, rest) = bootstrap_from_bytes(bytes)?;
    if rest.len() < 12 {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(rest[4 * i..4 * i + 4].try_into().expect("four bytes"));
    let staking = StakingParameters { period: word(0), day_window: word(1), action_delay: word(2) };
    let node_config = String::from_utf8(rest[12..].to_vec()).ok()?;
    Some((bootstrap, staking, node_config))
}

fn bootstrap_from_bytes(bytes: &[u8]) -> Option<(BftBootstrap, &[u8])> {
    match bytes {
        [TF_BOOTSTRAP_SUPPLIED, rest @ ..] => Some((BftBootstrap::Supplied, rest)),
        [TF_BOOTSTRAP_FROM_CHAIN, a0, a1, a2, a3, r0, r1, r2, r3, f0, f1, f2, f3, rest @ ..] => {
            // The file holds the three heights themselves.
            let activation_height = u32::from_le_bytes([*a0, *a1, *a2, *a3]);
            Some((
                BftBootstrap::FromChain {
                    activation_height,
                    roster_offset: u32::from_le_bytes([*r0, *r1, *r2, *r3]).checked_sub(activation_height)?,
                    finality_offset: u32::from_le_bytes([*f0, *f1, *f2, *f3]).checked_sub(activation_height)?,
                },
                rest,
            ))
        }
        _ => None,
    }
}

/// Version 0 left the calendar out when it equalled the prototype's, so such a file is read
/// under whatever the prototype calendar is now.
fn params_from_bytes_v0(bytes: &[u8]) -> Option<(BftBootstrap, StakingParameters)> {
    let (bootstrap, rest) = bootstrap_from_bytes(bytes)?;
    let word = |i: usize| u32::from_le_bytes(rest[4 * i..4 * i + 4].try_into().expect("four bytes"));
    let staking = match rest.len() {
        0 => PROTOTYPE_STAKING,
        12 => StakingParameters { period: word(0), day_window: word(1), action_delay: word(2) },
        _ => return None,
    };
    Some((bootstrap, staking))
}

/// The zebrad.toml fragment a test file's leading `SET_PARAMS` carries, empty if none. See
/// [`TF::new_with_node_config`] for the parts the harness applies.
pub fn node_config_for_test(bytes: &[u8]) -> String {
    let Ok(tf) = TF::read_from_bytes(bytes) else {
        return String::new();
    };
    match tf.instrs.first() {
        Some(first) if first.kind == TFInstr::SET_PARAMS => {
            match params_from_bytes(first.data_slice(bytes), file_version(bytes)) {
                Some((_, _, node_config)) => node_config,
                None => String::new(),
            }
        }
        _ => String::new(),
    }
}

/// The Crosslink parameters a test file's node must run with: its leading `SET_PARAMS`, or
/// [`PROTOTYPE_PARAMETERS`] if it has none. They are consensus parameters, so the harness builds the
/// network with them before the node boots instead of applying them when the instruction runs.
pub fn crosslink_parameters_for_test(bytes: &[u8]) -> ZcashCrosslinkParameters {
    let Ok(tf) = TF::read_from_bytes(bytes) else {
        return PROTOTYPE_PARAMETERS;
    };
    let Some(first) = tf.instrs.first() else {
        return PROTOTYPE_PARAMETERS;
    };
    if first.kind != TFInstr::SET_PARAMS {
        return PROTOTYPE_PARAMETERS;
    }
    // A malformed SET_PARAMS falls back here, then fails loudly when the instruction is read.
    if let Some(TestInstr::SetParams(params)) = tf_read_instr(bytes, first) {
        params
    } else {
        PROTOTYPE_PARAMETERS
    }
}

/// Reads the decided block and fat pointer that `LOAD_POS` and `BFT_PUSH_CANDIDATE` carry.
/// Older files follow them with the proposer's chunk signatures, 64 bytes each, and keep a valid
/// round in `val[0]`; both are read past and ignored.
fn read_decision_payload(data: &[u8]) -> Option<(TFC, FatPointerToTFC)> {
    let mut rest = data;
    let block_and_fat_ptr = TFCAndFatPointerToItWrap::zcash_deserialize(&mut rest).ok()?;
    if rest.len() % 64 != 0 {
        return None;
    }
    Some((block_and_fat_ptr.0.block, block_and_fat_ptr.0.fat_ptr))
}

/// A `LOAD_POS` instruction's decided block and fat pointer, or `None` for any other instruction
/// or one that does not parse.
pub fn read_load_pos(bytes: &[u8], instr: &TFInstr) -> Option<(TFC, FatPointerToTFC)> {
    match tf_read_instr(bytes, instr)? {
        TestInstr::LoadPoS { block, fat_ptr } => Some((block, fat_ptr)),
        _ => None,
    }
}

pub(crate) fn tf_read_instr(bytes: &[u8], instr: &TFInstr) -> Option<TestInstr> {
    const_assert!(TFInstr::COUNT == 52);
    match instr.kind {
        TFInstr::LOAD_POW => {
            let data = instr.data_slice(bytes);
            match instr.val[1] {
                TF_POW_DIRECT => Some(TestInstr::LoadPoW(Block::zcash_deserialize_with_signatures(data).ok()?)),
                TF_POW_STP_PEER => Some(TestInstr::RecvPoW { block: data.to_vec(), peer: instr.val[0], claim: None }),
                TF_POW_STP_CLAIMED => {
                    let (claim, bytes) = StpClaim::read(data)?;
                    Some(TestInstr::RecvPoW { block: bytes.to_vec(), peer: instr.val[0], claim: Some(claim) })
                }
                TF_POW_TEMPLATE => Some(TestInstr::MineFromTemplate { slot: instr.val[0] }),
                TF_POW_CHECK => Some(TestInstr::CheckPoW { block: Block::zcash_deserialize_with_signatures(data).ok()?, now: instr.val[0] }),
                _ => None,
            }
        }

        TFInstr::LOAD_POS => {
            let (block, fat_ptr) = read_decision_payload(instr.data_slice(bytes))?;
            Some(TestInstr::LoadPoS { block, fat_ptr })
        }

        TFInstr::BFT_PUSH_CANDIDATE => {
            let (block, fat_ptr) = read_decision_payload(instr.data_slice(bytes))?;
            Some(TestInstr::BftPushCandidate { block, fat_ptr })
        }

        TFInstr::BFT_FAIL_DECISION_WRITES => Some(TestInstr::BftFailDecisionWrites { count: instr.val[0] }),

        TFInstr::SET_PARAMS => {
            let (bootstrap, staking, _node_config) = params_from_bytes(instr.data_slice(bytes), file_version(bytes))?;
            let active_roster_max_n = match instr.val[1] {
                0 => PROTOTYPE_PARAMETERS.active_roster_max_n,
                n => usize::try_from(n).ok()?,
            };
            Some(TestInstr::SetParams(ZcashCrosslinkParameters {
                bc_confirmation_depth_sigma: instr.val[0],
                bootstrap,
                finality_wait: bootstrap.finality_wait(),
                staking,
                active_roster_max_n,
            }))
        }

        TFInstr::EXPECT_POW_CHAIN_LENGTH => {
            Some(TestInstr::ExpectPoWChainLength(instr.val[0] as u32))
        }
        TFInstr::EXPECT_POS_CHAIN_LENGTH => {
            let data = instr.data_slice(bytes);
            let tip = if data.is_empty() { None } else { Some(TFCHash(data.try_into().ok()?)) };
            Some(TestInstr::ExpectPoSChainLength(instr.val[0], tip))
        }

        TFInstr::EXPECT_POW_BLOCK_FINALITY => {
            // finality_from_val panics on an unknown code, and the code comes from the file.
            if instr.val[0] != 0 && instr.val[1] > TF_CANT_BE_FINALIZED {
                return None;
            }
            Some(TestInstr::ExpectPoWBlockFinality(
                ZebBlockHash(instr.data_slice(bytes).try_into().ok()?),
                finality_from_val(&instr.val),
            ))
        }

        TFInstr::ROSTER_FORCE_INCLUDE => Some(TestInstr::RosterForceInclude(
            instr.data_slice(bytes).try_into().ok()?,
            instr.val[0],
        )),
        TFInstr::EXPECT_ROSTER_INCLUDES => Some(TestInstr::ExpectRosterIncludes(
            instr.data_slice(bytes).try_into().ok()?,
            instr.val[0],
        )),

        TFInstr::EXPECT_REJECTION_REASON => Some(TestInstr::ExpectRejectionReason(
            String::from_utf8(instr.data_slice(bytes).to_vec()).ok()?,
        )),
        TFInstr::EXPECT_NODE_ALIVE => Some(TestInstr::ExpectNodeAlive),
        TFInstr::SUBMIT_TX => {
            let tx = Transaction::zcash_deserialize(instr.data_slice(bytes)).ok()?;
            match instr.val[1] {
                TF_TX_LOCAL => Some(TestInstr::SubmitTx(tx)),
                TF_TX_WIRE => Some(TestInstr::RecvTx { tx, peer: instr.val[0] }),
                TF_TX_STP_PEER => Some(TestInstr::RecvTxStp { tx, peer: instr.val[0] }),
                _ => None,
            }
        }
        TFInstr::EXPECT_MEMPOOL_CONTAINS => Some(TestInstr::ExpectMempoolContains(
            Transaction::zcash_deserialize(instr.data_slice(bytes)).ok()?,
        )),
        TFInstr::EXPECT_MEMPOOL_ABSENT => Some(TestInstr::ExpectMempoolAbsent(
            Transaction::zcash_deserialize(instr.data_slice(bytes)).ok()?,
        )),
        TFInstr::EXPECT_MEMPOOL_REJECTED => Some(TestInstr::ExpectMempoolRejected(
            Transaction::zcash_deserialize(instr.data_slice(bytes)).ok()?,
        )),
        TFInstr::EXPECT_BOND => Some(TestInstr::ExpectBond(
            instr.data_slice(bytes).try_into().ok()?,
            instr.val[1],
            instr.val[0],
        )),
        TFInstr::EXPECT_FINALIZER_BANK => Some(TestInstr::ExpectFinalizerBank(
            instr.data_slice(bytes).try_into().ok()?,
            instr.val[0],
        )),
        TFInstr::EXPECT_POOL_TOTALS => {
            let data: [u8; 24] = instr.data_slice(bytes).try_into().ok()?;
            let amount = |i: usize| u64::from_le_bytes(data[8 * i..8 * i + 8].try_into().expect("eight bytes"));
            Some(TestInstr::ExpectPoolTotals([amount(0), amount(1), amount(2)]))
        }
        TFInstr::CHECK_POS => {
            let block = match instr.val[0] {
                0 => TFCAndFatPointerToItWrap::zcash_deserialize(instr.data_slice(bytes)).ok()?.0.block,
                1 => TFC::from_canonical_bytes(instr.data_slice(bytes))?,
                _ => return None,
            };
            Some(TestInstr::CheckPoS(block))
        }
        TFInstr::NATIVE_BFT_REQUEST => Some(TestInstr::NativeBftRequest {
            height: instr.val[0], expected: instr.data_slice(bytes).to_vec(),
        }),
        TFInstr::NATIVE_REPAIR => Some(TestInstr::NativeRepair {
            action: instr.val[0], length: instr.val[1],
            tip: TFCHash(instr.data_slice(bytes).try_into().ok()?),
        }),
        TFInstr::HTTP_NOTIFY => {
            let hash = instr.data_slice(bytes).try_into().ok()?;
            let target = match instr.val[1] {
                0 => HttpNotificationTarget::Block(ZebBlockHash(hash)),
                1 => HttpNotificationTarget::Transaction(zebra_chain::transaction::Hash(hash)),
                _ => return None,
            };
            Some(TestInstr::HttpNotify { action: instr.val[0], target })
        },
        TFInstr::SET_TIME => Some(TestInstr::SetTime(instr.val[0])),
        TFInstr::CALL_RPC => {
            let text = std::str::from_utf8(instr.data_slice(bytes)).ok()?;
            let (method, params) = text.split_once('\n')?;
            Some(TestInstr::CallRpc { method: method.to_string(), params: params.to_string() })
        }
        TFInstr::EXPECT_STAKING_REPLAY_MATCHES => {
            let data = instr.data_slice(bytes);
            let snapshot = match (instr.val[0], data.is_empty()) {
                (0, true) => None,
                (0, false) => Some(StakingSnapshot::Finalized(ZebBlockHash(data.try_into().ok()?))),
                (1, false) => Some(StakingSnapshot::BestTip(ZebBlockHash(data.try_into().ok()?))),
                _ => return None,
            };
            Some(TestInstr::ExpectStakingReplayMatches(snapshot))
        }
        TFInstr::BFT_RECV_PACKET => Some(TestInstr::BftRecvPacket { packet: instr.data_slice(bytes).to_vec(), finalizer: instr.val[0] }),
        TFInstr::BFT_RECV_VOTE => {
            let data = instr.data_slice(bytes);
            Some(TestInstr::BftRecvVote {
                finalizer: instr.val[0] & 0xffff,
                bits: instr.val[0] & !0xffff,
                height: BftHeight64(instr.val[1] >> 32),
                round: instr.val[1] as u32,
                value_id: if data.is_empty() { None } else { Some(data.try_into().ok()?) },
            })
        }
        TFInstr::BFT_RECV_PROPOSAL => Some(TestInstr::BftRecvProposal {
            finalizer: instr.val[0] & 0xffff,
            height: BftHeight64(instr.val[1] >> 32),
            round: instr.val[1] as u32,
            valid_round: ((instr.val[0] >> 16) & 0xffff) as i64 - 1,
            chunk_mask: (instr.val[0] >> 32) as u32,
            value: instr.data_slice(bytes).to_vec(),
        }),
        TFInstr::ADVANCE_TIME => Some(TestInstr::AdvanceTime { millis: instr.val[0] }),
        TFInstr::EXPECT_BFT_STEP => Some(TestInstr::ExpectBftStep {
            height: BftHeight64(instr.val[0]),
            round: u32::try_from(instr.val[1] >> 8).ok()?,
            step: instr.val[1] & 0xff,
        }),
        TFInstr::EXPECT_BFT_SENT => {
            let data = instr.data_slice(bytes);
            let kind = instr.val[0] & !TF_BFT_FOR_NODE_PROPOSAL;
            let for_node_proposal = instr.val[0] != kind;
            if for_node_proposal && (kind >= 2 || !data.is_empty()) {
                return None;
            }
            Some(TestInstr::ExpectBftSent {
                kind,
                height: BftHeight64(instr.val[1] >> 32),
                round: instr.val[1] as u32,
                for_node_proposal,
                value_id: if data.is_empty() { None } else { Some(data.try_into().ok()?) },
            })
        }
        TFInstr::EXPECT_BFT_COSIGNED => Some(TestInstr::ExpectBftCosigned {
            kind: instr.val[0],
            height: BftHeight64(instr.val[1] >> 32),
            round: instr.val[1] as u32,
            key_version: u64::from_le_bytes(instr.data_slice(bytes).try_into().ok()?),
        }),
        TFInstr::EXPECT_BFT_PROPOSER => Some(TestInstr::ExpectBftProposer {
            finalizer: instr.val[0],
            height: BftHeight64(instr.val[1] >> 32),
            round: instr.val[1] as u32,
        }),
        TFInstr::EXPECT_POW_TIP | TFInstr::EXPECT_FINALIZED_TIP => {
            let data = instr.data_slice(bytes);
            let hash = if data.is_empty() { None } else { Some(ZebBlockHash(data.try_into().ok()?)) };
            let slot = instr.val[0];
            if instr.kind == TFInstr::EXPECT_POW_TIP {
                Some(TestInstr::ExpectPoWTip { hash, slot })
            } else {
                Some(TestInstr::ExpectFinalizedTip { hash, slot })
            }
        }
        TFInstr::RECV_STP_PACKET => Some(TestInstr::RecvStpPacket {
            packet: instr.data_slice(bytes).to_vec(),
            peer: instr.val[0],
            not_asked: instr.val[1] & TF_STP_NOT_ASKED != 0,
        }),
        TFInstr::EXPECT_STP_PACKET => Some(TestInstr::ExpectStpPacket {
            packet: instr.data_slice(bytes).to_vec(),
            peer: instr.val[0],
        }),
        TFInstr::FIN_WATCH => {
            let data = instr.data_slice(bytes);
            let action = match (instr.val[0], data.is_empty()) {
                (0, true) => FinWatch::Subscribe,
                (1, true) => FinWatch::Unchanged,
                (2, false) => FinWatch::Changed(ZebBlockHash(data.try_into().ok()?)),
                _ => return None,
            };
            Some(TestInstr::FinWatch(action))
        }
        TFInstr::EXPECT_PROPOSAL_SNAPSHOT => {
            let data = instr.data_slice(bytes);
            Some(TestInstr::ExpectProposalSnapshot(if data.is_empty() { None } else { Some(ZebBlockHash(data.try_into().ok()?)) }))
        }
        TFInstr::EXPECT_BFT_DROPPED => {
            let data = instr.data_slice(bytes);
            let hash = if data.is_empty() { None } else { Some(ZebBlockHash(data.try_into().ok()?)) };
            Some(TestInstr::ExpectBftDropped { dropped: instr.val[0] != 0, hash })
        }
        TFInstr::EXPECT_BFT_CONFLICTS => Some(TestInstr::ExpectBftConflicts { count: instr.val[0] }),
        TFInstr::EXPECT_BFT_EVIDENCE => match instr.val[1] {
            0 => Some(TestInstr::ExpectBftEvidence { count: instr.val[0], logged: false }),
            TF_BFT_EVIDENCE_LOGGED => Some(TestInstr::ExpectBftEvidence { count: instr.val[0], logged: true }),
            _ => None,
        },
        TFInstr::CLOCK_STEP_DURING => Some(TestInstr::ClockStepDuring { millis: instr.val[0], ticks: instr.val[1] }),
        TFInstr::MEMPOOL_LAG => Some(TestInstr::MempoolLag { tips: instr.val[0] }),
        TFInstr::EXPECT_BFT_RESTORES => Some(TestInstr::ExpectBftRestores {
            restores: u32::try_from(instr.val[0]).ok()?,
            held: match instr.val[1] {
                0 => Some(false),
                1 => Some(true),
                TF_BFT_HELD_ANY => None,
                _ => return None,
            },
        }),
        TFInstr::RESTART => match instr.val[0] {
            v if v & !(1 | TF_RESTART_WIPE_STATE | TF_RESTART_DROP_SIGNING_IMAGE) == 0 => Some(TestInstr::Restart {
                abort: instr.val[0] & 1 != 0,
                wipe_state: instr.val[0] & TF_RESTART_WIPE_STATE != 0,
                drop_signing_image: instr.val[0] & TF_RESTART_DROP_SIGNING_IMAGE != 0,
                lose_from: (instr.val[1] != 0).then(|| u32::try_from(instr.val[1]).ok()).flatten(),
                node_config: match instr.data_slice(bytes) {
                    [] => None,
                    data => Some(String::from_utf8(data.to_vec()).ok()?),
                },
            }),
            _ => None,
        },

        // An instruction this build doesn't know. The caller decides whether that is fatal
        // (a test) or skippable (the fuzzer, the GUI viewer).
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StakingSnapshot {
    Finalized(ZebBlockHash),
    BestTip(ZebBlockHash),
}

/// A notification identity includes the RPC's target kind and typed hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpNotificationTarget {
    /// A block identified by its block hash.
    Block(ZebBlockHash),
    /// A mined transaction identified by its transaction hash.
    Transaction(zebra_chain::transaction::Hash),
}

impl HttpNotificationTarget {
    fn method(self) -> &'static str {
        match self {
            Self::Block(_) => "notify_tfl_block_becomes_final_by_hash",
            Self::Transaction(_) => "notify_tfl_tx_becomes_final_by_hash",
        }
    }

    fn hash(self) -> String {
        match self {
            Self::Block(hash) => hash.to_string(),
            Self::Transaction(hash) => hash.to_string(),
        }
    }
}

impl std::fmt::Display for HttpNotificationTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Block(hash) => write!(f, "{hash}"),
            Self::Transaction(hash) => write!(f, "transaction {hash}"),
        }
    }
}

#[derive(Clone)]
pub(crate) enum FinWatch {
    Subscribe,
    Unchanged,
    Changed(ZebBlockHash),
}

#[derive(Clone)]
pub(crate) enum TestInstr {
    LoadPoW(Block),
    /// A decided BFT height: its block and its certificate.
    LoadPoS { block: TFC, fat_ptr: FatPointerToTFC },
    BftPushCandidate { block: TFC, fat_ptr: FatPointerToTFC },
    BftFailDecisionWrites { count: u64 },
    SetParams(ZcashCrosslinkParameters),
    ExpectPoWChainLength(u32),
    ExpectPoSChainLength(u64, Option<TFCHash>),
    ExpectPoWBlockFinality(ZebBlockHash, Option<TFLBlockFinality>),
    ExpectRejectionReason(String),
    ExpectNodeAlive,
    // The doorways of LOAD_POW and SUBMIT_TX stay separate variants: each drives the node its
    // own way.
    RecvTx { tx: Transaction, peer: u64 },
    SubmitTx(Transaction),
    ExpectMempoolContains(Transaction),
    ExpectMempoolAbsent(Transaction),
    ExpectMempoolRejected(Transaction),
    /// (bond key, expected status, expected amount)
    ExpectBond([u8; 32], u64, u64),
    ExpectFinalizerBank([u8; 32], u64),
    /// [delegated, undelegated, finalizer rewards]
    ExpectPoolTotals([u64; 3]),
    /// Raw bytes: the peer serves exactly what the file holds, parseable or not.
    /// With a claim, the peer advertises it instead of what the bytes parse to.
    RecvPoW { block: Vec<u8>, peer: u64, claim: Option<StpClaim> },
    RecvStpPacket { packet: Vec<u8>, peer: u64, not_asked: bool },
    ExpectStpPacket { packet: Vec<u8>, peer: u64 },
    RecvTxStp { tx: Transaction, peer: u64 },
    MineFromTemplate { slot: u64 },
    /// The block named by `hash`, or by `slot` when there is no hash.
    ExpectPoWTip { hash: Option<ZebBlockHash>, slot: u64 },
    ExpectFinalizedTip { hash: Option<ZebBlockHash>, slot: u64 },
    FinWatch(FinWatch),
    /// `now` is the time the checks take as the present, in UNIX seconds.
    CheckPoW { block: Block, now: u64 },
    CheckPoS(TFC),
    SetTime(u64),
    CallRpc { method: String, params: String },
    HttpNotify { action: u64, target: HttpNotificationTarget },
    NativeBftRequest { height: u64, expected: Vec<u8> },
    NativeRepair { action: u64, length: u64, tip: TFCHash },
    ExpectStakingReplayMatches(Option<StakingSnapshot>),
    BftRecvPacket { packet: Vec<u8>, finalizer: u64 },
    /// `bits` are the TF_BFT_* bits; `value_id` is `None` when the data was empty.
    BftRecvVote { finalizer: u64, bits: u64, height: BftHeight64, round: u32, value_id: Option<[u8; 32]> },
    BftRecvProposal { finalizer: u64, height: BftHeight64, round: u32, valid_round: i64, chunk_mask: u32, value: Vec<u8> },
    AdvanceTime { millis: u64 },
    ExpectBftStep { height: BftHeight64, round: u32, step: u64 },
    ExpectBftSent { kind: u64, height: BftHeight64, round: u32, value_id: Option<[u8; 32]>, for_node_proposal: bool },
    ExpectBftCosigned { kind: u64, height: BftHeight64, round: u32, key_version: u64 },
    ExpectBftProposer { finalizer: u64, height: BftHeight64, round: u32 },
    ExpectProposalSnapshot(Option<ZebBlockHash>),
    ExpectBftDropped { dropped: bool, hash: Option<ZebBlockHash> },
    ExpectBftConflicts { count: u64 },
    ExpectBftEvidence { count: u64, logged: bool },
    ClockStepDuring { millis: u64, ticks: u64 },
    MempoolLag { tips: u64 },
    Restart { abort: bool, wipe_state: bool, drop_signing_image: bool, lose_from: Option<u32>, node_config: Option<String> },
    ExpectBftRestores { restores: u32, held: Option<bool> },
    RosterForceInclude([u8; 32], u64),   // public address
    ExpectRosterIncludes([u8; 32], u64), // public address
}

pub(crate) async fn handle_instr(
    internal_handle: &NodeHandle,
    bytes: &[u8],
    instr: TestInstr,
    flags: u32,
    instr_i: usize,
    options: ReadOptions,
) {
    let is_bft = matches!(
        instr,
        TestInstr::BftRecvPacket { .. }
            | TestInstr::BftRecvVote { .. }
            | TestInstr::BftRecvProposal { .. }
            | TestInstr::AdvanceTime { .. }
            | TestInstr::ExpectBftStep { .. }
            | TestInstr::ExpectBftSent { .. }
            | TestInstr::ExpectBftCosigned { .. }
            | TestInstr::ExpectBftEvidence { .. }
            | TestInstr::ExpectBftProposer { .. }
    );
    if is_bft {
        bft_await_start(internal_handle).await;
    }
    // A delivery's verdict can come before the sync loop has done what it leads to, such as
    // committing a block that was waiting for the one delivered, so what reads the chain waits
    // for a tick that began after it.
    let reads_chain = matches!(
        instr,
        TestInstr::ExpectPoWTip { .. }
            | TestInstr::ExpectPoWChainLength(_)
            | TestInstr::ExpectPoSChainLength(..)
            | TestInstr::ExpectFinalizedTip { .. }
            | TestInstr::FinWatch(_)
            | TestInstr::ExpectPoWBlockFinality(..)
            | TestInstr::ExpectBond(..)
            | TestInstr::ExpectFinalizerBank(..)
            | TestInstr::ExpectPoolTotals(_)
            | TestInstr::ExpectStakingReplayMatches(_)
    );
    if reads_chain {
        sync_settle().await;
    }
    match instr {
        TestInstr::LoadPoW(block) => {
            // let path = format!("../crosslink-test-data/test_pow_block_{}.bin", instr_i);
            // info!("writing binary at {}", path);
            // let mut file = std::fs::File::create(&path).expect("valid file");
            // file.write_all(instr.data_slice(bytes));

            // Through new_network's ingest queue, the doorway submitblock uses, so blocks take
            // the production admission path rather than a parallel one.
            let outcome = if instr_i < options.trusted_before {
                zebra_state::new_network::submit_trusted_block_to_new_network(Arc::new(block), options.verdict_wait).await
            } else {
                zebra_state::new_network::submit_block_to_new_network(Arc::new(block), options.verdict_wait).await
            };
            check_ingest(flags, "", outcome);
        }

        TestInstr::MineFromTemplate { slot } => match internal_handle.call.block_from_template.get() {
            None => check_ingest(
                flags,
                "LOAD_POW from the template: ",
                Err("the node has no RPC implementation to take a template from".to_string()),
            ),
            Some(block_from_template) => match block_from_template().await {
                Err(err) => check_ingest(flags, "LOAD_POW from the template: ", Err(err)),
                Ok(block) => {
                    let label = format!(
                        "LOAD_POW from the template {} @ {:?}, {} transaction(s), parent {}: ",
                        block.hash(),
                        block.coinbase_height().map(|height| height.0),
                        block.transactions.len(),
                        block.header.previous_block_hash,
                    );
                    if slot != 0 {
                        let mut slots = TEST_BLOCK_SLOTS.lock().unwrap();
                        slots.retain(|(taken, _)| *taken != slot);
                        slots.push((slot, block.hash()));
                    }
                    // This is the actual block returned to the harness mining
                    // instruction, distinct from the preceding RPC template.
                    // Test networks disable PoW solving; serialization and ingest
                    // still use the real block and production admission path.
                    let mined_hash = block.hash();
                    network_trace::finality::feedback(|| format!("Mine {}", serde_json::json!({
                        "hash": mined_hash.to_string(),
                        "parent": block.header.previous_block_hash.to_string(),
                        "height": block.coinbase_height().map(|height| height.0),
                        "citation": block.fat_pointer_to_tfc.points_at_block_hash().to_string(),
                        "citation_height": block.fat_pointer_to_tfc.get_vote_template().height.0,
                        "citation_round": block.fat_pointer_to_tfc.get_vote_template().round,
                        "fat_pointer_digest": hex::encode(zebra_chain::block::fat_pointer_digest(&block.fat_pointer_to_tfc)),
                        "coinbase_hash": block.transactions.first().map(|tx| tx.hash().to_string()),
                        "merkle_serialized": hex::encode(block.header.merkle_root.0),
                        "commitment_serialized": hex::encode(*block.header.commitment_bytes),
                    })));
                    if let Some(directory) = std::env::var_os("BFT_FEEDBACK_EXPORT") {
                        let directory = std::path::PathBuf::from(directory);
                        std::fs::create_dir_all(&directory).expect("create feedback export directory");
                        let path = directory.join("mined.bin");
                        // One export per capture, with no overwrite of prior evidence.
                        let mut file = std::fs::OpenOptions::new().write(true).create_new(true)
                            .open(&path).expect("one mined block per feedback export directory");
                        let bytes = block.zcash_serialize_with_signatures().expect("serialize actual mined block");
                        std::io::Write::write_all(&mut file, &bytes).expect("write actual mined block");
                        file.sync_all().expect("finish actual mined block export");
                        network_trace::finality::feedback(|| format!("MineExport {}", serde_json::json!({
                            "hash": mined_hash.to_string(), "file": "mined.bin",
                            "bytes": file.metadata().expect("export metadata").len(),
                        })));
                    }
                    let outcome = zebra_state::new_network::submit_block_to_new_network(Arc::new(block), options.verdict_wait).await;
                    network_trace::finality::feedback(|| format!("MineVerdict {}", serde_json::json!({
                        "hash": mined_hash.to_string(), "outcome": format!("{outcome:?}"),
                    })));
                    check_ingest(flags, &label, outcome);
                }
            },
        },

        TestInstr::CheckPoW { block, now } => {
            use zebra_consensus::sync_verify::{block_check_body, block_check_header};
            let network = &internal_handle.network;
            let label = format!("LOAD_POW checks only {} at time {now}", block.hash());
            let (Some(height), Some(time)) = (block.coinbase_height(), chrono::DateTime::from_timestamp(now as i64, 0)) else {
                test_check(flags, false, &format!("{label}: rejected: no coinbase height, or a time out of range"));
                return;
            };
            // The order the commit loop runs them in: the header, then the body.
            let verdict = match block_check_header(&block.header, network, height, time, !network.disable_pow()) {
                Err(err) => Err(format!("header: {}", err.msg)),
                Ok(()) => match block_check_body(&block, network, height) {
                    Err(err) => Err(format!("body: {}", err.msg)),
                    Ok(_) => Ok(()),
                },
            };
            match verdict {
                Ok(()) => test_check(flags, true, &format!("{label}: accepted: the header and body checks pass")),
                Err(reason) => test_check(flags, false, &format!("{label}: rejected: {reason}")),
            }
        }

        TestInstr::CheckPoS(block) => {
            use tenderlink::TMStatus;
            let expect_pending = flags & SHOULD_DEFER != 0;
            let expect_rejected = !expect_pending && flags & SHOULD_FAIL != 0;
            let expect_accepted = !expect_pending && !expect_rejected;
            let answer = tokio::time::timeout(NODE_ANSWER_WAIT, zebra_state::new_network::bft::validate_tfc(block)).await;
            match answer {
                Ok(Ok((TMStatus::Pass, _))) => test_check_outcome(true, expect_accepted, "CHECK_POS: accepted"),
                Ok(Ok((TMStatus::Fail, reason))) if reason.may_pass_later() => {
                    test_check_outcome(false, expect_pending, &format!("CHECK_POS: pending: {reason:?}"))
                }
                Ok(Ok((TMStatus::Fail, reason))) => {
                    test_check_outcome(false, expect_rejected, &format!("CHECK_POS: rejected: {reason:?}"))
                }
                Ok(Err(msg)) => test_check_outcome(false, false, &format!("CHECK_POS: no verdict: {msg}")),
                Err(_) => test_check_outcome(false, false, &format!("CHECK_POS: no verdict within {NODE_ANSWER_WAIT:?}")),
            }
        }

        TestInstr::NativeBftRequest { height, expected } => {
            match native_bft_request(internal_handle, height, &expected).await {
                Ok(message) => test_check(flags, true, &message),
                Err(message) => test_check(flags, false, &message),
            }
        }

        TestInstr::NativeRepair { action, length, tip } => {
            match observe_native_repair(action, length, tip).await {
                Ok(message) => test_check(flags, true, &message),
                Err(message) => test_check(flags, false, &message),
            }
        }
        TestInstr::HttpNotify { action, target } => {
            let result = observe_http_notification(action, target).await;
            match result {
                Ok(message) => test_check(flags, true, &message),
                Err(message) => test_check(flags, false, &message),
            }
        }

        TestInstr::CallRpc { method, params } => match internal_handle.call.rpc_call.get() {
            None => test_check_outcome(false, false, "CALL_RPC: the node has no RPC implementation"),
            Some(rpc_call) => match tokio::time::timeout(NODE_ANSWER_WAIT, rpc_call(method.clone(), params.clone())).await {
                Ok(Ok(result)) => {
                    // Match the actual JSON-RPC response to the state read. Restrict
                    // the test trace to wallet queries and public header fields.
                    if matches!(method.as_str(), "getbestblockhash" | "getbestblockheightandhash"
                            | "get_tfl_final_block_hash" | "get_tfl_final_block_height_and_hash"
                            | "get_tfl_block_finality_from_hash" | "get_tfl_tx_finality_from_hash"
                            | "notify_tfl_block_becomes_final_by_hash" | "notify_tfl_tx_becomes_final_by_hash"
                            | "getblockheader") {
                        network_trace::wallet::record(|| {
                            let (Ok(args), Ok(mut reply)) = (
                                serde_json::from_str::<serde_json::Value>(&params),
                                serde_json::from_str::<serde_json::Value>(&result),
                            ) else {
                                return format!("InvalidRpc {method}");
                            };
                            if method == "getblockheader" {
                                reply = serde_json::json!([reply["hash"], reply["height"], reply["confirmations"]]);
                            }
                            format!("Rpc {method} {args} {reply}")
                        });
                    }
                    // A refused block proposal is answered with the reason, a string, not an error.
                    let refused_proposal = method == "getblocktemplate" && result.starts_with('"');
                    test_check(flags, !refused_proposal, &format!("CALL_RPC {method}: result {result}"));
                }
                Ok(Err(error)) => test_check(flags, false, &format!("CALL_RPC {method}: error {error}")),
                Err(_) => test_check_outcome(false, false, &format!("CALL_RPC {method}: no verdict within {NODE_ANSWER_WAIT:?}")),
            },
        },

        TestInstr::ExpectStakingReplayMatches(snapshot) => {
            let (holds, message) = match snapshot {
                Some(snapshot) => match snapshot {
                    StakingSnapshot::Finalized(hash) => finalized_snapshot_staking(internal_handle, hash).await,
                    StakingSnapshot::BestTip(hash) => best_tip_staking(internal_handle, hash).await,
                }.map_or_else(|error| (false, error), |observed| (true, observed)),
                None => staking_replay_matches(internal_handle).await,
            };
            test_check(flags, holds, &message);
        }

        TestInstr::SetTime(unix_time) => {
            zebra_debug_time::supply_time(unix_time as i64);
            let message = if unix_time == 0 {
                "SET_TIME: the node reads the real clock".to_string()
            } else {
                format!("SET_TIME: the node's clock reads {unix_time}")
            };
            test_check(flags, true, &message);
        }

        TestInstr::BftRecvPacket { packet, finalizer } => {
            let (survived, message) = bft_deliver(internal_handle, finalizer, vec![packet]).await;
            test_check(flags, survived, &format!("BFT_RECV_PACKET: {message}"));
        }

        TestInstr::BftRecvVote { finalizer, bits, height, round, value_id } => {
            let is_precommit = bits & TF_BFT_PRECOMMIT != 0;
            let packet = bft_engine_view().and_then(|view| {
                let key = synthetic_finalizer_key(finalizer);
                let roster_i = roster_index(&view.roster, &key.identity())
                    .ok_or_else(|| format!("synthetic finalizer {finalizer} is not on the engine's roster"))?;
                let value_id = if bits & TF_BFT_NIL != 0 {
                    None
                } else if bits & TF_BFT_FOR_NODE_PROPOSAL != 0 {
                    Some(node_proposal_id(internal_handle, &view, height, round)
                        .ok_or_else(|| format!("the node has sent no proposal at {height}.{round}"))?)
                } else if bits & TF_BFT_FOR_DELIVERED_PROPOSAL != 0 {
                    TEST_BFT_DELIVERED
                        .lock()
                        .unwrap()
                        .iter()
                        .rev()
                        .find(|(at, _)| *at == (height, round))
                        .map(|(_, id)| Some(*id))
                        .ok_or_else(|| format!("no proposal was delivered at {height}.{round}"))?
                } else {
                    value_id
                };
                let mut signs_under = view.engine.clone();
                if bits & TF_BFT_WRONG_NAMESPACE != 0 {
                    let config = &view.engine.config;
                    let mut namespace = config.domain();
                    namespace[0] ^= 1;
                    signs_under.config = tenderlink::engine::Config::crosslink(namespace, config.members().to_vec(), config.max_body(), config.rho(), config.timeouts())
                        .map_err(|err| format!("no tenderlink configuration under another namespace: {err:?}"))?;
                }
                let kind = if is_precommit { tenderlink::engine::VoteKind::Precommit } else { tenderlink::engine::VoteKind::Prevote };
                if let (false, 0, Some(id)) = (is_precommit, bits & TF_BFT_WRONG_NAMESPACE, value_id) {
                    TEST_BFT_SYNTHETIC_PREVOTES.lock().unwrap().push((height, u64::from(round), id, finalizer));
                }
                if bits & TF_BFT_COSIGN_NEXT != 0 {
                    let next = view.roster[roster_i].key_version + 1;
                    let next_key = key.public_key(next).ok_or_else(|| format!("synthetic finalizer {finalizer} has no hot key of version {next}"))?;
                    key.follow_published(Some((next, &next_key)));
                }
                // usize to u32: a roster index.
                tenderlink::engine::runtime::vote_packet(&signs_under, &key, kind, height, u64::from(round), value_id, roster_i as u32)
                    .map_err(|err| format!("the vote cannot be signed: {err}"))
            });
            match packet {
                Err(err) => test_check_outcome(false, false, &format!("BFT_RECV_VOTE: {err}")),
                Ok(packet) => {
                    let (survived, message) = bft_deliver(internal_handle, finalizer, vec![packet]).await;
                    test_check(flags, survived, &format!("BFT_RECV_VOTE: {message}"));
                }
            }
        }

        TestInstr::BftRecvProposal { finalizer, height, round, valid_round, chunk_mask, value } => {
            match bft_engine_view() {
                Err(err) => test_check_outcome(false, false, &format!("BFT_RECV_PROPOSAL: {err}")),
                Ok(view) => {
                    let key = synthetic_finalizer_key(finalizer);
                    let value = if flags & TF_BFT_ON_NODE_TIP != 0 {
                        match TFC::from_proposal_bytes(&value) {
                            Some(mut block) => {
                                let chain = zebra_state::new_network::bft::bft_chain().read().unwrap();
                                block.previous_block_fat_ptr = chain.fat_pointer_to_tip();
                                let history = chain.next_history(&block.previous_block_fat_ptr).expect("the tip's own certificate extends its history");
                                block.set_parent_history(&history);
                                block.to_proposal_bytes().expect("the tip's certificate has its signatures")
                            }
                            None => value,
                        }
                    } else {
                        value
                    };
                    TEST_BFT_DELIVERED.lock().unwrap().push(((height, round), view.engine.config.body_id(&value)));
                    // A tenderlink proposal travels whole, so one that a chunk mask leaves short of a
                    // chunk does not arrive.
                    let chunks_n = value.len().div_ceil(TF_PROPOSAL_CHUNK_SIZE);
                    let whole = chunk_mask == 0 || (0..chunks_n).all(|chunk_i| chunk_i < 32 && chunk_mask & (1 << chunk_i) != 0);
                    let signer = roster_index(&view.roster, &key.identity()).unwrap_or(usize::MAX);
                    if flags & TF_BFT_PROPOSAL_COSIGN_NEXT != 0 {
                        if let Some(member) = view.roster.get(signer) {
                            let next = member.key_version + 1;
                            if let Some(next_key) = key.public_key(next) {
                                key.follow_published(Some((next, &next_key)));
                            }
                        }
                    }
                    // i64 to u64: no valid round is negative.
                    let valid_round = (valid_round >= 0).then_some(valid_round as u64);
                    // usize to u32: a roster index, or none, which signs as no member.
                    let packet = match valid_round.and_then(|valid_round| proposal_packet_with_polka(internal_handle, &view, &key, height, u64::from(round), valid_round, &value, signer as u32)) {
                        Some(packet) => packet,
                        None => tenderlink::engine::runtime::proposal_packet(&view.engine, &key, height, u64::from(round), valid_round, &value, signer as u32)
                            .map(|(packet, _)| packet)
                            .map_err(|err| format!("the proposal cannot be signed: {err}")),
                    };
                    match packet {
                        Err(err) => test_check_outcome(false, false, &format!("BFT_RECV_PROPOSAL: {err}")),
                        Ok(packet) => {
                            let (survived, message) = bft_deliver(internal_handle, finalizer, if whole { vec![packet] } else { Vec::new() }).await;
                            test_check(flags, survived, &format!("BFT_RECV_PROPOSAL: {message}"));
                        }
                    }
                }
            }
        }

        TestInstr::AdvanceTime { millis } => {
            // Every synthetic finalizer on the roster is connected, so whatever the node sends a
            // finalizer reaches the record whether or not the test has used that one yet. The
            // engine takes the connections and statuses in before the clock moves: a tick that
            // ran first would answer peers it does not have yet.
            let mut settled = Ok(());
            if bft_engine_view().is_ok() {
                bft_connect_and_ask();
                settled = bft_settle().await;
            }
            zebra_debug_time::advance_instant(Duration::from_millis(millis));
            // The sync loop's deadlines run on the same clock.
            zebra_state::new_network::wake_sync_loop_now();
            if !bft_engine_running() {
                test_check(flags, true, &format!("ADVANCE_TIME: the clock moved {millis} ms; BFT is not running"));
            } else {
                // The engine serves a proposal only to a peer whose status says it is in the
                // proposal's round and lacks it, and the round is known only once the tick ran.
                let mut caught_up = settled.and(bft_settle().await);
                if caught_up.is_ok() {
                    bft_connect_and_ask();
                    caught_up = bft_settle().await;
                }
                match caught_up {
                    Ok(()) => test_check(flags, true, &format!("ADVANCE_TIME: the clock moved {millis} ms and the engine caught up")),
                    Err(err) => test_check(flags, false, &format!("ADVANCE_TIME: {err}")),
                }
            }
        }

        TestInstr::ExpectBftStep { height, round, step } => match bft_engine_view() {
            Err(err) => test_check_outcome(false, false, &format!("BFT step: {err}")),
            Ok(view) => {
                let actual_step = match view.step {
                    tenderlink::engine::Step::Propose => 0,
                    tenderlink::engine::Step::Prevote => 1,
                    tenderlink::engine::Step::Precommit => 2,
                    // Named by no EXPECT_BFT_STEP, so only any step matches them.
                    tenderlink::engine::Step::PreRound | tenderlink::engine::Step::Decided => TF_BFT_ANY_STEP - 1,
                };
                let holds = view.height == height && view.round == round && (step == TF_BFT_ANY_STEP || step == actual_step);
                let evidence = if ledger_evidence() {
                    let members = view.engine.config.members();
                    let roster = members.iter().map(|member| {
                        format!("{}:{}", blake3::hash(&member.identity), member.weight)
                    }).collect::<Vec<_>>().join(",");
                    let mut evidence = format!("; installed roster {}", if roster.is_empty() { "-" } else { &roster });
                    if std::env::var_os("CROSSLINK_TEST_HOT_KEY_EVIDENCE").is_some() {
                        let versions = members.iter().map(|member| member.key_version.to_string())
                            .collect::<Vec<_>>().join(",");
                        evidence.push_str(&format!("; key versions {versions}"));
                    }
                    evidence
                } else {
                    String::new()
                };
                test_check(flags, holds, &format!(
                    "BFT step: expected {height}.{round} step {step}, the engine is at {}.{} {:?}{evidence}",
                    view.height, view.round, view.step,
                ));
            }
        },

        TestInstr::ExpectBftSent { kind, height, round, value_id, for_node_proposal } => {
            let settled = if bft_engine_running() { bft_settle().await } else { Ok(()) };
            match settled.and_then(|()| bft_engine_view()) {
                Err(err) => test_check_outcome(false, false, &format!("BFT sent: {err}")),
                Ok(view) => {
                    let value_id = if for_node_proposal {
                        let Some(id) = node_proposal_id(internal_handle, &view, height, round) else {
                            test_check_outcome(false, false, "BFT sent: no node proposal was delivered for this round");
                            return;
                        };
                        Some(id)
                    } else {
                        value_id
                    };
                    let node_i = view_at_height(&view, height).and_then(|at| node_roster_index(internal_handle, &at));
                    let node_proposes = node_proposes(internal_handle, &view, height, round);
                    use tenderlink::engine::{runtime::SentConsensus, VoteKind};
                    let sent = TEST_BFT_SENT.lock().unwrap().iter().any(|sent| match *sent {
                        SentConsensus::Vote(vote) => {
                            let vote_kind = match vote.kind {
                                VoteKind::Prevote => 0,
                                VoteKind::Precommit => 1,
                                VoteKind::Enter => return false,
                            };
                            kind == vote_kind
                                && (vote.height, vote.round) == (height, u64::from(round))
                                && vote.id == value_id
                                && node_i == Some(vote.signer as usize)
                        }
                        SentConsensus::Proposal(proposal) => {
                            kind == 2
                                && (proposal.height, proposal.round) == (height, u64::from(round))
                                && (value_id.is_none() || Some(proposal.id) == value_id)
                                && node_proposes
                        }
                    });
                    test_check(flags, sent, &format!(
                        "BFT sent: the node {} kind {kind} at {height}.{round} for {}",
                        if sent { "sent" } else { "has not sent" },
                        value_id.map_or("none".to_string(), |v| stored_hex32(&v)),
                    ));
                }
            }
        }

        TestInstr::ExpectBftCosigned { kind, height, round, key_version } => {
            let settled = if bft_engine_running() { bft_settle().await } else { Ok(()) };
            match settled.and_then(|()| bft_engine_view()) {
                Err(err) => test_check_outcome(false, false, &format!("BFT co-signed: {err}")),
                Ok(view) => {
                    let node_i = view_at_height(&view, height).and_then(|at| node_roster_index(internal_handle, &at));
                    let node_proposes = node_proposes(internal_handle, &view, height, round);
                    use tenderlink::engine::{runtime::SentConsensus, VoteKind};
                    let cosigned = TEST_BFT_COSIGNED.lock().unwrap().iter().any(|&(sent, version)| version == key_version && match sent {
                        SentConsensus::Vote(vote) => {
                            let vote_kind = match vote.kind {
                                VoteKind::Prevote => 0,
                                VoteKind::Precommit => 1,
                                VoteKind::Enter => return false,
                            };
                            kind == vote_kind && (vote.height, vote.round) == (height, u64::from(round)) && node_i == Some(vote.signer as usize)
                        }
                        SentConsensus::Proposal(proposal) => {
                            kind == 2 && (proposal.height, proposal.round) == (height, u64::from(round)) && node_proposes
                        }
                    });
                    test_check(flags, cosigned, &format!(
                        "BFT co-signed: the node {} kind {kind} at {height}.{round} co-signed with v{key_version}",
                        if cosigned { "sent" } else { "has not sent" },
                    ));
                }
            }
        }

        TestInstr::ExpectBftProposer { finalizer, height, round } => match bft_engine_view() {
            Err(err) => test_check_outcome(false, false, &format!("BFT proposer: {err}")),
            Ok(view) => {
                let expected = if finalizer == TF_BFT_THE_NODE {
                    node_roster_index(internal_handle, &view)
                } else {
                    roster_index(&view.roster, &synthetic_finalizer_identity(finalizer))
                };
                let actual = view_proposer(&view, height, round);
                test_check(flags, expected.is_some() && expected == actual, &format!(
                    "BFT proposer at {height}.{round}: roster index {actual:?}, finalizer {finalizer} is at {expected:?}",
                ));
            }
        },

        TestInstr::ExpectPoWTip { hash, slot } => match named_block(hash, slot) {
            Err(err) => test_check_outcome(false, false, &format!("PoW tip: {err}")),
            Ok(expect) => {
                let answer = tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await;
                match answer {
                    Ok(Ok(StateResponse::Tip(Some((height, actual))))) => test_check(
                        flags,
                        Some(actual) == expect,
                        &format!("PoW tip: expected {expect:?}, actually {actual} @ {}", height.0),
                    ),
                    Ok(Ok(StateResponse::Tip(None))) => {
                        test_check(flags, expect.is_none(), &format!("PoW tip: expected {expect:?}, but the node has no tip"))
                    }
                    Ok(other) => test_check_outcome(false, false, &format!("PoW tip: no verdict, the tip request answered {other:?}")),
                    Err(_) => test_check_outcome(false, false, &format!("PoW tip: no verdict within {NODE_ANSWER_WAIT:?}")),
                }
            }
        },

        TestInstr::ExpectFinalizedTip { hash, slot } => match named_block(hash, slot) {
            Err(err) => test_check_outcome(false, false, &format!("finalized tip: {err}")),
            Ok(expect) => {
                let fin = zebra_state::new_network::fin::fin();
                let actual = fin.map(|(_, hash)| hash);
                test_check(
                    flags,
                    actual == expect,
                    &format!("finalized tip: expected {expect:?}, actually {:?}", fin.map(|(height, hash)| (height.0, hash))),
                );
            }
        },

        TestInstr::BftFailDecisionWrites { count } => {
            zebra_state::new_network::bft::fail_decision_writes(count);
            test_check(flags, true, "BFT_FAIL_DECISION_WRITES");
        }

        TestInstr::BftPushCandidate { block, fat_ptr } => {
            let height = block.height;
            let sent = zebra_state::new_network::bft::push_candidate(block, fat_ptr);
            // Taken on the sync thread's next request pass; a settled tick has served it.
            sync_settle().await;
            sync_settle().await;
            test_check(flags, sent, &format!("BFT_PUSH_CANDIDATE: a decision at BFT height {height} handed to the sync thread"));
        }

        TestInstr::LoadPoS { block, fat_ptr } => {
            // let path = format!("../crosslink-test-data/test_pos_block_{}.bin", instr_i);
            // info!("writing binary at {}", path);
            // let mut file = std::fs::File::create(&path).expect("valid file");
            // file.write_all(instr.data_slice(bytes)).expect("write success");

            // A force-feed is decided or refused at once, so it is never pending: SHOULD_DEFER
            // cannot hold. Not reaching the BFT loop at all is no verdict, as for LOAD_POW.
            let expect_rejected = flags & SHOULD_DEFER == 0 && flags & SHOULD_FAIL != 0;
            let expect_accepted = flags & SHOULD_DEFER == 0 && !expect_rejected;
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                zebra_state::new_network::bft::force_feed_tfc(Arc::new(block), fat_ptr, options.importing_prefix),
            )
            .await;
            match answer {
                Ok(Ok(())) => test_check_outcome(true, expect_accepted, "accepted: PoS force feed ok"),
                Ok(Err(msg)) if msg.starts_with("new_network ") => {
                    test_check_outcome(false, false, &format!("no verdict: {msg}"))
                }
                Ok(Err(msg)) => test_check_outcome(false, expect_rejected, &format!("rejected: {msg}")),
                Err(_) => test_check_outcome(false, false, &format!("no verdict: no answer within {NODE_ANSWER_WAIT:?}")),
            }
        }

        TestInstr::SetParams(params) => {
            debug_assert!(instr_i == 0, "should only be set at the beginning");
            // Consensus parameters are fixed when the network is built, before the node boots (see
            // `crosslink_parameters_for_test`), so all that remains is confirming the node agrees.
            test_check(
                flags,
                params == internal_handle.params,
                &format!("SET_PARAMS: file declares {:?}, node runs {:?}", params, internal_handle.params),
            );
        }

        TestInstr::ExpectPoWChainLength(h) => {
            // Bounded, and every answer is recorded: an unbounded wait hangs the test if the state
            // service stops answering, and skipping the check on a missing tip passed silently.
            let (holds, message) = match tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.state(StateRequest::Tip),
            )
            .await
            {
                Ok(Ok(StateResponse::Tip(Some((height, _))))) => {
                    let actual = height.0 + 1;
                    (h == actual, format!("PoW chain length: expected {h}, actually {actual}"))
                }
                Ok(Ok(StateResponse::Tip(None))) => {
                    (false, format!("PoW chain length: expected {h}, but the node has no tip"))
                }
                Ok(Ok(other)) => (false, format!("PoW chain length: the tip request answered {other:?}")),
                Ok(Err(err)) => (false, format!("PoW chain length: the tip request failed: {err}")),
                Err(_) => (false, format!("PoW chain length: no answer to the tip request within {NODE_ANSWER_WAIT:?}")),
            };
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectRejectionReason(reason) => {
            let previous = TEST_PREV_OUTCOME.lock().unwrap().clone();
            let (holds, message) = match previous {
                Some((false, rejection)) => (
                    rejection.contains(&reason),
                    format!("rejection reason: expected it to contain {reason:?}, actually {rejection:?}"),
                ),
                Some((true, accepted)) => (
                    false,
                    format!("rejection reason: expected a rejection containing {reason:?}, but the previous instruction was accepted: {accepted:?}"),
                ),
                None => (
                    false,
                    format!("rejection reason: expected a rejection containing {reason:?}, but the previous instruction made no check"),
                ),
            };
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectNodeAlive => {
            let (alive, message) = node_alive(internal_handle).await;
            test_check(flags, alive, &message);
        }

        TestInstr::ExpectBftConflicts { count } => {
            // Reported on the sync thread as a decision is checked; a settled pass has checked
            // what arrived before this instruction.
            sync_settle().await;
            let seen = u64::from(zebra_state::new_network::bft::bft_recency_status().conflicting_quorums);
            test_check(flags, seen == count, &format!("conflicting BFT quorums: expected {count}, actually {seen}"));
        }

        TestInstr::ExpectBftEvidence { count, logged: false } => {
            let kept = internal_handle.finalizer_hot_keys.get().map_or(0, |keys| keys.watch().evidence_len() as u64);
            test_check(flags, kept == count, &format!("BFT evidence bundles: expected {count}, actually {kept}"));
        }

        TestInstr::ExpectBftEvidence { count, logged: true } => {
            let log = internal_handle.evidence_dir.join(crate::crosslink::evidence::DETECTED_LOG);
            let lines = std::fs::read_to_string(&log).ok().map_or(0, |text| text.lines().count() as u64);
            test_check(flags, lines == count, &format!("BFT evidence log {log:?}: expected {count} bundles, actually {lines}"));
        }

        TestInstr::FinWatch(action) => {
            let (holds, message) = observe_fin_watch(internal_handle, action).await;
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectProposalSnapshot(expected) => {
            sync_settle().await;
            let answer = tokio::time::timeout(NODE_ANSWER_WAIT, zebra_state::new_network::bft::proposal_snapshot()).await;
            match answer {
                Ok(Ok(actual)) => test_check(flags, actual == expected, &format!("expected proposal {expected:?}, got {actual:?}")),
                other => test_check_outcome(false, false, &format!("no proposal verdict: {other:?}")),
            }
        }

        TestInstr::ExpectBftDropped { dropped, hash } => {
            // On restart the sync thread restores the in-memory flag from the durable record.
            sync_settle().await;
            let in_memory = zebra_state::new_network::bft::bft_is_dropped();
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.read_state(zebra_state::ReadRequest::CrosslinkBftDropped),
            )
            .await;
            let record = match answer {
                Ok(Ok(zebra_state::ReadResponse::CrosslinkBftDropped(record))) => record,
                other => {
                    test_check_outcome(false, false, &format!("EXPECT_BFT_DROPPED: no verdict, the record request answered {other:?}"));
                    return;
                }
            };
            let record_matches = match (dropped, hash, record) {
                (false, _, None) => true,
                (true, None, Some(_)) => true,
                (true, Some(hash), Some((_, recorded))) => recorded == hash,
                _ => false,
            };
            let holds = in_memory == dropped && record_matches;
            test_check(
                flags,
                holds,
                &format!("EXPECT_BFT_DROPPED: BFT dropped in memory: {in_memory}; database record: {record:?}"),
            );
        }

        TestInstr::RecvTx { tx, peer } => {
            let sender = synthetic_peer(peer);
            let label = format!("SUBMIT_TX {} via wire peer {sender}", tx.hash());
            let (accepted, message) = match zebra_network::wire::tx_message_bytes(&internal_handle.network, UnminedTx::from(Arc::new(tx.clone()))) {
                Err(err) => (false, format!("{label}: does not frame: {err}")),
                Ok(wire) => match tokio::time::timeout(NODE_ANSWER_WAIT, (internal_handle.call.inbound_wire)(sender, wire)).await {
                    Ok(Ok(())) => await_tx_verdict(internal_handle, &tx, &label).await,
                    Ok(Err(err)) => (false, format!("{label}: rejected: the message was refused: {err}")),
                    Err(_) => (false, format!("{label}: no answer delivering it within {NODE_ANSWER_WAIT:?}")),
                },
            };
            test_check(flags, accepted, &message);
        }

        TestInstr::SubmitTx(transaction) => {
            let (accepted, message) = submit_tx(internal_handle, transaction).await;
            test_check(flags, accepted, &message);
        }

        TestInstr::RecvPoW { block, peer, claim } => match take_stp_peer(peer) {
            Err(err) => check_ingest(flags, "LOAD_POW via STP: ", Err(err)),
            Ok(mut stp) => {
                let mut requested_hash = None;
                let outcome =
                    serve_block(internal_handle, &mut stp, &block, claim, &mut requested_hash).await;
                put_stp_peer(stp);
                let request = requested_hash.map_or_else(String::new, |hash| {
                    format!(" (answered by-hash request for {hash})")
                });
                check_ingest(flags, &format!("LOAD_POW via STP peer {peer}{request}: "), outcome);
            }
        },

        TestInstr::RecvStpPacket { packet, peer, not_asked } => match take_stp_peer(peer) {
            Err(err) => test_check_outcome(false, false, &format!("RECV_STP_PACKET: {err}")),
            Ok(mut stp) => {
                let (survived, message) = deliver_stp_packet(&mut stp, packet, not_asked).await;
                put_stp_peer(stp);
                test_check(flags, survived, &message);
            }
        },

        TestInstr::ExpectStpPacket { packet, peer } => match take_stp_peer(peer) {
            Err(err) => test_check_outcome(false, false, &format!("EXPECT_STP_PACKET: {err}")),
            Ok(mut stp) => {
                let mut actual = Vec::new();
                while let Ok(bytes) = stp.link.outbound.try_recv() {
                    actual.push(bytes);
                }
                let matching = actual.iter().filter(|bytes| bytes.first() == packet.first()).count();
                let matched = exact_stp_packet(&packet, &actual);
                put_stp_peer(stp);
                test_check(flags, matched, &format!(
                    "EXPECT_STP_PACKET: peer {peer} type {:?}, {matching} matching-type packet(s), {} exact bytes: {matched}",
                    packet.first(), packet.len(),
                ));
            }
        },

        TestInstr::RecvTxStp { tx, peer } => match take_stp_peer(peer) {
            Err(err) => test_check_outcome(false, false, &format!("SUBMIT_TX via STP: {err}")),
            Ok(mut stp) => {
                let label = format!("SUBMIT_TX {} via STP peer {peer}", tx.hash());
                let wire_tx = tx.zcash_serialize_to_vec().expect("a parsed transaction serializes");
                let (served, message) = serve_tx(internal_handle, &mut stp, &wire_tx).await;
                let (accepted, message) = if served {
                    await_stp_tx_outcome(&mut stp, &tx, &label).await
                } else {
                    (false, format!("{label}: rejected: {message}"))
                };
                put_stp_peer(stp);
                test_check(flags, accepted, &message);
            }
        },

        TestInstr::ExpectMempoolContains(transaction) => {
            let (holds, message) = await_mempool(internal_handle, &transaction, MempoolExpect::Resident).await;
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectMempoolAbsent(transaction) => {
            let (holds, message) = await_mempool(internal_handle, &transaction, MempoolExpect::Absent).await;
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectMempoolRejected(transaction) => {
            let (holds, message) = await_mempool(internal_handle, &transaction, MempoolExpect::Rejected).await;
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectBond(key, status, amount) => {
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.state(StateRequest::BondInfo(zebra_state::BondKey(key))),
            )
            .await;
            let (holds, message) = match answer {
                Ok(Ok(StateResponse::BondInfo(info))) => {
                    let actual_status = info.as_ref().map_or(TF_BOND_ABSENT, |info| u64::from(info.status.code()));
                    let actual_amount = info.as_ref().map(|info| u64::from(info.amount));
                    let status_holds = status == TEST_STAKE_IGNORED || status == actual_status;
                    let amount_holds = amount == TEST_STAKE_IGNORED || actual_amount == Some(amount);
                    let actual = match &info {
                        Some(info) => format!(
                            "status {} amount {} (last action at {}, target {})",
                            info.status.code(),
                            u64::from(info.amount),
                            info.last_action_height.0,
                            info.target_finalizer,
                        ),
                        None => "no such bond".to_string(),
                    };
                    (
                        status_holds && amount_holds,
                        format!("bond {}: expected status {} amount {}, actually {actual}{}",
                            BondKey(key), stake_expectation(status), stake_expectation(amount), ledger_identity(&key)),
                    )
                }
                Ok(Ok(other)) => (false, format!("bond {}: the bond request answered {other:?}", BondKey(key))),
                Ok(Err(err)) => (false, format!("bond {}: the bond request failed: {err}", BondKey(key))),
                Err(_) => (false, format!("bond {}: no answer within {NODE_ANSWER_WAIT:?}", BondKey(key))),
            };
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectFinalizerBank(pub_key, amount) => {
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.state(StateRequest::FinalizerRewardBalance(PubKeyID(pub_key))),
            )
            .await;
            let finalizer = PubKeyID(pub_key);
            let (holds, message) = match answer {
                Ok(Ok(StateResponse::FinalizerRewardBalance(bank))) => {
                    (bank == amount, format!("finalizer {finalizer} bank: expected {amount}, actually {bank}{}", ledger_identity(&pub_key)))
                }
                Ok(Ok(other)) => (false, format!("finalizer {finalizer} bank: the request answered {other:?}")),
                Ok(Err(err)) => (false, format!("finalizer {finalizer} bank: the request failed: {err}")),
                Err(_) => (false, format!("finalizer {finalizer} bank: no answer within {NODE_ANSWER_WAIT:?}")),
            };
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectPoolTotals(expected) => {
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.read_state(zebra_state::ReadRequest::TipPoolValues),
            )
            .await;
            let (holds, message) = match answer {
                Ok(Ok(zebra_state::ReadResponse::TipPoolValues { tip_height, value_balance, .. })) => {
                    let actual = [
                        u64::from(value_balance.staking_delegated_amount()),
                        u64::from(value_balance.staking_undelegated_amount()),
                        u64::from(value_balance.finalizer_rewards_amount()),
                    ];
                    let holds = expected.iter().zip(actual).all(|(&e, a)| e == TEST_STAKE_IGNORED || e == a);
                    (
                        holds,
                        format!(
                            "pool totals at height {} [delegated, undelegated, finalizer rewards]: expected [{}], actually {actual:?}",
                            tip_height.0,
                            expected.map(stake_expectation).join(", ")
                        ),
                    )
                }
                Ok(Ok(other)) => (false, format!("pool totals: the request answered {other:?}")),
                Ok(Err(err)) => (false, format!("pool totals: the request failed: {err}")),
                Err(_) => (false, format!("pool totals: no answer within {NODE_ANSWER_WAIT:?}")),
            };
            test_check(flags, holds, &message);
        }

        TestInstr::ExpectPoSChainLength(h, tip) => {
            let expect = h as usize;
            use zebra_state::new_network::bft::{bft_chain, decided_block};
            let chain = bft_chain().read().unwrap();
            let actual = chain.blocks.len();
            let actual_tip = tip.and_then(|_| actual.checked_sub(1))
                .and_then(|height| decided_block(&chain, height))
                .map(|block| block.blake3_hash());
            drop(chain);
            let mut detail = format!("PoS chain length: expected {expect}, actually {actual}");
            if let Some(tip) = tip {
                detail += &format!(
                    "; tip expected {tip}, actually {}",
                    actual_tip.map_or_else(|| "-".to_string(), |hash| hash.to_string()),
                );
            }
            test_check(flags, expect == actual && tip == actual_tip, &detail);
        }

        TestInstr::ExpectPoWBlockFinality(hash, f) => {
            let expect = f;
            // Only for the message, so a slow or failed lookup just leaves it out.
            let height = tokio::time::timeout(NODE_ANSWER_WAIT, block_height_from_hash(&internal_handle.call.clone(), hash))
                .await
                .ok()
                .flatten();
            // The state service answers `fin` and the best chain in one read,
            // so the harness asks it exactly as the RPC does. It always answers with a
            // finality, so an expected `None` never matches; a failed or missing answer is no
            // verdict, which never passes.
            let answer = tokio::time::timeout(
                NODE_ANSWER_WAIT,
                internal_handle.call.read_state(zebra_state::ReadRequest::CrosslinkBlockFinality(hash)),
            )
            .await;
            match answer {
                Ok(Ok(zebra_state::ReadResponse::CrosslinkBlockFinality(finality))) => {
                    let actual = Some(finality);
                    test_check(
                        flags,
                        expect == actual,
                        &format!(
                            "PoW block finality at hash={}, height={:?}: expected {:?}, actually {:?}",
                            hash, height, expect, actual
                        ),
                    );
                }
                Ok(other) => test_check_outcome(
                    false,
                    false,
                    &format!("PoW block finality at hash={hash}: no verdict, the read answered {other:?}"),
                ),
                Err(_) => test_check_outcome(
                    false,
                    false,
                    &format!("PoW block finality at hash={hash}: no verdict within {NODE_ANSWER_WAIT:?}"),
                ),
            }
        }

        TestInstr::ExpectRosterIncludes(pub_key, stake) => {
            let key = PubKeyID(pub_key);
            let finalizer = zebra_state::new_network::bft::bft_chain()
                .read()
                .unwrap()
                .roster
                .iter()
                .find(|x| x.pub_key == key)
                .cloned();

            if let Some(finalizer) = finalizer {
                test_check(
                    flags,
                    stake == TEST_STAKE_IGNORED || stake == finalizer.voting_power,
                    &format!(
                        "Finalizer stake: expected {}, actually {}",
                        stake, finalizer.voting_power
                    ),
                );
            } else {
                test_check(
                    flags,
                    false,
                    &format!("Finalizer found: {}", key),
                );
            }
        }

        TestInstr::ClockStepDuring { millis, ticks } => {
            *TEST_CLOCK_STEP_DURING_NEXT.lock().unwrap() = Some((millis, ticks));
            test_check(flags, true, &format!("CLOCK_STEP_DURING: the next instruction sees the clock move {millis} ms after {ticks} sync tick(s)"));
        }

        TestInstr::ExpectBftRestores { restores, held } => {
            sync_settle().await;
            let status = zebra_state::new_network::bft::bft_recency_status();
            let holds = status.bft_restores == restores && held.is_none_or(|held| held == status.tenderlink_held);
            test_check(flags, holds, &format!(
                "BFT restores: expected {restores}, held {}; the node has restored {} time(s), held {}",
                held.map_or("any".to_string(), |held| held.to_string()),
                status.bft_restores,
                status.tenderlink_held,
            ));
        }

        // read_instrs ends the life at a RESTART before it gets here.
        TestInstr::Restart { .. } => test_check(flags, false, "RESTART: reached handle_instr, which cannot restart the node"),

        TestInstr::MempoolLag { tips } => {
            TEST_MEMPOOL_LAG.store(tips, std::sync::atomic::Ordering::Release);
            test_check(flags, true, &format!("MEMPOOL_LAG: the mempool is not shown the next {tips} tip(s)"));
        }

        TestInstr::RosterForceInclude(pub_key, stake) => {
            zebra_state::new_network::bft::bft_chain()
                .write()
                .unwrap()
                .roster
                .push(RosterMember { pub_key: PubKeyID(pub_key), voting_power: stake, ..Default::default() });
        }
    }
}

/// How long an instruction waits for the node to answer before recording that it didn't.
const NODE_ANSWER_WAIT: Duration = Duration::from_secs(30);

/// Whether the node still answers: its state service returns the tip within a bound, and
/// re-submitting the tip block through the ingest path -- the doorway every LOAD_POW uses --
/// answers `Known`, which only a live sync loop can do.
///
/// The tip can move between reading it and reading its block: a block still being adopted, as race
/// mode leaves them, can reorganize the best chain, the only chain the block read searches. So a
/// tip whose block is gone is read again, and fails the check only if it has not moved.
async fn node_alive(internal_handle: &NodeHandle) -> (bool, String) {
    async fn read_tip(internal_handle: &NodeHandle) -> Result<(zebra_chain::block::Height, zebra_chain::block::Hash), String> {
        let tip = tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await;
        match tip {
            Ok(Ok(StateResponse::Tip(Some(tip)))) => Ok(tip),
            Ok(Ok(other)) => Err(format!("node alive: the tip request answered {other:?}")),
            Ok(Err(err)) => Err(format!("node alive: the tip request failed: {err}")),
            Err(_) => Err(format!("node alive: no answer to the tip request within {NODE_ANSWER_WAIT:?}")),
        }
    }
    const TIP_MOVES: usize = 10;
    let mut moves = 0;
    let (height, hash, block) = loop {
        let (height, hash) = match read_tip(internal_handle).await {
            Ok(tip) => tip,
            Err(err) => return (false, err),
        };
        let block = tokio::time::timeout(
            NODE_ANSWER_WAIT,
            internal_handle.call.state(StateRequest::Block(hash.into())),
        )
        .await;
        match block {
            Ok(Ok(StateResponse::Block(Some(block)))) => break (height, hash, block),
            other => {
                let moved = read_tip(internal_handle).await.is_ok_and(|tip| tip != (height, hash));
                if !moved || moves == TIP_MOVES {
                    return (false, format!("node alive: could not read the tip block {hash} at height {}: {other:?}", height.0));
                }
                moves += 1;
            }
        }
    };
    match zebra_state::new_network::submit_block_to_new_network(block, NODE_ANSWER_WAIT).await {
        Ok(zebra_state::new_network::IngestOutcome::Known { .. }) => {
            (true, format!("node alive: re-submitting tip {hash} at height {} answered Known", height.0))
        }
        Ok(other) => (false, format!("node alive: re-submitting the tip answered {other:?}, not Known")),
        Err(err) => (false, format!("node alive: the ingest loop did not answer re-submitting the tip: {err}")),
    }
}

/// 32 bytes as hex in stored order: the form for BFT value ids and block hashes, as
/// [TFCHash] shows them. Keys and txids go through their types' Display instead.
fn stored_hex32(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A synthetic STP peer and what the harness knows about it. A killed peer stays killed for the
/// rest of the test, as a real one would.
struct HarnessStpPeer {
    index: u64,
    link: zebra_state::new_network::SyntheticPeer,
    killed: Option<String>,
}

/// Peers wait here between instructions; an instruction takes its peer out, so no lock is held
/// across an await.
static TEST_STP_PEERS: Mutex<Vec<HarnessStpPeer>> = Mutex::new(Vec::new());

/// Sync loop passes a packet gets to provoke a kill after the pass that read it: a refusal decided
/// off the loop, such as a transaction body the relay bridge decodes, comes back a pass or two
/// later. Nothing acknowledges a packet, so this is a bound rather than a handshake.
const STP_PACKET_SETTLE_PASSES: usize = 3;

/// How long, in real time and in sync passes, an STP delivery waits for a request before a block too
/// deep to be adopted counts as one the node will not fetch (see `serve_block`), or a transaction as
/// one it will not ask for (`serve_tx`).
const NOT_FETCHED_GRACE: Duration = Duration::from_millis(50);
const NOT_FETCHED_PASSES: u64 = 10;

/// How long to watch a peer advertise a block the node already has. The node never requests it,
/// so there is no verdict to wait for, only a kill to rule out; a STATUS naming a new tip brings
/// the download pass forward to within DL_INIT_WOKEN_MIN_MS, so a request would come well within.
const KNOWN_BLOCK_SETTLE: Duration = Duration::from_millis(100);

/// The test node's native STP port; the fixture uses a fixed public test identity.
pub static TEST_NATIVE_STP_PORT: Mutex<Option<u16>> = Mutex::new(None);
pub const TEST_NATIVE_STP_SEED: &str = "crosslink native decision server";
#[path = "native_live_fixture.rs"]
mod native_live_fixture;

struct NativeBftPeer {
    handle: tenderlink::transport::NetworkThreadHandle,
    server: tenderlink::STPAddress,
    session: Option<[u8; 64]>,
}
static TEST_NATIVE_BFT_PEER: Mutex<Option<NativeBftPeer>> = Mutex::new(None);

async fn native_bft_request(
    node: &NodeHandle,
    height: u64,
    expected: &[u8],
) -> Result<String, String> {
    use tenderlink::transport::{
        application_id, NetworkThreadHandle, NetworkThreadPush, TransportLimits,
    };
    let magic = tenderlink::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;
    let body = expected
        .get(1..)
        .ok_or("native BFT reply fixture is empty")?;
    let decisions = zebra_state::new_network::bft_sync::read_bft_decisions(body)
        .ok_or("native BFT reply fixture is malformed")?;
    if decisions.len() != 1 || decisions[0].height != BftHeight64(height) {
        return Err("native BFT reply fixture names a different height".into());
    }
    let mut peer = match TEST_NATIVE_BFT_PEER.lock().unwrap().take() {
        Some(peer) => peer,
        None => {
            let port = TEST_NATIVE_STP_PORT
                .lock()
                .unwrap()
                .ok_or("native STP port is unset")?;
            let server_key = tenderlink::new_keypair_from_connect_magic1_with_seed(
                magic,
                *blake3::hash(TEST_NATIVE_STP_SEED.as_bytes()).as_bytes(),
            )
            .ok_or("native server identity is unavailable")?;
            let key = tenderlink::new_keypair_from_connect_magic1_with_seed(
                magic,
                *blake3::hash(b"crosslink native decision client").as_bytes(),
            )
            .ok_or("native client identity is unavailable")?;
            let socket = std::net::UdpSocket::bind("[::1]:0").map_err(|e| e.to_string())?;
            let client_port = socket.local_addr().map_err(|e| e.to_string())?.port();
            drop(socket);
            NativeBftPeer {
                handle: NetworkThreadHandle::new(
                    vec![key],
                    client_port,
                    None,
                    (1_000_000, 512 * 1024, 8 << 20),
                    TransportLimits {
                        application_id: application_id(node.network.magic().0),
                        ..TransportLimits::default()
                    },
                ),
                server: tenderlink::STPAddress::from(
                    std::net::Ipv6Addr::LOCALHOST,
                    port,
                    &server_key,
                ),
                session: None,
            }
        }
    };
    let key = peer.server.connection_key();
    let mut push = NetworkThreadPush {
        initiate_connections: vec![peer.server.clone()],
        ..Default::default()
    };
    let connect_by = std::time::Instant::now() + NODE_ANSWER_WAIT;
    loop {
        let received = peer.handle.service(std::mem::take(&mut push));
        if let Some((address, epoch)) = received
            .current_connections
            .iter()
            .find(|(address, _)| address.connection_key() == key)
        {
            if let Some(previous) = peer.session {
                if previous != *epoch {
                    return Err("native session changed during engine advance".into());
                }
            }
            peer.session = Some(*epoch);
            push.wanted_connections = vec![(address.clone(), *epoch)];
            break;
        }
        if std::time::Instant::now() >= connect_by {
            return Err("native BFT connection timed out".into());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let session = peer
        .session
        .expect("the native connection supplied its epoch");
    let request = zebra_state::new_network::bft_sync::bft_req_packet(height, 1);
    push.send_unreliable.push((key, request));
    let reply_by = std::time::Instant::now() + NODE_ANSWER_WAIT;
    let mut packets = Vec::new();
    loop {
        let received = peer.handle.service(std::mem::take(&mut push));
        push.wanted_connections = received.current_connections;
        if !push
            .wanted_connections
            .iter()
            .any(|(address, epoch)| address.connection_key() == key && *epoch == session)
        {
            return Err("native session changed before receiving the reply".into());
        }
        for (sender, bytes) in received.received_unreliable_messages {
            if sender != key {
                return Err("native reply came from a different peer".into());
            }
            if bytes.first() == expected.first() {
                packets.push(bytes);
            }
        }
        if !packets.is_empty() {
            break;
        }
        if std::time::Instant::now() >= reply_by {
            return Err("native BFT decision reply timed out".into());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    if !exact_stp_packet(expected, &packets) {
        return Err("native BFT reply differs from the independent decision fixture".into());
    }
    let received = hex::encode(&packets[0]);
    *TEST_NATIVE_BFT_PEER.lock().unwrap() = Some(peer);
    Ok(format!(
        "NATIVE_BFT_REQUEST height {height}, session {}, reply {received}",
        hex::encode(session)
    ))
}

/// Outer coordinator directory for the two-node native repair fixture.
pub const NATIVE_REPAIR_DIR_ENV: &str = "CROSSLINK_NATIVE_REPAIR_DIR";
pub const NATIVE_REPAIR_ROLE_ENV: &str = "CROSSLINK_NATIVE_REPAIR_ROLE";
/// The fixed archive fixture whose live inputs go through a real STP socket.
pub const NATIVE_LIVE_HANDOVER_CASE: &str = "crosslink_native_archive_hands_over_to_live_wire";

async fn observe_native_repair(action: u64, length: u64, tip: TFCHash) -> Result<String, String> {
    let directory = std::env::var_os(NATIVE_REPAIR_DIR_ENV).map(PathBuf::from)
        .ok_or("native repair coordinator directory is unset")?;
    let role = std::env::var(NATIVE_REPAIR_ROLE_ENV).map_err(|e| e.to_string())?;
    if action > 7 || !matches!(role.as_str(), "sender" | "receiver") {
        return Err("invalid native repair role or action".into());
    }
    let expected_peer = if matches!(action, 3 | 6) {
        let config: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.join("nodes.json")).map_err(|e| e.to_string())?
        ).map_err(|e| e.to_string())?;
        Some(config["sender_port"].as_u64().ok_or("missing sender port")?)
    } else { None };
    let deadline = std::time::Instant::now() + Duration::from_secs(if matches!(action, 2 | 5) { 120 } else { 30 });
    loop {
        let actual = {
            let chain = zebra_state::new_network::bft::bft_chain().read().unwrap();
            (u64::try_from(chain.blocks.len()).expect("the chain fits in u64"),
             chain.tip.as_ref().map(|tip| tip.block_hash))
        };
        let exact = actual == (length, Some(tip));
        if actual.0 > length || (actual.0 == length && !exact) {
            return Err(format!("NATIVE_REPAIR wrong target: expected {length} {tip}, actual {actual:?}"));
        }
        if action == 7 {
            if role != "receiver" || !exact { return Err("wrong handover boundary".into()); }
            std::fs::write(directory.join("receiver.archive.ready"), tip.to_string())
                .map_err(|e| e.to_string())?;
            // Freeze the supplied consensus clock while the coordinator closes
            // the archive donor. Its shutdown duration does not advance round 0.
            while !directory.join("live.go").exists() {
                if std::time::Instant::now() >= deadline { return Err("archive shutdown timed out".into()); }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            break;
        }
        if action == 4 {
            if !exact { return Err("NATIVE_REPAIR seal differs from target".into()); }
            zebra_state::new_network::finish_test_trace(true).await;
            break;
        }
        if action == 0 {
            if !exact { return Err("NATIVE_REPAIR readiness was not at the lagging tip".into()); }
            std::fs::write(directory.join("receiver.ready"), tip.to_string()).map_err(|e| e.to_string())?;
            break;
        }
        if matches!(action, 2 | 5) {
            if !exact { return Err("NATIVE_REPAIR sender archive differs".into()); }
            let (ready, release) = if action == 5 {
                ("sender.phase1.ready", "append.go")
            } else {
                ("sender.ready", "release")
            };
            if !directory.join(ready).exists() {
                std::fs::write(directory.join(ready), tip.to_string()).map_err(|e| e.to_string())?;
            }
            if directory.join(release).exists() { break; }
        } else if action == 1 && exact {
            break;
        } else if matches!(action, 3 | 6) && exact && zebra_state::new_network::POW_PEERS.borrow().iter()
            .any(|peer| peer.ip().is_loopback() && Some(u64::from(peer.port())) == expected_peer)
        {
            if action == 6 {
                // Let capability setup and ordinary status heartbeats progress
                // together: a single clock jump can precede that setup.
                for _ in 0..100 {
                    zebra_debug_time::advance_instant(Duration::from_millis(100));
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                sync_settle().await;
                let current = {
                    let chain = zebra_state::new_network::bft::bft_chain().read().unwrap();
                    (u64::try_from(chain.blocks.len()).expect("the chain fits in u64"),
                     chain.tip.as_ref().map(|tip| tip.block_hash))
                };
                if current != (length, Some(tip)) {
                    return Err(format!("NATIVE_REPAIR continuation readiness changed target: {current:?}"));
                }
                // Independent of recorder state. The companion audit must prove
                // the actual fresh-session status receipt preceded donor append.
                std::fs::write(directory.join("receiver.phase2.ready"), tip.to_string())
                    .map_err(|e| e.to_string())?;
            } else {
                // Preserve the fixed-target fixture's existing reopen schedule.
                zebra_debug_time::advance_instant(Duration::from_secs(5));
                sync_settle().await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("NATIVE_REPAIR action {action} timed out at {actual:?}"));
        }
        // Both nodes need ordinary heartbeat and retry time while this fixture waits.
        zebra_debug_time::advance_instant(Duration::from_millis(100));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(format!("NATIVE_REPAIR {}", serde_json::json!({"action":action,"role":role,"length":length,"tfc":tip.to_string()})))
}

/// Loopback endpoint and cookie directory supplied by the HTTP fixture before boot.
pub static TEST_HTTP_RPC_CONFIG: Mutex<Option<(std::net::SocketAddr, PathBuf)>> = Mutex::new(None);
struct PendingHttpNotification {
    target: HttpNotificationTarget,
    task: tokio::task::JoinHandle<Result<String, String>>,
}
static TEST_HTTP_NOTIFICATION: Mutex<Option<PendingHttpNotification>> = Mutex::new(None);

async fn observe_http_notification(action: u64, target: HttpNotificationTarget) -> Result<String, String> {
    if action == 0 {
        let (address, directory) = TEST_HTTP_RPC_CONFIG.lock().unwrap().clone()
            .ok_or("HTTP notification endpoint is unset")?;
        if TEST_HTTP_NOTIFICATION.lock().unwrap().is_some() {
            return Err("HTTP notification already pending".into());
        }
        let cookie = std::fs::read_to_string(directory.join(".cookie"))
            .map_err(|_| "HTTP notification cookie is unavailable")?;
        let (user, password) = cookie.trim().split_once(':').ok_or("invalid test cookie")?;
        let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
        let unauthenticated = tokio::time::timeout(NODE_ANSWER_WAIT,
            client.post(format!("http://{address}/"))
                .header("Content-Type", "application/json")
                .body(r#"{"jsonrpc":"2.0","id":0,"method":"getbestblockhash","params":[]}"#)
                .send()).await.map_err(|_| "HTTP authentication check timed out")?
                .map_err(|e| e.to_string())?;
        if unauthenticated.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Err("HTTP endpoint accepted an unauthenticated request".into());
        }
        let request = client.post(format!("http://{address}/"))
            .basic_auth(user, Some(password))
            .header("Content-Type", "application/json")
            .body(serde_json::json!({"jsonrpc":"2.0", "id":1,
                "method":target.method(), "params":[target.hash()]}).to_string());
        let task = tokio::spawn(async move {
            let response = request.send().await.map_err(|e| e.to_string())?;
            if response.status() != reqwest::StatusCode::OK {
                return Err(format!("HTTP notification status {}", response.status()));
            }
            response.text().await.map_err(|e| e.to_string())
        });
        *TEST_HTTP_NOTIFICATION.lock().unwrap() = Some(PendingHttpNotification { target, task });
        return Ok(format!("HTTP_NOTIFY started {target}"));
    }
    let mut pending = TEST_HTTP_NOTIFICATION.lock().unwrap().take()
        .ok_or("HTTP notification was not started")?;
    if pending.target != target {
        pending.task.abort();
        return Err("HTTP notification identity changed".into());
    }
    if action == 1 {
        let completed = tokio::time::timeout(Duration::from_millis(100), &mut pending.task).await.is_ok();
        if completed {
            return Err("HTTP notification completed before finality publication".into());
        }
        *TEST_HTTP_NOTIFICATION.lock().unwrap() = Some(pending);
        return Ok(format!("HTTP_NOTIFY pending {target}"));
    }
    if action != 2 {
        pending.task.abort();
        return Err("unknown HTTP notification action".into());
    }
    let response = match tokio::time::timeout(NODE_ANSWER_WAIT, &mut pending.task).await {
        Ok(result) => result.map_err(|e| e.to_string())??,
        Err(_) => {
            pending.task.abort();
            return Err("HTTP notification did not complete after publication".into());
        }
    };
    let json: serde_json::Value = serde_json::from_str(&response).map_err(|e| e.to_string())?;
    if json != serde_json::json!({"jsonrpc":"2.0", "id":1, "result":"Finalized"}) {
        return Err(format!("HTTP notification returned an unexpected response: {json}"));
    }
    Ok(format!("HTTP_NOTIFY finalized {target} {json}"))
}

type FinMarker = Option<(zebra_chain::block::Height, ZebBlockHash)>;
static TEST_FIN_WATCH: Mutex<Option<tokio::sync::watch::Receiver<FinMarker>>> = Mutex::new(None);

async fn observe_fin_watch(internal_handle: &NodeHandle, action: FinWatch) -> (bool, String) {
    use zebra_state::{ReadRequest, ReadResponse};

    let point = |marker: FinMarker| marker.map_or_else(|| "-".to_string(), |(height, hash)| format!("{}:{hash}", height.0));
    if matches!(action, FinWatch::Subscribe) {
        let outcome = tokio::time::timeout(
            NODE_ANSWER_WAIT,
            internal_handle.call.read_state(ReadRequest::CrosslinkFinalizedTipChange),
        ).await;
        let Ok(Ok(ReadResponse::CrosslinkFinalizedTipChange(listener))) = outcome else {
            return (false, format!("fin watch: subscription answered {outcome:?}"));
        };
        let mut receiver = listener.0;
        let initial = *receiver.borrow_and_update();
        let previous = TEST_FIN_WATCH.lock().unwrap().replace(receiver);
        return (initial.is_none() && previous.is_none(), format!("fin watch: subscribed marker {}", point(initial)));
    }
    let mut watch = TEST_FIN_WATCH.lock().unwrap();
    let Some(receiver) = watch.as_mut() else {
        return (false, "fin watch: subscription is missing".into());
    };
    let Ok(changed) = receiver.has_changed() else {
        return (false, "fin watch: subscription closed".into());
    };
    match action {
        FinWatch::Unchanged => (
            !changed,
            format!("fin watch: changed {changed}, marker {}", point(*receiver.borrow())),
        ),
        FinWatch::Changed(expected) => {
            let actual = *receiver.borrow_and_update();
            (changed && actual.is_some_and(|(_, hash)| hash == expected),
             format!("fin watch: changed {changed}, marker {}", point(actual)))
        }
        FinWatch::Subscribe => unreachable!("handled above"),
    }
}

type FinalizedBonds = Vec<(zebra_state::BondKey, zebra_state::Bond, zebra_state::BondStatus)>;

/// Only the integration harness can access the finalized database directly.
pub static TEST_FINALIZED_BONDS: std::sync::Mutex<Option<fn(&zebra_state::ReadStateService) -> FinalizedBonds>> =
    std::sync::Mutex::new(None);

async fn finalized_snapshot_staking(internal_handle: &NodeHandle, snapshot: ZebBlockHash) -> Result<String, String> {
    use zebra_state::{BondStatus, ReadRequest, ReadResponse};

    let bonds_read = TEST_FINALIZED_BONDS.lock().unwrap().ok_or("finalized bond inventory is unavailable")?;
    let node = &internal_handle.call;
    let tip = node.read_state_service.finalized_tip();
    let (height, hash) = tip.ok_or("no finalized DB tip")?;
    if hash != snapshot {
        return Err(format!("staking snapshot {snapshot} is not the finalized DB tip {hash}"));
    }
    let blocks = read_staking_prefix(internal_handle, height, snapshot).await?;
    let replay = replay_staking(internal_handle, &blocks)?;
    let mut actual_bonds = bonds_read(&node.read_state_service);
    let mut actual_stakes = match tokio::time::timeout(
        NODE_ANSWER_WAIT,
        node.read_state(ReadRequest::CrosslinkAggregatedStakes(snapshot)),
    ).await {
        Ok(Ok(ReadResponse::CrosslinkAggregatedStakes(Some(stakes)))) => stakes,
        other => return Err(format!("missing aggregate at staking snapshot {snapshot}: {other:?}")),
    };
    if node.read_state_service.finalized_tip() != tip {
        return Err(format!("the finalized DB moved while reading staking snapshot {snapshot}"));
    }
    let mut expected_bonds = replay.bonds.iter().map(|(&key, &(bond, status))| {
        (key, bond, BondStatus::from(status))
    }).collect::<FinalizedBonds>();
    expected_bonds.sort_unstable_by_key(|entry| entry.0);
    actual_bonds.sort_unstable_by_key(|entry| entry.0);
    if expected_bonds.is_empty() || actual_bonds != expected_bonds {
        return Err(format!("bond inventory differs from the replayed prefix at {snapshot}: \
                           expected {expected_bonds:?}, read {actual_bonds:?}"));
    }
    let expected_stakes = replayed_voting_power(&replay);
    actual_stakes.sort_unstable_by_key(|entry| entry.0);
    if expected_stakes.is_empty() || !actual_stakes.iter().copied().eq(expected_stakes) {
        return Err(format!("aggregate differs from the replayed prefix at {snapshot}: read {actual_stakes:?}"));
    }
    let observed = staking_observation(hash, &blocks, actual_bonds, actual_stakes);
    Ok(format!("finalized staking inventory {observed}"))
}

/// Independently read the current best tip's known active bonds and positive
/// voting powers at a quiescent test boundary.
async fn best_tip_staking(internal_handle: &NodeHandle, snapshot: ZebBlockHash) -> Result<String, String> {
    use zebra_state::{Bond, BondStatus, BondStatusInChain, ReadRequest, ReadResponse};

    let node = &internal_handle.call;
    let tip = node.read_state_service.best_tip();
    let (height, hash) = tip.ok_or("no best PoW tip")?;
    if hash != snapshot {
        return Err(format!("staking snapshot {snapshot} is not the best PoW tip {hash}"));
    }
    let (finalized_height, finalized_hash) = node.read_state_service.finalized_tip().ok_or("no finalized DB tip")?;
    let blocks = read_staking_prefix(internal_handle, height, snapshot).await?;
    if finalized_height >= height
        || blocks.get(finalized_height.0 as usize).map(|block| block.hash()) != Some(finalized_hash)
    {
        return Err(format!("best-tip staking snapshot {snapshot} is not above the finalized DB tip"));
    }
    let replay = replay_staking(internal_handle, &blocks)?;
    if replay.bonds.is_empty() || replay.bonds.values().any(|(_, status)| *status != BondStatusInChain::Active) {
        return Err(format!("the fixture at {snapshot} needs a nonempty set of active bonds"));
    }
    let mut actual_bonds = Vec::with_capacity(replay.bonds.len());
    for (&key, (bond, _)) in &replay.bonds {
        let response = tokio::time::timeout(NODE_ANSWER_WAIT, node.read_state(ReadRequest::BondInfo(key))).await;
        let info = match response {
            Ok(Ok(ReadResponse::BondInfo(Some(info)))) => info,
            other => return Err(format!("known bond {key} at {snapshot} is unavailable: {other:?}")),
        };
        if info.amount != bond.amount || info.status != BondStatus::Active
            || info.target_finalizer != bond.target_finalizer || info.bond_txid != bond.bond_txid
            || info.last_action_height != bond.created_at.height || info.chain_finalized_height.is_some()
        {
            return Err(format!("known bond {key} differs from the replayed prefix at {snapshot}: read {info:?}"));
        }
        // The read supplies the creation height for an active bond. Its
        // transaction index comes from the admitted block's body.
        let observed = Bond {
            amount: info.amount,
            target_finalizer: info.target_finalizer,
            created_at: bond.created_at,
            bond_txid: info.bond_txid,
        };
        actual_bonds.push((key, observed, info.status));
    }
    let mut actual_stakes: Vec<_> = match tokio::time::timeout(
        NODE_ANSWER_WAIT,
        node.read_state(ReadRequest::CrosslinkBcTipRoster),
    ).await {
        Ok(Ok(ReadResponse::CrosslinkBcTipRoster { roster, .. })) => {
            roster.into_iter().map(|member| (member.pub_key, member.voting_power)).collect()
        }
        other => return Err(format!("positive voting power at {snapshot} is unavailable: {other:?}")),
    };
    if node.read_state_service.best_tip() != tip
        || node.read_state_service.finalized_tip() != Some((finalized_height, finalized_hash))
    {
        return Err(format!("the PoW chain moved while reading staking snapshot {snapshot}"));
    }
    let expected_stakes = replayed_voting_power(&replay);
    actual_stakes.sort_unstable_by_key(|entry| entry.0);
    if actual_stakes.is_empty()
        || !actual_stakes.iter().copied().eq(expected_stakes.into_iter().filter(|(_, power)| *power > 0))
    {
        return Err(format!("positive voting power differs from the replayed prefix at {snapshot}: read {actual_stakes:?}"));
    }
    actual_bonds.sort_unstable_by_key(|entry| entry.0);
    let mut observed = staking_observation(hash, &blocks, actual_bonds, actual_stakes);
    observed["finalized_db_tip"] = serde_json::json!([finalized_height.0, finalized_hash.to_string()]);
    Ok(format!("best-tip staking reads {observed}"))
}

async fn read_staking_prefix(
    internal_handle: &NodeHandle,
    height: zebra_chain::block::Height,
    snapshot: ZebBlockHash,
) -> Result<Vec<Arc<Block>>, String> {
    use zebra_state::{ReadRequest, ReadResponse};

    let mut blocks: Vec<Arc<Block>> = Vec::with_capacity(height.0 as usize + 1);
    for height in 0..=height.0 {
        let request = ReadRequest::Block(zebra_chain::block::Height(height).into());
        match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.read_state(request)).await {
            Ok(Ok(ReadResponse::Block(Some(block))))
                if block.coinbase_height() == Some(zebra_chain::block::Height(height))
                    && blocks.last().map_or(
                        block.hash() == internal_handle.network.genesis_hash(),
                        |parent| block.header.previous_block_hash == parent.hash(),
                    ) =>
            {
                blocks.push(block);
            }
            other => return Err(format!("staking prefix lacks a matching block at {height}: {other:?}")),
        }
    }
    if blocks.last().map(|block| block.hash()) != Some(snapshot) {
        return Err(format!("the read prefix does not end at staking snapshot {snapshot}"));
    }
    Ok(blocks)
}

fn replayed_voting_power(replay: &zebra_state::StakingReplay) -> std::collections::BTreeMap<PubKeyID, u64> {
    let mut stakes = std::collections::BTreeMap::<PubKeyID, u64>::new();
    for (bond, status) in replay.bonds.values() {
        if *status == zebra_state::BondStatusInChain::Active {
            *stakes.entry(bond.target_finalizer).or_default() += u64::from(bond.amount);
        }
    }
    for (&identity, &bank) in replay.finalizer_rewards.iter().filter(|(_, bank)| **bank != 0) {
        *stakes.entry(identity).or_default() += bank;
    }
    stakes
}

fn staking_observation(
    hash: ZebBlockHash,
    blocks: &[Arc<Block>],
    bonds: FinalizedBonds,
    stakes: Vec<(PubKeyID, u64)>,
) -> serde_json::Value {
    let bonds: Vec<_> = bonds.into_iter().map(|(key, bond, status)| serde_json::json!({
        "key": key.to_string(),
        "location": [bond.created_at.height.0 as usize, bond.created_at.index.as_usize()],
        "txid": bond.bond_txid.to_string(),
        "target": bond.target_finalizer.to_string(),
        "amount": u64::from(bond.amount),
        "status": status.code(),
    })).collect();
    let stakes: Vec<_> = stakes.into_iter().map(|(key, power)| (key.to_string(), power)).collect();
    let prefix: Vec<_> = blocks.iter().map(|block| block.hash().to_string()).collect();
    serde_json::json!({ "snapshot": hash.to_string(), "prefix": prefix, "bonds": bonds, "stakes": stakes })
}

fn replay_staking(internal_handle: &NodeHandle, blocks: &[Arc<Block>]) -> Result<zebra_state::StakingReplay, String> {
    let slashfork_schedule = zebra_chain::parameters::SlashForkSchedule::from_canonical(internal_handle.slashforks.clone());
    let mut replay = zebra_state::StakingReplay::new(
        internal_handle.network.genesis_hash().0,
        &slashfork_schedule,
        internal_handle.params.staking.slash_analysis_window(),
    );
    for (height, block) in blocks.iter().enumerate() {
        // Variable reward is disabled in Chain::push: every block pays issuance.
        let block_at = |at: zebra_chain::block::Height| blocks[at.0 as usize].clone();
        let height = zebra_chain::block::Height(height as u32);
        replay.apply_block(&internal_handle.network, height, block, true, block_at)
            .map_err(|err| format!("staking replay: the chain does not replay at height {}: {err:?}", height.0))?;
    }
    Ok(replay)
}

/// Replays the best chain's staking from genesis and compares the result with the node's bonds
/// and finalizer banks. `holds` is false on any difference; a read the node did not answer is a
/// failure too, since the comparison could not be made.
async fn staking_replay_matches(internal_handle: &NodeHandle) -> (bool, String) {
    use zebra_state::BondStatusInChain;

    let tip = match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await {
        Ok(Ok(StateResponse::Tip(Some((height, _))))) => height.0,
        other => return (false, format!("staking replay: no verdict, the tip request answered {other:?}")),
    };
    let mut blocks: Vec<Arc<Block>> = Vec::with_capacity(tip as usize + 1);
    for height in 0..=tip {
        let request = zebra_state::ReadRequest::Block(zebra_chain::block::Height(height).into());
        match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.read_state(request)).await {
            Ok(Ok(zebra_state::ReadResponse::Block(Some(block)))) => blocks.push(block),
            other => return (false, format!("staking replay: no verdict, block {height} answered {other:?}")),
        }
    }

    let replay = match replay_staking(internal_handle, &blocks) {
        Ok(replay) => replay,
        Err(err) => return (false, err),
    };

    let mut differences = Vec::new();
    for (key, (bond, status)) in &replay.bonds {
        let replayed_status = zebra_state::BondStatus::from(*status).code();
        let answer = tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::BondInfo(*key))).await;
        match answer {
            Ok(Ok(StateResponse::BondInfo(Some(info)))) => {
                if info.amount != bond.amount
                    || info.status.code() != replayed_status
                    || info.target_finalizer != bond.target_finalizer
                    || info.bond_txid != bond.bond_txid
                {
                    differences.push(format!(
                        "bond {}: replay has amount {} status {replayed_status} bond txid {}, node has amount {} status {} bond txid {}",
                        key,
                        u64::from(bond.amount),
                        bond.bond_txid,
                        u64::from(info.amount),
                        info.status.code(),
                        info.bond_txid
                    ));
                }
            }
            Ok(Ok(StateResponse::BondInfo(None))) => differences.push(format!("bond {}: in the replay, not in the node", key)),
            other => return (false, format!("staking replay: no verdict, bond {} answered {other:?}", key)),
        }
    }

    let node_banks = match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::FinalizerRewardBalances)).await {
        Ok(Ok(StateResponse::FinalizerRewardBalances(banks))) => banks,
        other => return (false, format!("staking replay: no verdict, the banks request answered {other:?}")),
    };
    let replayed_banks: std::collections::BTreeMap<PubKeyID, u64> =
        replay.finalizer_rewards.iter().filter(|(_, bank)| **bank != 0).map(|(finalizer, bank)| (*finalizer, *bank)).collect();
    let node_banks: std::collections::BTreeMap<PubKeyID, u64> = node_banks.into_iter().filter(|(_, bank)| *bank != 0).collect();
    for finalizer in replayed_banks.keys().chain(node_banks.keys()).collect::<std::collections::BTreeSet<_>>() {
        let (replayed, node) = (replayed_banks.get(finalizer), node_banks.get(finalizer));
        if replayed != node {
            differences.push(format!("bank of {}: replay has {replayed:?}, node has {node:?}", finalizer));
        }
    }

    // The hot keys in force, which the stake repair tool fills snapshot rows from.
    for (identity, replayed) in &replay.hot_keys {
        let node = internal_handle.call.read_state_service.published_hot_key(identity);
        if node.as_ref() != Some(replayed) {
            differences.push(format!(
                "hot key of {identity}: replay has version {}, node has {:?}",
                replayed.key_version,
                node.map(|key| key.key_version)
            ));
        }
    }

    for (finalizer, replayed) in &replay.last_conversions {
        let node = internal_handle.call.read_state_service.last_reward_conversion(finalizer);
        if node != *replayed {
            differences.push(format!("last conversion of {finalizer}: replay has {replayed}, node has {node}"));
        }
    }

    // Each staking pool holds exactly what its bonds or banks account for: value in a pool that
    // no bond or bank backs was minted from nothing.
    let (mut bonded, mut unbonded) = (0u64, 0u64);
    for (bond, status) in replay.bonds.values() {
        match status {
            BondStatusInChain::Active => bonded += u64::from(bond.amount),
            BondStatusInChain::Unbonding { .. } => unbonded += u64::from(bond.amount),
        }
    }
    let banked: u64 = replayed_banks.values().sum();
    let pools = match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.read_state(zebra_state::ReadRequest::TipPoolValues)).await {
        Ok(Ok(zebra_state::ReadResponse::TipPoolValues { tip_hash, value_balance, .. })) => {
            (Some(tip_hash) == blocks.last().map(|block| block.hash())).then_some(value_balance)
        }
        other => return (false, format!("staking replay: no verdict, the tip pools request answered {other:?}")),
    };
    let pools_checked = match pools {
        Some(pools) => {
            for (pool, in_pool, backed) in [
                ("staking_delegated", u64::from(pools.staking_delegated_amount()), bonded),
                ("staking_undelegated", u64::from(pools.staking_undelegated_amount()), unbonded),
                ("finalizer_rewards", u64::from(pools.finalizer_rewards_amount()), banked),
            ] {
                if in_pool != backed {
                    differences.push(format!("pool {pool}: the node's pool holds {in_pool}, the replayed bonds and banks account for {backed}"));
                }
            }
            "pools checked"
        }
        None => "pools unchecked, the tip moved",
    };

    let checked = format!(
        "{} bonds, {} banks and {} hot keys over {} blocks, {pools_checked}",
        replay.bonds.len(),
        replayed_banks.len(),
        replay.hot_keys.len(),
        blocks.len()
    );
    if differences.is_empty() {
        (true, format!("staking replay matches the node: {checked}"))
    } else {
        (false, format!("staking replay differs from the node ({checked}): {}", differences.join("; ")))
    }
}

/// Hashes of blocks the node built during the test, by the slot LOAD_POW from the template put them in.
static TEST_BLOCK_SLOTS: Mutex<Vec<(u64, ZebBlockHash)>> = Mutex::new(Vec::new());

/// The block an instruction names: its hash, else the one remembered in its slot, else none.
fn named_block(hash: Option<ZebBlockHash>, slot: u64) -> Result<Option<ZebBlockHash>, String> {
    if hash.is_some() || slot == 0 {
        return Ok(hash);
    }
    match TEST_BLOCK_SLOTS.lock().unwrap().iter().find(|(taken, _)| *taken == slot) {
        Some((_, hash)) => Ok(Some(*hash)),
        None => Err(format!("slot {slot} holds no block; LOAD_POW from the template fills slots")),
    }
}

struct HarnessBftPeer {
    index: u64,
    link: tenderlink::SyntheticBftPeer,
}

static TEST_BFT_PEERS: Mutex<Vec<HarnessBftPeer>> = Mutex::new(Vec::new());

/// The votes and proposal chunks the node has sent any synthetic finalizer during the test, each
/// once. The node resends what a peer's status asks for on every tick, so most arrive many times.
static TEST_BFT_SENT: Mutex<Vec<tenderlink::engine::runtime::SentConsensus>> = Mutex::new(Vec::new());
/// Those of `TEST_BFT_SENT` the node sent with a co-signature, with its version, each once.
static TEST_BFT_COSIGNED: Mutex<Vec<(tenderlink::engine::runtime::SentConsensus, u64)>> = Mutex::new(Vec::new());
/// The value id of every proposal BFT_RECV_PROPOSAL delivered, by height and round, as sent.
static TEST_BFT_DELIVERED: Mutex<Vec<((BftHeight64, u32), [u8; 32])>> = Mutex::new(Vec::new());
/// Every prevote for a value BFT_RECV_VOTE delivered under the right namespace: height, round,
/// value id and synthetic finalizer.
static TEST_BFT_SYNTHETIC_PREVOTES: Mutex<Vec<(BftHeight64, u64, [u8; 32], u64)>> = Mutex::new(Vec::new());

/// A frame carrying synthetic finalizer `key`'s proposal of `value` at `height` and `round` with
/// valid round `valid_round`, and the quorum of prevotes for it there that a real proposer
/// carries with it: tenderlink takes such a proposal as justified only on that certificate in the same
/// frame. The prevotes are the synthetic finalizers' that BFT_RECV_VOTE delivered at the valid
/// round, and the node's own if it sent one there, signed again as it signed it. None when no
/// prevote at the valid round is known, so the proposal goes as `proposal_packet` sends it.
fn proposal_packet_with_polka(
    internal_handle: &NodeHandle,
    view: &BftView,
    key: &tenderlink::engine::HotKeys,
    height: BftHeight64,
    round: u64,
    valid_round: u64,
    value: &[u8],
    signer: u32,
) -> Option<Result<Vec<u8>, String>> {
    use tenderlink::engine::{runtime::SentConsensus, CertKind, Frame, Group, Header, Message, Proposal, ProposalContent, Vote, VoteContent, VoteKind, Votes};
    let config = &view.engine.config;
    let id = config.body_id(value);
    let prevote = |signer: u32| VoteContent { height, round: valid_round, kind: VoteKind::Prevote, id: Some(id), signer };
    let mut signed: Vec<(tenderlink::engine::HotKeys, VoteContent)> = Vec::new();
    for &(_, _, _, k) in TEST_BFT_SYNTHETIC_PREVOTES.lock().unwrap().iter().filter(|&&(h, r, v, _)| (h, r, v) == (height, valid_round, id)) {
        let k_key = synthetic_finalizer_key(k);
        if let Some(i) = roster_index(&view.roster, &k_key.identity()) {
            // usize to u32: a roster index.
            signed.push((k_key, prevote(i as u32)));
        }
    }
    if let Some(node_i) = node_roster_index(internal_handle, view) {
        // usize to u32: a roster index.
        let content = prevote(node_i as u32);
        if TEST_BFT_SENT.lock().unwrap().iter().any(|sent| *sent == SentConsensus::Vote(content)) {
            signed.push((test_node_finalizer_keys(&test_node_finalizer_secret()).hot_keys, content));
        }
    }
    signed.sort_by_key(|(_, content)| content.signer);
    signed.dedup_by_key(|(_, content)| content.signer);
    if signed.is_empty() {
        return None;
    }
    let packet = (|| {
        let votes: Vec<Vote> = signed
            .iter()
            .map(|(k_key, content)| Vote::try_sign(config, k_key, *content).map_err(|err| format!("a prevote of the polka cannot be signed: {err:?}")))
            .collect::<Result<_, _>>()?;
        let header = Header::try_sign(config, key, ProposalContent { height, round, valid_round: Some(valid_round), id, signer })
            .map_err(|err| format!("the proposal cannot be signed: {err:?}"))?;
        let groups = [Group { kind: CertKind::Polka { round: valid_round, id }, votes: Votes::Dense(&votes) }];
        let frame = Frame { message: Message::Ordinary, outer: None, proposal: Some(Proposal { header: &header, body: value }), groups: &groups };
        tenderlink::engine::wire::encode_frame(frame, None, view.engine.limits).map_err(|err| format!("the proposal cannot be encoded: {err:?}"))
    })();
    Some(packet)
}

/// Synthetic finalizer `k`'s hot keys, which sign its votes, proposals and hellos.
fn synthetic_finalizer_key(k: u64) -> tenderlink::engine::HotKeys {
    derive_synthetic_finalizers();
    test_finalizer_keys(synthetic_finalizer_seed(k).as_bytes()).hot_keys
}

/// The roster position of `identity`.
fn roster_index(roster: &[tenderlink::SortedRosterMember], identity: &[u8; 32]) -> Option<usize> {
    roster.iter().position(|member| member.pub_key.0 == *identity)
}

fn node_roster_index(internal_handle: &NodeHandle, view: &BftView) -> Option<usize> {
    roster_index(&view.roster, &test_node_finalizer_keys(&test_node_finalizer_secret()).identity().0)
}

/// The node's finalizer secret, which the test harness writes as its seed.
fn test_node_finalizer_secret() -> [u8; 32] {
    test_finalizer_secret(TEST_NODE_FINALIZER_SEED.as_bytes())
}

fn view_proposer(view: &BftView, height: BftHeight64, round: u32) -> Option<usize> {
    Some(view.engine.config.proposer(height, u64::from(round)))
}

/// The last engine view the harness saw at each height. A round's proposer, and a finalizer's
/// roster index, are what its height's roster says, and the engine holds only the current height's.
static TEST_BFT_HEIGHT_VIEWS: Mutex<Vec<BftView>> = Mutex::new(Vec::new());

/// The engine view for `height`: `view` when it is at that height, otherwise the last one the
/// harness saw there.
fn view_at_height(view: &BftView, height: BftHeight64) -> Option<BftView> {
    if view.height == height {
        return Some(view.clone());
    }
    TEST_BFT_HEIGHT_VIEWS.lock().unwrap().iter().find(|seen| seen.height == height).cloned()
}

/// Whether the node was the proposer of `height` and `round`.
fn node_proposes(internal_handle: &NodeHandle, view: &BftView, height: BftHeight64, round: u32) -> bool {
    view_at_height(view, height).is_some_and(|at| {
        node_roster_index(internal_handle, &at).is_some_and(|node_i| view_proposer(&at, height, round) == Some(node_i))
    })
}

/// The id of the proposal the node sent at `height` and `round`, when it was that round's proposer.
/// Only then: the node also relays other proposers' chunks, but no one else can sign a chunk for a
/// round it proposes.
fn node_proposal_id(internal_handle: &NodeHandle, view: &BftView, height: BftHeight64, round: u32) -> Option<[u8; 32]> {
    if !node_proposes(internal_handle, view, height, round) {
        return None;
    }
    TEST_BFT_SENT.lock().unwrap().iter().find_map(|sent| match *sent {
        tenderlink::engine::runtime::SentConsensus::Proposal(proposal) if (proposal.height, proposal.round) == (height, u64::from(round)) => Some(proposal.id),
        _ => None,
    })
}

fn bft_engine_running() -> bool {
    zebra_state::new_network::bft::bft_chain().read().unwrap().is_activated
}

/// BFT starts on the sync loop's tick after the finality height's block commits, so it can trail the
/// instruction that loaded that block. With a bootstrap configured and PoW at its finality
/// height, waits for it to start; the bound is for a node that never starts it, which the
/// instruction then reports. Below the finality height BFT is not due, so nothing waits: a wait
/// there would only let the clock driver move the clock for the instruction. Nor does anything
/// wait while an import's signing floor holds tenderlink back: it starts only once the file's TFCs above
/// the decided chain have loaded, which no wait brings.
async fn bft_await_start(internal_handle: &NodeHandle) {
    let Some(finality_height) = internal_handle.params.bootstrap.finality_height() else {
        return;
    };
    if bft_engine_running() {
        return;
    }
    let next_height = zebra_state::new_network::bft::bft_chain().read().unwrap().blocks.len() as u64;
    if zebra_state::new_network::bft::IMPORT_SIGNING_FLOOR.lock().unwrap().is_some_and(|floor| next_height <= u64::from(floor.0)) {
        return;
    }
    let tip = tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await;
    if !matches!(tip, Ok(Ok(StateResponse::Tip(Some((height, _))))) if height.0 >= finality_height) {
        return;
    }
    let _ = tokio::time::timeout(NODE_ANSWER_WAIT, async {
        while !bft_engine_running() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
}

fn bft_engine_view() -> Result<BftView, String> {
    if !bft_engine_running() {
        return Err("BFT is not running (it starts at a FromChain bootstrap's finality height)".to_string());
    }
    let view = engine_view().ok_or_else(|| "the BFT engine has not ticked yet; ADVANCE_TIME makes it".to_string())?;
    let mut seen = TEST_BFT_HEIGHT_VIEWS.lock().unwrap();
    match seen.iter_mut().find(|seen| seen.height == view.height) {
        Some(at) => *at = view.clone(),
        None => seen.push(view.clone()),
    }
    Ok(view)
}

/// Where synthetic finalizer `k` is in `peers`, connecting it to the engine, with its identity
/// hello, if it is not there yet.
fn bft_peer_index(peers: &mut Vec<HarnessBftPeer>, k: u16) -> usize {
    if let Some(peer_i) = peers.iter().position(|p| p.index == u64::from(k)) {
        return peer_i;
    }
    let link = tenderlink::attach_synthetic_bft_peer(k);
    let peer = HarnessBftPeer { index: k.into(), link };
    bft_hello(&peer);
    peers.push(peer);
    peers.len() - 1
}

/// Synthetic finalizer `peer`'s identity hello. Tenderlink forgets which peer is which member when it
/// moves to a new height, and a real peer's next hello, which it sends every second, tells it
/// again; so the harness sends one ahead of everything a synthetic finalizer sends.
fn bft_hello(peer: &HarnessBftPeer) {
    let _ = peer.link.inbound.send(tenderlink::engine::runtime::hello_packet(&synthetic_finalizer_key(peer.index), &peer.link.handshake_hash));
}

/// A status's sequence number, which a peer's must rise by.
static TEST_BFT_STATUS_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Connects every synthetic finalizer on the roster, so whatever the node sends a finalizer
/// reaches the record whether or not the test has used that one yet, and has each ask the node for
/// the proposal of the round it is in. The engine takes the connections and statuses in before
/// the clock moves: a tick that ran first would answer peers it does not have yet.
fn bft_connect_and_ask() {
    if native_live_fixture::enabled() { return; }
    let Ok(view) = bft_engine_view() else { return };
    let sequence = TEST_BFT_STATUS_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let Ok(status) = tenderlink::engine::runtime::status_packet_wanting_the_proposal(&view.engine, view.engine.height, view.engine.round, sequence) else { return };
    let mut peers = TEST_BFT_PEERS.lock().unwrap();
    for k in 0..SYNTHETIC_FINALIZERS_MAX_N {
        if roster_index(&view.roster, &synthetic_finalizer_identity(k.into())).is_some() {
            bft_peer_index(&mut peers, k);
        }
    }
    for peer in peers.iter() {
        bft_hello(peer);
        let _ = peer.link.inbound.send(status.clone());
    }
}

/// Synthetic finalizers are looked for on the roster up to this index.
pub const SYNTHETIC_FINALIZERS_MAX_N: u16 = 64;

/// Hands `packets` to the engine as synthetic finalizer `k` sent them, connecting it first, then
/// waits for the engine to take them in. Answers whether the peer is still connected, and why not.
async fn bft_deliver(node: &NodeHandle, k: u64, packets: Vec<Vec<u8>>) -> (bool, String) {
    if native_live_fixture::enabled() {
        return match native_live_fixture::deliver(node, k, packets).await {
            Ok(message) => (true, message),
            Err(error) => (false, error),
        };
    }
    if !bft_engine_running() {
        return (false, "BFT is not running (it starts at a FromChain bootstrap's finality height)".to_string());
    }
    let Ok(link_index) = u16::try_from(k) else {
        return (false, format!("synthetic finalizer index {k} does not fit in 16 bits"));
    };
    let packets_n = packets.len();
    {
        let mut peers = TEST_BFT_PEERS.lock().unwrap();
        let peer_i = bft_peer_index(&mut peers, link_index);
        let peer = &peers[peer_i];
        if !peer.link.alive.load(std::sync::atomic::Ordering::Relaxed) {
            return (false, format!("the node had already disconnected synthetic finalizer {k}"));
        }
        bft_hello(peer);
    }
    // The hello is taken in before the packets, not beside them. Tenderlink reads a peer's control
    // messages (hellos, statuses, small frames) and its bulk ones (frames over 160 bytes, so every
    // vote and proposal) in turn, so a packet sent with its hello can be read first, and a peer
    // with no seat yet at the engine's height has its packet dropped. A parked decision stops the
    // engine reading either; the packets then wait with the hello, and the settle below says so.
    let _ = bft_settle().await;
    {
        let peers = TEST_BFT_PEERS.lock().unwrap();
        if let Some(peer) = peers.iter().find(|p| p.index == k) {
            for packet in packets {
                let _ = peer.link.inbound.send(packet);
            }
        }
    }
    if let Err(err) = bft_settle().await {
        return (false, err);
    }
    let alive = TEST_BFT_PEERS.lock().unwrap().iter().find(|p| p.index == k).is_some_and(|p| p.link.alive.load(std::sync::atomic::Ordering::Relaxed));
    if alive {
        (true, format!("{packets_n} packet(s) from synthetic finalizer {k} taken in"))
    } else {
        (false, format!("the node disconnected synthetic finalizer {k}"))
    }
}

/// Returns once the engine and the node have done all they will with what reached the engine, then
/// records what the node sent. Settled is: the engine has run the loop passes that take in, read and
/// act on what reached it before the call; the node has answered every request the engine made of it
/// (a proposal, a validation, a decision to store and publish), so nothing waits on the sync thread;
/// and one more pass then changes nothing the harness can see (the engine's height, round and step,
/// the decided chain, what the node sent). Whatever the outcome (a decision stored, refused or never
/// taken up), that comes in a few passes, so a test never waits out the bound to learn it.
///
/// The engine takes a published decided tip only on a tick, which only ADVANCE_TIME brings while it
/// runs: so the node has published the tip before the clock moves, and the tick takes it.
///
/// A decision the node has parked (its status names the height) ends the wait at once: the engine
/// waits on the node's answer to it, which the node gives only once the decision's snapshot is
/// back, so no pass will come until a later instruction brings it. The bound is for an engine or a
/// sync thread that has stopped.
async fn bft_settle() -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let passes = || tenderlink::LOOP_PASSES.load(Ordering::Acquire);
    let parked = || zebra_state::new_network::bft::bft_recency_status().parked_decision_height;
    let seen = || {
        record_bft_sent();
        let view = engine_view().map(|view| (view.height, view.round, view.step));
        let decided = zebra_state::new_network::bft::bft_chain().read().unwrap().blocks.len();
        (view, decided, TEST_BFT_SENT.lock().unwrap().len())
    };
    let parked_error = |height| {
        format!("the BFT engine waits on the node, which holds back its decision at height {height} until that decision's snapshot is back")
    };
    // Wakes the engine and waits for it to finish a pass begun after `from` passes had run, or for
    // the node to park a decision, while which the engine runs no pass.
    let pass_after = |from: u64| async move {
        while tenderlink::LOOP_PASSES.load(Ordering::Acquire) <= from {
            if let Some(height) = zebra_state::new_network::bft::bft_recency_status().parked_decision_height {
                return Err(height);
            }
            tenderlink::wake_engine();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Ok(())
    };
    let start = passes();
    // The single-signer feedback fixture settles the entire activation backlog
    // in one logical tick. Only its wall-clock harness watchdog is longer.
    let settle_wait = if crate::crosslink::TEST_NAME.lock().unwrap().starts_with("crosslink_branch_feedback_") {
        Duration::from_secs(600)
    } else {
        NODE_ANSWER_WAIT
    };
    let waited = tokio::time::timeout(settle_wait, async {
        pass_after(start + 2).await.map_err(parked_error)?;
        loop {
            if let Some(height) = parked() {
                return Err(parked_error(height));
            }
            if zebra_state::new_network::bft::bft_requests_in_flight() > 0 {
                zebra_state::new_network::wake_sync_loop_now();
                tenderlink::wake_engine();
                tokio::time::sleep(Duration::from_millis(1)).await;
                continue;
            }
            let before = seen();
            pass_after(passes()).await.map_err(parked_error)?;
            if zebra_state::new_network::bft::bft_requests_in_flight() == 0 && seen() == before {
                return Ok(());
            }
        }
    })
    .await;
    let settled = match waited {
        Ok(settled) => settled,
        Err(_) => Err(format!("the BFT engine and the node did not settle within {settle_wait:?}")),
    };
    let _ = bft_engine_view();
    record_bft_sent();
    settled
}

/// A CLOCK_STEP_DURING's step, for the next instruction: milliseconds, and the sync loop ticks into
/// that instruction it comes after.
static TEST_CLOCK_STEP_DURING_NEXT: Mutex<Option<(u64, u64)>> = Mutex::new(None);

/// How many more tips a MEMPOOL_LAG keeps from the mempool.
static TEST_MEMPOOL_LAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Moves the clock `millis` once the sync loop has finished `ticks` ticks after `ticks_at_start`:
/// a CLOCK_STEP_DURING, run beside the instruction it applies to. While that instruction is at
/// work its ticks are not woken, like the clock driver's; once it is `done`, nothing waits on
/// where they fall, so they are. Bounded for a loop that has stopped.
async fn clock_step_during(millis: u64, ticks: u64, ticks_at_start: u64, done: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
    let _ = tokio::time::timeout(NODE_ANSWER_WAIT, async {
        while zebra_state::new_network::SYNC_TICKS_DONE.load(Ordering::Acquire) < ticks_at_start + ticks {
            if done.load(Ordering::Acquire) {
                zebra_state::new_network::wake_sync_loop_now();
            }
            tokio::time::sleep(Duration::from_micros(200)).await;
        }
    })
    .await;
    if !bft_engine_running() && zebra_debug_time::instant_is_supplied() {
        zebra_debug_time::advance_instant(Duration::from_millis(millis));
        zebra_state::new_network::wake_sync_loop_now();
    }
}

/// When the instruction in hand began, while one runs: the clock driver's cue.
static TEST_INSTR_RUNNING_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// An instruction stuck this long, in real time, is waiting on one of the node's timers.
const AUTO_ADVANCE_GRACE: Duration = Duration::from_millis(50);
/// How far the clock driver moves the supplied clock each time, and how often.
const AUTO_ADVANCE_STEP: Duration = Duration::from_millis(250);
const AUTO_ADVANCE_EVERY: Duration = Duration::from_millis(2);
/// The sync loop ticks an instruction must also have outlasted before the clock moves. A tick that
/// verifies and commits a block runs as long as that takes, so an instruction slowed by a loaded
/// machine is not taken for one waiting on a timer, as the real-time grace alone took it.
const AUTO_ADVANCE_IDLE_TICKS: u64 = 3;

/// Set while the instruction in hand is one the clock must not move during: one that waits on the
/// harness's own work, not the node's timers, however long that takes.
static TEST_INSTR_KEEPS_CLOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Moves the test's supplied clock (`zebra_debug_time::advance_instant`) while an instruction is
/// stuck, as tokio's paused clock auto-advances: the node's timers (a retry backoff, the mempool's
/// verification timeout) run out in milliseconds rather than seconds, and only when nothing else is
/// left to happen. Never while the BFT engine runs: its rounds run on the same clock, which there
/// only ADVANCE_TIME moves, so they stay where the file put them.
///
/// So that the same input moves the clock the same number of times in every run: an instruction is
/// stuck once it has outlasted both a real-time grace and a few sync loop ticks (one slowed by a
/// loaded machine is not), and each step waits for a tick that saw the one before, so the node
/// takes each step in, rather than however many the machine's speed let by.
async fn drive_clock() {
    use std::sync::atomic::Ordering;
    // The instruction in hand, and how many sync loop ticks were done when this first saw it.
    let mut seen: Option<(std::time::Instant, u64)> = None;
    loop {
        tokio::time::sleep(AUTO_ADVANCE_EVERY).await;
        let since = *TEST_INSTR_RUNNING_SINCE.lock().unwrap();
        let ticks = zebra_state::new_network::SYNC_TICKS_DONE.load(Ordering::Acquire);
        let Some(since) = since else {
            seen = None;
            continue;
        };
        let ticks_at_start = match seen {
            Some((seen_since, at_start)) if seen_since == since => at_start,
            _ => {
                seen = Some((since, ticks));
                ticks
            }
        };
        // The ticks are not woken: woken ticks come so fast that a few go by before a block's
        // commit begins, and an instruction waiting on that commit was taken for a stuck one.
        let stuck = since.elapsed() >= AUTO_ADVANCE_GRACE
            && ticks >= ticks_at_start + AUTO_ADVANCE_IDLE_TICKS
            && !TEST_INSTR_KEEPS_CLOCK.load(Ordering::Acquire);
        if stuck && !bft_engine_running() && zebra_debug_time::instant_is_supplied() {
            zebra_debug_time::advance_instant(AUTO_ADVANCE_STEP);
            // In step with the node: the next step waits for a sync loop tick that saw this one.
            sync_settle().await;
        }
    }
}

/// Lets the mempool see the chain each instruction leaves, at the same point every run. The mempool
/// reads the tip only when it is called, and a tip more than one block on from the last it read is a
/// reset (`ChainTipChange::last_tip_change`): it clears its rejections and verifies all it holds
/// again, where one block at a time expires and mines transactions. Left to its own callers, which
/// run on timers, how many blocks it sees at once, and so which path it takes, depends on timing.
/// So a tip the instruction moved is shown to it as the instruction ends. This does not settle the
/// sync loop first: a commit that trails the instruction's verdict is shown with the next one, and
/// settling here cost two-thirds more time per input with no difference measured.
async fn mempool_follow_tip(internal_handle: &NodeHandle, last: &mut Option<zebra_chain::block::Hash>) {
    use std::sync::atomic::Ordering;
    if TEST_MEMPOOL_LAG.load(Ordering::Acquire) > 0 {
        TEST_MEMPOOL_LAG.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let tip = match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await {
        Ok(Ok(StateResponse::Tip(Some((_, hash))))) => hash,
        _ => return,
    };
    if *last != Some(tip) {
        *last = Some(tip);
        let _ = tokio::time::timeout(
            NODE_ANSWER_WAIT,
            internal_handle.call.mempool(zebra_node_services::mempool::Request::TransactionIds),
        )
        .await;
    }
}

/// Returns once a sync loop tick that began after the call has finished, waking the loop so it does
/// not wait out its idle time. Bounded for a loop that has stopped, which the check after reports.
async fn sync_settle() {
    use std::sync::atomic::Ordering;
    let start = zebra_state::new_network::SYNC_TICKS_DONE.load(Ordering::Acquire);
    let _ = tokio::time::timeout(NODE_ANSWER_WAIT, async {
        while zebra_state::new_network::SYNC_TICKS_DONE.load(Ordering::Acquire) < start + 2 {
            zebra_state::new_network::wake_sync_loop_now();
            tokio::time::sleep(Duration::from_micros(200)).await;
        }
    })
    .await;
}

/// Records what the node has sent the synthetic finalizers since the last call.
fn record_bft_sent() {
    use tenderlink::engine::{runtime::SentConsensus, VoteKind};
    // A frame is read under its height's limits, which the engine publishes with its first pass.
    let Some(limits) = tenderlink::engine::runtime::engine_view().map(|view| view.limits) else { return };
    let snapshot_evidence = std::env::var_os("CROSSLINK_TEST_SNAPSHOT_EVIDENCE").is_some();
    let mut votes = Vec::new();
    {
        let mut sent = TEST_BFT_SENT.lock().unwrap();
        let mut cosigned = TEST_BFT_COSIGNED.lock().unwrap();
        for peer in TEST_BFT_PEERS.lock().unwrap().iter() {
            while let Ok(packet) = peer.link.outbound.try_recv() {
                if snapshot_evidence {
                    record_snapshot_proposal(&packet, limits);
                }
                for (item, cosig) in tenderlink::engine::runtime::sent_consensus(&packet, limits) {
                    if let Some(version) = cosig.filter(|&version| !cosigned.contains(&(item, version))) {
                        cosigned.push((item, version));
                    }
                    if !sent.contains(&item) {
                        if let SentConsensus::Vote(vote) = item {
                            if vote.kind != VoteKind::Enter {
                                // u64 to u32: a chain round has 31 bits. u32 to u16: a roster index.
                                let node_vote = NodeVote { is_precommit: vote.kind == VoteKind::Precommit, height: vote.height, round: vote.round as u32, value_id: vote.id.unwrap_or([0; 32]) };
                                votes.push((node_vote, vote.signer as u16));
                            }
                        }
                        sent.push(item);
                    }
                }
            }
        }
    }
    for (vote, roster_i) in votes {
        note_node_vote(vote, roster_i);
    }
}

/// Decode the actual inline proposal body delivered to a synthetic peer.
/// The snapshot checker recovers its parent from the separate PoW admission log.
fn record_snapshot_proposal(packet: &[u8], limits: tenderlink::engine::wire::Limits) {
    fn observation(frame: tenderlink::engine::Frame<'_>) -> Option<String> {
        let proposal = frame.proposal?;
        let mut bytes = proposal.body;
        let tfc = TFC::read_proposal(&mut bytes).ok()?;
        let at = proposal.header.content;
        if !bytes.is_empty() || u64::from(tfc.height.0) != at.height.0 {
            return None;
        }
        let first = zcash_primitives::block::BlockHash::from_header_data(tfc.headers.first()?);
        Some(format!(
            "BFT_SNAPSHOT_HARNESS_PROPOSAL {}.{} {} {first}",
            at.height, at.round, tfc.blake3_hash()
        ))
    }

    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let Ok(decoded) = tenderlink::engine::wire::decode_frame(packet, limits) else { return };
    if let Some(row) = decoded.with_frame(observation) {
        let mut seen = SEEN.lock().unwrap();
        if !seen.contains(&row) {
            println!("{row}");
            seen.push(row);
        }
    }
}

fn ledger_evidence() -> bool {
    std::env::var_os("CROSSLINK_TEST_LEDGER_EVIDENCE").is_some()
}

fn ledger_identity(key: &[u8; 32]) -> String {
    if ledger_evidence() {
        format!("; identity {}", blake3::hash(key))
    } else {
        String::new()
    }
}

/// One of the node's own votes, as it sent it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct NodeVote {
    is_precommit: bool,
    height: BftHeight64,
    round: u32,
    /// Tenderlink's value id, nil as zeros. Hex in `carry.json`; a byte array still reads.
    #[serde(with = "zcash_primitives::bft::serde_as::bytes32_stored_hex")]
    value_id: [u8; 32],
}

/// Every vote the node has sent, in this life and in the lives before it: it votes once per
/// height, round and step, so a second vote there for another value is an equivocation, after a
/// restart as much as before one.
static TEST_NODE_VOTES: Mutex<Vec<NodeVote>> = Mutex::new(Vec::new());

/// Where the fuzzer's state features start among its coverage edges: far above the code edges,
/// which number in the tens of thousands.
pub const FUZZ_STATE_EDGE_BASE: u32 = 1 << 30;

/// The protocol states a run reached, as coverage edges for the guided fuzzer (IJON-style): a run
/// that reaches a new one, as a later height, a later round or a later round at a height, is new
/// to it though the code it ran is not. Each feature takes 4096 edges, one per value. Read at exit,
/// so a lock another thread holds is skipped rather than waited for.
pub fn fuzz_state_features() -> Vec<u32> {
    let feature = |f: u32, value: u32| FUZZ_STATE_EDGE_BASE + f * 4096 + value.min(4095);
    let mut edges = Vec::new();
    let decided = zebra_state::new_network::bft::bft_chain().try_read().ok().map(|chain| chain.blocks.len());
    let max_round = TEST_BFT_HEIGHT_VIEWS.try_lock().ok().map(|views| views.iter().map(|view| view.round).max().unwrap_or(0));
    if let Some(decided) = decided {
        // usize to u32: capped first.
        edges.push(feature(0, decided.min(15) as u32));
    }
    if let Some(round) = max_round {
        edges.push(feature(1, round.min(7)));
        if let Some(decided) = decided {
            edges.push(feature(2, decided.min(15) as u32 * 8 + round.min(7)));
        }
    }
    if let Ok(votes) = TEST_NODE_VOTES.try_lock() {
        // usize to u32: a vote count, far below u32::MAX.
        edges.push(feature(3, (votes.len() as u32 + 1).ilog2().min(7)));
    }
    edges
}

/// The node's finalizer secret, to tell its own votes from the ones it relays.
static TEST_NODE_BFT_SECRET: Mutex<Option<[u8; 32]>> = Mutex::new(None);

/// The vote in `votes` that `vote` conflicts with: one at its height, round and step, for another
/// value (nil being a value).
fn conflicting_vote(votes: &[NodeVote], vote: &NodeVote) -> Option<NodeVote> {
    votes
        .iter()
        .find(|seen| (seen.is_precommit, seen.height, seen.round) == (vote.is_precommit, vote.height, vote.round) && seen.value_id != vote.value_id)
        .copied()
}

/// Takes in a vote the node sent, by `roster_i`, failing the instruction in hand if it is the
/// node's own and conflicts with one the node sent before. The node relays the votes it receives,
/// so a vote is its own only if `roster_i` is the node's seat at the vote's height, by the engine
/// view the harness saw there; a vote at a height it saw no view of is left alone.
fn note_node_vote(vote: NodeVote, roster_i: u16) {
    let Some(secret) = *TEST_NODE_BFT_SECRET.lock().unwrap() else { return };
    let own = TEST_BFT_HEIGHT_VIEWS
        .lock()
        .unwrap()
        .iter()
        .find(|view| view.height == vote.height)
        .is_some_and(|view| roster_index(&view.roster, &test_node_finalizer_keys(&secret).identity().0) == Some(usize::from(roster_i)));
    if !own {
        return;
    }
    let mut votes = TEST_NODE_VOTES.lock().unwrap();
    if votes.contains(&vote) {
        return;
    }
    if let Some(earlier) = conflicting_vote(&votes, &vote) {
        let step = if vote.is_precommit { "precommit" } else { "prevote" };
        let message = format!(
            "BFT equivocation: the node sent a {step} at {}.{} for {}, having sent one there for {}",
            vote.height,
            vote.round,
            stored_hex32(&vote.value_id),
            stored_hex32(&earlier.value_id),
        );
        error!("{message}");
        let instr_i = *TEST_INSTR_C.lock().unwrap();
        TEST_FAILED_INSTR_IDXS.lock().unwrap().push((instr_i, message));
    }
    votes.push(vote);
}

fn take_stp_peer(index: u64) -> Result<HarnessStpPeer, String> {
    let mut peers = TEST_STP_PEERS.lock().unwrap();
    if let Some(i) = peers.iter().position(|p| p.index == index) {
        return Ok(peers.swap_remove(i));
    }
    let Ok(link_index) = u16::try_from(index) else {
        return Err(format!("synthetic peer index {index} does not fit in 16 bits"));
    };
    Ok(HarnessStpPeer { index, link: zebra_state::new_network::attach_synthetic_peer(link_index), killed: None })
}

fn put_stp_peer(peer: HarnessStpPeer) {
    TEST_STP_PEERS.lock().unwrap().push(peer);
}

/// One exact reply of the expected type, ignoring unrelated periodic output.
fn exact_stp_packet(expected: &[u8], packets: &[Vec<u8>]) -> bool {
    let Some(kind) = expected.first() else { return false };
    let mut matching = packets.iter().filter(|packet| packet.first() == Some(kind));
    matching.next().is_some_and(|packet| packet == expected) && matching.next().is_none()
}

/// Forgets whatever the peer received since its last instruction, keeping only a kill.
fn drain_stp_peer(stp: &mut HarnessStpPeer) {
    while stp.link.outbound.try_recv().is_ok() {}
    while let Ok(event) = stp.link.events.try_recv() {
        if let zebra_state::new_network::SyntheticPeerEvent::Killed(reason) = event {
            stp.killed = Some(reason);
        }
    }
}

async fn deliver_stp_packet(stp: &mut HarnessStpPeer, packet: Vec<u8>, not_asked: bool) -> (bool, String) {
    use zebra_state::new_network::SyntheticPeerEvent;
    let index = stp.index;
    drain_stp_peer(stp);
    if let Some(reason) = &stp.killed {
        return (false, format!("RECV_STP_PACKET: peer {index} was already killed: {reason}"));
    }
    stp.link.send(packet);

    let sent_at = std::time::Instant::now();
    let mut passes = 0;
    // A request can trail the packet by a download pass, which has a floor in real time.
    while passes < 1 + STP_PACKET_SETTLE_PASSES || (not_asked && sent_at.elapsed() < NOT_FETCHED_GRACE) {
        sync_settle().await;
        passes += 1;
    }
    loop {
        match stp.link.events.try_recv() {
            Ok(SyntheticPeerEvent::Killed(reason)) => {
                stp.killed = Some(reason.clone());
                return (false, format!("RECV_STP_PACKET: the node killed peer {index}: {reason}"));
            }
            Ok(_) => {}
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                while not_asked {
                    let Ok(sent) = stp.link.outbound.try_recv() else { break };
                    if let Some((height, hash, _)) = zebra_state::new_network::parse_block_request(&sent) {
                        return (false, format!("RECV_STP_PACKET: the node asked peer {index} for block {hash} @ {height}"));
                    }
                }
                return (true, format!("RECV_STP_PACKET: peer {index} still connected {STP_PACKET_SETTLE_PASSES} sync passes after the one that read it"));
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                return (false, "RECV_STP_PACKET: the sync loop is gone".to_string());
            }
        }
    }
}

/// Plays a peer that has `wire_block`: advertises it, then answers the node's requests for it.
/// `requested_hash` records a matching by-hash request that this peer answered with chunks.
/// A kill is a rejection: the node refused the peer, and the block with it. `Err` is a delivery
/// that never reached a verdict.
async fn serve_block(
    internal_handle: &NodeHandle,
    stp: &mut HarnessStpPeer,
    wire_block: &[u8],
    claim: Option<StpClaim>,
    requested_hash: &mut Option<ZebBlockHash>,
) -> Result<zebra_state::new_network::IngestOutcome, String> {
    use zebra_state::new_network::{
        block_chunk_packets, parse_block_request, status_packet, IngestOutcome, NearTipChains, ShadowBlock,
        SyntheticPeerEvent,
    };
    let index = stp.index;
    let killed = |reason: String| Ok(IngestOutcome::Failed { reason, misbehavior_score: 0 });
    let StpClaim { hash, parent, height } = match claim {
        Some(claim) => claim,
        None => {
            let Ok(block) = Block::zcash_deserialize_with_signatures(wire_block) else {
                return Err("the block does not parse, so no STATUS can advertise it; serve it under a claim (TF_POW_STP_CLAIMED)".to_string());
            };
            let Some(claim) = StpClaim::of(&block) else {
                return Err(format!("block {} has no coinbase height, so no STATUS can advertise it; serve it under a claim (TF_POW_STP_CLAIMED)", block.hash()));
            };
            claim
        }
    };

    drain_stp_peer(stp);
    if let Some(reason) = &stp.killed {
        return killed(format!("peer {index} was already killed: {reason}"));
    }

    let already_known = match tokio::time::timeout(
        NODE_ANSWER_WAIT,
        internal_handle.call.state(StateRequest::KnownBlock(hash)),
    )
    .await
    {
        Ok(Ok(StateResponse::KnownBlock(Some(known)))) => Some(known),
        _ => None,
    };

    let mut chains = NearTipChains::default();
    chains.push_chain_unchecked(vec![ShadowBlock { this_hash: hash, parent_hash: parent, this_height: height }]);
    stp.link.send(status_packet(&[], &chains, None));

    let deadline = tokio::time::Instant::now() + if already_known.is_some() { KNOWN_BLOCK_SETTLE } else { NODE_ANSWER_WAIT };
    let (mut requests, mut chunks) = (0usize, 0usize);
    // Kept across the loop: the node's other packets to this peer would reset a fresh sleep.
    let mut not_fetched_check = tokio::time::interval(Duration::from_millis(5));
    let status_sent = std::time::Instant::now();
    let status_ticks = zebra_state::new_network::SYNC_TICKS_DONE.load(std::sync::atomic::Ordering::Acquire);
    // Every offset the node asked from, so a request the peer cannot answer is still reported.
    let mut offsets: Vec<u32> = Vec::new();
    loop {
        tokio::select! {
            packet = stp.link.outbound.recv() => {
                let Some(packet) = packet else {
                    return Err("the sync loop is gone".to_string());
                };
                let Some((req_height, req_hash, offset)) = parse_block_request(&packet) else {
                    continue; // STATUS, address gossip, hole punching: a real peer would handle these, but they don't bear on this block
                };
                let asks_for_this = req_hash == hash || (req_hash == ZebBlockHash([0; 32]) && req_height == height);
                if asks_for_this {
                    requests += 1;
                    if offsets.len() < 8 {
                        offsets.push(offset);
                    }
                }
                // A peer holding fewer bytes than the offset asked from has nothing to send.
                if asks_for_this && (offset as usize) < wire_block.len() {
                    if req_hash == hash {
                        *requested_hash = Some(hash);
                    }
                    for chunk in block_chunk_packets(wire_block, height, hash, offset as usize) {
                        chunks += 1;
                        stp.link.send(chunk);
                    }
                }
            }
            event = stp.link.events.recv() => match event {
                Some(SyntheticPeerEvent::Killed(reason)) => {
                    stp.killed = Some(reason.clone());
                    return killed(format!("the node killed peer {index}: {reason}"));
                }
                Some(SyntheticPeerEvent::Outcome { hash: decided, outcome }) if decided == hash => {
                    return Ok(outcome);
                }
                Some(_) => {}
                None => return Err("the sync loop is gone".to_string()),
            },
            // A block at or below the finalized height, or whose parent is below the near-tip
            // chains a branch must link into (NEAR_TIP_CHAIN_LEN), is a fork's block that can
            // never be adopted, and the node does not fetch it, unless it is on the decided chain.
            // A block the node wants it asks for within a pass or two of the STATUS, so one it has
            // let several passes go by without asking for, and that is that deep, it is not going
            // to: waiting longer would only run out the bound. The grace and the passes are checked
            // in the branch, on each tick: a select! guard is read once, when the select! starts, so
            // one false then would keep the branch off until some other packet came.
            _ = not_fetched_check.tick(), if requests == 0 => {
                if status_sent.elapsed() < NOT_FETCHED_GRACE
                    || zebra_state::new_network::SYNC_TICKS_DONE.load(std::sync::atomic::Ordering::Acquire) < status_ticks + NOT_FETCHED_PASSES
                {
                    continue;
                }
                let finalized = internal_handle.call.read_state(zebra_state::ReadRequest::FinalizedTip).await;
                let finalized_height = match finalized {
                    Ok(zebra_state::ReadResponse::Tip(Some((finalized_height, _)))) => finalized_height.0,
                    _ => 0,
                };
                let tip = internal_handle.call.state(StateRequest::Tip).await;
                let window_start = match tip {
                    Ok(StateResponse::Tip(Some((tip_height, _)))) => {
                        tip_height.0.saturating_sub(zebra_state::new_network::NEAR_TIP_CHAIN_LEN - 1)
                    }
                    _ => 0,
                };
                if finalized_height >= height || height.saturating_sub(1) < window_start {
                    return Ok(IngestOutcome::Failed {
                        reason: format!(
                            "{hash} @ {height} is not fetched: the finalized height is {finalized_height}, and the near-tip chains a branch must link into start at {window_start}"
                        ),
                        misbehavior_score: 0,
                    });
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                if let (Some(known), 0) = (&already_known, requests) {
                    return Ok(IngestOutcome::Known { location: known.location.clone(), height: known.height });
                }
                return Err(format!(
                    "{hash} @ {height} after {NODE_ANSWER_WAIT:?}; the node sent {requests} request(s) for it (from offsets {offsets:?}, of the {} bytes served), answered with {chunks} chunk(s)",
                    wire_block.len()
                ));
            }
        }
    }
}

/// How often the peer `serve_tx` plays lists its transaction again, on the node's clock: as a real
/// peer's status heartbeat does (`tx_relay_state::STATUS_HEARTBEAT`).
const TX_RELIST_EVERY: Duration = Duration::from_secs(30);

/// Plays a peer that has `wire_tx` in its mempool: lists it, then answers the node's TX_REQ for
/// it with a TX. `true` once it was asked for and sent; a kill or no ask is `false`.
///
/// Like a real peer, it first tells the node its tip, which is the node's own, and lists the
/// transaction again each heartbeat. The node hears listings only while it relays, which it does
/// not while the peers that told it their tips put it more than a few blocks behind; so a peer that
/// said nothing of its tip left the node behind whenever another peer claimed a higher one. The
/// node judges relay once a tick, so the listing goes once the tick after the STATUS is done.
async fn serve_tx(internal_handle: &NodeHandle, stp: &mut HarnessStpPeer, wire_tx: &[u8]) -> (bool, String) {
    use zebra_chain::transaction::UnminedTxId;
    use zebra_state::new_network::tx_relay::{parse_tx_req, tx_packets, tx_status_packet};
    use zebra_state::new_network::{status_packet, NearTipChains, ShadowBlock, SyntheticPeerEvent};
    let index = stp.index;
    let Ok(tx) = Transaction::zcash_deserialize(wire_tx) else {
        return (false, "the transaction does not parse; send its packets with RECV_STP_PACKET".to_string());
    };
    let id = UnminedTxId::from(&tx);
    drain_stp_peer(stp);
    if let Some(reason) = &stp.killed {
        return (false, format!("peer {index} was already killed: {reason}"));
    }
    if let Ok(Ok(StateResponse::Tip(Some((height, hash))))) =
        tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Tip)).await
    {
        if let Ok(Ok(StateResponse::Block(Some(block)))) =
            tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Block(hash.into()))).await
        {
            let mut chains = NearTipChains::default();
            chains.push_chain_unchecked(vec![ShadowBlock { this_hash: hash, parent_hash: block.header.previous_block_hash, this_height: height.0 }]);
            stp.link.send(status_packet(&[], &chains, None));
            sync_settle().await;
        }
    }
    // Wire sizes fit u32: a transaction is at most MAX_BLOCK_BYTES.
    let listing = tx_status_packet(1, [(&id, wire_tx.len() as u32)]);
    stp.link.send(listing.clone());
    let mut listed_at = zebra_debug_time::instant_now();
    let (listed_real, listed_ticks) = (std::time::Instant::now(), zebra_state::new_network::SYNC_TICKS_DONE.load(std::sync::atomic::Ordering::Acquire));

    let deadline = tokio::time::Instant::now() + NODE_ANSWER_WAIT;
    // Polls the node's clock for the heartbeat; kept across the loop, as a fresh sleep would be
    // reset by the node's other packets.
    let mut heartbeat = tokio::time::interval(Duration::from_millis(5));
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                // The node asks for a transaction it wants within a pass or two of the listing (one
                // to read it, one to take the mempool's filter), so one it has let several passes go
                // by without asking for it is not going to ask for: one it holds, has refused or is
                // verifying. Waiting out the bound took 30 s of every such delivery, and as the
                // guided corpus kept inputs that reach that path, of most of a CI campaign.
                if listed_real.elapsed() >= NOT_FETCHED_GRACE
                    && zebra_state::new_network::SYNC_TICKS_DONE.load(std::sync::atomic::Ordering::Acquire) >= listed_ticks + NOT_FETCHED_PASSES
                {
                    return (false, format!("the node did not ask peer {index} for {id} within {NOT_FETCHED_PASSES} sync passes"));
                }
                if zebra_debug_time::instant_now().saturating_duration_since(listed_at) >= TX_RELIST_EVERY {
                    stp.link.send(listing.clone());
                    listed_at = zebra_debug_time::instant_now();
                }
            }
            packet = stp.link.outbound.recv() => {
                let Some(packet) = packet else {
                    return (false, "the sync loop is gone".to_string());
                };
                // HELLO, STATUS, TX_STATUS, MEMPOOL_REQ: not this exchange.
                if parse_tx_req(&packet).is_some_and(|ids| ids.contains(&id)) {
                    for packet in tx_packets([&tx]) {
                        stp.link.send(packet);
                    }
                    return (true, format!("peer {index} was asked for {id} and sent it"));
                }
            }
            event = stp.link.events.recv() => match event {
                Some(SyntheticPeerEvent::Killed(reason)) => {
                    stp.killed = Some(reason.clone());
                    return (false, format!("the node killed peer {index}: {reason}"));
                }
                Some(_) => {}
                None => return (false, "the sync loop is gone".to_string()),
            },
            _ = tokio::time::sleep_until(deadline) => {
                return (false, format!("the node never asked peer {index} for {id} within {NODE_ANSWER_WAIT:?}"));
            }
        }
    }
}

fn stake_expectation(value: u64) -> String {
    if value == TEST_STAKE_IGNORED { "*".to_string() } else { value.to_string() }
}

/// The address synthetic peer `index` sends from. Distinct peers get distinct addresses, so each
/// meets the mempool's per-peer limits separately.
fn synthetic_peer(index: u64) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 1, (index >> 8) as u8, index as u8], 18233))
}

/// Submits `transaction` locally, as the wallet and RPC do, and returns the mempool's verdict:
/// accepted, or rejected with its reason.
async fn submit_tx(internal_handle: &NodeHandle, transaction: Transaction) -> (bool, String) {
    use zebra_node_services::mempool::{Gossip, Request, Response, Verdict};

    let txid = transaction.hash();
    let queued = tokio::time::timeout(
        NODE_ANSWER_WAIT,
        internal_handle.call.mempool(Request::Queue(vec![Gossip::Tx(Arc::new(transaction).into())])),
    )
    .await;
    let verdict = match queued {
        Ok(Ok(Response::Queued(mut results))) if results.len() == 1 => match results.remove(0) {
            Ok(verdict) => verdict,
            Err(err) => return (false, format!("SUBMIT_TX {txid}: the mempool refused to queue it: {err}")),
        },
        Ok(Ok(other)) => return (false, format!("SUBMIT_TX {txid}: the mempool answered {other:?}")),
        Ok(Err(err)) => return (false, format!("SUBMIT_TX {txid}: the queue request failed: {err}")),
        Err(_) => return (false, format!("SUBMIT_TX {txid}: no answer from the mempool within {NODE_ANSWER_WAIT:?}")),
    };
    match tokio::time::timeout(NODE_ANSWER_WAIT, verdict).await {
        Ok(Ok(Verdict::Accepted)) => (true, format!("SUBMIT_TX {txid}: accepted into the mempool")),
        Ok(Ok(verdict)) => (false, format!("SUBMIT_TX {txid}: rejected: {verdict:?}")),
        Ok(Err(_)) => (false, format!("SUBMIT_TX {txid}: the mempool dropped the verdict")),
        Err(_) => (false, format!("SUBMIT_TX {txid}: no verdict within {NODE_ANSWER_WAIT:?}")),
    }
}

#[derive(Clone, Copy, Debug)]
enum MempoolExpect {
    Resident,
    Absent,
    Rejected,
}

/// Waits, within a bound, for `transaction` to reach the state `expect` names in the mempool.
/// Peer-sent transactions are downloaded and verified asynchronously, so a single read would race
/// the verification.
async fn await_mempool(
    internal_handle: &NodeHandle,
    transaction: &Transaction,
    expect: MempoolExpect,
) -> (bool, String) {
    let txid = transaction.hash();
    let deadline = tokio::time::Instant::now() + NODE_ANSWER_WAIT;
    loop {
        let (resident, rejected, mined) = match mempool_tx_state(internal_handle, transaction).await {
            Ok(state) => state,
            Err(err) => return (false, err),
        };
        let state = format!("resident {resident}, rejected {rejected}, mined {mined}");
        let reached = match expect {
            MempoolExpect::Resident => resident,
            MempoolExpect::Absent => !resident,
            MempoolExpect::Rejected => rejected,
        };
        if reached {
            return (true, format!("mempool {txid}: {expect:?} ({state})"));
        }
        // A rejected or mined transaction won't become resident, and a mined one won't become
        // rejected; say so now rather than at the deadline.
        let settled_otherwise = match expect {
            MempoolExpect::Resident => rejected || mined,
            MempoolExpect::Rejected => mined,
            MempoolExpect::Absent => false,
        };
        if settled_otherwise {
            return (false, format!("mempool {txid}: expected {expect:?}, but it is {state}"));
        }
        if tokio::time::Instant::now() >= deadline {
            return (
                false,
                format!(
                    "mempool {txid}: expected {expect:?}, still {state} after {NODE_ANSWER_WAIT:?} \
                     (a disabled mempool drops peer transactions without a word)"
                ),
            );
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Whether `transaction` is resident in the mempool, rejected by it, and mined on the best chain.
async fn mempool_tx_state(internal_handle: &NodeHandle, transaction: &Transaction) -> Result<(bool, bool, bool), String> {
    use zebra_node_services::mempool::{Request, Response};

    let id = UnminedTxId::from(transaction);
    let txid = transaction.hash();
    let ask = |request: Request| {
        tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.mempool(request))
    };
    let resident = match ask(Request::TransactionIds).await {
        Ok(Ok(Response::TransactionIds(ids))) => ids.contains(&id),
        other => return Err(format!("mempool {txid}: the transaction ids request answered {other:?}")),
    };
    let in_rejected_set = match ask(Request::RejectedTransactionIds([id].into_iter().collect())).await {
        Ok(Ok(Response::RejectedTransactionIds(ids))) => !ids.is_empty(),
        other => return Err(format!("mempool {txid}: the rejected ids request answered {other:?}")),
    };
    // The mempool files a mined transaction under its rejected ids too (as Mined), and does not
    // say which reason applies, so the best chain decides: mined is not rejected.
    let mined = match tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.state(StateRequest::Transaction(txid))).await {
        Ok(Ok(StateResponse::Transaction(found))) => found.is_some(),
        other => return Err(format!("mempool {txid}: the mined transaction request answered {other:?}")),
    };
    Ok((resident, in_rejected_set && !mined, mined))
}

/// The mempool's verdict on a transaction synthetic peer `stp` relayed, as the node reports it to
/// the peer: taken (accepted, or already held) or not, with the relay's outcome. The relay hears
/// of every refusal, including one the mempool files nowhere, such as a spend conflict refused at
/// the queue, which a poll of the mempool could only wait out.
async fn await_stp_tx_outcome(stp: &mut HarnessStpPeer, transaction: &Transaction, label: &str) -> (bool, String) {
    use zebra_state::new_network::SyntheticPeerEvent;
    let id = UnminedTxId::from(transaction);
    let deadline = tokio::time::Instant::now() + NODE_ANSWER_WAIT;
    loop {
        tokio::select! {
            event = stp.link.events.recv() => match event {
                Some(SyntheticPeerEvent::TxOutcome { id: got, taken, outcome }) if got == id => {
                    return if taken {
                        (true, format!("{label}: accepted into the mempool ({outcome})"))
                    } else {
                        (false, format!("{label}: rejected: the relay's outcome is {outcome}"))
                    };
                }
                Some(SyntheticPeerEvent::Killed(reason)) => {
                    stp.killed = Some(reason.clone());
                    return (false, format!("{label}: rejected: the node killed the peer: {reason}"));
                }
                Some(_) => {}
                None => return (false, format!("{label}: the sync loop is gone")),
            },
            _ = tokio::time::sleep_until(deadline) => {
                return (false, format!("{label}: no relay outcome within {NODE_ANSWER_WAIT:?}"));
            }
        }
    }
}

/// Waits, within a bound, for the mempool's verdict on a transaction that reached it from a peer:
/// accepted once it is resident or mined, rejected once it is in the rejected set. Peer-sent
/// transactions are downloaded and verified asynchronously, so the delivery alone says nothing.
async fn await_tx_verdict(internal_handle: &NodeHandle, transaction: &Transaction, label: &str) -> (bool, String) {
    use zebra_node_services::mempool::{Request, Response};
    let id = UnminedTxId::from(transaction);
    let deadline = tokio::time::Instant::now() + NODE_ANSWER_WAIT;
    loop {
        match mempool_tx_state(internal_handle, transaction).await {
            Err(err) => return (false, format!("{label}: {err}")),
            Ok((true, _, _)) => return (true, format!("{label}: accepted into the mempool")),
            Ok((_, _, true)) => return (true, format!("{label}: accepted: already mined")),
            Ok((_, true, _)) => return (false, format!("{label}: rejected: in the mempool's rejected set")),
            // The mempool takes a finished transaction out of flight and stores or rejects it in
            // one step, so one in none of the four states was refused when it was queued.
            Ok(_) => {
                let in_flight = tokio::time::timeout(NODE_ANSWER_WAIT, internal_handle.call.mempool(Request::InFlightTransactionIds)).await;
                match in_flight {
                    Ok(Ok(Response::TransactionIds(ids))) if !ids.contains(&id) => {
                        // The states were read before the in-flight ids, so it may have finished
                        // in between: read them once more.
                        match mempool_tx_state(internal_handle, transaction).await {
                            Ok((true, _, _)) => return (true, format!("{label}: accepted into the mempool")),
                            Ok((_, _, true)) => return (true, format!("{label}: accepted: already mined")),
                            Ok((_, true, _)) => return (false, format!("{label}: rejected: in the mempool's rejected set")),
                            Ok(_) => return (false, format!("{label}: rejected: refused when queued (not in flight, resident, rejected or mined)")),
                            Err(err) => return (false, format!("{label}: {err}")),
                        }
                    }
                    Ok(Ok(Response::TransactionIds(_))) => {}
                    other => return (false, format!("{label}: the in-flight ids request answered {other:?}")),
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return (false, format!("{label}: no mempool verdict within {NODE_ANSWER_WAIT:?}"));
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

// Record the input before handing it to the node. The instruction timing row
// joins it to the actual verdict without consulting the pointer-history recorder.
fn pointer_history_audit_input(instr: &TestInstr) -> Option<serde_json::Value> {
    match instr {
        TestInstr::LoadPoW(block) => Some(serde_json::json!({
            "hash": block.hash().to_string(),
            "parent": block.header.previous_block_hash.to_string(),
            "certificate": pointer_history_audit_certificate(&block.fat_pointer_to_tfc),
            "commitment": hex::encode(*block.header.commitment_bytes),
        })),
        TestInstr::LoadPoS { block, fat_ptr } => {
            let mut input = pointer_history_audit_tfc(block);
            input["certificate"] = pointer_history_audit_certificate(fat_ptr).into();
            Some(input)
        }
        TestInstr::BftRecvProposal { value, .. } => {
            TFC::from_proposal_bytes(value).map(|block| pointer_history_audit_tfc(&block))
        }
        _ => None,
    }
}

fn pointer_history_audit_certificate(pointer: &FatPointerToTFC) -> String {
    if *pointer == FatPointerToTFC::null() {
        return "-".to_owned();
    }
    let vote = pointer.get_vote_template();
    format!("{}:{}:{}:{}", pointer.points_at_block_hash(), vote.height.0, vote.round,
            hex::encode(zebra_chain::block::fat_pointer_digest(pointer)))
}

fn pointer_history_audit_tfc(block: &TFC) -> serde_json::Value {
    serde_json::json!({
        "hash": block.blake3_hash().to_string(),
        "height": block.height.0,
        "predecessor": pointer_history_audit_certificate(&block.previous_block_fat_ptr),
        "root": hex::encode(block.fat_pointer_history_root),
    })
}

pub async fn read_instrs(internal_handle: NodeHandle, bytes: &[u8], instrs: &[TFInstr], options: ReadOptions) {
    // A failed deserialize is a hard error for a normal test but an expected input rejection
    // for the fuzzer; `uhh_option` decides which via TEST_ON_FAIL (PANIC vs recover).
    let on_fail = *TEST_ON_FAIL.lock().unwrap();
    // Race mode's run of deliveries in flight, and the STP peers they hold: a peer serves one
    // delivery at a time, so one asked for again ends the run first.
    let mut racing: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>> = Vec::new();
    let mut racing_peers: Vec<u64> = Vec::new();
    let mut mempool_tip = None;
    let handle = &internal_handle;
    let audit_history = std::env::var_os("CROSSLINK_POINTER_HISTORY_AUDIT").is_some()
        && matches!(*TEST_NAME.lock().unwrap(),
            "crosslink_pointer_histories_across_reorg_and_restart"
            | "crosslink_pointer_histories_genesis_proposal_and_skip"
            | "crosslink_pointer_histories_repeat_the_parents_certificate"
            | "crosslink_bidirectional_ancestry");
    for instr_i in TEST_LIFE_START.load(std::sync::atomic::Ordering::Acquire)..instrs.len() {
        // info!(
        //     "Loading instruction {}: {} ({})",
        //     instr_i,
        //     TFInstr::string_from_instr(bytes, &instrs[instr_i]),
        //     instrs[instr_i].kind
        // );

        let parsed = tf_read_instr(bytes, &instrs[instr_i]);
        if parsed.is_none() {
            #[allow(clippy::print_stderr)]
            {
                eprintln!(
                    "test format: instruction {instr_i} ({}, kind {}) does not parse",
                    TFInstr::str_from_kind(instrs[instr_i].kind),
                    instrs[instr_i].kind
                );
            }
        }
        if let Some(TestInstr::Restart { abort, wipe_state, drop_signing_image, lose_from, node_config }) = parsed {
            futures::future::join_all(racing.drain(..)).await;
            restart(instr_i, abort, wipe_state, drop_signing_image, lose_from, node_config).await;
            continue;
        }
        if options.race {
            if let Some(instr) = parsed.clone() {
                let is_delivery = matches!(
                    instr,
                    TestInstr::LoadPoW(_) | TestInstr::RecvPoW { .. } | TestInstr::SubmitTx(_) | TestInstr::RecvTx { .. } | TestInstr::RecvTxStp { .. }
                );
                let peer = match &instr {
                    TestInstr::RecvPoW { peer, .. } | TestInstr::RecvTxStp { peer, .. } => Some(*peer),
                    _ => None,
                };
                if !is_delivery || peer.is_some_and(|peer| racing_peers.contains(&peer)) {
                    TEST_INSTR_KEEPS_CLOCK.store(false, std::sync::atomic::Ordering::Release);
                    *TEST_INSTR_RUNNING_SINCE.lock().unwrap() = Some(std::time::Instant::now());
                    futures::future::join_all(racing.drain(..)).await;
                    *TEST_INSTR_RUNNING_SINCE.lock().unwrap() = None;
                    racing_peers.clear();
                    mempool_follow_tip(handle, &mut mempool_tip).await;
                }
                if is_delivery {
                    racing_peers.extend(peer);
                    racing.push(Box::pin(handle_instr(handle, bytes, instr, ANY_OUTCOME, instr_i, options)));
                    *TEST_INSTR_C.lock().unwrap() = instr_i + 1;
                    continue;
                }
                if matches!(instr, TestInstr::ExpectRejectionReason(_)) {
                    *TEST_INSTR_C.lock().unwrap() = instr_i + 1;
                    continue;
                }
            }
        }
        if let Some(instr) = uhh_option(parsed, on_fail) {
            let audit_input = if audit_history { pointer_history_audit_input(&instr) } else { None };
            let height = match &instr {
                TestInstr::LoadPoW(block) => block.coinbase_height().map(|height| height.0),
                TestInstr::RecvPoW { claim: Some(claim), .. } => Some(claim.height),
                TestInstr::RecvPoW { block, .. } => Block::zcash_deserialize_with_signatures(&block[..])
                    .ok()
                    .and_then(|block| block.coinbase_height())
                    .map(|height| height.0),
                _ => None,
            };
            let moves_tip = matches!(
                instr,
                TestInstr::LoadPoW(_)
                    | TestInstr::LoadPoS { .. }
                    | TestInstr::BftPushCandidate { .. }
                    | TestInstr::RecvPoW { .. }
                    | TestInstr::RecvStpPacket { .. }
                    | TestInstr::MineFromTemplate { .. }
                    | TestInstr::SetTime(_)
                    | TestInstr::CallRpc { .. }
                    | TestInstr::BftRecvPacket { .. }
                    | TestInstr::BftRecvVote { .. }
                    | TestInstr::BftRecvProposal { .. }
                    | TestInstr::AdvanceTime { .. }
            );
            // The staking replay is the harness's computation, which a loaded machine slows past the
            // clock driver's grace. A check that the node does not ask must not wait out the reason.
            let keeps_clock = matches!(instr, TestInstr::ExpectStakingReplayMatches(_) | TestInstr::RecvStpPacket { not_asked: true, .. });
            TEST_INSTR_KEEPS_CLOCK.store(keeps_clock, std::sync::atomic::Ordering::Release);
            let failed_before = TEST_FAILED_INSTR_IDXS.lock().unwrap().len();
            *TEST_LAST_CHECK.lock().unwrap() = None;
            let start = std::time::Instant::now();
            *TEST_INSTR_RUNNING_SINCE.lock().unwrap() = Some(start);

            let handled = handle_instr(
                &internal_handle,
                bytes,
                instr,
                instrs[instr_i].flags,
                instr_i,
                options,
            );
            let step = TEST_CLOCK_STEP_DURING_NEXT.lock().unwrap().take();
            match step {
                Some((millis, ticks)) => {
                    let ticks_at_start = zebra_state::new_network::SYNC_TICKS_DONE.load(std::sync::atomic::Ordering::Acquire);
                    let done = std::sync::atomic::AtomicBool::new(false);
                    let handled = async {
                        handled.await;
                        done.store(true, std::sync::atomic::Ordering::Release);
                    };
                    futures::join!(handled, clock_step_during(millis, ticks, ticks_at_start, &done));
                }
                None => handled.await,
            }

            *TEST_INSTR_RUNNING_SINCE.lock().unwrap() = None;
            if moves_tip {
                mempool_follow_tip(&internal_handle, &mut mempool_tip).await;
            }
            let outcome = TEST_LAST_CHECK.lock().unwrap().take();
            *TEST_PREV_OUTCOME.lock().unwrap() = outcome.clone();
            let failed = TEST_FAILED_INSTR_IDXS.lock().unwrap().len() > failed_before;
            let test = *TEST_NAME.lock().unwrap();
            let audit_input = if audit_history && instrs[instr_i].kind == TFInstr::EXPECT_POS_CHAIN_LENGTH {
                use zebra_state::new_network::bft::{bft_chain, decided_blocks};
                let chain = bft_chain().read().unwrap();
                let blocks = decided_blocks(&chain, 0, chain.blocks.len());
                Some(serde_json::json!({"decided": blocks.iter().map(pointer_history_audit_tfc).collect::<Vec<_>>()}))
            } else {
                audit_input
            };
            crate::crosslink::test_timing::record_instr(
                test,
                instr_i,
                TFInstr::str_from_kind(instrs[instr_i].kind),
                instrs[instr_i].flags & SHOULD_FAIL != 0,
                start,
                outcome,
                failed,
                height,
                instrs[instr_i].data_slice(bytes).len(),
                audit_input,
            );
        } else {
            // An instruction that didn't parse (reachable only when failures are recovered from,
            // as import-chain does) did nothing the file expects, so it counts as failed. It made
            // no check, so an instruction about it must not see the one before it.
            TEST_FAILED_INSTR_IDXS.lock().unwrap().push((
                instr_i,
                format!(
                    "{} (kind {}) does not parse",
                    TFInstr::str_from_kind(instrs[instr_i].kind),
                    instrs[instr_i].kind
                ),
            ));
            *TEST_PREV_OUTCOME.lock().unwrap() = None;
        }

        *TEST_INSTR_C.lock().unwrap() = instr_i + 1; // accounts for end
    }
    futures::future::join_all(racing.drain(..)).await;
}

// # Restarts
//
// A file with a RESTART runs each stretch of instructions between them (a life) in a process of its
// own, on one state directory, as a node does when it is restarted. The test binary's test_start
// sees the RESTART and, as a driver, runs the binary again once per life with
// CROSSLINK_TEST_LIFE_DIR naming that directory. A life ends at a RESTART by writing to it what the
// harness holds and the node does not (the failures so far, the block slots, the supplied clock),
// then exiting or aborting. The next life starts the node on the same state, reads that, and goes on
// from the instruction after the RESTART. A file without a RESTART runs as it always did.

/// The environment variable that names a restarting test's directory, which holds the node's state
/// and what one life hands the next.
pub const TEST_LIFE_DIR_ENV: &str = "CROSSLINK_TEST_LIFE_DIR";

/// The file in a restarting test's directory that holds the input its driver runs, which every
/// life runs in turn.
pub const TEST_LIFE_INPUT_FILE: &str = "input.zeccltf";

/// The exit code of a life that ended at a RESTART by exiting.
pub const RESTART_EXIT_CODE: i32 = 75;

/// What one life hands the next.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct LifeCarry {
    /// How many lives have ended at a RESTART.
    pub restarts: u32,
    /// The instruction the next life starts at.
    pub next_instr: usize,
    failed: Vec<(usize, String)>,
    block_slots: Vec<(u64, ZebBlockHash)>,
    supplied_time: i64,
    instant_advanced_nanos: Option<u64>,
    /// The height from which the driver drops the non-finalized backup's blocks before the next
    /// life starts.
    pub lose_from: Option<u32>,
    /// The driver deletes the state before the next life starts, keeping the seed and what lies
    /// beside it.
    #[serde(default)]
    pub wipe_state: bool,
    /// The driver deletes tenderlink's signing image and its journal before the next life starts, keeping
    /// the seed and the state.
    #[serde(default)]
    pub drop_signing_image: bool,
    /// The node's own votes so far, which those it sends after the restart must not conflict with.
    #[serde(default)]
    node_votes: Vec<NodeVote>,
    /// The node config the lives from here on run with in place of the file's: the last RESTART's
    /// that carried one.
    #[serde(default)]
    pub node_config: Option<String>,
}

/// The directory of the restarting test this process is a life of, if it is one.
pub fn test_life_dir() -> Option<std::path::PathBuf> {
    std::env::var_os(TEST_LIFE_DIR_ENV).map(std::path::PathBuf::from)
}

/// What the lives before this one handed on; nothing in the first.
pub fn read_life_carry(dir: &std::path::Path) -> LifeCarry {
    std::fs::read(dir.join("carry.json")).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Whether a test file asks for a restart, so it must run as lives.
pub fn bytes_restart(bytes: &[u8]) -> bool {
    TF::read_from_bytes(bytes).is_ok_and(|tf| tf.instrs.iter().any(|instr| instr.kind == TFInstr::RESTART))
}

/// What runs just before a life ends at a RESTART by aborting, which runs no exit handler: the
/// fuzzer writes the life's coverage. It is the harness's, so to the node the abort is a crash.
pub static TEST_BEFORE_ABORT: std::sync::Mutex<Option<fn()>> = std::sync::Mutex::new(None);

/// The instruction this life starts at.
static TEST_LIFE_START: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Ends this life at the RESTART at `instr_i`: hands the next one what it needs and exits or
/// aborts. Outside a restarting test there is no next life, which is a failure of the file's.
async fn restart(
    instr_i: usize,
    abort: bool,
    wipe_state: bool,
    drop_signing_image: bool,
    lose_from: Option<u32>,
    node_config: Option<String>,
) {
    let Some(dir) = test_life_dir() else {
        test_check_outcome(false, false, "RESTART: this test does not run as lives (test_start runs a file with a RESTART that way)");
        *TEST_INSTR_C.lock().unwrap() = instr_i + 1;
        return;
    };
    if !abort {
        // A quiet point to stop at: what the instructions before led to is done.
        sync_settle().await;
    }
    let before = read_life_carry(&dir);
    let carry = LifeCarry {
        restarts: before.restarts + 1,
        next_instr: instr_i + 1,
        failed: TEST_FAILED_INSTR_IDXS.lock().unwrap().clone(),
        block_slots: TEST_BLOCK_SLOTS.lock().unwrap().clone(),
        supplied_time: zebra_debug_time::supplied_time(),
        // u128 nanoseconds to u64: the supplied clock is kept in u64 nanoseconds.
        instant_advanced_nanos: zebra_debug_time::instant_advanced().map(|by| by.as_nanos() as u64),
        lose_from,
        wipe_state,
        drop_signing_image,
        node_votes: TEST_NODE_VOTES.lock().unwrap().clone(),
        node_config: node_config.or(before.node_config),
    };
    let bytes = serde_json::to_vec(&carry).expect("the carry serializes");
    let tmp = dir.join("carry.json.tmp");
    std::fs::write(&tmp, bytes).expect("the carry writes");
    std::fs::rename(&tmp, dir.join("carry.json")).expect("the carry is put in place");
    #[allow(clippy::print_stdout)]
    {
        println!("RESTART at instruction {instr_i}: {}", if abort { "aborting" } else { "exiting" });
    }
    if abort {
        if let Some(before) = *TEST_BEFORE_ABORT.lock().unwrap() {
            before();
        }
        std::process::abort();
    }
    zebra_state::new_network::finish_test_trace(false).await;
    std::process::exit(RESTART_EXIT_CODE);
}

/// Takes up what the life before handed on, in a life after the first.
fn resume_life() {
    let Some(dir) = test_life_dir() else { return };
    let carry = read_life_carry(&dir);
    if carry.restarts == 0 {
        return;
    }
    *TEST_FAILED_INSTR_IDXS.lock().unwrap() = carry.failed;
    *TEST_NODE_VOTES.lock().unwrap() = carry.node_votes;
    *TEST_BLOCK_SLOTS.lock().unwrap() = carry.block_slots;
    TEST_LIFE_START.store(carry.next_instr, std::sync::atomic::Ordering::Release);
    *TEST_INSTR_C.lock().unwrap() = carry.next_instr;
}

/// Takes up the clock the lives before handed on, in a life after the first. Called before the node
/// starts: a node reads the clock as it starts, the BFT engine entering its round, and a clock that
/// moved on after that would run the round's timeouts out at once, as no restart does.
pub fn resume_life_clock() {
    let Some(dir) = test_life_dir() else { return };
    let carry = read_life_carry(&dir);
    if carry.supplied_time != 0 {
        zebra_debug_time::supply_time(carry.supplied_time);
    }
    if let Some(nanos) = carry.instant_advanced_nanos {
        zebra_debug_time::advance_instant(Duration::from_nanos(nanos));
    }
}

pub(crate) async fn instr_reader(internal_handle: NodeHandle) {
    use zebra_chain::serialization::{ZcashDeserialize, ZcashSerialize};
    let call = internal_handle.call.clone();
    println!("waiting for tip before starting the test...");
    let before_time = Instant::now();
    loop {
        // A node on stored state, as after a RESTART, has a tip before its sync thread takes
        // anything, so both are waited for.
        let tip = matches!(call.state(StateRequest::Tip).await, Ok(StateResponse::Tip(Some(_))));
        if tip && zebra_state::new_network::sync_thread_open() {
            break;
        } else {
            // warn!("Failed to read tip");
            if before_time.elapsed().as_secs() > 30 {
                panic!("Timeout waiting for test to start.");
            }
            // Short, since every test waits here once: the node is usually up within milliseconds.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    println!("Starting test!");

    if let Some(path) = TEST_INSTR_PATH.lock().unwrap().clone() {
        *TEST_INSTR_BYTES.lock().unwrap() = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => panic!("Invalid test file: {:?}: {}", path, err), // TODO: specifics
        };
    }

    let bytes = TEST_INSTR_BYTES.lock().unwrap().clone();

    // Normal tests PANIC on an unparseable envelope; the fuzzer recovers (TEST_ON_FAIL).
    let on_fail = *TEST_ON_FAIL.lock().unwrap();
    let tf = match uhh(TF::read_from_bytes(&bytes), on_fail) {
        Ok(tf) => tf,
        Err(_) => return, // uhh already panicked (PANIC) or logged (fuzzer)
    };

    *TEST_INSTRS.lock().unwrap() = tf.instrs.clone();
    *TEST_NODE_BFT_SECRET.lock().unwrap() = Some(test_node_finalizer_secret());
    resume_life();

    let params = internal_handle.params;
    let options = *crate::crosslink::TEST_READ_OPTIONS.lock().unwrap();
    tokio::spawn(drive_clock());
    read_instrs(internal_handle, &bytes, &tf.instrs, options).await;

    // Copy everything out and release every lock BEFORE asserting. The panic hook runs before
    // unwinding, while anything the failing statement holds is still held, and it calls
    // dump_test_instrs, which locks TEST_FAILED_INSTR_IDXS and TEST_INSTR_C; the shutdown path
    // below does the same. std Mutex is not reentrant, so a guard alive at either point deadlocks
    // this thread: a failing test hangs in the hook instead of aborting, a passing one at exit.
    let failed_instrs = TEST_FAILED_INSTR_IDXS.lock().unwrap().clone();
    let completed_instrs = *TEST_INSTR_C.lock().unwrap();
    let test = *TEST_NAME.lock().unwrap();

    // Before the asserts, so a failing test still gets its timing row.
    let passed = failed_instrs.is_empty() && completed_instrs == tf.instrs.len();
    crate::crosslink::test_timing::record_test_end(test, &params, passed);

    assert_eq!(completed_instrs, tf.instrs.len(), "didn't complete test {test}");
    // The (instruction index, message) pairs make a red test self-describing.
    assert!(failed_instrs.is_empty(), "failed test {test}: {failed_instrs:?}");
    println!("Test done, shutting down");
    // #[cfg(feature = "viz_gui")]
    // tokio::time::sleep(Duration::from_secs(120)).await;

    // Seal only after every instruction and its success assertions completed.
    zebra_state::new_network::finish_test_trace(true).await;
    TEST_SHUTDOWN_FN.lock().unwrap()();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_stp_packet_rejects_missing_duplicate_and_changed_replies() {
        let expected = vec![0x42, 1, 2, 3];
        assert!(exact_stp_packet(&expected, &[vec![0x40], expected.clone()]));
        assert!(!exact_stp_packet(&expected, &[]));
        assert!(!exact_stp_packet(&[], &[vec![]]));
        assert!(!exact_stp_packet(&expected, &[expected.clone(), expected.clone()]));
        for i in 1..expected.len() {
            let mut changed = expected.clone();
            changed[i] ^= 1;
            assert!(!exact_stp_packet(&expected, &[changed]));
        }
        let mut tf = TF::new(&HARNESS_PARAMETERS);
        tf.push_instr_expect_stp_packet(&expected, 7, 0);
        let bytes = tf.write_to_bytes();
        let tf = TF::read_from_bytes(&bytes).unwrap();
        let instr = tf.instrs.last().unwrap();
        assert_eq!(instr.kind, 48);
        assert_eq!(TFInstr::str_from_kind(instr.kind), "EXPECT_STP_PACKET");
        assert!(matches!(tf_read_instr(&bytes, instr), Some(TestInstr::ExpectStpPacket { packet, peer: 7 }) if packet == expected));
    }

    #[test]
    fn http_notify_preserves_block_bytes_and_distinguishes_transaction_identity() {
        let block = HttpNotificationTarget::Block(ZebBlockHash([9; 32]));
        let transaction = HttpNotificationTarget::Transaction(zebra_chain::transaction::Hash([9; 32]));
        assert_ne!(block, transaction);
        for (target, kind) in [(block, 0), (transaction, 1)] {
            let mut tf = TF::new(&HARNESS_PARAMETERS);
            tf.push_instr_http_notify(0, target);
            let instr = tf.instrs.last().unwrap();
            assert_eq!(instr.val, [0, kind]);
            let bytes = tf.write_to_bytes();
            let tf = TF::read_from_bytes(&bytes).unwrap();
            assert!(matches!(tf_read_instr(&bytes, tf.instrs.last().unwrap()),
                Some(TestInstr::HttpNotify { action: 0, target: actual }) if actual == target));
        }
        assert_eq!(block.method(), "notify_tfl_block_becomes_final_by_hash");
        assert_eq!(transaction.method(), "notify_tfl_tx_becomes_final_by_hash");
        let mut legacy = TF::new(&HARNESS_PARAMETERS);
        legacy.push_instr_ex(TFInstr::HTTP_NOTIFY, 0, &[9; 32], [0, 0]);
        let mut typed = TF::new(&HARNESS_PARAMETERS);
        typed.push_instr_http_notify(0, block);
        assert_eq!(legacy.write_to_bytes(), typed.write_to_bytes());
    }

    const SHORT: StakingParameters = StakingParameters { period: 10, day_window: 5, action_delay: 6 };

    /// A vote conflicts with the node's earlier one only at the same height, round and step, for
    /// another value: nil counts as one, and the same vote again does not conflict.
    #[test]
    fn a_node_vote_conflicts_only_at_its_own_step_for_another_value() {
        let vote = |is_precommit, height, round, value: u8| NodeVote { is_precommit, height, round, value_id: [value; 32] };
        let earlier = [vote(false, BftHeight64(5), 0, 1), vote(true, BftHeight64(5), 0, 1)];
        assert_eq!(conflicting_vote(&earlier, &vote(false, BftHeight64(5), 0, 2)), Some(earlier[0]));
        assert_eq!(conflicting_vote(&earlier, &vote(true, BftHeight64(5), 0, 0)), Some(earlier[1]), "nil after a value");
        assert_eq!(conflicting_vote(&earlier, &vote(false, BftHeight64(5), 0, 1)), None, "the same vote");
        assert_eq!(conflicting_vote(&earlier, &vote(false, BftHeight64(5), 1, 2)), None, "another round");
        assert_eq!(conflicting_vote(&earlier, &vote(false, BftHeight64(6), 0, 2)), None, "another height");
    }

    /// A node vote's value id is hex in `carry.json`, and a carry written with the byte array
    /// it was before still reads, so a life is not handed an empty carry.
    #[test]
    fn a_node_vote_reads_its_value_id_as_hex_or_the_old_byte_array() {
        let vote = NodeVote { is_precommit: true, height: BftHeight64(5), round: 1, value_id: std::array::from_fn(|i| i as u8) };
        let json = serde_json::to_string(&vote).unwrap();
        assert_eq!(json, r#"{"is_precommit":true,"height":5,"round":1,"value_id":"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"}"#);
        let old = format!(r#"{{"is_precommit":true,"height":5,"round":1,"value_id":{}}}"#, serde_json::to_string(&vote.value_id).unwrap());
        assert_eq!(serde_json::from_str::<NodeVote>(&json).unwrap(), vote);
        assert_eq!(serde_json::from_str::<NodeVote>(&old).unwrap(), vote);
    }

    /// An older file's proposal signatures after the fat pointer, any whole number of them, and
    /// its valid round are read past; a partial signature is malformed.
    #[test]
    fn load_pos_reads_past_older_files_signatures() {
        let block = TFC {
            version: 0,
            height: BftHeight(1),
            previous_block_fat_ptr: FatPointerToTFC::null(),
            fat_pointer_history_root: [0; 32],
            headers: Vec::new(),
            slashforks: Vec::new(),
            do_not_include_until_bc_height: BlockHeight64(0),
        };
        let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr: FatPointerToTFC::null() });
        let read = |extra: &[u8]| {
            let mut payload = data.zcash_serialize_to_vec().unwrap();
            payload.extend_from_slice(extra);
            let mut tf = TF::new(&HARNESS_PARAMETERS);
            // An older file's valid round of 1, stored plus one.
            tf.push_instr_ex(TFInstr::LOAD_POS, 0, &payload, [2, 0]);
            let bytes = tf.write_to_bytes();
            let tf = TF::read_from_bytes(&bytes).unwrap();
            match tf_read_instr(&bytes, tf.instrs.last().unwrap()) {
                Some(TestInstr::LoadPoS { block, fat_ptr }) => Some((block, fat_ptr)),
                _ => None,
            }
        };
        let decision = Some((data.0.block.clone(), data.0.fat_ptr.clone()));
        assert_eq!(read(&[]), decision);
        assert_eq!(read(&[7; 64]), decision);
        assert_eq!(read(&[7; 3 * 64]), decision);
        assert_eq!(read(&[7; 64 + 3]), None, "a partial signature");
    }

    #[test]
    fn set_params_round_trips_the_staking_calendar_and_node_config() {
        for bootstrap in [BftBootstrap::Supplied, BftBootstrap::FromChain { activation_height: 0, roster_offset: 5, finality_offset: 300 }] {
            for staking in [PROTOTYPE_STAKING, SHORT] {
                for node_config in ["", "[state]\nnetwork_checkpoint = \"10:00\"\n"] {
                    assert_eq!(
                        params_from_bytes(&params_to_bytes(bootstrap, staking, node_config), 1),
                        Some((bootstrap, staking, node_config.to_string()))
                    );
                }
            }
        }
    }

    /// A version 0 file ends after the bootstrap when its calendar was the prototype's, and is
    /// read under the prototype calendar of the build reading it. Version 1 always writes it.
    #[test]
    fn version_0_set_params_without_a_calendar_is_the_current_prototype_calendar() {
        assert_eq!(params_from_bytes(&[TF_BOOTSTRAP_SUPPLIED], 0), Some((BftBootstrap::Supplied, PROTOTYPE_STAKING, String::new())));
        assert_eq!(params_from_bytes(&[TF_BOOTSTRAP_SUPPLIED], 1), None);
        assert_eq!(params_to_bytes(BftBootstrap::Supplied, PROTOTYPE_STAKING, "").len(), 1 + 12);
    }

    /// The roster cap rides in SET_PARAMS `val[1]`; a file from before it did holds 0 there, read
    /// as the prototype's cap.
    #[test]
    fn set_params_carries_the_roster_cap() {
        let read = |params: &ZcashCrosslinkParameters| {
            let bytes = TF::new(params).write_to_bytes();
            let tf = TF::read_from_bytes(&bytes).expect("a written file reads");
            (tf.instrs[0].val[1], crosslink_parameters_for_test(&bytes))
        };
        let prototype_cap = u64::try_from(PROTOTYPE_PARAMETERS.active_roster_max_n).expect("a roster cap fits in a u64");
        assert_eq!(read(&HARNESS_PARAMETERS), (prototype_cap, HARNESS_PARAMETERS));
        let four = ZcashCrosslinkParameters { active_roster_max_n: 4, ..HARNESS_PARAMETERS };
        assert_eq!(read(&four), (4, four));

        let mut legacy = TF::new(&four);
        legacy.instrs[0].val[1] = 0;
        assert_eq!(crosslink_parameters_for_test(&legacy.write_to_bytes()).active_roster_max_n, PROTOTYPE_PARAMETERS.active_roster_max_n);
    }

    /// Every committed test file names its parameters with a leading SET_PARAMS. A file without
    /// one runs under the prototype's, which a file made for any other set would not mean.
    #[test]
    fn committed_test_files_name_their_parameters() {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("the test data directory reads") {
                let path = entry.expect("a directory entry reads").path();
                if path.is_dir() {
                    files(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "zeccltf") {
                    out.push(path);
                }
            }
        }
        let mut paths = Vec::new();
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crosslink-test-data"), &mut paths);
        assert!(!paths.is_empty(), "found the committed test files");
        let mut problems = Vec::new();
        for path in paths {
            let bytes = std::fs::read(&path).expect("a test file reads");
            let Ok(tf) = TF::read_from_bytes(&bytes) else { continue };
            if tf.instrs.first().map_or(true, |first| first.kind != TFInstr::SET_PARAMS) {
                problems.push(format!("{}: no leading SET_PARAMS", path.display()));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn short_staking_follows_sigma_and_keeps_its_margins() {
        // Harness sigma 3 and liveness allowance 3 give a period of 2 * (3 + 3 + 1) = 14.
        assert_eq!(short_calendar(&HARNESS_PARAMETERS), StakingParameters { period: 14, day_window: 3, action_delay: 4 });
        // The prototype's sigma of 4 gives 16.
        assert_eq!(short_calendar(&PROTOTYPE_PARAMETERS).period, 16);

        let staking = short_calendar(&HARNESS_PARAMETERS);
        // Room for a withdrawal late in a later window: the delay leaves the rest of the period.
        assert!(staking.action_delay <= staking.period - staking.day_window);
    }

    #[test]
    fn set_params_with_a_partial_calendar_is_rejected() {
        let mut bytes = params_to_bytes(BftBootstrap::Supplied, SHORT, "");
        bytes.pop();
        assert_eq!(params_from_bytes(&bytes, 1), None);
        assert_eq!(params_from_bytes(&bytes, 0), None);
    }
}
