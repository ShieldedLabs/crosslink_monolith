//! Signature schemes for Crosslink's finalizer keys, behind one interface (post-quantum plan).
//! D28's votes, proposals and hellos, and the certificates made of its precommits, sign and
//! verify through it.
//!
//! A key or a signature carries its scheme as a one-byte tag ahead of its fixed-size bytes, so a
//! verifier takes the scheme from the tag and never tries another one on failure. Bonsai's own
//! wire format names no revision, so its tag names the revision too: a later Bonsai revision gets
//! a new tag, never this one.
//!
//! Every signature binds a context, as FIPS 205 does, so that one key's signatures for one purpose
//! are never signatures for another. Bonsai encodes the context itself; for Ed25519 the bytes
//! signed are `0 || len(context) || context || message`, the same encoding.

use std::boxed::Box;
use std::vec::Vec;

/// A signature scheme, as tagged on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Scheme {
    /// Ed25519, as `ed25519_zebra` implements it.
    Ed25519 = 1,
    /// Bonsai `ZPQ-B2SB-160` (ZIP 274), as `zpq-blake2-160` 0.4.0 defines it.
    Bonsai040 = 2,
}

/// Bonsai 0.4.0's public key and signature sizes; `zpq-blake2-160` asserts them below.
const BONSAI_PUBLIC_KEY_BYTES: usize = 40;
const BONSAI_SIGNATURE_BYTES: usize = 7812;
#[cfg(feature = "bonsai")]
const _: () = assert!(
    zpq_blake2_160::PUBLIC_KEY_BYTES == BONSAI_PUBLIC_KEY_BYTES
        && zpq_blake2_160::SIGNATURE_BYTES == BONSAI_SIGNATURE_BYTES
);

/// The longest context a signature binds, as FIPS 205 allows.
pub const MAX_CONTEXT_BYTES: usize = 255;

/// The longest tagged public key and signature of any scheme this build can verify. Formats that
/// reserve fixed space for a key or a signature reserve this much; a build without `bonsai` cannot
/// hold a Bonsai signature, which it could not verify anyway.
#[cfg(feature = "bonsai")]
pub const MAX_TAGGED_PUBLIC_KEY_BYTES: usize = 1 + BONSAI_PUBLIC_KEY_BYTES;
#[cfg(feature = "bonsai")]
pub const MAX_TAGGED_SIGNATURE_BYTES: usize = 1 + BONSAI_SIGNATURE_BYTES;
#[cfg(not(feature = "bonsai"))]
pub const MAX_TAGGED_PUBLIC_KEY_BYTES: usize = 1 + 32;
#[cfg(not(feature = "bonsai"))]
pub const MAX_TAGGED_SIGNATURE_BYTES: usize = 1 + 64;

impl Scheme {
    pub fn from_tag(tag: u8) -> Option<Scheme> {
        match tag {
            1 => Some(Scheme::Ed25519),
            2 => Some(Scheme::Bonsai040),
            _ => None,
        }
    }

    pub const fn public_key_len(self) -> usize {
        match self {
            Scheme::Ed25519 => 32,
            Scheme::Bonsai040 => BONSAI_PUBLIC_KEY_BYTES,
        }
    }

    pub const fn signature_len(self) -> usize {
        match self {
            Scheme::Ed25519 => 64,
            Scheme::Bonsai040 => BONSAI_SIGNATURE_BYTES,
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
    /// This build has no signer for the scheme (Bonsai needs the `bonsai` feature).
    SchemeUnavailable(Scheme),
    #[cfg(feature = "bonsai")]
    Bonsai(zpq_blake2_160::Error),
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

/// A public key and its scheme.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PublicKey {
    Ed25519([u8; 32]),
    Bonsai040([u8; BONSAI_PUBLIC_KEY_BYTES]),
}

/// A signature and its scheme. Bonsai's is boxed: at 7,812 bytes it is too large to move about
/// by value.
#[derive(Clone, PartialEq, Eq)]
pub enum Signature {
    Ed25519([u8; 64]),
    Bonsai040(Box<[u8; BONSAI_SIGNATURE_BYTES]>),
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
            PublicKey::Bonsai040(_) => Scheme::Bonsai040,
        }
    }

