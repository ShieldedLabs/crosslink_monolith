//! Hot-key certificates (post-quantum plan, "Hot-key certificates and rotation"). A finalizer's
//! identity comes from its cold key, which signs rarely; day-to-day it signs with a hot key that
//! the cold key certifies, with a version. A certificate is published as a PoW staking action
//! (`StakingAction::PublishHotKey`), and the roster built from the first snapshot at or after the
//! block that carries it names the new hot key: validity is a function of (identity, height).
//!
//! The certificate authorizes itself: it carries the cold key and the intent commitment, from
//! which anyone derives the identity it speaks for ([`HotKeyCertificate::identity`]), so it carries
//! no identity, no bond key and no bond signature.

use std::io::{self, Read, Write};
use std::string::String;
use std::vec::Vec;

use super::identity::{cold_key_hash, identity_of};
use super::scheme::{self, ColdPublicKey, ColdSignature, PublicKey, Scheme};
use super::{PubKeyID, PubKeyIDExt};

#[cfg(any(test, feature = "blincs-signing"))]
use super::scheme::ColdSecretKey;

/// The context the cold key signs a certificate under.
pub const CONTEXT: &[u8] = b"Crosslink/hot-key-cert/v1";

/// The certificate format's first byte.
pub const FORMAT: u8 = 1;

/// A cold key's statement that `hot_key` is its identity's hot key from `key_version` on, on the
/// chain whose genesis block hash is `chain_id`. The identity is not carried: it is
/// [`identity_of`] the chain, the cold key's hash and `intent_commitment`.
///
/// Bytes: `FORMAT`, `chain_id` (32), `key_version` (u64 LE), `hot_key` (tagged), `cold_key`
/// (tagged), `intent_commitment` (32), `cold_signature` (tagged). The cold signature covers every
/// byte before it, under [`CONTEXT`].
#[derive(Clone, PartialEq, Eq)]
pub struct HotKeyCertificate {
    pub chain_id: [u8; 32],
    pub key_version: u64,
    pub hot_key: PublicKey,
    pub cold_key: ColdPublicKey,
    /// `c`, the commitment to the identity's intent secret (`identity::intent_commitment`).
    pub intent_commitment: [u8; 32],
    pub cold_signature: ColdSignature,
}

/// A hot-key certificate before its cold signature: what any custody of the cold key is asked to
/// sign ([`UnsignedHotKeyCertificate::bytes_to_sign`], under [`CONTEXT`]) and what that signature
/// completes ([`UnsignedHotKeyCertificate::assemble`]). Its bytes are the certificate's up to the
/// cold signature, which are also the bytes signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsignedHotKeyCertificate {
    pub chain_id: [u8; 32],
    pub key_version: u64,
    pub hot_key: PublicKey,
    pub cold_key: ColdPublicKey,
    pub intent_commitment: [u8; 32],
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
    /// The cold key did not sign it.
    BadColdSignature,
    /// Its hot key is not of [`NODE_HOT_KEY_SCHEME`], or no signature can verify under it, or
    /// anyone can make one that does.
    UnusableHotKey,
}

impl core::fmt::Display for CertificateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            CertificateError::WrongChain => "it names another chain",
            CertificateError::BadColdSignature => "its cold signature does not verify",
            CertificateError::UnusableHotKey => "its hot key is unusable",
        })
    }
}

/// Reads one tagged field, its length from its tag; `what` names the field in an error.
pub(super) fn read_tagged<R: Read>(mut reader: R, len_of: fn(u8) -> Option<usize>, what: &str) -> io::Result<Vec<u8>> {
    let mut tag = [0u8; 1];
    reader.read_exact(&mut tag)?;
    let len = len_of(tag[0])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown scheme tag {} in {what}", tag[0])))?;
    let mut bytes = std::vec![0u8; len];
    bytes[0] = tag[0];
    reader.read_exact(&mut bytes[1..])?;
    Ok(bytes)
}

impl UnsignedHotKeyCertificate {
    /// The bytes the cold key signs, under [`CONTEXT`]: `FORMAT`, `chain_id` (32), `key_version`
    /// (u64 LE), `hot_key` (tagged), `cold_key` (tagged), `intent_commitment` (32).
    pub fn bytes_to_sign(&self) -> Vec<u8> {
        let (hot, cold) = (self.hot_key.to_bytes(), self.cold_key.to_bytes());
        let mut bytes = Vec::with_capacity(1 + 32 + 8 + hot.len() + cold.len() + 32);
        bytes.push(FORMAT);
        bytes.extend_from_slice(&self.chain_id);
        bytes.extend_from_slice(&self.key_version.to_le_bytes());
        bytes.extend_from_slice(&hot);
        bytes.extend_from_slice(&cold);
        bytes.extend_from_slice(&self.intent_commitment);
        bytes
    }

    /// The identity the certificate will speak for: [`identity_of`] its chain, its cold key's
    /// hash and its intent commitment.
    pub fn identity(&self) -> [u8; 32] {
        identity_of(&self.chain_id, &cold_key_hash(&self.cold_key), &self.intent_commitment)
    }

