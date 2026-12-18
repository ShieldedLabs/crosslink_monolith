//! Hot-key certificates (post-quantum plan, "Hot key and version"). A finalizer's identity comes
//! from its cold key, which signs rarely; day-to-day it signs with a hot key that the cold key
//! certifies, with a version. A certificate is published as a PoW staking action
//! (`StakingAction::PublishHotKey`), and the roster built from the first snapshot at or after the
//! block that carries it names the new hot key: validity is a function of (identity, height).
//!
//! The certificate authorizes itself: anyone holding it can check it against the identity, so it
//! carries no bond key and no bond signature.

use std::io::{self, Read, Write};
use std::string::String;
use std::vec::Vec;

use super::scheme::{self, identity_of, PublicKey, Scheme, SecretKey, TaggedSignature};
use super::{PubKeyID, PubKeyIDExt};

/// The context the cold key signs a certificate under.
pub const CONTEXT: &[u8] = b"Crosslink/hot-key-cert/v1";

/// The certificate format's first byte.
pub const FORMAT: u8 = 1;

/// A cold key's statement that `hot_key` is `identity`'s hot key from `key_version` on, on the
/// chain whose genesis block hash is `chain_id`.
///
/// Bytes: `FORMAT`, `chain_id` (32), `identity` (32), `key_version` (u64 LE), `hot_key` (tagged),
/// `cold_key` (tagged), `cold_signature` (tagged). The cold signature covers every byte before
/// it, under [`CONTEXT`].
#[derive(Clone, PartialEq, Eq)]
pub struct HotKeyCertificate {
    pub chain_id: [u8; 32],
    pub identity: [u8; 32],
    pub key_version: u64,
    pub hot_key: PublicKey,
    pub cold_key: PublicKey,
    pub cold_signature: TaggedSignature,
}

/// The hot key a roster names for an identity, and its version: what a certificate leaves in
/// force once it is published.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PublishedHotKey {
    pub key_version: u64,
    pub hot_key: PublicKey,
}

/// Why a certificate is refused without reading the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateError {
    /// It names another chain's genesis block.
    WrongChain,
    /// Its identity is not the hash of its tagged cold key.
    ColdKeyNotIdentity,
    /// The cold key did not sign it.
    BadColdSignature,
    /// No signature can verify under its hot key, or anyone can make one that does.
    UnusableHotKey,
}

impl core::fmt::Display for CertificateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            CertificateError::WrongChain => "it names another chain",
            CertificateError::ColdKeyNotIdentity => "its cold key is not its identity's",
            CertificateError::BadColdSignature => "its cold signature does not verify",
            CertificateError::UnusableHotKey => "its hot key is unusable",
        })
    }
}

fn signed_part(chain_id: &[u8; 32], identity: &[u8; 32], key_version: u64, hot_key: &PublicKey, cold_key: &PublicKey) -> Vec<u8> {
    let (hot, cold) = (hot_key.to_bytes(), cold_key.to_bytes());
    let mut bytes = Vec::with_capacity(1 + 32 + 32 + 8 + hot.len() + cold.len());
    bytes.push(FORMAT);
    bytes.extend_from_slice(chain_id);
    bytes.extend_from_slice(identity);
    bytes.extend_from_slice(&key_version.to_le_bytes());
    bytes.extend_from_slice(&hot);
    bytes.extend_from_slice(&cold);
    bytes
}

/// Reads one tagged field, its length from its tag.
fn read_tagged<R: Read>(mut reader: R, len_of: fn(u8) -> Option<usize>, what: &str) -> io::Result<Vec<u8>> {
    let mut tag = [0u8; 1];
    reader.read_exact(&mut tag)?;
    let len = len_of(tag[0])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown scheme tag {} in a hot-key certificate's {what}", tag[0])))?;
    let mut bytes = std::vec![0u8; len];
    bytes[0] = tag[0];
    reader.read_exact(&mut bytes[1..])?;
    Ok(bytes)
}