    /// The tag, then the key.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            PublicKey::Ed25519(key) => tagged(Scheme::Ed25519, key),
            PublicKey::Bonsai040(key) => tagged(Scheme::Bonsai040, key),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<PublicKey> {
        let (scheme, body) = untagged(bytes, Scheme::public_key_len)?;
        Some(match scheme {
            Scheme::Ed25519 => PublicKey::Ed25519(body.try_into().ok()?),
            Scheme::Bonsai040 => PublicKey::Bonsai040(body.try_into().ok()?),
        })
    }

    /// Whether `signature` is this key's, of its scheme, over `message` in `context`. A signature
    /// of another scheme never verifies, and a build without the `bonsai` feature verifies no
    /// Bonsai signature.
    pub fn verify(&self, context: &[u8], message: &[u8], signature: &Signature) -> bool {
        match signature {
            Signature::Ed25519(sig) => self.verify_body(context, message, Scheme::Ed25519, sig),
            Signature::Bonsai040(sig) => self.verify_body(context, message, Scheme::Bonsai040, &sig[..]),
        }
    }

    /// Like [`PublicKey::verify`], for a signature still in its tagged bytes, so a verifier need
    /// not copy a Bonsai signature out of a frame first. Bytes that are no tagged signature never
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
            #[cfg(feature = "bonsai")]
            (PublicKey::Bonsai040(key), Scheme::Bonsai040) => zpq_blake2_160::verify(key, message, context, body),
            _ => false,
        }
    }
}

/// The BLAKE3 key-derivation context of [`cold_key_hash`].
pub const COLD_KEY_CONTEXT: &str = "Crosslink cold key v1";
/// The BLAKE3 key-derivation context of [`SecretKey::derive`].
pub const SIGNING_KEY_CONTEXT: &str = "Crosslink signing key v1";

/// Fills `out` with BLAKE3's key derivation function of `key_material` under `context`, computed
/// by `blake3-servil-core`. Every hash the post-quantum design adds is this, each under a context
/// of its own, so no two of them give one output for two purposes. The first 32 bytes are
/// BLAKE3's `derive_key`; a longer `out` takes more of its extendable output.
pub fn derive(context: &str, key_material: &[u8], out: &mut [u8]) {
    // The crate refuses to hash before its startup self-test has run: the first call in a process
    // runs it, and every later one returns at once.
    blake3_servil_core::initialize();
    blake3_servil_core::convenience::hash_xof(blake3_servil_core::Mode::DeriveKey(context), key_material).fill(out);
}

/// `K`: the hash of a tagged cold public key. The scheme's tag is hashed with the key, so one
/// key's bytes under two schemes give two hashes.
pub fn cold_key_hash(cold_key: &PublicKey) -> [u8; 32] {
    let mut hash = [0; 32];
    derive(COLD_KEY_CONTEXT, &cold_key.to_bytes(), &mut hash);
    hash
}

/// A finalizer's identity: `K` of its cold key ([`cold_key_hash`]). Rosters, bonds and votes name
/// the identity, never a signing key, so a new hot key leaves who the finalizer is unchanged.
// TODO (PQ I3): the identity becomes BLAKE3 under "Crosslink identity v1" of the chain id, `K` and
// BLAKE3 under "Crosslink intent v1" of `r`, so that it commits to `r`; this then takes those too.
pub fn identity_of(cold_key: &PublicKey) -> [u8; 32] {
    cold_key_hash(cold_key)
}

/// A signature in its tagged bytes, checked on parse to be a whole signature of a known scheme:
/// for formats that carry a signature of any scheme in one field.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaggedSignature(Vec<u8>);

impl TaggedSignature {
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