    /// The certificate these parts and `cold_signature` make. It checks nothing:
    /// [`HotKeyCertificate::check`] says whether the signature is the cold key's.
    pub fn assemble(self, cold_signature: ColdSignature) -> HotKeyCertificate {
        let UnsignedHotKeyCertificate { chain_id, key_version, hot_key, cold_key, intent_commitment } = self;
        HotKeyCertificate { chain_id, key_version, hot_key, cold_key, intent_commitment, cold_signature }
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_all(&self.bytes_to_sign())
    }

    /// Reads the parts' bytes ([`UnsignedHotKeyCertificate::bytes_to_sign`]). Structural only.
    pub fn read<R: Read>(mut reader: R) -> io::Result<UnsignedHotKeyCertificate> {
        let mut format = [0u8; 1];
        reader.read_exact(&mut format)?;
        if format[0] != FORMAT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown hot-key certificate format {}", format[0])));
        }
        let mut chain_id = [0u8; 32];
        let mut key_version = [0u8; 8];
        reader.read_exact(&mut chain_id)?;
        reader.read_exact(&mut key_version)?;
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, std::format!("invalid {what} in a hot-key certificate"));
        let hot_key = PublicKey::from_bytes(&read_tagged(&mut reader, Scheme::tagged_public_key_len, "a hot-key certificate's hot key")?).ok_or_else(|| invalid("hot key"))?;
        let cold_key = ColdPublicKey::from_bytes(&read_tagged(&mut reader, ColdPublicKey::tagged_len, "a hot-key certificate's cold key")?).ok_or_else(|| invalid("cold key"))?;
        let mut intent_commitment = [0u8; 32];
        reader.read_exact(&mut intent_commitment)?;
        Ok(UnsignedHotKeyCertificate { chain_id, key_version: u64::from_le_bytes(key_version), hot_key, cold_key, intent_commitment })
    }
}

impl HotKeyCertificate {
    /// The bytes the cold key signs, under [`CONTEXT`], to certify `hot_key` as version
    /// `key_version` on the chain `chain_id` for the identity of `cold_key` and
    /// `intent_commitment` ([`UnsignedHotKeyCertificate::bytes_to_sign`]).
    pub fn bytes_to_sign(chain_id: &[u8; 32], key_version: u64, hot_key: &PublicKey, cold_key: &ColdPublicKey, intent_commitment: &[u8; 32]) -> Vec<u8> {
        UnsignedHotKeyCertificate { chain_id: *chain_id, key_version, hot_key: hot_key.clone(), cold_key: *cold_key, intent_commitment: *intent_commitment }
            .bytes_to_sign()
    }

    /// The certificate `cold` signs for its identity's `hot_key` of `key_version`, with its salt
    /// state in the file `salt` (`ColdSecretKey::sign`).
    #[cfg(any(test, feature = "blincs-signing"))]
    pub fn sign(
        chain_id: [u8; 32],
        key_version: u64,
        hot_key: PublicKey,
        cold: &ColdSecretKey,
        intent_commitment: [u8; 32],
        salt: &std::path::Path,
    ) -> Result<HotKeyCertificate, scheme::Error> {
        let unsigned = UnsignedHotKeyCertificate { chain_id, key_version, hot_key, cold_key: cold.public_key(), intent_commitment };
        let cold_signature = cold.sign(salt, CONTEXT, &unsigned.bytes_to_sign())?;
        Ok(unsigned.assemble(cold_signature))
    }

    /// The certificate without its cold signature.
    pub fn unsigned(&self) -> UnsignedHotKeyCertificate {
        UnsignedHotKeyCertificate {
            chain_id: self.chain_id,
            key_version: self.key_version,
            hot_key: self.hot_key.clone(),
            cold_key: self.cold_key,
            intent_commitment: self.intent_commitment,
        }
    }

    /// The bytes the cold signature covers.
    pub fn signed_bytes(&self) -> Vec<u8> {
        self.unsigned().bytes_to_sign()
    }