impl HotKeyCertificate {
    /// The certificate `cold` signs for `identity`'s `hot_key` of `key_version`.
    pub fn sign(chain_id: [u8; 32], identity: [u8; 32], key_version: u64, hot_key: PublicKey, cold: &SecretKey) -> Result<HotKeyCertificate, scheme::Error> {
        let cold_key = cold.public_key();
        let signature = cold.sign(CONTEXT, &signed_part(&chain_id, &identity, key_version, &hot_key, &cold_key))?;
        Ok(HotKeyCertificate { chain_id, identity, key_version, hot_key, cold_key, cold_signature: TaggedSignature::from(&signature) })
    }

    /// The bytes the cold signature covers.
    pub fn signed_bytes(&self) -> Vec<u8> {
        signed_part(&self.chain_id, &self.identity, self.key_version, &self.hot_key, &self.cold_key)
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_all(&self.signed_bytes())?;
        writer.write_all(self.cold_signature.as_bytes())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes).expect("writing to a Vec never fails");
        bytes
    }

    /// Reads a certificate's bytes. Structural only: [`HotKeyCertificate::check`] says whether
    /// it is one a chain accepts.
    pub fn read<R: Read>(mut reader: R) -> io::Result<HotKeyCertificate> {
        let mut format = [0u8; 1];
        reader.read_exact(&mut format)?;
        if format[0] != FORMAT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown hot-key certificate format {}", format[0])));
        }
        let mut chain_id = [0u8; 32];
        let mut identity = [0u8; 32];
        let mut key_version = [0u8; 8];
        reader.read_exact(&mut chain_id)?;
        reader.read_exact(&mut identity)?;
        reader.read_exact(&mut key_version)?;
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, std::format!("invalid {what} in a hot-key certificate"));
        let hot_key = PublicKey::from_bytes(&read_tagged(&mut reader, Scheme::tagged_public_key_len, "hot key")?).ok_or_else(|| invalid("hot key"))?;
        let cold_key = PublicKey::from_bytes(&read_tagged(&mut reader, Scheme::tagged_public_key_len, "cold key")?).ok_or_else(|| invalid("cold key"))?;
        let cold_signature = TaggedSignature::from_bytes(&read_tagged(&mut reader, Scheme::tagged_signature_len, "cold signature")?)
            .ok_or_else(|| invalid("cold signature"))?;
        Ok(HotKeyCertificate { chain_id, identity, key_version: u64::from_le_bytes(key_version), hot_key, cold_key, cold_signature })
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<HotKeyCertificate> {
        let mut reader = bytes;
        let certificate = HotKeyCertificate::read(&mut reader).ok()?;
        reader.is_empty().then_some(certificate)
    }

    /// Whether `identity` is the cold key's: the hash of the tagged cold key.
    pub fn names_cold_keys_identity(&self) -> bool {
        identity_of(&self.cold_key) == self.identity
    }

    /// The rules a certificate meets on its own, for a chain whose genesis block hash is
    /// `chain_id`. Whether its version is above the one in force is a rule of the chain.
    pub fn check(&self, chain_id: &[u8; 32]) -> Result<(), CertificateError> {
        if self.chain_id != *chain_id {
            return Err(CertificateError::WrongChain);
        }
        if !self.names_cold_keys_identity() {
            return Err(CertificateError::ColdKeyNotIdentity);
        }
        if !hot_key_is_usable(&self.hot_key) {
            return Err(CertificateError::UnusableHotKey);
        }
        if !self.cold_key.verify_tagged(CONTEXT, &self.signed_bytes(), self.cold_signature.as_bytes()) {
            return Err(CertificateError::BadColdSignature);
        }
        Ok(())
    }

    /// What the certificate puts in force once published.
    pub fn published(&self) -> PublishedHotKey {
        PublishedHotKey { key_version: self.key_version, hot_key: self.hot_key.clone() }
    }
}

