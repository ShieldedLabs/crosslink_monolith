//! D28's signing keys and signatures, through `zcash_primitives::bft::scheme`.
//!
//! A roster member is an identity with one hot key of a stated version. A node holds its
//! identity's hot keys ([`HotKeys`]): it signs with the version its roster entry names and, when
//! the host's best chain has published a newer one, co-signs with that too. Every signature binds a context naming what it
//! signs, so a vote's signature is never a proposal's or a hello's.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use zcash_primitives::bft::scheme::{
    self, KeySpec, MAX_TAGGED_SIGNATURE_BYTES, PublicKey, Scheme, SecretKey,
};

use super::{Error, Id, Member, Result};

/// What each D28 signature signs. A co-signature signs the same message under its context with
/// `/cosign` appended, so neither can stand in for the other.
pub mod context {
    /// The chain verifies precommits under this context in certificates.
    pub const VOTE: &[u8] = zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT;
    pub const VOTE_COSIGN: &[u8] = b"Crosslink/D28/vote/v1/cosign";
    pub const ENTER: &[u8] = b"Crosslink/D28/enter/v1";
    pub const ENTER_COSIGN: &[u8] = b"Crosslink/D28/enter/v1/cosign";
    pub const PROPOSAL: &[u8] = b"Crosslink/D28/proposal/v1";
    pub const PROPOSAL_COSIGN: &[u8] = b"Crosslink/D28/proposal/v1/cosign";
    pub const MERKLE_PROPOSER: &[u8] = b"Crosslink/D28/merkle-proposer/v1";
    pub const MERKLE_HOLDER: &[u8] = b"Crosslink/D28/merkle-holder/v1";
    pub const HELLO: &[u8] = b"Crosslink/D28/hello/v1";
}

/// A tagged signature in a buffer as long as the longest this build can verify, zero after its
/// end. Fixed-size so that votes and headers stay `Copy` and their durable slots stay bounded, at
/// the cost of about 7.8 KB a signature with Bonsai (PoC shortcut S1).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sig([u8; MAX_TAGGED_SIGNATURE_BYTES]);

impl Sig {
    /// The signature in `bytes`, if they are exactly one tagged signature this build can hold.
    pub fn from_tagged(bytes: &[u8]) -> Option<Sig> {
        let len = Scheme::tagged_signature_len(*bytes.first()?)?;
        if bytes.len() != len || len > MAX_TAGGED_SIGNATURE_BYTES {
            return None;
        }
        let mut sig = [0; MAX_TAGGED_SIGNATURE_BYTES];
        sig[..len].copy_from_slice(bytes);
        Some(Sig(sig))
    }

    /// An Ed25519 signature of these bytes.
    pub fn ed25519(bytes: [u8; 64]) -> Sig {
        let mut sig = [0; MAX_TAGGED_SIGNATURE_BYTES];
        sig[0] = Scheme::Ed25519 as u8;
        sig[1..65].copy_from_slice(&bytes);
        Sig(sig)
    }

    /// The tag, then the signature.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0[..self.len()]
    }

    pub fn len(&self) -> usize {
        Scheme::tagged_signature_len(self.0[0]).expect("checked on construction")
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn scheme(&self) -> Scheme {
        Scheme::from_tag(self.0[0]).expect("checked on construction")
    }

    /// Whether `key` signed `message` in `context`.
    pub fn verify(&self, key: &PublicKey, context: &[u8], message: &[u8]) -> bool {
        key.verify_tagged(context, message, self.as_bytes())
    }
}

/// Indexes the signature's bytes after its tag, so changing one keeps it a signature of its
/// scheme that fails to verify.
impl std::ops::Index<usize> for Sig {
    type Output = u8;
    fn index(&self, i: usize) -> &u8 {
        &self.as_bytes()[1..][i]
    }
}
impl std::ops::IndexMut<usize> for Sig {
    fn index_mut(&mut self, i: usize) -> &mut u8 {
        let len = self.len();
        &mut self.0[1..len][i]
    }
}

impl std::fmt::Debug for Sig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sig({:?}, {})", self.scheme(), hex::encode(&self.0[1..9]))
    }
}

/// A co-signature by the signer's newest hot key, carried beside the signature its roster entry
/// names while the roster has yet to name the newer key. Certificates never carry it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CoSig {
    pub key_version: u64,
    pub signature: Sig,
}

/// The newest hot key each identity has published on the host's best chain, which the host sets
/// as its tip moves: what co-signatures are checked against. Nothing is gossiped and nothing is
/// refused for lacking a co-signature (PoC shortcut S7).
static PUBLISHED_HOT_KEYS: std::sync::LazyLock<std::sync::RwLock<std::collections::HashMap<Id, (u64, PublicKey)>>> =
    std::sync::LazyLock::new(Default::default);
