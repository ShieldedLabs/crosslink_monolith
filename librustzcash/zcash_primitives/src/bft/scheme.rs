//! Signature schemes for Crosslink's finalizer keys, behind one interface (post-quantum plan).
//! Tenderlink's votes, proposals and hellos, and the certificates made of its precommits, sign and
//! verify through it.
//!
//! A key or a signature carries its scheme as a one-byte tag ahead of its fixed-size bytes, so a
//! verifier takes the scheme from the tag and never tries another one on failure. A change to a
//! scheme's bytes or to what it signs takes a new tag, never an old one.
//!
//! Hot keys ([`PublicKey`], [`SecretKey`], [`Signature`]) sign BFT messages; cold keys
//! ([`ColdPublicKey`], [`ColdSignature`]) certify hot keys and are BLINCS. A build accepts hot
//! keys of one scheme (`hot_key::NODE_HOT_KEY_SCHEME`): BLINCS, or with the feature
//! `expensive-signatures` the hybrid of Ed25519 and ML-DSA-44. Ed25519 by itself serves tenderlink
//! as an engine, which takes the keys its host gives it, in its tests and benches.
//!
//! Every signature binds a context, as FIPS 204 and FIPS 205 do, so that one key's signatures for
//! one purpose are never signatures for another. For Ed25519 and BLINCS the bytes signed are
//! `0 || len(context) || context || message`; BLINCS hashes them with BLAKE3 itself, so nothing
//! hashes them first. A BLINCS hot key's prevotes and precommits are the exception: it signs the
//! 32 bytes of [`blincs_vote_message`], which are what `pq-fat-pointer` proves. The hybrid
//! ([`Scheme::MlDsa44Ed25519`]) signs [`hash`]`(message)` in the composite framing of
//! draft-ietf-lamps-pq-composite-sigs ([`composite_message`]), with [`HYBRID_LABEL`] as its label.

use std::boxed::Box;
use std::sync::{Arc, OnceLock};
use std::vec::Vec;

use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer, Verifier};

/// A signature scheme, as tagged on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Scheme {
    /// Ed25519, as `ed25519_zebra` implements it (ZIP 215's validation rules).
    Ed25519 = 1,
    /// Ed25519 and ML-DSA-44 (FIPS 204, as `fips204` 0.5.1 implements it) together, both of which
    /// must verify:
    /// MLDSA44-Ed25519 of draft-ietf-lamps-pq-composite-sigs, with BLAKE3 in place of its
    /// SHA-512 pre-hash and [`HYBRID_LABEL`] as its label. Tag 2 was Bonsai's and is not reused.
    MlDsa44Ed25519 = 3,
    /// BLINCS, SLINCS-128[BLAKE3] revision 2026-12-10-r2, as `blincs-verify` verifies it: for hot
    /// keys and cold keys.
    Blincs = 4,
}

/// BLINCS's verifying key (`SignetId`: `P || root`) and signature (`Imprint`).
pub const BLINCS_PUBLIC_KEY_BYTES: usize = blincs_verify::SIGNET_ID_LEN;
pub const BLINCS_SIGNATURE_BYTES: usize = blincs_verify::IMPRINT_LEN;
const _: () = assert!(BLINCS_PUBLIC_KEY_BYTES == 48 && BLINCS_SIGNATURE_BYTES == 6656);

/// ML-DSA-44's encoded public key and signature (FIPS 204, table 2).
const ML_DSA_44_PUBLIC_KEY_BYTES: usize = ml_dsa_44::PK_LEN;
const ML_DSA_44_SIGNATURE_BYTES: usize = ml_dsa_44::SIG_LEN;
const _: () = assert!(ML_DSA_44_PUBLIC_KEY_BYTES == 1312 && ML_DSA_44_SIGNATURE_BYTES == 2420);
/// The hybrid's public key and signature: ML-DSA-44's, then Ed25519's, as the composite draft
/// serializes them.
pub const HYBRID_PUBLIC_KEY_BYTES: usize = ML_DSA_44_PUBLIC_KEY_BYTES + 32;
pub const HYBRID_SIGNATURE_BYTES: usize = ML_DSA_44_SIGNATURE_BYTES + 64;

/// The longest context a signature binds, as FIPS 204 and FIPS 205 allow.
pub const MAX_CONTEXT_BYTES: usize = 255;

/// The longest tagged public key and signature of any hot-key scheme. Formats that reserve fixed
/// space for a hot key or its signature reserve this much.
pub const MAX_TAGGED_PUBLIC_KEY_BYTES: usize = 1 + HYBRID_PUBLIC_KEY_BYTES;
pub const MAX_TAGGED_SIGNATURE_BYTES: usize = 1 + BLINCS_SIGNATURE_BYTES;
const _: () = assert!(HYBRID_PUBLIC_KEY_BYTES > BLINCS_PUBLIC_KEY_BYTES && BLINCS_SIGNATURE_BYTES > HYBRID_SIGNATURE_BYTES);

/// The fixed prefix of the composite draft's message representative: the ASCII bytes of
/// "CompositeAlgorithmSignatures2025" (draft-ietf-lamps-pq-composite-sigs, section 2.2).
const COMPOSITE_PREFIX: &[u8; 32] = b"CompositeAlgorithmSignatures2025";

/// The hybrid's label, in the place of the composite draft's per-algorithm label: bound into every
/// message it signs, and the context its ML-DSA half signs under. A hybrid signature therefore
/// never verifies as one of the draft's MLDSA44-Ed25519-SHA512 signatures, and neither half
/// verifies alone as a plain signature of its own scheme.
pub const HYBRID_LABEL: &[u8] = b"Crosslink hot key v1";

/// The BLAKE3 key-derivation contexts of a hybrid key's two halves in [`SecretKey::derive`].
pub const HYBRID_ED25519_CONTEXT: &str = "Crosslink hot key v1 Ed25519";
pub const HYBRID_ML_DSA_CONTEXT: &str = "Crosslink hot key v1 ML-DSA-44";

