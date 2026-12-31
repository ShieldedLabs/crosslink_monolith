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
//! `0 || len(context) || context || message`; BLINCS adds the first of these and hashes them with
//! BLAKE3 itself. For a prevote or precommit a BLINCS key signs the 32 bytes of
//! [`blincs_vote_message`] in the context [`BLINCS_VOTE_SIGNATURE_CONTEXT`], which are what
//! `pq-fat-pointer` proves. The hybrid
//! ([`Scheme::MlDsa44Ed25519`]) signs [`hash`]`(message)` in the composite framing of
//! draft-ietf-lamps-pq-composite-sigs ([`composite_message`]), with [`HYBRID_LABEL`] as its label.

use std::boxed::Box;
use std::sync::{Arc, OnceLock};
use std::vec::Vec;

use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer, Verifier};

#[cfg(any(test, feature = "blincs-signing"))]
mod blincs_signer;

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
    /// BLINCS of the shape [`BLINCS_SHAPE`], as `blincs-verify` verifies it: for hot keys and cold
    /// keys. Tag 5, [`BLINCS_BOND_TAG`], is BLINCS of the bonds' shape, which no hot or cold key
    /// takes.
    Blincs = 4,
}

/// The tag of a bond key and a bond signature (`zcash_protocol::bft::BondKey`): BLINCS of the
/// shape [`BLINCS_BOND_SHAPE`]. [`Scheme::from_tag`] knows no scheme by it, so no bond key is ever
/// taken for a hot or cold key, nor one of those for a bond key.
pub const BLINCS_BOND_TAG: u8 = 5;

/// The first four bytes of every BLINCS signature here: a hypertree of 14 levels under one of 20.
/// `blincs-verify` verifies any shape, and others give signatures of this same length, so
/// [`blincs_verifies`] compares these bytes itself.
pub const BLINCS_SHAPE: [u8; 4] = [0x39, 0x14, 0x00, 0x08];
/// BLINCS's verifying key, a hash that commits to the signer's top root, seed `P` and shape.
pub const BLINCS_PUBLIC_KEY_BYTES: usize = blincs_verify::VERIFYING_KEY_LEN;
pub const BLINCS_SIGNATURE_BYTES: usize = 4948;
const _: () = assert!(BLINCS_PUBLIC_KEY_BYTES == 24);

/// The first four bytes of every bond signature's BLINCS signature: a hypertree of 14 levels under
/// one of 14. Its budget is 17.8 million signatures at 128-bit security or more, which no bond
/// nears, and a key takes tens of milliseconds to make.
pub const BLINCS_BOND_SHAPE: [u8; 4] = [0x39, 0x0e, 0x00, 0x08];
pub const BLINCS_BOND_SIGNATURE_BYTES: usize = 4852;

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
    /// A BLINCS signature did not verify under its own key: a fault of the signer or the machine.
    BadBlincsSignature,
    /// A BLINCS key was asked for of a build without the feature `blincs-signing`.
    NoBlincsSigner,
}

/// The BLAKE3 key-derivation context of a vote's digest in [`blincs_vote_message`]. The prover's
/// circuit has it built in (`Vote::identity` in `pq-fat-pointer/statement`).
pub const BLINCS_VOTE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 identity v1";

/// What a BLINCS hot key signs for a prevote or precommit whose `VoteNamespace::signed_vote_bytes`
/// are `signed_vote`: BLAKE3 of the finalizer's identity (32), keyed with [`derive`] under
/// [`BLINCS_VOTE_CONTEXT`] of the namespace (32), the TFC hash (32), the height (u64 LE) and the
/// round with its precommit bit (u32 LE). `pq-fat-pointer` proves signatures of exactly these
/// bytes, so any change to them leaves a chain's certificates unprovable.
///
/// Two finalizers may publish one hot key. The identity makes each signature the vote of one of
/// them. The hot key needs no place here, because BLINCS hashes a message under the public key.
pub fn blincs_vote_message(signed_vote: &[u8; 108]) -> [u8; 32] {
    let mut material = [0u8; 76];
    material[..32].copy_from_slice(&signed_vote[76..]);
    material[32..].copy_from_slice(&signed_vote[32..76]);
    let mut digest = [0u8; 32];
    derive(BLINCS_VOTE_CONTEXT, &material, &mut digest);
    blake3_servil_core::convenience::hash_with(blake3_servil_core::Mode::Keyed(&digest), &signed_vote[..32]).into()
}