static COSIGNATURES_VERIFIED: AtomicU64 = AtomicU64::new(0);
static COSIGNATURES_STRIPPED: AtomicU64 = AtomicU64::new(0);

/// Sets the newest hot key each identity has published, replacing what was set before.
pub fn set_published_hot_keys(keys: impl IntoIterator<Item = (Id, u64, PublicKey)>) {
    let keys = keys.into_iter().map(|(identity, version, key)| (identity, (version, key))).collect();
    *PUBLISHED_HOT_KEYS.write().unwrap() = keys;
}

/// How many co-signatures have verified under a published key, in this process.
pub fn cosignatures_verified() -> u64 {
    COSIGNATURES_VERIFIED.load(Ordering::Relaxed)
}

/// How many received co-signatures were dropped for not verifying under a published key, in this
/// process.
pub fn cosignatures_stripped() -> u64 {
    COSIGNATURES_STRIPPED.load(Ordering::Relaxed)
}

/// The heights kept for each identity in [`VOTES_VERIFIED`].
const VOTES_VERIFIED_KEPT: usize = 64;
/// For each identity, the latest heights at which one of its votes verified in this process under
/// the key its roster entry names, each with that key's version (oldest first). A measurement
/// only: what a run reads to see each member's votes reach this node at every height, whichever
/// precommits a certificate happened to keep.
static VOTES_VERIFIED: std::sync::LazyLock<Mutex<std::collections::HashMap<Id, std::collections::VecDeque<(u64, u64)>>>> =
    std::sync::LazyLock::new(Default::default);

pub(super) fn note_vote_verified(member: &Member, height: u64) {
    let mut verified = VOTES_VERIFIED.lock().unwrap();
    let heights = verified.entry(member.identity).or_default();
    if !heights.contains(&(height, member.key_version)) {
        if heights.len() == VOTES_VERIFIED_KEPT {
            heights.pop_front();
        }
        heights.push_back((height, member.key_version));
    }
}

/// Each identity a vote of which verified at `height` in this process, with the version of the
/// hot key it verified under (the highest, if more than one did), in no particular order. Only
/// recent heights are kept.
pub fn votes_verified_at(height: u64) -> Vec<(Id, u64)> {
    let verified = VOTES_VERIFIED.lock().unwrap();
    verified
        .iter()
        .filter_map(|(identity, heights)| {
            heights.iter().filter(|(h, _)| *h == height).map(|(_, version)| *version).max().map(|version| (*identity, version))
        })
        .collect()
}

/// `cosig`, if it verifies for `member` (see [`CoSig::verify_for`]); otherwise none, counted.
pub(super) fn kept_cosig(cosig: Option<CoSig>, member: Option<&Member>, context: &[u8], message: &[u8]) -> Option<CoSig> {
    let cosig = cosig?;
    if member.is_some_and(|member| cosig.verify_for(member, context, message)) {
        Some(cosig)
    } else {
        COSIGNATURES_STRIPPED.fetch_add(1, Ordering::Relaxed);
        None
    }
}

impl CoSig {
    /// Whether this co-signature is worth keeping beside `member`'s signature on `message`: its
    /// version is newer than the one `member`'s roster entry names, it is the version `member`'s
    /// identity last published, and that published key made it under `context`. The signature
    /// does not cover the co-signature, so a relay can change, add or drop one at will: one that
    /// fails is dropped, and never decides whether what carried it is valid.
    pub fn verify_for(&self, member: &Member, context: &[u8], message: &[u8]) -> bool {
        if self.key_version <= member.key_version {
            return false;
        }
        let published = PUBLISHED_HOT_KEYS.read().unwrap().get(&member.identity).cloned();
        match published {
            Some((version, key)) if version == self.key_version => {
                let verified = self.signature.verify(&key, context, message);
                if verified {
                    COSIGNATURES_VERIFIED.fetch_add(1, Ordering::Relaxed);
                }
                verified
            }
            _ => false,
        }
    }
}

struct Inner {
    identity: Id,
    /// Where keys of versions not yet held come from.
    seed: Option<(KeySpec, [u8; 32])>,
    /// Each version's secret key, derived on first use: deriving a Bonsai key takes about 28 ms.
    keys: Mutex<Vec<(u64, Arc<SecretKey>, PublicKey)>>,
    /// The version these keys hold before any certificate: what `newest` falls back to.
    base: u64,
    newest: AtomicU64,
    signed: AtomicU64,
    signing_nanos: AtomicU64,
    /// The version the last signature made as a roster member was made with, and how many
    /// co-signatures these keys have made: what a run watches a rotation by.
    signed_as_version: AtomicU64,
    cosigned: AtomicU64,
    /// One more than the version `warn_unheld` last warned of; zero before any.
    unheld_warned: AtomicU64,
}