impl Scheme {
    pub fn from_tag(tag: u8) -> Option<Scheme> {
        match tag {
            1 => Some(Scheme::Ed25519),
            3 => Some(Scheme::MlDsa44Ed25519),
            4 => Some(Scheme::Blincs),
            _ => None,
        }
    }

    /// Whether the scheme is a cold key's, which [`ColdPublicKey`] and [`ColdSignature`] hold.
    /// [`PublicKey`] and [`Signature`] hold every scheme.
    pub const fn is_cold(self) -> bool {
        match self {
            Scheme::Ed25519 | Scheme::MlDsa44Ed25519 => false,
            Scheme::Blincs => true,
        }
    }

    pub const fn public_key_len(self) -> usize {
        match self {
            Scheme::Ed25519 => 32,
            Scheme::MlDsa44Ed25519 => HYBRID_PUBLIC_KEY_BYTES,
            Scheme::Blincs => BLINCS_PUBLIC_KEY_BYTES,
        }
    }

    pub const fn signature_len(self) -> usize {
        match self {
            Scheme::Ed25519 => 64,
            Scheme::MlDsa44Ed25519 => HYBRID_SIGNATURE_BYTES,
            Scheme::Blincs => BLINCS_SIGNATURE_BYTES,
        }
    }

    /// The length of a tagged signature whose first byte is `tag`, if the tag names a scheme.
    pub fn tagged_signature_len(tag: u8) -> Option<usize> {
        Scheme::from_tag(tag).map(|scheme| 1 + scheme.signature_len())
    }

    /// The length of a tagged public key whose first byte is `tag`, if the tag names a scheme.
    pub fn tagged_public_key_len(tag: u8) -> Option<usize> {
        Scheme::from_tag(tag).map(|scheme| 1 + scheme.public_key_len())
    }
}

/// Why a key could not be made or could not sign.
#[derive(Debug)]
pub enum Error {
    /// The context is longer than [`MAX_CONTEXT_BYTES`].
    ContextTooLong,
    /// ML-DSA's rejection sampling found no signature within its bound (FIPS 204 allows this; at
    /// ML-DSA-44's parameters it is never expected to happen).
    MlDsaSigning,
    /// A BLINCS key's salt state could not be created, read or replaced.
    ColdSalt(std::io::Error),
    /// A BLINCS key was asked for of a build without the feature `blincs-signing`.
    NoBlincsSigner,
}

/// The BLAKE3 key-derivation context of a vote's digest in [`blincs_vote_message`]. The prover's
/// circuit has it built in (`Vote::identity` in `pq-fat-pointer/statement`).
pub const BLINCS_VOTE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 identity v1";

/// What the BLINCS hot key `key` signs for a prevote or precommit whose
/// `VoteNamespace::signed_vote_bytes` are `signed_vote`: BLAKE3 of `key`, keyed with [`derive`]
/// under [`BLINCS_VOTE_CONTEXT`] of the namespace (32), the TFC hash (32), the height (u64 LE) and
/// the round with its precommit bit (u32 LE). `pq-fat-pointer` proves signatures of exactly these
/// bytes, so any change to them leaves a chain's certificates unprovable.
///
/// The finalizer's identity is left out, so where two finalizers publish one hot key, a signature
/// by it is a vote of either.
pub fn blincs_vote_message(key: &[u8; BLINCS_PUBLIC_KEY_BYTES], signed_vote: &[u8; 108]) -> [u8; 32] {
    let mut material = [0u8; 76];
    material[..32].copy_from_slice(&signed_vote[76..]);
    material[32..].copy_from_slice(&signed_vote[32..76]);
    let mut digest = [0u8; 32];
    derive(BLINCS_VOTE_CONTEXT, &material, &mut digest);
    blake3_servil_core::convenience::hash_with(blake3_servil_core::Mode::Keyed(&digest), key).into()
}

/// The bytes the BLINCS hot key `key` signs for `message` in `context`: [`blincs_vote_message`]
/// for a chain's prevote or precommit, and otherwise the framing of [`context_message`]. The two
/// never meet: under every context tenderlink and the chain use, the framing is over 32 bytes.
fn blincs_hot_message(key: &[u8; BLINCS_PUBLIC_KEY_BYTES], context: &[u8], message: &[u8]) -> Option<Vec<u8>> {
    if context == super::VOTE_SIGNATURE_CONTEXT {
        if let Ok(signed_vote) = message.try_into() {
            return Some(blincs_vote_message(key, signed_vote).to_vec());
        }
    }
    context_message(context, message)
}

/// The bytes an Ed25519 signature covers: the context bound as FIPS 205 binds it.
fn context_message(context: &[u8], message: &[u8]) -> Option<Vec<u8>> {
    let len = u8::try_from(context.len()).ok()?;
    let mut bytes = Vec::with_capacity(2 + context.len() + message.len());
    bytes.extend_from_slice(&[0, len]);
    bytes.extend_from_slice(context);
    bytes.extend_from_slice(message);
    Some(bytes)
}

/// The composite draft's message representative `M'`: `Prefix || label || len(context) ||
/// context || digest`, where `digest` is the pre-hash of the message. `None` for a context
/// longer than [`MAX_CONTEXT_BYTES`]. The hybrid signs `M'` with `label` = [`HYBRID_LABEL`]
/// and `digest` = [`hash`]`(message)`.
pub fn composite_message(label: &[u8], context: &[u8], digest: &[u8]) -> Option<Vec<u8>> {
    let len = u8::try_from(context.len()).ok()?;
    let mut bytes = Vec::with_capacity(COMPOSITE_PREFIX.len() + label.len() + 1 + context.len() + digest.len());
    bytes.extend_from_slice(COMPOSITE_PREFIX);
    bytes.extend_from_slice(label);
    bytes.push(len);
    bytes.extend_from_slice(context);
    bytes.extend_from_slice(digest);
    Some(bytes)
}

/// BLAKE3's plain hash of `data`, computed by `blake3-servil-core`: what the hybrid signs in
/// place of the data.
pub fn hash(data: &[u8]) -> [u8; 32] {
    // The crate refuses to hash before its startup self-test has run: the first call in a process
    // runs it, and every later one returns at once.
    blake3_servil_core::initialize();
    blake3_servil_core::convenience::hash(data).into()
}