/// The context a BLINCS key signs [`blincs_vote_message`] in. The prover's circuit has it built in
/// (`CONTEXT` in `pq-fat-pointer/blincs`). Nothing else may be signed in it.
pub const BLINCS_VOTE_SIGNATURE_CONTEXT: &[u8] = b"crosslink vote";

/// What `context` and `message` stand for when they are a chain's prevote or precommit, which a
/// BLINCS hot key signs in [`BLINCS_VOTE_SIGNATURE_CONTEXT`].
fn blincs_vote(context: &[u8], message: &[u8]) -> Option<[u8; 32]> {
    if context != super::VOTE_SIGNATURE_CONTEXT {
        return None;
    }
    <&[u8; 108]>::try_from(message).ok().map(blincs_vote_message)
}

/// Whether `signature` is `key`'s over `message` in `context`, and of the shape [`BLINCS_SHAPE`].
/// Every BLINCS signature of a hot or cold key the chain takes is checked here.
fn blincs_verifies(key: &[u8; BLINCS_PUBLIC_KEY_BYTES], context: &[u8], message: &[u8], signature: &[u8]) -> bool {
    blincs_shape_verifies(BLINCS_SHAPE, BLINCS_SIGNATURE_BYTES, key, context, message, signature)
}

/// Whether `signature` is `key`'s over `message` in `context`, and of the shape
/// [`BLINCS_BOND_SHAPE`]: an untagged bond signature. Every bond signature the chain takes is
/// checked here.
pub fn blincs_bond_verifies(key: &[u8; BLINCS_PUBLIC_KEY_BYTES], context: &[u8], message: &[u8], signature: &[u8]) -> bool {
    blincs_shape_verifies(BLINCS_BOND_SHAPE, BLINCS_BOND_SIGNATURE_BYTES, key, context, message, signature)
}

/// `blincs-verify` verifies every shape, and a key commits to its own; the shape and length are
/// checked here as well so that each kind of key takes signatures of its one shape alone.
fn blincs_shape_verifies(shape: [u8; 4], len: usize, key: &[u8; BLINCS_PUBLIC_KEY_BYTES], context: &[u8], message: &[u8], signature: &[u8]) -> bool {
    signature.len() == len
        && signature.starts_with(&shape)
        && blincs_verify::VerifyingKey::from_bytes(*key).verify(context, message, signature).is_ok()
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
    /// BLINCS's verifying key.
    Blincs([u8; BLINCS_PUBLIC_KEY_BYTES]),
}

/// A signature and its scheme. The hybrid's and BLINCS's are boxed: at 2,484 and 4,948 bytes they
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
            (PublicKey::Blincs(key), Scheme::Blincs) => match blincs_vote(context, message) {
                Some(vote) => blincs_verifies(key, BLINCS_VOTE_SIGNATURE_CONTEXT, &vote, body),
                None => blincs_verifies(key, context, message, body),
            },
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

/// The length of the tree a BLINCS key gives ([`SecretKey::blincs_tree`], [`ColdSecretKey::tree`]).
#[cfg(any(test, feature = "blincs-signing"))]
pub const BLINCS_TREE_BYTES: usize = blincs_signer::TREE_BYTES;