/// The version rule (D5), decided here alone: a certificate of `key_version` replaces `in_force`,
/// the version in force for its identity (`None` when it has none), only if it is above it.
/// Versions may skip.
///
/// Blocks and templates refuse a certificate this rejects (zebra-state's
/// `check::check_hot_key_version`), and so does the mempool, against the version in force at the
/// tip and against a certificate for the identity it already holds. The finalized state writes a
/// certificate only where this accepts it, as it does not validate a checkpointed block; the
/// non-finalized chain takes every certificate of a block it was handed, which validation passed.
pub fn supersedes(key_version: u64, in_force: Option<u64>) -> bool {
    in_force.is_none_or(|in_force| key_version > in_force)
}

/// Whether a roster may name `key`: its Ed25519 part (the whole of an Ed25519 key, a hybrid
/// key's Ed25519 half) must decode and must not be small order, or no vote could verify under
/// it, or anyone could make that part's signature. Any bytes are an ML-DSA-44 key.
pub fn hot_key_is_usable(key: &PublicKey) -> bool {
    let ed25519 = key.ed25519_part();
    ed25519_zebra::VerificationKey::try_from(ed25519).is_ok() && !PubKeyID(ed25519).is_small_order()
}

impl PartialOrd for HotKeyCertificate {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// By bytes, so that staking actions, which derive their order, keep one.
impl Ord for HotKeyCertificate {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.to_bytes().cmp(&other.to_bytes())
    }
}

impl core::fmt::Debug for HotKeyCertificate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HotKeyCertificate")
            .field("chain_id", &hex::encode(self.chain_id))
            .field("identity", &PubKeyID(self.identity))
            .field("key_version", &self.key_version)
            .field("hot_key", &self.hot_key)
            .field("cold_key", &self.cold_key)
            .field("cold_signature", &self.cold_signature)
            .finish()
    }
}

/// JSON: each key and the signature as hex of its tagged bytes, the identity as a [PubKeyID] is
/// shown, and the chain id in stored order.
impl serde::Serialize for HotKeyCertificate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("HotKeyCertificate", 6)?;
        s.serialize_field("chain_id", &hex::encode(self.chain_id))?;
        s.serialize_field("identity", &std::format!("{}", PubKeyID(self.identity)))?;
        s.serialize_field("key_version", &self.key_version)?;
        s.serialize_field("hot_key", &hex::encode(self.hot_key.to_bytes()))?;
        s.serialize_field("cold_key", &hex::encode(self.cold_key.to_bytes()))?;
        s.serialize_field("cold_signature", &hex::encode(self.cold_signature.as_bytes()))?;
        s.end()
    }
}

impl PublishedHotKey {
    /// `key_version` (u64 big-endian, so stored rows sort by it), then the tagged key.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&self.key_version.to_be_bytes());
        bytes.extend_from_slice(&self.hot_key.to_bytes());
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<PublishedHotKey> {
        let (version, key) = bytes.split_at_checked(8)?;
        Some(PublishedHotKey {
            key_version: u64::from_be_bytes(version.try_into().ok()?),
            hot_key: PublicKey::from_bytes(key)?,
        })
    }
}

/// The seed a node's hot keys derive from: version `v` is
/// `SecretKey::derive(NODE_HOT_KEY_SCHEME, &seed, v)` (PoC shortcut S5: the node holds its keys).
/// One seed gives both halves of every version's hybrid key (`SecretKey::derive`).
pub fn node_hot_key_seed(node_secret: &[u8; 32]) -> [u8; 32] {
    let mut seed = [0; 32];
    scheme::derive(HOT_SEED_CONTEXT, node_secret, &mut seed);
    seed
}

/// The BLAKE3 key-derivation context of [`node_hot_key_seed`].
pub const HOT_SEED_CONTEXT: &str = "Crosslink hot seed v1";
/// The BLAKE3 key-derivation context of the seed [`node_cold_key`] derives from.
pub const COLD_SEED_CONTEXT: &str = "Crosslink cold seed v1";