/// A hybrid public key: ML-DSA-44's encoded key, then Ed25519's. Both halves are decoded when
/// the key is first used to verify and kept with it, so a roster's keys are decoded once.
/// Cheap to clone: clones share the bytes and the decoded halves.
#[derive(Clone)]
pub struct HybridPublicKey(Arc<HybridKeyInner>);

struct HybridKeyInner {
    bytes: [u8; HYBRID_PUBLIC_KEY_BYTES],
    /// `None` when the Ed25519 half is no curve point. `fips204` decodes any 1,312 bytes as an
    /// ML-DSA-44 key; its `Result` is kept as a refusal all the same.
    decoded: OnceLock<Option<DecodedHybridKey>>,
}

struct DecodedHybridKey {
    /// With its precomputed values (`tr` and `t1` in NTT form), so a signature costs only the
    /// verification itself.
    ml_dsa: ml_dsa_44::PublicKey,
    ed25519: ed25519_zebra::VerificationKey,
}

impl HybridPublicKey {
    pub fn from_bytes(bytes: [u8; HYBRID_PUBLIC_KEY_BYTES]) -> HybridPublicKey {
        HybridPublicKey(Arc::new(HybridKeyInner { bytes, decoded: OnceLock::new() }))
    }

    pub fn as_bytes(&self) -> &[u8; HYBRID_PUBLIC_KEY_BYTES] {
        &self.0.bytes
    }

    /// The Ed25519 half.
    pub fn ed25519(&self) -> [u8; 32] {
        self.0.bytes[ML_DSA_44_PUBLIC_KEY_BYTES..].try_into().expect("the last 32 bytes")
    }

    fn decoded(&self) -> Option<&DecodedHybridKey> {
        self.0
            .decoded
            .get_or_init(|| {
                let ml_dsa: [u8; ML_DSA_44_PUBLIC_KEY_BYTES] =
                    self.0.bytes[..ML_DSA_44_PUBLIC_KEY_BYTES].try_into().expect("ML-DSA-44's key length");
                Some(DecodedHybridKey {
                    ml_dsa: ml_dsa_44::PublicKey::try_from_bytes(ml_dsa).ok()?,
                    ed25519: ed25519_zebra::VerificationKey::try_from(self.ed25519()).ok()?,
                })
            })
            .as_ref()
    }

    /// Whether `signature` is this key's over the composite message `message` (`M'`), each half
    /// under its own scheme, with `label` as the ML-DSA half's context. Both must verify.
    fn verify_composite(&self, label: &[u8], message: &[u8], signature: &[u8; HYBRID_SIGNATURE_BYTES]) -> bool {
        let Some(key) = self.decoded() else {
            return false;
        };
        let (ml_dsa, ed25519) = signature.split_at(ML_DSA_44_SIGNATURE_BYTES);
        let ml_dsa: &[u8; ML_DSA_44_SIGNATURE_BYTES] = ml_dsa.try_into().expect("the first 2,420 bytes");
        let ed25519 = ed25519_zebra::Signature::from(<[u8; 64]>::try_from(ed25519).expect("the last 64 bytes"));
        // Ed25519 first: it is far cheaper, so a forged or garbled signature costs less.
        key.ed25519.verify(&ed25519, message).is_ok() && key.ml_dsa.verify(message, ml_dsa, label)
    }
}

impl PartialEq for HybridPublicKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.bytes == other.0.bytes
    }
}

impl Eq for HybridPublicKey {}

impl core::hash::Hash for HybridPublicKey {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.0.bytes.hash(state)
    }
}

/// A public key and its scheme.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PublicKey {
    Ed25519([u8; 32]),
    MlDsa44Ed25519(HybridPublicKey),
    /// BLINCS's verifying key (`SignetId`).
    Blincs([u8; BLINCS_PUBLIC_KEY_BYTES]),
}

/// A signature and its scheme. The hybrid's and BLINCS's are boxed: at 2,484 and 6,656 bytes they
/// are too large to move about by value.
#[derive(Clone, PartialEq, Eq)]
pub enum Signature {
    Ed25519([u8; 64]),
    MlDsa44Ed25519(Box<[u8; HYBRID_SIGNATURE_BYTES]>),
    Blincs(Box<[u8; BLINCS_SIGNATURE_BYTES]>),
}

fn tagged(scheme: Scheme, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(1 + body.len());
    bytes.push(scheme as u8);
    bytes.extend_from_slice(body);
    bytes
}

/// The scheme and body of tagged bytes, if the tag names a scheme and the body is its length.
fn untagged(bytes: &[u8], len: fn(Scheme) -> usize) -> Option<(Scheme, &[u8])> {
    let (&tag, body) = bytes.split_first()?;
    let scheme = Scheme::from_tag(tag)?;
    (body.len() == len(scheme)).then_some((scheme, body))
}

impl PublicKey {
    pub fn scheme(&self) -> Scheme {
        match self {
            PublicKey::Ed25519(_) => Scheme::Ed25519,
            PublicKey::MlDsa44Ed25519(_) => Scheme::MlDsa44Ed25519,
            PublicKey::Blincs(_) => Scheme::Blincs,
        }
    }