/// One identity's hot keys, by version. Cheap to clone: clones share keys and counters.
#[derive(Clone)]
pub struct HotKeys(Arc<Inner>);

impl HotKeys {
    /// A legacy identity: the Ed25519 key's own bytes are the identity, and the key is its
    /// version 0 (PoC shortcut S4).
    pub fn legacy(key: SigningKey) -> HotKeys {
        let public: [u8; 32] = VerificationKeyBytes::from(&key).into();
        HotKeys::with_key(public, 0, SecretKey::Ed25519(key))
    }

    /// An identity holding one key, of version `key_version`.
    pub fn with_key(identity: Id, key_version: u64, key: SecretKey) -> HotKeys {
        let public = key.public_key();
        HotKeys(Arc::new(Inner {
            identity,
            seed: None,
            keys: Mutex::new(vec![(key_version, Arc::new(key), public)]),
            base: key_version,
            newest: AtomicU64::new(key_version),
            signed: AtomicU64::new(0),
            signing_nanos: AtomicU64::new(0),
            signed_as_version: AtomicU64::new(0),
            cosigned: AtomicU64::new(0),
            unheld_warned: AtomicU64::new(0),
        }))
    }

    /// A legacy identity that may move to newer hot keys: version 0 is its Ed25519 key, whose
    /// bytes are the identity (PoC shortcut S4), and version `v` from 1 is
    /// `SecretKey::derive(spec, seed, v)`, derived when first used.
    pub fn legacy_with_seed(key: SigningKey, spec: KeySpec, seed: [u8; 32]) -> HotKeys {
        let identity: [u8; 32] = VerificationKeyBytes::from(&key).into();
        let key = SecretKey::Ed25519(key);
        let public = key.public_key();
        HotKeys(Arc::new(Inner {
            identity,
            seed: Some((spec, seed)),
            keys: Mutex::new(vec![(0, Arc::new(key), public)]),
            base: 0,
            newest: AtomicU64::new(0),
            signed: AtomicU64::new(0),
            signing_nanos: AtomicU64::new(0),
            signed_as_version: AtomicU64::new(0),
            cosigned: AtomicU64::new(0),
            unheld_warned: AtomicU64::new(0),
        }))
    }

    /// An identity whose version-`v` key is `SecretKey::derive(spec, seed, v)`, derived when
    /// first used. `newest` is the version it co-signs with until [`HotKeys::follow_published`]
    /// says otherwise, and the one that falls back to.
    pub fn derived(identity: Id, spec: KeySpec, seed: [u8; 32], newest: u64) -> HotKeys {
        HotKeys(Arc::new(Inner {
            identity,
            seed: Some((spec, seed)),
            keys: Mutex::new(Vec::new()),
            base: newest,
            newest: AtomicU64::new(newest),
            signed: AtomicU64::new(0),
            signing_nanos: AtomicU64::new(0),
            signed_as_version: AtomicU64::new(0),
            cosigned: AtomicU64::new(0),
            unheld_warned: AtomicU64::new(0),
        }))
    }

    pub fn identity(&self) -> Id {
        self.0.identity
    }

    /// The version these keys co-sign with while the roster names an older one: the one the
    /// host's best chain last published for this identity (see [`HotKeys::follow_published`]).
    pub fn newest(&self) -> u64 {
        self.0.newest.load(Ordering::Acquire)
    }

    /// Makes the newest version the one `published` names when these keys derive the key it
    /// names, and otherwise the version these keys began with. The host passes what its best
    /// chain last published for this identity, as the chain moves: a certificate signed but not
    /// mined, or taken out by a reorg, names nothing here, so these keys co-sign only with a key
    /// a peer can check, and the newest falls back with the chain rather than only rising.
    /// Returns the version before, when it changed.
    pub fn follow_published(&self, published: Option<(u64, &PublicKey)>) -> Option<u64> {
        let version = match published {
            Some((version, key)) if self.public_key(version).as_ref() == Some(key) => version,
            _ => self.0.base,
        };
        let before = self.0.newest.swap(version, Ordering::AcqRel);
        (before != version).then_some(before)
    }

    /// How many signatures these keys have made. Nothing enforces a Bonsai key's budget (PoC
    /// shortcut S6); this is only counted.
    pub fn signatures(&self) -> u64 {
        self.0.signed.load(Ordering::Relaxed)
    }

    /// The version of the key the last signature as a roster member was made with.
    pub fn signed_as_version(&self) -> u64 {
        self.0.signed_as_version.load(Ordering::Relaxed)
    }