    /// A signature of the longest scheme this build holds, all zero after its tag: for sizing.
    pub fn longest() -> TaggedSignature {
        let scheme = [Scheme::Ed25519, Scheme::Bonsai040]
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
            Signature::Bonsai040(_) => Scheme::Bonsai040,
        }
    }

    /// The tag, then the signature.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Signature::Ed25519(sig) => tagged(Scheme::Ed25519, sig),
            Signature::Bonsai040(sig) => tagged(Scheme::Bonsai040, &sig[..]),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Signature> {
        let (scheme, body) = untagged(bytes, Scheme::signature_len)?;
        Some(match scheme {
            Scheme::Ed25519 => Signature::Ed25519(body.try_into().ok()?),
            Scheme::Bonsai040 => Signature::Bonsai040(Box::new(body.try_into().ok()?)),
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

impl core::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PublicKey({:?}, ", self.scheme())?;
        for byte in &self.to_bytes()[1..] {
            write!(f, "{byte:02x}")?;
        }
        write!(f, ")")
    }
}

/// How large a Bonsai key's signing budget is. Both modes share the verifier and the public key
/// format; a custody key prepares far more one-time keys, so it is slower to make and holds more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BonsaiMode {
    /// About 2^21 signatures.
    Regular,
    /// About 2^28 signatures.
    Custody,
}

/// Which kind of secret key to derive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySpec {
    Ed25519,
    Bonsai040(BonsaiMode),
}

impl KeySpec {
    pub fn scheme(self) -> Scheme {
        match self {
            KeySpec::Ed25519 => Scheme::Ed25519,
            KeySpec::Bonsai040(_) => Scheme::Bonsai040,
        }
    }

    /// The byte that tells the derivation's modes apart (0 for a scheme without modes).
    fn mode_byte(self) -> u8 {
        match self {
            KeySpec::Ed25519 | KeySpec::Bonsai040(BonsaiMode::Regular) => 0,
            KeySpec::Bonsai040(BonsaiMode::Custody) => 1,
        }
    }
}

/// A secret key and its scheme.
pub enum SecretKey {
    Ed25519(ed25519_zebra::SigningKey),
    #[cfg(feature = "bonsai")]
    Bonsai040(Box<zpq_blake2_160::SigningKey>),
}

impl SecretKey {
    /// Derives the `key_index`-th key of kind `spec` from a 32-byte seed. The scheme's tag, the
    /// mode and the index all enter the derivation, so every (scheme revision, mode, index) gives
    /// an unrelated key, as Bonsai asks of a public seed ("derive it on a path unique to the
    /// revision, mode and key index"). Deterministic: the seed and these alone recover the key.
    pub fn derive(spec: KeySpec, seed: &[u8; 32], key_index: u32) -> Result<SecretKey, Error> {
        let mut input = [0u8; 2 + 4 + 32];
        input[0] = spec.scheme() as u8;
        input[1] = spec.mode_byte();
        input[2..6].copy_from_slice(&key_index.to_le_bytes());
        input[6..].copy_from_slice(seed);
        let mut derived = [0u8; 64];
        derive(SIGNING_KEY_CONTEXT, &input, &mut derived);
        match spec {
            KeySpec::Ed25519 => {
                let secret: [u8; 32] = derived[..32].try_into().expect("32 of 64 bytes");
                Ok(SecretKey::Ed25519(ed25519_zebra::SigningKey::from(secret)))
            }
            #[cfg(feature = "bonsai")]
            KeySpec::Bonsai040(mode) => {
                let mut secret: [u8; 40] = derived[..40].try_into().expect("40 of 64 bytes");
                let pk_seed: [u8; 20] = derived[40..60].try_into().expect("20 of 64 bytes");
                let mode = match mode {
                    BonsaiMode::Regular => zpq_blake2_160::KeyMode::Regular,
                    BonsaiMode::Custody => zpq_blake2_160::KeyMode::Custody,
                };
                // `from_seed` wipes `secret` once it has derived the key's own secrets from it.
                Ok(SecretKey::Bonsai040(Box::new(zpq_blake2_160::SigningKey::from_seed(mode, &mut secret, pk_seed))))
            }
            #[cfg(not(feature = "bonsai"))]
            KeySpec::Bonsai040(_) => Err(Error::SchemeUnavailable(Scheme::Bonsai040)),
        }
    }