    /// The tag, then the key.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            PublicKey::Ed25519(key) => tagged(Scheme::Ed25519, key),
            PublicKey::MlDsa44Ed25519(key) => tagged(Scheme::MlDsa44Ed25519, key.as_bytes()),
            PublicKey::Blincs(key) => tagged(Scheme::Blincs, key),
        }
    }

    /// The key these tagged bytes are, if they are a scheme's.
    pub fn from_bytes(bytes: &[u8]) -> Option<PublicKey> {
        let (scheme, body) = untagged(bytes, Scheme::public_key_len)?;
        Some(match scheme {
            Scheme::Ed25519 => PublicKey::Ed25519(body.try_into().ok()?),
            Scheme::MlDsa44Ed25519 => PublicKey::MlDsa44Ed25519(HybridPublicKey::from_bytes(body.try_into().ok()?)),
            Scheme::Blincs => PublicKey::Blincs(body.try_into().ok()?),
        })
    }

    /// The key's Ed25519 part: the whole of an Ed25519 key, or a hybrid key's Ed25519 half. A
    /// BLINCS key has none.
    pub fn ed25519_part(&self) -> Option<[u8; 32]> {
        match self {
            PublicKey::Ed25519(key) => Some(*key),
            PublicKey::MlDsa44Ed25519(key) => Some(key.ed25519()),
            PublicKey::Blincs(_) => None,
        }
    }

    /// Whether `signature` is this key's, of its scheme, over `message` in `context`. A signature
    /// of another scheme never verifies.
    pub fn verify(&self, context: &[u8], message: &[u8], signature: &Signature) -> bool {
        match signature {
            Signature::Ed25519(sig) => self.verify_body(context, message, Scheme::Ed25519, sig),
            Signature::MlDsa44Ed25519(sig) => self.verify_body(context, message, Scheme::MlDsa44Ed25519, &sig[..]),
            Signature::Blincs(sig) => self.verify_body(context, message, Scheme::Blincs, &sig[..]),
        }
    }

    /// Like [`PublicKey::verify`], for a signature still in its tagged bytes, so a verifier need
    /// not copy a hybrid signature out of a frame first. Bytes that are no tagged signature never
    /// verify.
    pub fn verify_tagged(&self, context: &[u8], message: &[u8], tagged: &[u8]) -> bool {
        untagged(tagged, Scheme::signature_len)
            .is_some_and(|(scheme, body)| self.verify_body(context, message, scheme, body))
    }

    fn verify_body(&self, context: &[u8], message: &[u8], scheme: Scheme, body: &[u8]) -> bool {
        if context.len() > MAX_CONTEXT_BYTES || body.len() != scheme.signature_len() {
            return false;
        }
        match (self, scheme) {
            (PublicKey::Ed25519(key), Scheme::Ed25519) => {
                let (Ok(key), Ok(sig), Some(bytes)) = (
                    ed25519_zebra::VerificationKey::try_from(*key),
                    <[u8; 64]>::try_from(body),
                    context_message(context, message),
                ) else {
                    return false;
                };
                key.verify(&ed25519_zebra::Signature::from(sig), &bytes).is_ok()
            }
            (PublicKey::MlDsa44Ed25519(key), Scheme::MlDsa44Ed25519) => {
                let (Ok(sig), Some(composite)) = (
                    <&[u8; HYBRID_SIGNATURE_BYTES]>::try_from(body),
                    composite_message(HYBRID_LABEL, context, &hash(message)),
                ) else {
                    return false;
                };
                key.verify_composite(HYBRID_LABEL, &composite, sig)
            }
            (PublicKey::Blincs(key), Scheme::Blincs) => {
                let (Ok(sig), Some(bytes)) = (
                    <&[u8; BLINCS_SIGNATURE_BYTES]>::try_from(body),
                    blincs_hot_message(key, context, message),
                ) else {
                    return false;
                };
                blincs_verify::SignetId::from_bytes(key).verify(&bytes, sig).is_ok()
            }
            _ => false,
        }
    }
}

/// The BLAKE3 key-derivation context of an Ed25519 key in [`SecretKey::derive`].
pub const SIGNING_KEY_CONTEXT: &str = "Crosslink signing key v1";

/// Fills `out` with BLAKE3's key derivation function of `key_material` under `context`, computed
/// by `blake3-servil-core`. Every hash the post-quantum design adds is this, each under a context
/// of its own, so no two of them give one output for two purposes. The first 32 bytes are
/// BLAKE3's `derive_key`; a longer `out` takes more of its extendable output.
pub fn derive(context: &str, key_material: &[u8], out: &mut [u8]) {
    blake3_servil_core::initialize();
    blake3_servil_core::convenience::hash_xof(blake3_servil_core::Mode::DeriveKey(context), key_material).fill(out);
}

/// A signature in its tagged bytes, checked on parse to be a whole signature of a known scheme:
/// for formats that carry a signature of any scheme in one field.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaggedSignature(Vec<u8>);

impl TaggedSignature {
    /// The signature these tagged bytes are, if they are a scheme's.
    pub fn from_bytes(bytes: &[u8]) -> Option<TaggedSignature> {
        untagged(bytes, Scheme::signature_len)?;
        Some(TaggedSignature(bytes.to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// These bytes as an Ed25519 signature.
    pub fn ed25519(signature: [u8; 64]) -> TaggedSignature {
        TaggedSignature(tagged(Scheme::Ed25519, &signature))
    }

    pub fn scheme(&self) -> Scheme {
        Scheme::from_tag(self.0[0]).expect("checked on parse")
    }

    /// The signature's bytes after its tag: a change to them leaves a signature of the same
    /// scheme, which no longer verifies.
    pub fn body_mut(&mut self) -> &mut [u8] {
        &mut self.0[1..]
    }

    /// A signature of the longest scheme, all zero after its tag: for sizing.
    pub fn longest() -> TaggedSignature {
        let scheme = [Scheme::Ed25519, Scheme::MlDsa44Ed25519, Scheme::Blincs]
            .into_iter()
            .find(|s| 1 + s.signature_len() == MAX_TAGGED_SIGNATURE_BYTES)
            .expect("the longest is some scheme's");
        let mut bytes = vec![0; MAX_TAGGED_SIGNATURE_BYTES];
        bytes[0] = scheme as u8;
        TaggedSignature(bytes)
    }
}

impl serde::Serialize for TaggedSignature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for TaggedSignature {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<TaggedSignature, D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        TaggedSignature::from_bytes(&bytes).ok_or_else(|| serde::de::Error::custom("not a tagged signature"))
    }
}

impl From<&Signature> for TaggedSignature {
    fn from(signature: &Signature) -> TaggedSignature {
        TaggedSignature(signature.to_bytes())
    }
}

impl core::fmt::Debug for TaggedSignature {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "TaggedSignature({:?}, ", self.scheme())?;
        for byte in &self.0[1..9] {
            write!(f, "{byte:02x}")?;
        }
        write!(f, "..)")
    }
}