/// A BLINCS key, for signing. Making one of the finalizers' shape takes seconds on every thread,
/// and it holds about 200 KiB; one of the bonds' shape takes tens of milliseconds. A signature
/// takes tens of milliseconds on every thread.
#[cfg(any(test, feature = "blincs-signing"))]
pub struct BlincsSecretKey {
    seed: [u8; 32],
    signer: blincs_signer::BlincsSigner,
}

#[cfg(any(test, feature = "blincs-signing"))]
impl BlincsSecretKey {
    fn from_seed(seed: [u8; 32], layers: blincs_signer::Layers) -> BlincsSecretKey {
        BlincsSecretKey { seed, signer: blincs_signer::BlincsSigner::from_seed(&seed, layers) }
    }

    fn from_seed_and_tree(seed: [u8; 32], layers: blincs_signer::Layers, tree: &[u8]) -> Option<BlincsSecretKey> {
        Some(BlincsSecretKey { seed, signer: blincs_signer::BlincsSigner::from_seed_and_tree(&seed, layers, tree)? })
    }

    /// Signs `message` in `context`, and checks the signature before returning it. BLINCS asks for
    /// fresh randomness with every signature; this gives it [`derive`] under `randomness_context`
    /// of the secret seed, the context's length, the context and the message, so one key, context
    /// and message give one signature, as SLH-DSA's deterministic variant does and as the other
    /// schemes here do. Only the key's holder can predict it, which is what BLINCS's message hash
    /// needs of it.
    /// `LEN` is the length of a signature of the key's shape.
    fn sign<const LEN: usize>(&self, randomness_context: &str, context: &[u8], message: &[u8]) -> Result<Box<[u8; LEN]>, Error> {
        let len = u8::try_from(context.len()).map_err(|_| Error::ContextTooLong)?;
        let mut material = Vec::with_capacity(self.seed.len() + 1 + context.len() + message.len());
        material.extend_from_slice(&self.seed);
        material.push(len);
        material.extend_from_slice(context);
        material.extend_from_slice(message);
        let mut opt_rand = [0u8; 32];
        derive(randomness_context, &material, &mut opt_rand);
        let signature = self.signer.sign(&opt_rand, context, message);
        let layers = self.signer.layers();
        if !blincs_shape_verifies(layers.shape_bytes(), LEN, self.signer.public_key(), context, message, &signature) {
            return Err(Error::BadBlincsSignature);
        }
        signature.try_into().map_err(|_| Error::BadBlincsSignature)
    }
}

/// The BLAKE3 key-derivation context of the 32-byte BLINCS seed of a hot key in
/// [`SecretKey::derive`].
pub const BLINCS_HOT_SEED_CONTEXT: &str = "Crosslink hot key v1 BLINCS seed";
/// The BLAKE3 key-derivation context of a BLINCS hot key's per-signature randomness.
pub const BLINCS_HOT_RANDOMNESS_CONTEXT: &str = "Crosslink hot key v1 BLINCS randomness";

/// A secret key and its scheme.
pub enum SecretKey {
    Ed25519(ed25519_zebra::SigningKey),
    MlDsa44Ed25519(Box<HybridSecretKey>),
    #[cfg(any(test, feature = "blincs-signing"))]
    Blincs(Box<BlincsSecretKey>),
}