    /// The identity the certificate speaks for: [`identity_of`] its chain, its cold key's hash
    /// and its intent commitment.
    pub fn identity(&self) -> [u8; 32] {
        identity_of(&self.chain_id, &cold_key_hash(&self.cold_key), &self.intent_commitment)
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_all(&self.signed_bytes())?;
        writer.write_all(&self.cold_signature.to_bytes())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes).expect("writing to a Vec never fails");
        bytes
    }

    /// Reads a certificate's bytes. Structural only: [`HotKeyCertificate::check`] says whether
    /// it is one a chain accepts.
    pub fn read<R: Read>(mut reader: R) -> io::Result<HotKeyCertificate> {
        let unsigned = UnsignedHotKeyCertificate::read(&mut reader)?;
        let cold_signature = ColdSignature::from_bytes(&read_tagged(&mut reader, ColdSignature::tagged_len, "a hot-key certificate's cold signature")?)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid cold signature in a hot-key certificate"))?;
        Ok(unsigned.assemble(cold_signature))
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<HotKeyCertificate> {
        let mut reader = bytes;
        let certificate = HotKeyCertificate::read(&mut reader).ok()?;
        reader.is_empty().then_some(certificate)
    }

    /// The rules a certificate meets on its own, for a chain whose genesis block hash is
    /// `chain_id`. Whether its version is above the one in force is a rule of the chain.
    pub fn check(&self, chain_id: &[u8; 32]) -> Result<(), CertificateError> {
        if self.chain_id != *chain_id {
            return Err(CertificateError::WrongChain);
        }
        if !hot_key_is_usable(&self.hot_key) {
            return Err(CertificateError::UnusableHotKey);
        }
        if !self.cold_key.verify(CONTEXT, &self.signed_bytes(), &self.cold_signature) {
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

/// Whether a roster may name `key`: it must be of [`NODE_HOT_KEY_SCHEME`]. Any 48 bytes are a
/// BLINCS key. A hybrid key's Ed25519 half must decode and must not be small order, or no vote
/// could verify under it, or anyone could make that half's signature; any bytes are an ML-DSA-44
/// key. Ed25519 alone is refused in every build: it gives no post-quantum security.
pub fn hot_key_is_usable(key: &PublicKey) -> bool {
    key.scheme() == NODE_HOT_KEY_SCHEME
        && match key {
            PublicKey::Ed25519(_) => false,
            PublicKey::Blincs(_) => true,
            PublicKey::MlDsa44Ed25519(key) => {
                let ed25519 = key.ed25519();
                ed25519_zebra::VerificationKey::try_from(ed25519).is_ok() && !PubKeyID(ed25519).is_small_order()
            }
        }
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
            .field("identity", &PubKeyID(self.identity()))
            .field("key_version", &self.key_version)
            .field("hot_key", &self.hot_key)
            .field("cold_key", &self.cold_key)
            .field("intent_commitment", &hex::encode(self.intent_commitment))
            .field("cold_signature", &self.cold_signature)
            .finish()
    }
}

/// JSON: each key and the signature as hex of its tagged bytes, the derived identity as a
/// [PubKeyID] is shown, and the chain id and intent commitment in stored order.
impl serde::Serialize for HotKeyCertificate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("HotKeyCertificate", 7)?;
        s.serialize_field("chain_id", &hex::encode(self.chain_id))?;
        s.serialize_field("identity", &std::format!("{}", PubKeyID(self.identity())))?;
        s.serialize_field("key_version", &self.key_version)?;
        s.serialize_field("hot_key", &hex::encode(self.hot_key.to_bytes()))?;
        s.serialize_field("cold_key", &hex::encode(self.cold_key.to_bytes()))?;
        s.serialize_field("intent_commitment", &hex::encode(self.intent_commitment))?;
        s.serialize_field("cold_signature", &hex::encode(self.cold_signature.to_bytes()))?;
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
/// One seed gives every version's key, both halves of a hybrid one (`SecretKey::derive`).
pub fn node_hot_key_seed(node_secret: &[u8; 32]) -> [u8; 32] {
    let mut seed = [0; 32];
    scheme::derive(HOT_SEED_CONTEXT, node_secret, &mut seed);
    seed
}

/// The BLAKE3 key-derivation context of [`node_hot_key_seed`].
pub const HOT_SEED_CONTEXT: &str = "Crosslink hot seed v1";
/// The BLAKE3 key-derivation context of [`node_cold_seed`].
pub const COLD_SEED_CONTEXT: &str = "Crosslink cold seed v1";

/// The scheme of a node's hot keys, the only one a certificate may name ([`hot_key_is_usable`]):
/// BLINCS, whose signatures `pq-fat-pointer` can prove, or with the feature
/// `expensive-signatures` the hybrid of Ed25519 and ML-DSA-44, which it cannot. Every node of a
/// network is built with the same one: each refuses the other's certificates, and so its blocks.
pub const NODE_HOT_KEY_SCHEME: Scheme =
    if cfg!(feature = "expensive-signatures") { Scheme::MlDsa44Ed25519 } else { Scheme::Blincs };

/// A node's cold seed, from its secret (PoC shortcut S5: the cold key lives on the node, not
/// air-gapped). The BLINCS cold key and the intent secret derive from it.
pub fn node_cold_seed(node_secret: &[u8; 32]) -> [u8; 32] {
    let mut seed = [0; 32];
    scheme::derive(COLD_SEED_CONTEXT, node_secret, &mut seed);
    seed
}

/// A node's BLINCS cold key, from its secret's cold seed ([`node_cold_seed`]).
#[cfg(any(test, feature = "blincs-signing"))]
pub fn node_cold_key(node_secret: &[u8; 32]) -> ColdSecretKey {
    ColdSecretKey::from_cold_seed(&node_cold_seed(node_secret))
}

/// For messages: a certificate's identity, version and hot key in a line.
pub fn describe(certificate: &HotKeyCertificate) -> String {
    std::format!(
        "identity {} version {} hot key {:?}",
        PubKeyID(certificate.identity()),
        certificate.key_version,
        certificate.hot_key.scheme(),
    )
}

#[cfg(test)]
mod tests;