impl Signature {
    pub fn scheme(&self) -> Scheme {
        match self {
            Signature::Ed25519(_) => Scheme::Ed25519,
            Signature::MlDsa44Ed25519(_) => Scheme::MlDsa44Ed25519,
            Signature::Blincs(_) => Scheme::Blincs,
        }
    }

    /// The tag, then the signature.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Signature::Ed25519(sig) => tagged(Scheme::Ed25519, sig),
            Signature::MlDsa44Ed25519(sig) => tagged(Scheme::MlDsa44Ed25519, &sig[..]),
            Signature::Blincs(sig) => tagged(Scheme::Blincs, &sig[..]),
        }
    }

    /// The signature these tagged bytes are, if they are a scheme's.
    pub fn from_bytes(bytes: &[u8]) -> Option<Signature> {
        let (scheme, body) = untagged(bytes, Scheme::signature_len)?;
        Some(match scheme {
            Scheme::Ed25519 => Signature::Ed25519(body.try_into().ok()?),
            Scheme::MlDsa44Ed25519 => Signature::MlDsa44Ed25519(Box::new(body.try_into().ok()?)),
            Scheme::Blincs => Signature::Blincs(Box::new(body.try_into().ok()?)),
        })
    }
}

impl core::fmt::Debug for Signature {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let bytes = self.to_bytes();
        write!(f, "Signature({:?}, {} bytes, ", self.scheme(), bytes.len() - 1)?;
        for byte in &bytes[1..9] {
            write!(f, "{byte:02x}")?;
        }
        write!(f, "..)")
    }
}

/// The whole of an Ed25519 or BLINCS key; a hybrid key's first 32 bytes, its Ed25519 half and the BLAKE3
/// hash of the whole (a hybrid key is 1,344 bytes).
impl core::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PublicKey({:?}, ", self.scheme())?;
        match self {
            PublicKey::Ed25519(key) => write!(f, "{})", hex::encode(key)),
            PublicKey::Blincs(key) => write!(f, "{})", hex::encode(key)),
            PublicKey::MlDsa44Ed25519(key) => write!(
                f,
                "{}.. Ed25519 {} BLAKE3 {})",
                hex::encode(&key.as_bytes()[..32]),
                hex::encode(key.ed25519()),
                hex::encode(hash(key.as_bytes())),
            ),
        }
    }
}

/// A hybrid key's secret halves and its public key.
pub struct HybridSecretKey {
    ml_dsa: ml_dsa_44::PrivateKey,
    ed25519: ed25519_zebra::SigningKey,
    public: HybridPublicKey,
}

impl HybridSecretKey {
    /// The key whose ML-DSA-44 half is `ML-DSA.KeyGen_internal(ml_dsa_seed)` (FIPS 204,
    /// algorithm 6) and whose Ed25519 half has the 32-byte secret `ed25519_secret`: the
    /// composite draft's private key `ml_dsa_seed || ed25519_secret`.
    fn from_seeds(ml_dsa_seed: &[u8; 32], ed25519_secret: [u8; 32]) -> HybridSecretKey {
        let (ml_dsa_public, ml_dsa) = ml_dsa_44::KG::keygen_from_seed(ml_dsa_seed);
        let ed25519 = ed25519_zebra::SigningKey::from(ed25519_secret);
        let mut public = [0u8; HYBRID_PUBLIC_KEY_BYTES];
        public[..ML_DSA_44_PUBLIC_KEY_BYTES].copy_from_slice(&ml_dsa_public.into_bytes());
        public[ML_DSA_44_PUBLIC_KEY_BYTES..].copy_from_slice(&<[u8; 32]>::from(ed25519_zebra::VerificationKeyBytes::from(&ed25519)));
        HybridSecretKey { ml_dsa, ed25519, public: HybridPublicKey::from_bytes(public) }
    }

    /// Signs the composite message `message` (`M'`) with both halves, the ML-DSA half
    /// deterministically (FIPS 204's optional deterministic variant) under `label`.
    fn sign_composite(&self, label: &[u8], message: &[u8]) -> Result<Box<[u8; HYBRID_SIGNATURE_BYTES]>, Error> {
        // An all-zero `rnd` is FIPS 204's deterministic variant (algorithm 2, line 5).
        let ml_dsa = self.ml_dsa.try_sign_with_seed(&[0; 32], message, label).map_err(|_| Error::MlDsaSigning)?;
        let ed25519 = self.ed25519.sign(message);
        let mut signature = Box::new([0u8; HYBRID_SIGNATURE_BYTES]);
        signature[..ML_DSA_44_SIGNATURE_BYTES].copy_from_slice(&ml_dsa);
        signature[ML_DSA_44_SIGNATURE_BYTES..].copy_from_slice(&<[u8; 64]>::from(ed25519));
        Ok(signature)
    }
}

/// What [`SecretKey::derive`] derives a key from: `scheme`'s tag, a zero byte, the index (u32
/// LE) and the seed.
fn derivation_input(scheme: Scheme, seed: &[u8; 32], key_index: u32) -> [u8; 2 + 4 + 32] {
    let mut input = [0u8; 2 + 4 + 32];
    input[0] = scheme as u8;
    input[2..6].copy_from_slice(&key_index.to_le_bytes());
    input[6..].copy_from_slice(seed);
    input
}

/// BLINCS's signer that takes its per-signature randomness as given, with its 4 KiB cache.
#[cfg(any(test, feature = "blincs-signing"))]
type CompactSigner = (blincs::CompactSignet, Box<[[u8; 16]; blincs::TOP_CACHE_SLOTS]>);

/// The compact signer of `keypair_seed`, whose public key an earlier call gave as `public_key`.
#[cfg(any(test, feature = "blincs-signing"))]
fn compact_signer(keypair_seed: &[u8; blincs::SEED_LEN], public_key: &[u8; BLINCS_PUBLIC_KEY_BYTES]) -> CompactSigner {
    let mut cache = Box::new([[0u8; 16]; blincs::TOP_CACHE_SLOTS]);
    let compact = blincs::CompactSignet::from_seed_with_cache_writer(keypair_seed, |slot, node| cache[slot] = *node);
    assert_eq!(compact.id().as_bytes(), public_key, "the public key given is not this seed's");
    (compact, cache)
}