impl SecretKey {
    /// Derives the `key_index`-th key of `scheme` from a 32-byte seed, with BLAKE3's key
    /// derivation ([`derive`]) of `scheme`'s tag, a zero byte, the index (u32 LE) and the seed:
    /// under [`SIGNING_KEY_CONTEXT`] for an Ed25519 key's secret, and under
    /// [`HYBRID_ED25519_CONTEXT`] and [`HYBRID_ML_DSA_CONTEXT`] for a hybrid key's two halves'
    /// seeds, and under [`BLINCS_HOT_SEED_CONTEXT`] for a BLINCS key's seed. Every
    /// (scheme, index) gives an unrelated key, and the seed and these alone recover it. A BLINCS
    /// key takes seconds to make.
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
            Scheme::Blincs => SecretKey::Blincs(Box::new(BlincsSecretKey::from_seed(
                derived(BLINCS_HOT_SEED_CONTEXT),
                blincs_signer::Layers::FINALIZER,
            ))),
            #[cfg(not(any(test, feature = "blincs-signing")))]
            Scheme::Blincs => return Err(Error::NoBlincsSigner),
        })
    }

    /// The nodes of a BLINCS key's top tree, [`BLINCS_TREE_BYTES`] long, from which
    /// [`SecretKey::derive_from_tree`] makes the key again at once. They are not secret.
    #[cfg(any(test, feature = "blincs-signing"))]
    pub fn blincs_tree(&self) -> Option<&[u8]> {
        match self {
            SecretKey::Blincs(key) => Some(key.signer.tree()),
            SecretKey::Ed25519(_) | SecretKey::MlDsa44Ed25519(_) => None,
        }
    }

    /// The BLINCS key [`SecretKey::derive`] gives for `seed` and `key_index`, from the tree that key
    /// gave. `None` if `tree` is plainly another key's; whatever else is wrong with it, no
    /// signature that fails to verify comes of it.
    #[cfg(any(test, feature = "blincs-signing"))]
    pub fn derive_from_tree(seed: &[u8; 32], key_index: u32, tree: &[u8]) -> Option<SecretKey> {
        let mut blincs_seed = [0u8; 32];
        derive(BLINCS_HOT_SEED_CONTEXT, &derivation_input(Scheme::Blincs, seed, key_index), &mut blincs_seed);
        Some(SecretKey::Blincs(Box::new(BlincsSecretKey::from_seed_and_tree(blincs_seed, blincs_signer::Layers::FINALIZER, tree)?)))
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
            SecretKey::Blincs(key) => PublicKey::Blincs(*key.signer.public_key()),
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
                let signature = match blincs_vote(context, message) {
                    Some(vote) => key.sign(BLINCS_HOT_RANDOMNESS_CONTEXT, BLINCS_VOTE_SIGNATURE_CONTEXT, &vote)?,
                    None => key.sign(BLINCS_HOT_RANDOMNESS_CONTEXT, context, message)?,
                };
                Ok(Signature::Blincs(signature))
            }
        }
    }
}

/// The BLAKE3 key-derivation context of the 32-byte BLINCS seed a cold seed gives
/// ([`ColdSecretKey::from_cold_seed`]).
pub const BLINCS_SEED_CONTEXT: &str = "Crosslink cold key v1 BLINCS seed";
/// The BLAKE3 key-derivation context of a cold key's per-signature randomness.
pub const BLINCS_COLD_RANDOMNESS_CONTEXT: &str = "Crosslink cold key v1 BLINCS randomness";

/// A cold public key and its scheme. BLINCS is the only cold-key scheme.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColdPublicKey {
    /// BLINCS's verifying key.
    Blincs([u8; BLINCS_PUBLIC_KEY_BYTES]),
}