/// The scheme of a node's hot keys: the hybrid of Ed25519 and ML-DSA-44.
pub const NODE_HOT_KEY_SCHEME: Scheme = Scheme::MlDsa44Ed25519;

/// The scheme of a node's cold key.
// TODO (PQ I3): BLINCS, which the node only verifies.
pub const NODE_COLD_KEY_SCHEME: Scheme = Scheme::Ed25519;

/// A node's cold key, from its secret: its identity is the hash of this key (PoC shortcut S5: the
/// cold key lives on the node, not air-gapped).
pub fn node_cold_key(node_secret: &[u8; 32]) -> Result<SecretKey, scheme::Error> {
    let mut seed = [0; 32];
    scheme::derive(COLD_SEED_CONTEXT, node_secret, &mut seed);
    SecretKey::derive(NODE_COLD_KEY_SCHEME, &seed, 0)
}

/// For messages: a certificate's identity, version and hot key in a line.
pub fn describe(certificate: &HotKeyCertificate) -> String {
    std::format!(
        "identity {} version {} hot key {:?}",
        PubKeyID(certificate.identity),
        certificate.key_version,
        certificate.hot_key.scheme(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bft::scheme::{HybridPublicKey, HYBRID_PUBLIC_KEY_BYTES};

    const CHAIN: [u8; 32] = [9; 32];

    fn cold() -> SecretKey {
        SecretKey::derive(Scheme::Ed25519, &[3; 32], 0).unwrap()
    }

    fn hot(version: u32) -> PublicKey {
        SecretKey::derive(Scheme::Ed25519, &[4; 32], version).unwrap().public_key()
    }

    fn certificate() -> HotKeyCertificate {
        let cold = cold();
        HotKeyCertificate::sign(CHAIN, identity_of(&cold.public_key()), 2, hot(2), &cold).unwrap()
    }

    #[test]
    fn a_certificate_reads_back_and_checks() {
        let certificate = certificate();
        let bytes = certificate.to_bytes();
        assert_eq!(bytes.len(), 1 + 32 + 32 + 8 + 33 + 33 + 65);
        assert_eq!(HotKeyCertificate::from_bytes(&bytes), Some(certificate.clone()));
        assert_eq!(certificate.check(&CHAIN), Ok(()));
        assert_eq!(certificate.check(&[8; 32]), Err(CertificateError::WrongChain));
        assert_eq!(HotKeyCertificate::from_bytes(&bytes[..bytes.len() - 1]), None, "short");
        let mut long = bytes.clone();
        long.push(0);
        assert_eq!(HotKeyCertificate::from_bytes(&long), None, "long");
        let mut format = bytes.clone();
        format[0] = 2;
        assert_eq!(HotKeyCertificate::from_bytes(&format), None, "unknown format");
    }

    #[test]
    fn each_signed_field_is_bound() {
        let certificate = certificate();
        let mut version = certificate.clone();
        version.key_version = 3;
        assert_eq!(version.check(&CHAIN), Err(CertificateError::BadColdSignature));
        let mut key = certificate.clone();
        key.hot_key = hot(3);
        assert_eq!(key.check(&CHAIN), Err(CertificateError::BadColdSignature));
        let mut chain = certificate.clone();
        chain.chain_id = [8; 32];
        assert_eq!(chain.check(&[8; 32]), Err(CertificateError::BadColdSignature));
        let mut signature = certificate.clone();
        signature.cold_signature.body_mut()[0] ^= 1;
        assert_eq!(signature.check(&CHAIN), Err(CertificateError::BadColdSignature));
    }

    /// An identity is the hash of its cold key and nothing else: an Ed25519 cold key whose own
    /// bytes are named as the identity certifies nothing.
    #[test]
    fn only_the_cold_keys_hash_is_its_identity() {
        let cold = cold();
        let PublicKey::Ed25519(key_bytes) = cold.public_key() else { unreachable!() };
        let certificate = HotKeyCertificate::sign(CHAIN, key_bytes, 1, hot(1), &cold).unwrap();
        assert_eq!(certificate.check(&CHAIN), Err(CertificateError::ColdKeyNotIdentity));
        let other = HotKeyCertificate::sign(CHAIN, [5; 32], 1, hot(1), &cold).unwrap();
        assert_eq!(other.check(&CHAIN), Err(CertificateError::ColdKeyNotIdentity));
    }

    #[test]
    fn an_unusable_hot_key_is_refused() {
        let cold = cold();
        let identity = identity_of(&cold.public_key());
        // The identity point is small order: anyone can sign for it.
        let mut identity_point = [0u8; 32];
        identity_point[0] = 1;
        let small = HotKeyCertificate::sign(CHAIN, identity, 1, PublicKey::Ed25519(identity_point), &cold).unwrap();
        assert_eq!(small.check(&CHAIN), Err(CertificateError::UnusableHotKey));
    }

    /// A hybrid hot key is certified like any other, and its Ed25519 half is held to the rule an
    /// Ed25519 hot key is: the identity point, small order, is refused.
    #[test]
    fn a_hybrid_hot_key_is_certified_and_its_ed25519_half_must_be_usable() {
        let cold = cold();
        let identity = identity_of(&cold.public_key());
        let hot = SecretKey::derive(Scheme::MlDsa44Ed25519, &[4; 32], 1).unwrap().public_key();
        let certificate = HotKeyCertificate::sign(CHAIN, identity, 1, hot.clone(), &cold).unwrap();
        assert_eq!(certificate.check(&CHAIN), Ok(()));
        assert_eq!(certificate.to_bytes().len(), 1 + 32 + 32 + 8 + (1 + HYBRID_PUBLIC_KEY_BYTES) + 33 + 65);
        assert_eq!(HotKeyCertificate::from_bytes(&certificate.to_bytes()), Some(certificate));
        let PublicKey::MlDsa44Ed25519(key) = hot else { unreachable!() };
        let mut bytes = *key.as_bytes();
        bytes[HYBRID_PUBLIC_KEY_BYTES - 32..].fill(0);
        bytes[HYBRID_PUBLIC_KEY_BYTES - 32] = 1;
        let small = PublicKey::MlDsa44Ed25519(HybridPublicKey::from_bytes(bytes));
        let small = HotKeyCertificate::sign(CHAIN, identity, 1, small, &cold).unwrap();
        assert_eq!(small.check(&CHAIN), Err(CertificateError::UnusableHotKey));
    }

    #[test]
    fn a_published_key_reads_back() {
        let published = certificate().published();
        assert_eq!(PublishedHotKey::from_bytes(&published.to_bytes()), Some(published.clone()));
        assert_eq!(&published.to_bytes()[..8], &2u64.to_be_bytes());
        assert_eq!(PublishedHotKey::from_bytes(&published.to_bytes()[..40]), None);
    }

    /// Known answer: the certificate's bytes are consensus data. Ed25519 signs deterministically,
    /// so the cold signature is pinned too. Recorded from the code: the keys, the identity and the
    /// signature all come from BLAKE3 derivations that `scheme`'s tests hold to BLAKE3's published
    /// vectors and to the reference `blake3` crate.
    #[test]
    fn certificate_bytes_are_pinned() {
        assert_eq!(hex::encode(certificate().to_bytes()), "01090909090909090909090909090909090909090909090909090909090909090930cc978dd331d0ec317cd92c56f8a671a72693b720b42bdd0fe8ff90727ecb03020000000000000001c4d6166b8e2e58f1e04a826016bf1bf9d13812c8c8b9c0223c28f8b2f826fd5901e2c5b550f662738204f593d4fce29013aa32c86890384ff3880349b803c477b701dd750b22820d7467bca896b89e997de4fe63bb24e76ee198047b303bbd8b5cd146cd7e70ae1854f8cd83c62af7e4fcbe5b1270bfa70b170ead50b7d49eac9f0d");
    }
}