/// A BLINCS hot key, for signing.
#[cfg(any(test, feature = "blincs-signing"))]
pub struct BlincsHotKey {
    keypair_seed: [u8; blincs::SEED_LEN],
    public_key: [u8; BLINCS_PUBLIC_KEY_BYTES],
    /// Made for the first signature: it costs several times what the public key does.
    signer: OnceLock<CompactSigner>,
}

#[cfg(any(test, feature = "blincs-signing"))]
impl BlincsHotKey {
    fn from_keypair_seed(keypair_seed: [u8; blincs::SEED_LEN]) -> BlincsHotKey {
        let public_key = *blincs::Signet::from_seed(&keypair_seed).id().as_bytes();
        BlincsHotKey { keypair_seed, public_key, signer: OnceLock::new() }
    }

    /// Signs `bytes` as they stand. BLINCS asks for fresh randomness with every signature; this
    /// gives it [`derive`] under [`BLINCS_HOT_RANDOMNESS_CONTEXT`] of the secret seed and `bytes`,
    /// so one key and message give one signature, as SLH-DSA's deterministic variant does and as
    /// the other schemes here do. Only the key's holder can predict it, which is what BLINCS's
    /// message hash needs of it.
    fn sign(&self, bytes: &[u8]) -> Box<[u8; BLINCS_SIGNATURE_BYTES]> {
        let mut material = Vec::with_capacity(blincs::SEED_LEN + bytes.len());
        material.extend_from_slice(&self.keypair_seed);
        material.extend_from_slice(bytes);
        let mut opt_rand = [0u8; 32];
        derive(BLINCS_HOT_RANDOMNESS_CONTEXT, &material, &mut opt_rand);
        let (compact, cache) = self.signer.get_or_init(|| compact_signer(&self.keypair_seed, &self.public_key));
        let mut signature = Box::new([0u8; BLINCS_SIGNATURE_BYTES]);
        compact.imprint_into(&opt_rand, bytes, |slot| cache[slot], &mut signature);
        signature
    }
}

/// The BLAKE3 key-derivation context of the 64-byte BLINCS keypair seed of a hot key in
/// [`SecretKey::derive`].
pub const BLINCS_HOT_SEED_CONTEXT: &str = "Crosslink hot key v1 BLINCS seed";
/// The BLAKE3 key-derivation context of a BLINCS hot key's per-signature randomness.
pub const BLINCS_HOT_RANDOMNESS_CONTEXT: &str = "Crosslink hot key v1 BLINCS randomness";

/// A secret key and its scheme.
pub enum SecretKey {
    Ed25519(ed25519_zebra::SigningKey),
    MlDsa44Ed25519(Box<HybridSecretKey>),
    #[cfg(any(test, feature = "blincs-signing"))]
    Blincs(Box<BlincsHotKey>),
}

impl SecretKey {
    /// Derives the `key_index`-th key of `scheme` from a 32-byte seed, with BLAKE3's key
    /// derivation ([`derive`]) of `scheme`'s tag, a zero byte, the index (u32 LE) and the seed:
    /// under [`SIGNING_KEY_CONTEXT`] for an Ed25519 key's secret, and under
    /// [`HYBRID_ED25519_CONTEXT`] and [`HYBRID_ML_DSA_CONTEXT`] for a hybrid key's two halves'
    /// seeds, and 64 bytes under [`BLINCS_HOT_SEED_CONTEXT`] for a BLINCS key. Every
    /// (scheme, index) gives an unrelated key, and the seed and these alone recover it.
    pub fn derive(scheme: Scheme, seed: &[u8; 32], key_index: u32) -> Result<SecretKey, Error> {
        let input = derivation_input(scheme, seed, key_index);
        let derived = |context: &str| {
            let mut out = [0u8; 32];
            derive(context, &input, &mut out);
            out
        };
        Ok(match scheme {
            Scheme::Ed25519 => SecretKey::Ed25519(ed25519_zebra::SigningKey::from(derived(SIGNING_KEY_CONTEXT))),
            Scheme::MlDsa44Ed25519 => SecretKey::MlDsa44Ed25519(Box::new(HybridSecretKey::from_seeds(
                &derived(HYBRID_ML_DSA_CONTEXT),
                derived(HYBRID_ED25519_CONTEXT),
            ))),
            #[cfg(any(test, feature = "blincs-signing"))]
            Scheme::Blincs => {
                let mut keypair_seed = [0u8; blincs::SEED_LEN];
                derive(BLINCS_HOT_SEED_CONTEXT, &input, &mut keypair_seed);
                SecretKey::Blincs(Box::new(BlincsHotKey::from_keypair_seed(keypair_seed)))
            }
            #[cfg(not(any(test, feature = "blincs-signing")))]
            Scheme::Blincs => return Err(Error::NoBlincsSigner),
        })
    }

    pub fn scheme(&self) -> Scheme {
        match self {
            SecretKey::Ed25519(_) => Scheme::Ed25519,
            SecretKey::MlDsa44Ed25519(_) => Scheme::MlDsa44Ed25519,
            #[cfg(any(test, feature = "blincs-signing"))]
            SecretKey::Blincs(_) => Scheme::Blincs,
        }
    }

    pub fn public_key(&self) -> PublicKey {
        match self {
            SecretKey::Ed25519(key) => {
                PublicKey::Ed25519(ed25519_zebra::VerificationKeyBytes::from(key).into())
            }
            SecretKey::MlDsa44Ed25519(key) => PublicKey::MlDsa44Ed25519(key.public.clone()),
            #[cfg(any(test, feature = "blincs-signing"))]
            SecretKey::Blincs(key) => PublicKey::Blincs(key.public_key),
        }
    }