/// A cold key's signature and its scheme. Boxed: a BLINCS signature is 4,948 bytes.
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

    /// Whether `signature` is this key's over `message` in `context`.
    pub fn verify(&self, context: &[u8], message: &[u8], signature: &ColdSignature) -> bool {
        match (self, signature) {
            (ColdPublicKey::Blincs(key), ColdSignature::Blincs(sig)) => blincs_verifies(key, context, message, &sig[..]),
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
pub struct ColdSecretKey(BlincsSecretKey);

#[cfg(any(test, feature = "blincs-signing"))]
impl ColdSecretKey {
    /// The BLINCS key whose seed is [`derive`] of `cold_seed` under [`BLINCS_SEED_CONTEXT`]. Takes
    /// seconds.
    pub fn from_cold_seed(cold_seed: &[u8; 32]) -> ColdSecretKey {
        ColdSecretKey(BlincsSecretKey::from_seed(cold_blincs_seed(cold_seed), blincs_signer::Layers::FINALIZER))
    }

    /// The key of [`ColdSecretKey::from_cold_seed`], from the tree that key gave
    /// ([`ColdSecretKey::tree`]): see [`SecretKey::derive_from_tree`].
    pub fn from_cold_seed_and_tree(cold_seed: &[u8; 32], tree: &[u8]) -> Option<ColdSecretKey> {
        BlincsSecretKey::from_seed_and_tree(cold_blincs_seed(cold_seed), blincs_signer::Layers::FINALIZER, tree).map(ColdSecretKey)
    }

    pub fn public_key(&self) -> ColdPublicKey {
        ColdPublicKey::Blincs(*self.0.signer.public_key())
    }

    /// The nodes of the key's top tree, [`BLINCS_TREE_BYTES`] long. They are not secret.
    pub fn tree(&self) -> &[u8] {
        self.0.signer.tree()
    }

    /// Signs `message` in `context`, as [`ColdPublicKey::verify`] checks it. One key, context and
    /// message give one signature.
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<ColdSignature, Error> {
        self.0.sign(BLINCS_COLD_RANDOMNESS_CONTEXT, context, message).map(ColdSignature::Blincs)
    }
}

/// The length of a bond key's tree ([`BlincsBondKey::tree`]).
#[cfg(any(test, feature = "blincs-signing"))]
pub const BLINCS_BOND_TREE_BYTES: usize = blincs_signer::Layers::BOND.tree_bytes();

/// A BLINCS key of the bonds' shape, [`BLINCS_BOND_SHAPE`], made from a 32-byte seed its owner
/// derives (`bft::BondSigningKey`), which draws each signature's randomness under
/// `randomness_context` ([`BlincsSecretKey::sign`]). Making one takes tens of milliseconds;
/// [`BlincsBondKey::from_seed_and_tree`] makes it again at once.
#[cfg(any(test, feature = "blincs-signing"))]
pub struct BlincsBondKey {
    key: BlincsSecretKey,
    randomness_context: &'static str,
}

#[cfg(any(test, feature = "blincs-signing"))]
impl BlincsBondKey {
    pub fn from_seed(seed: [u8; 32], randomness_context: &'static str) -> BlincsBondKey {
        BlincsBondKey { key: BlincsSecretKey::from_seed(seed, blincs_signer::Layers::BOND), randomness_context }
    }

    /// The key of [`BlincsBondKey::from_seed`], from the tree that key gave
    /// ([`BlincsBondKey::tree`]): see [`SecretKey::derive_from_tree`].
    pub fn from_seed_and_tree(seed: [u8; 32], tree: &[u8], randomness_context: &'static str) -> Option<BlincsBondKey> {
        let key = BlincsSecretKey::from_seed_and_tree(seed, blincs_signer::Layers::BOND, tree)?;
        Some(BlincsBondKey { key, randomness_context })
    }

    /// BLINCS's verifying key, untagged.
    pub fn public_key(&self) -> [u8; BLINCS_PUBLIC_KEY_BYTES] {
        *self.key.signer.public_key()
    }

    /// The nodes of the key's top tree, [`BLINCS_BOND_TREE_BYTES`] long. They are not secret.
    pub fn tree(&self) -> &[u8] {
        self.key.signer.tree()
    }

    /// Signs `message` in `context`, untagged, as [`blincs_bond_verifies`] checks it. One key,
    /// context and message give one signature.
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<Box<[u8; BLINCS_BOND_SIGNATURE_BYTES]>, Error> {
        self.key.sign(self.randomness_context, context, message)
    }
}

#[cfg(any(test, feature = "blincs-signing"))]
fn cold_blincs_seed(cold_seed: &[u8; 32]) -> [u8; 32] {
    let mut seed = [0u8; 32];
    derive(BLINCS_SEED_CONTEXT, cold_seed, &mut seed);
    seed
}

#[cfg(test)]
pub(in crate::bft) mod tests;