    pub fn scheme(&self) -> Scheme {
        match self {
            SecretKey::Ed25519(_) => Scheme::Ed25519,
            #[cfg(feature = "bonsai")]
            SecretKey::Bonsai040(_) => Scheme::Bonsai040,
        }
    }

    pub fn public_key(&self) -> PublicKey {
        match self {
            SecretKey::Ed25519(key) => {
                PublicKey::Ed25519(ed25519_zebra::VerificationKeyBytes::from(key).into())
            }
            #[cfg(feature = "bonsai")]
            SecretKey::Bonsai040(key) => PublicKey::Bonsai040(key.public_key()),
        }
    }

    /// Signs `message` in `context`. A Bonsai key is stateless and does not count what it signs:
    /// keeping within its budget (see [`BonsaiMode`]) is the caller's job.
    pub fn sign(&self, context: &[u8], message: &[u8]) -> Result<Signature, Error> {
        if context.len() > MAX_CONTEXT_BYTES {
            return Err(Error::ContextTooLong);
        }
        match self {
            SecretKey::Ed25519(key) => {
                let bytes = context_message(context, message).ok_or(Error::ContextTooLong)?;
                Ok(Signature::Ed25519(key.sign(&bytes).into()))
            }
            #[cfg(feature = "bonsai")]
            SecretKey::Bonsai040(key) => {
                key.sign(message, context).map(|sig| Signature::Bonsai040(Box::new(sig))).map_err(Error::Bonsai)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{eprintln, format, vec};

    use super::*;

    const SEED: [u8; 32] = [7; 32];

    fn specs() -> Vec<KeySpec> {
        let mut specs = vec![KeySpec::Ed25519];
        if cfg!(feature = "bonsai") {
            specs.push(KeySpec::Bonsai040(BonsaiMode::Regular));
        }
        specs
    }

    #[test]
    fn a_signature_verifies_only_for_its_key_message_and_context() {
        for spec in specs() {
            let key = SecretKey::derive(spec, &SEED, 0).unwrap();
            let other = SecretKey::derive(spec, &SEED, 1).unwrap();
            let public = key.public_key();
            let sig = key.sign(b"vote", b"height 5").unwrap();
            assert_eq!(sig.scheme(), spec.scheme());
            assert!(public.verify(b"vote", b"height 5", &sig), "{spec:?}");
            assert!(!public.verify(b"vote", b"height 6", &sig), "{spec:?}: another message");
            assert!(!public.verify(b"proposal", b"height 5", &sig), "{spec:?}: another context");
            assert!(!other.public_key().verify(b"vote", b"height 5", &sig), "{spec:?}: another key");
            assert!(key.sign(&[0; MAX_CONTEXT_BYTES + 1], b"x").is_err());
        }
    }

    #[test]
    fn keys_and_signatures_read_back_from_their_tagged_bytes_and_nothing_else_does() {
        for spec in specs() {
            let key = SecretKey::derive(spec, &SEED, 0).unwrap();
            let public = key.public_key();
            let sig = key.sign(b"c", b"m").unwrap();
            let (public_bytes, sig_bytes) = (public.to_bytes(), sig.to_bytes());
            assert_eq!(public_bytes.len(), 1 + spec.scheme().public_key_len());
            assert_eq!(sig_bytes.len(), 1 + spec.scheme().signature_len());
            assert_eq!(PublicKey::from_bytes(&public_bytes), Some(public.clone()));
            assert_eq!(Signature::from_bytes(&sig_bytes), Some(sig.clone()));
            assert_eq!(Signature::from_bytes(&sig_bytes[..sig_bytes.len() - 1]), None, "short");
            let mut long = sig_bytes.clone();
            long.push(0);
            assert_eq!(Signature::from_bytes(&long), None, "long");
            let mut unknown = public_bytes.clone();
            unknown[0] = 0xff;
            assert_eq!(PublicKey::from_bytes(&unknown), None, "unknown tag");
            assert!(public_bytes.len() <= MAX_TAGGED_PUBLIC_KEY_BYTES && sig_bytes.len() <= MAX_TAGGED_SIGNATURE_BYTES);
            assert_eq!(Scheme::tagged_signature_len(sig_bytes[0]), Some(sig_bytes.len()));
            assert!(public.verify_tagged(b"c", b"m", &sig_bytes));
            assert!(!public.verify_tagged(b"c", b"m", &sig_bytes[..sig_bytes.len() - 1]), "short");
            assert!(!public.verify_tagged(b"c", b"m", &long), "long");
            let tagged = TaggedSignature::from_bytes(&sig_bytes).unwrap();
            assert_eq!(tagged.as_bytes(), &sig_bytes[..]);
            assert_eq!(tagged, TaggedSignature::from(&sig));
            assert_eq!(TaggedSignature::from_bytes(&long), None, "long");
        }
    }

    /// `derive` against the `derive_key` cases of BLAKE3's published test vectors
    /// (`test_vectors/test_vectors.json` in github.com/BLAKE3-team/BLAKE3, copied from that file,
    /// not computed here): the input is `input_len` bytes, byte `i` being `i % 251`, under the
    /// file's context string, and the expected output is the file's 131 extended bytes.
    #[test]
    fn derive_matches_blake3_published_vectors() {
        const CONTEXT: &str = "BLAKE3 2019-12-27 16:29:52 test vectors context";
        const CASES: [(usize, &str); 3] = [
            (0, "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d905630c8be290dfcf3e6842f13bddd573c098c3f17361f1f206b8cad9d088aa4a3f746752c6b0ce6a83b0da81d59649257cdf8eb3e9f7d4998e41021fac119deefb896224ac99f860011f73609e6e0e4540f93b273e56547dfd3aa1a035ba6689d89a0"),
            (65, "51fd05c3c1cfbc8ed67d139ad76f5cf8236cd2acd26627a30c104dfd9d3ff8a82b02e8bd36d8498a75ad8c8e9b15eb386970283d6dd42c8ae7911cc592887fdbe26a0a5f0bf821cd92986c60b2502c9be3f98a9c133a7e8045ea867e0828c7252e739321f7c2d65daee4468eb4429efae469a42763f1f94977435d10dccae3e3dce88d"),
            (1025, "effaa245f065fbf82ac186839a249707c3bddf6d3fdda22d1b95a3c970379bcb5d31013a167509e9066273ab6e2123bc835b408b067d88f96addb550d96b6852dad38e320b9d940f86db74d398c770f462118b35d2724efa13da97194491d96dd37c3c09cbef665953f2ee85ec83d88b88d11547a6f911c8217cca46defa2751e7f3ad"),
        ];
        for (input_len, expected) in CASES {
            let input: Vec<u8> = (0..input_len).map(|i| (i % 251) as u8).collect();
            let mut out = [0u8; 131];
            derive(CONTEXT, &input, &mut out);
            let hex: std::string::String = out.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(hex, expected, "input_len {input_len}");
        }
    }

    /// The derivations agree with the key derivation of the reference `blake3` crate, the
    /// implementation `blake3-servil-core` was forked from.
    #[test]
    fn derivations_match_the_reference_blake3_crate() {
        let ed = SecretKey::derive(KeySpec::Ed25519, &SEED, 0).unwrap().public_key();
        assert_eq!(cold_key_hash(&ed), blake3::derive_key(COLD_KEY_CONTEXT, &ed.to_bytes()));
        let mut ours = [0u8; 64];
        derive(SIGNING_KEY_CONTEXT, b"key material", &mut ours);
        let mut reference = [0u8; 64];
        blake3::Hasher::new_derive_key(SIGNING_KEY_CONTEXT).update(b"key material").finalize_xof().fill(&mut reference);
        assert_eq!(ours, reference);
    }

    #[test]
    fn identities_are_pinned_and_bind_the_scheme() {
        let ed = SecretKey::derive(KeySpec::Ed25519, &SEED, 0).unwrap().public_key();
        let PublicKey::Ed25519(bytes) = ed else { unreachable!() };
        let mut as_bonsai = [0; BONSAI_PUBLIC_KEY_BYTES];
        as_bonsai[..32].copy_from_slice(&bytes);
        assert_ne!(identity_of(&ed), identity_of(&PublicKey::Bonsai040(as_bonsai)));
        let hex: std::string::String = identity_of(&ed).iter().map(|b| format!("{b:02x}")).collect();
        // Recorded from the code; `derivations_match_the_reference_blake3_crate` holds `K` to the
        // reference `blake3` crate.
        assert_eq!(hex, "a71d7eeab7142d8b630666b66d9539b6eecb8af1e761c5e84c4e693a7a05ad30");
    }

    #[test]
    fn a_signature_of_one_scheme_never_verifies_under_another() {
        let ed = SecretKey::derive(KeySpec::Ed25519, &SEED, 0).unwrap();
        let sig = ed.sign(b"c", b"m").unwrap();
        // A Bonsai key of any bytes, against an Ed25519 signature.
        assert!(!PublicKey::Bonsai040([0; BONSAI_PUBLIC_KEY_BYTES]).verify(b"c", b"m", &sig));
        let bonsai_sig = Signature::Bonsai040(Box::new([0; BONSAI_SIGNATURE_BYTES]));
        assert!(!ed.public_key().verify(b"c", b"m", &bonsai_sig));
    }

    /// The derivation is pinned: a wallet recovers its keys from the seed alone, so a change to
    /// it would lose them. Recorded from the code.
    #[test]
    fn derived_keys_are_pinned() {
        let ed = SecretKey::derive(KeySpec::Ed25519, &SEED, 0).unwrap().public_key();
        assert_eq!(format!("{ed:?}"), "PublicKey(Ed25519, 8e235237924f09cfb9d938b87d383cae2d27f7dd93599013b3b41d2e9b789178)");
        #[cfg(feature = "bonsai")]
        {
            let bonsai = SecretKey::derive(KeySpec::Bonsai040(BonsaiMode::Regular), &SEED, 0).unwrap().public_key();
            assert_eq!(format!("{bonsai:?}"), "PublicKey(Bonsai040, 8bed449e9625a7401b4224dc48b9262f55925274766985d3768be74827ef380d01b9f3dcae25dcc6)");
        }
    }

    /// Times making a key, signing and verifying for each scheme. Run with
    /// `cargo test --release -p zcash_primitives --features bonsai -- --ignored --nocapture bench_`.
    #[test]
    #[ignore]
    fn bench_signature_schemes() {
        use std::time::Instant;
        let mut specs = specs();
        if cfg!(feature = "bonsai") {
            specs.push(KeySpec::Bonsai040(BonsaiMode::Custody));
        }
        for spec in specs {
            let started = Instant::now();
            let key = SecretKey::derive(spec, &SEED, 0).unwrap();
            let keygen = started.elapsed();
            let public = key.public_key();
            const N: u32 = 20;
            let started = Instant::now();
            let sigs: Vec<Signature> = (0..N).map(|i| key.sign(b"bench", &i.to_le_bytes()).unwrap()).collect();
            let sign = started.elapsed() / N;
            let started = Instant::now();
            for (i, sig) in (0..N).zip(&sigs) {
                assert!(public.verify(b"bench", &i.to_le_bytes(), sig));
            }
            let verify = started.elapsed() / N;
            eprintln!(
                "{spec:?}: key {keygen:?}, sign {sign:?}, verify {verify:?}, public key {} B, signature {} B",
                spec.scheme().public_key_len(),
                spec.scheme().signature_len(),
            );
        }
    }
}