    /// Signs `message` in `context`. Every scheme signs deterministically: one key, context and
    /// message give one signature.
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<Signature, Error> {
        if context.len() > MAX_CONTEXT_BYTES {
            return Err(Error::ContextTooLong);
        }
        match self {
            SecretKey::Ed25519(key) => {
                let bytes = context_message(context, message).ok_or(Error::ContextTooLong)?;
                Ok(Signature::Ed25519(key.sign(&bytes).into()))
            }
            SecretKey::MlDsa44Ed25519(key) => {
                let composite = composite_message(HYBRID_LABEL, context, &hash(message)).ok_or(Error::ContextTooLong)?;
                key.sign_composite(HYBRID_LABEL, &composite).map(Signature::MlDsa44Ed25519)
            }
            #[cfg(any(test, feature = "blincs-signing"))]
            SecretKey::Blincs(key) => {
                let bytes = blincs_hot_message(&key.public_key, context, message).ok_or(Error::ContextTooLong)?;
                Ok(Signature::Blincs(key.sign(&bytes)))
            }
        }
    }
}

/// The BLAKE3 key-derivation context of the 64-byte BLINCS keypair seed a cold seed gives
/// ([`ColdSecretKey::from_cold_seed`]).
pub const BLINCS_SEED_CONTEXT: &str = "Crosslink cold key v1 BLINCS seed";

/// A cold public key and its scheme. BLINCS is the only cold-key scheme.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColdPublicKey {
    /// BLINCS's verifying key (`SignetId`).
    Blincs([u8; BLINCS_PUBLIC_KEY_BYTES]),
}

/// A cold key's signature and its scheme. Boxed: a BLINCS signature is 6,656 bytes.
#[derive(Clone, PartialEq, Eq)]
pub enum ColdSignature {
    Blincs(Box<[u8; BLINCS_SIGNATURE_BYTES]>),
}

/// The scheme and body of tagged bytes, if the tag names a cold-key scheme and the body is its
/// length.
fn untagged_cold(bytes: &[u8], len: fn(Scheme) -> usize) -> Option<(Scheme, &[u8])> {
    let (&tag, body) = bytes.split_first()?;
    let scheme = Scheme::from_tag(tag).filter(|scheme| scheme.is_cold())?;
    (body.len() == len(scheme)).then_some((scheme, body))
}

impl ColdPublicKey {
    pub fn scheme(&self) -> Scheme {
        match self {
            ColdPublicKey::Blincs(_) => Scheme::Blincs,
        }
    }

    /// The tag, then the key.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            ColdPublicKey::Blincs(key) => tagged(Scheme::Blincs, key),
        }
    }

    /// The key these tagged bytes are, if they are a cold-key scheme's.
    pub fn from_bytes(bytes: &[u8]) -> Option<ColdPublicKey> {
        let (scheme, body) = untagged_cold(bytes, Scheme::public_key_len)?;
        match scheme {
            Scheme::Blincs => Some(ColdPublicKey::Blincs(body.try_into().ok()?)),
            Scheme::Ed25519 | Scheme::MlDsa44Ed25519 => None,
        }
    }

    /// The length of a tagged cold public key whose first byte is `tag`, if the tag names a
    /// cold-key scheme.
    pub fn tagged_len(tag: u8) -> Option<usize> {
        Scheme::from_tag(tag).filter(|scheme| scheme.is_cold()).map(|scheme| 1 + scheme.public_key_len())
    }

    /// Whether `signature` is this key's over `message` in `context`. BLINCS is given
    /// `0 || len(context) || context || message` as it stands and hashes it itself.
    pub fn verify(&self, context: &[u8], message: &[u8], signature: &ColdSignature) -> bool {
        let Ok(len) = u8::try_from(context.len()) else {
            return false;
        };
        match (self, signature) {
            (ColdPublicKey::Blincs(key), ColdSignature::Blincs(sig)) => blincs_verify::SignetId::from_bytes(key)
                .verify_with(sig, |sink| {
                    sink.update(&[0, len]);
                    sink.update(context);
                    sink.update(message);
                    Ok::<(), core::convert::Infallible>(())
                })
                .is_ok(),
        }
    }
}

impl ColdSignature {
    pub fn scheme(&self) -> Scheme {
        match self {
            ColdSignature::Blincs(_) => Scheme::Blincs,
        }
    }

    /// The tag, then the signature.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            ColdSignature::Blincs(sig) => tagged(Scheme::Blincs, &sig[..]),
        }
    }

    /// The signature these tagged bytes are, if they are a cold-key scheme's.
    pub fn from_bytes(bytes: &[u8]) -> Option<ColdSignature> {
        let (scheme, body) = untagged_cold(bytes, Scheme::signature_len)?;
        match scheme {
            Scheme::Blincs => Some(ColdSignature::Blincs(Box::new(body.try_into().ok()?))),
            Scheme::Ed25519 | Scheme::MlDsa44Ed25519 => None,
        }
    }

    /// The length of a tagged cold signature whose first byte is `tag`, if the tag names a
    /// cold-key scheme.
    pub fn tagged_len(tag: u8) -> Option<usize> {
        Scheme::from_tag(tag).filter(|scheme| scheme.is_cold()).map(|scheme| 1 + scheme.signature_len())
    }

    /// The signature's bytes after its tag: a change to them leaves a signature of the same
    /// scheme, which no longer verifies.
    pub fn body_mut(&mut self) -> &mut [u8] {
        match self {
            ColdSignature::Blincs(sig) => &mut sig[..],
        }
    }
}

impl core::fmt::Debug for ColdPublicKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ColdPublicKey::Blincs(key) => write!(f, "ColdPublicKey(Blincs, {})", hex::encode(key)),
        }
    }
}

impl core::fmt::Debug for ColdSignature {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ColdSignature::Blincs(sig) => write!(f, "ColdSignature(Blincs, {} bytes, {}..)", sig.len(), hex::encode(&sig[..8])),
        }
    }
}

/// A BLINCS cold key, for signing. A node holds one only as a test signer; a cold key is meant to
/// sign where its owner keeps it, away from any node.
#[cfg(any(test, feature = "blincs-signing"))]
pub struct ColdSecretKey {
    keypair_seed: [u8; blincs::SEED_LEN],
    public_key: [u8; BLINCS_PUBLIC_KEY_BYTES],
    /// BLINCS's signer with its 512 KiB cache: made with the key by
    /// [`ColdSecretKey::from_cold_seed`], or when [`ColdSecretKey::sign`] is first called.
    signet: OnceLock<blincs::Signet>,
    /// Made when [`ColdSecretKey::sign_with_randomness`] is first called.
    compact: OnceLock<CompactSigner>,
}