    /// How many co-signatures these keys have made.
    pub fn cosignatures(&self) -> u64 {
        self.0.cosigned.load(Ordering::Relaxed)
    }

    /// The wall time these keys have spent signing, deriving keys included.
    pub fn signing_time(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.0.signing_nanos.load(Ordering::Relaxed))
    }

    fn key(&self, version: u64) -> Option<(Arc<SecretKey>, PublicKey)> {
        let mut keys = self.0.keys.lock().unwrap();
        if let Some((_, key, public)) = keys.iter().find(|(v, ..)| *v == version) {
            return Some((key.clone(), public.clone()));
        }
        let (spec, seed) = self.0.seed?;
        let key = SecretKey::derive(spec, &seed, u32::try_from(version).ok()?).ok()?;
        let public = key.public_key();
        let key = Arc::new(key);
        keys.push((version, key.clone(), public.clone()));
        Some((key, public))
    }

    pub fn public_key(&self, version: u64) -> Option<PublicKey> {
        self.key(version).map(|(_, public)| public)
    }

    /// Whether these keys can sign as `member`: its identity, and the key its entry names.
    pub fn signs_as(&self, member: &Member) -> bool {
        member.identity == self.identity()
            && self.public_key(member.key_version).as_ref() == Some(&member.hot_key)
    }

    /// Warns, once for each version in a row, that the roster names this identity with a hot
    /// key these keys do not hold, so the node signs nothing: a build without `bonsai` derives
    /// other keys than the published ones, or the seed is not the one that certified the key.
    pub(super) fn warn_unheld(&self, member: &Member) {
        let warned = member.key_version.wrapping_add(1);
        if self.0.unheld_warned.swap(warned, Ordering::Relaxed) != warned {
            tracing::warn!(
                key_version = member.key_version,
                named = ?member.hot_key.scheme(),
                derived = ?self.public_key(member.key_version).map(|key| key.scheme()),
                "the roster names this node's identity with a hot key it does not hold: it signs nothing until a roster names one it holds",
            );
        }
    }

    pub fn sign(&self, version: u64, context: &[u8], message: &[u8]) -> Result<Sig> {
        let started = std::time::Instant::now();
        let (key, _) = self.key(version).ok_or(Error::Invalid)?;
        let signature = key.sign(context, message).map_err(|_| Error::Invalid)?;
        self.0.signed.fetch_add(1, Ordering::Relaxed);
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.0.signing_nanos.fetch_add(nanos, Ordering::Relaxed);
        Sig::from_tagged(&signature.to_bytes()).ok_or(Error::Invalid)
    }

    /// Signs as `member` with the key its entry names, and co-signs with the newest key when that
    /// is newer.
    pub fn sign_as(
        &self,
        member: &Member,
        context: &[u8],
        cosign_context: &[u8],
        message: &[u8],
    ) -> Result<(Sig, Option<CoSig>)> {
        if !self.signs_as(member) {
            return Err(Error::Invalid);
        }
        let signature = self.sign(member.key_version, context, message)?;
        self.0.signed_as_version.store(member.key_version, Ordering::Relaxed);
        let newest = self.newest();
        let cosig = if newest > member.key_version {
            self.0.cosigned.fetch_add(1, Ordering::Relaxed);
            Some(CoSig {
                key_version: newest,
                signature: self.sign(newest, cosign_context, message)?,
            })
        } else {
            None
        };
        Ok((signature, cosig))
    }
}

impl From<SigningKey> for HotKeys {
    fn from(key: SigningKey) -> HotKeys {
        HotKeys::legacy(key)
    }
}

impl From<&SigningKey> for HotKeys {
    fn from(key: &SigningKey) -> HotKeys {
        HotKeys::legacy(key.clone())
    }
}

impl From<&HotKeys> for HotKeys {
    fn from(keys: &HotKeys) -> HotKeys {
        keys.clone()
    }
}

impl std::fmt::Debug for HotKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HotKeys({}, newest {})", hex::encode(self.identity()), self.newest())
    }
}

impl Member {
    /// A legacy member: its Ed25519 key is its identity and its version-0 hot key (PoC shortcut
    /// S4).
    pub fn legacy(public_key: [u8; 32], weight: u64) -> Member {
        Member {
            identity: public_key,
            hot_key: PublicKey::Ed25519(public_key),
            key_version: 0,
            weight,
        }
    }
}

/// Whether `key` can verify anything: an Ed25519 key must be a valid point.
pub(super) fn usable(key: &PublicKey) -> bool {
    match key {
        PublicKey::Ed25519(bytes) => {
            ed25519_zebra::VerificationKey::try_from(VerificationKeyBytes::from(*bytes)).is_ok()
        }
        PublicKey::Bonsai040(_) => true,
    }
}