#[cfg(any(test, feature = "blincs-signing"))]
impl ColdSecretKey {
    /// The BLINCS key whose 64-byte keypair seed is the first 64 bytes of [`derive`] of
    /// `cold_seed` under [`BLINCS_SEED_CONTEXT`]. Builds BLINCS's 512 KiB signing cache.
    pub fn from_cold_seed(cold_seed: &[u8; 32]) -> ColdSecretKey {
        let keypair_seed = blincs_keypair_seed(cold_seed);
        let signet = blincs::Signet::from_seed(&keypair_seed);
        let public_key = *signet.id().as_bytes();
        ColdSecretKey { keypair_seed, public_key, signet: OnceLock::from(signet), compact: OnceLock::new() }
    }

    /// The key of [`ColdSecretKey::from_cold_seed`], whose public key `public_key` an earlier
    /// call gave, without building a signing cache until it signs: for tests, which make many
    /// keys and sign with few. The first signature panics if `public_key` is not this seed's.
    pub fn from_cold_seed_and_public_key(cold_seed: &[u8; 32], public_key: &ColdPublicKey) -> ColdSecretKey {
        let ColdPublicKey::Blincs(public_key) = public_key;
        ColdSecretKey { keypair_seed: blincs_keypair_seed(cold_seed), public_key: *public_key, signet: OnceLock::new(), compact: OnceLock::new() }
    }

    pub fn public_key(&self) -> ColdPublicKey {
        ColdPublicKey::Blincs(self.public_key)
    }

    fn signet(&self) -> &blincs::Signet {
        self.signet.get_or_init(|| {
            let signet = blincs::Signet::from_seed(&self.keypair_seed);
            assert_eq!(signet.id().as_bytes(), &self.public_key, "the public key given is not this cold seed's");
            signet
        })
    }

    /// Signs `message` in `context` as [`ColdSecretKey::sign`] does, with `opt_rand` as BLINCS's
    /// per-signature randomness in place of fresh randomness and the salt state: one key, context,
    /// message and `opt_rand` give one signature, which verifies like any other. For tests and
    /// known answers, whose bytes must repeat; a key's owner signs with [`ColdSecretKey::sign`].
    pub fn sign_with_randomness(&self, opt_rand: &[u8; 32], context: &[u8], message: &[u8]) -> Result<ColdSignature, Error> {
        let framed = context_message(context, message).ok_or(Error::ContextTooLong)?;
        let (compact, cache) = self.compact.get_or_init(|| compact_signer(&self.keypair_seed, &self.public_key));
        let mut signature = Box::new([0u8; BLINCS_SIGNATURE_BYTES]);
        compact.imprint_into(opt_rand, &framed, |slot| cache[slot], &mut signature);
        Ok(ColdSignature::Blincs(signature))
    }

    /// Signs `message` in `context`, as [`ColdPublicKey::verify`] checks it. BLINCS draws fresh
    /// randomness for every signature and mixes in a salt state kept in the file `salt`; this
    /// re-initialises that state before each signature (creating the file when there is none), so
    /// a key restored from a backup or a machine image never signs from a state it signed from
    /// before. The file must be private to the signing user (BLINCS refuses it otherwise).
    ///
    /// Signers of one salt file on one machine take turns: BLINCS replaces the file on each
    /// initialisation and refuses one it sees mid-replacement, so this holds a lock on the file
    /// `<salt>.lock` beside it (and a lock within the process) while it initialises and signs.
    pub fn sign(&self, salt: &std::path::Path, context: &[u8], message: &[u8]) -> Result<ColdSignature, Error> {
        static IN_PROCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let len = u8::try_from(context.len()).map_err(|_| Error::ContextTooLong)?;
        let _in_process = IN_PROCESS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut lock_path = std::ffi::OsString::from(salt.as_os_str());
        lock_path.push(".lock");
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path).map_err(Error::ColdSalt)?;
        // Released when `lock` closes, after signing.
        lock.lock().map_err(Error::ColdSalt)?;
        let randomness = match blincs::Randomness::initialize(salt) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Another signer may make it first; initializing then reads that one.
                if let Err(error) = blincs::Randomness::create(salt) {
                    if error.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(Error::ColdSalt(error));
                    }
                }
                blincs::Randomness::initialize(salt)
            }
            initialized => initialized,
        }
        .map_err(Error::ColdSalt)?;
        let imprint = self
            .signet()
            .imprint_with(&randomness, |sink| {
                sink.update(&[0, len]);
                sink.update(context);
                sink.update(message);
                Ok::<(), core::convert::Infallible>(())
            })
            .expect("one feed gives the same bytes on both of BLINCS's passes, and never fails");
        Ok(ColdSignature::Blincs(Box::new(*imprint.as_bytes())))
    }
}

/// The 64-byte BLINCS keypair seed of `cold_seed`: the first 64 bytes of [`derive`] under
/// [`BLINCS_SEED_CONTEXT`].
#[cfg(any(test, feature = "blincs-signing"))]
fn blincs_keypair_seed(cold_seed: &[u8; 32]) -> [u8; blincs::SEED_LEN] {
    let mut keypair_seed = [0u8; blincs::SEED_LEN];
    derive(BLINCS_SEED_CONTEXT, cold_seed, &mut keypair_seed);
    keypair_seed
}

/// The salt state file this crate's tests sign cold keys with: one for the user, in the temporary
/// directory, made once.
#[cfg(test)]
pub(crate) fn test_salt() -> &'static std::path::Path {
    static SALT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    SALT.get_or_init(|| {
        let path = std::env::temp_dir().join("zcash_primitives-test-blincs.salt");
        if let Err(error) = blincs::Randomness::create(&path) {
            assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists, "the test salt file: {error}");
        }
        path
    })
}

#[cfg(test)]
mod tests;
