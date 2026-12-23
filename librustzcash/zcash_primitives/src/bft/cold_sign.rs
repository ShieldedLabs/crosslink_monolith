//! Cold-key custody (post-quantum plan, "Cold-key custody API"). A finalizer's cold key signs
//! rarely and is meant to be kept away from any node, so what it signs travels as a request and
//! comes back as a response, whatever carries them (a file, a QR code, an STP control message):
//!
//! 1. Whoever prepares an artefact (a node, for a hot-key certificate) makes a
//!    [`ColdSignRequest`] from the artefact's parts.
//! 2. The cold key's custody, a [`ColdSigner`], shows a person [`ColdSignRequest::summary`],
//!    checks that the request is for its own key and identity, and signs the bytes it recomputes
//!    from the parts, never the bytes the request carries.
//! 3. [`ColdSignRequest::complete`] turns the request and the [`ColdSignResponse`] into the
//!    artefact, which is then checked as any other.
//!
//! Every custody option signs the bytes of one encoding (`hot_key::UnsignedHotKeyCertificate`),
//! so a signature made one way completes a request prepared another.

use std::io::{self, Read, Write};
use std::string::String;
use std::vec::Vec;

use super::hot_key::{self, read_tagged, HotKeyCertificate, UnsignedHotKeyCertificate};
use super::scheme::{self, derive, ColdPublicKey, ColdSignature, PublicKey};
use super::PubKeyID;

#[cfg(any(test, feature = "blincs-signing"))]
use {
    super::identity::ColdIdentity,
    super::scheme::ColdSecretKey,
    std::path::PathBuf,
    std::sync::Mutex,
};

/// A request's first byte.
pub const REQUEST_FORMAT: u8 = 1;

/// A response's first byte.
pub const RESPONSE_FORMAT: u8 = 1;

/// The BLAKE3 key-derivation context of [`ColdSignRequest::digest`].
pub const REQUEST_DIGEST_CONTEXT: &str = "Crosslink cold sign request v1";

/// The BLAKE3 key-derivation context of [`hot_key_fingerprint`].
pub const HOT_KEY_FINGERPRINT_CONTEXT: &str = "Crosslink hot key fingerprint v1";

/// The length of [`hot_key_fingerprint`].
pub const HOT_KEY_FINGERPRINT_BYTES: usize = 8;

/// A short name for a tagged hot key, for a person to compare where the full key is too long to
/// read: a request's summary shows it, and so does the node that prepared the request
/// (`finalizer.cold_sign_request`). It names the key to a person; it proves nothing.
pub fn hot_key_fingerprint(hot_key: &PublicKey) -> [u8; HOT_KEY_FINGERPRINT_BYTES] {
    let mut fingerprint = [0u8; HOT_KEY_FINGERPRINT_BYTES];
    derive(HOT_KEY_FINGERPRINT_CONTEXT, &hot_key.to_bytes(), &mut fingerprint);
    fingerprint
}

/// The longest `to_sign` a request may carry: far above any artefact's (a hot-key certificate's
/// is under 1,500 bytes), and low enough that reading one allocates little.
pub const MAX_TO_SIGN_BYTES: usize = 1 << 16;

/// The byte that names a request's kind.
const HOT_KEY_CERTIFICATE_KIND: u8 = 1;

/// What a cold key is asked to sign, with the parts its bytes are made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdSignKind {
    /// A hot-key certificate, signed under `hot_key::CONTEXT`.
    HotKeyCertificate(UnsignedHotKeyCertificate),
}

/// An artefact a cold key's signature completed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdSigned {
    HotKeyCertificate(HotKeyCertificate),
}

impl ColdSignKind {
    fn tag(&self) -> u8 {
        match self {
            ColdSignKind::HotKeyCertificate(_) => HOT_KEY_CERTIFICATE_KIND,
        }
    }

    /// The context the cold key signs this kind under.
    pub fn context(&self) -> &'static [u8] {
        match self {
            ColdSignKind::HotKeyCertificate(_) => hot_key::CONTEXT,
        }
    }

    /// The chain the artefact is for.
    pub fn chain_id(&self) -> [u8; 32] {
        match self {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.chain_id,
        }
    }

    /// The cold key that must sign it.
    pub fn cold_key(&self) -> ColdPublicKey {
        match self {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.cold_key,
        }
    }

    /// The identity the artefact speaks for, derived from its parts.
    pub fn identity(&self) -> [u8; 32] {
        match self {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.identity(),
        }
    }

    /// The intent commitment the artefact names, which only its identity's cold seed gives.
    pub fn intent_commitment(&self) -> [u8; 32] {
        match self {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.intent_commitment,
        }
    }

    /// The bytes the cold key signs, made from the parts.
    pub fn bytes_to_sign(&self) -> Vec<u8> {
        match self {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.bytes_to_sign(),
        }
    }
}

/// A request to a cold key's custody. `chain`, `identity` and `to_sign` are what the parts in
/// `kind` give ([`ColdSignRequest::new`]); [`ColdSignRequest::check`] says whether they do, and
/// a signer refuses a request they do not.
///
/// Bytes: [`REQUEST_FORMAT`], the kind (1), `chain` (32), `identity` (32), the kind's parts
/// (for a hot-key certificate, `UnsignedHotKeyCertificate`'s bytes), the length of `to_sign`
/// (u32 LE, at most [`MAX_TO_SIGN_BYTES`]), `to_sign`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColdSignRequest {
    pub kind: ColdSignKind,
    pub chain: [u8; 32],
    pub identity: [u8; 32],
    pub to_sign: Vec<u8>,
}

/// A cold key's answer to a request: the digest of the request it signed, the key and the
/// signature over the request's recomputed `to_sign`, under its kind's context.
///
/// Bytes: [`RESPONSE_FORMAT`], `request_digest` (32), `cold` (tagged), `sig` (tagged).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColdSignResponse {
    pub request_digest: [u8; 32],
    pub cold: ColdPublicKey,
    pub sig: ColdSignature,
}

/// Why a request is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RequestError {
    /// Its chain is not the one its parts name.
    ChainMismatch,
    /// Its identity is not the one its parts give.
    IdentityMismatch,
    /// Its `to_sign` is not the bytes its parts give.
    ToSignMismatch,
}

/// Why a response does not complete a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResponseError {
    /// The request itself is refused.
    Request(RequestError),
    /// It answers another request.
    WrongRequest,
    /// Its key is not the cold key the request names.
    WrongColdKey,
    /// Its signature does not verify.
    BadSignature,
}

/// Why a signer did not sign.
#[derive(Debug)]
#[non_exhaustive]
pub enum ColdSignError {
    /// The request is refused ([`ColdSignRequest::check`]).
    Request(RequestError),
    /// The request names another cold key than the signer's.
    WrongColdKey,
    /// The request names an intent commitment, and so an identity, that is not the signer's on its
    /// chain.
    WrongIdentity,
    /// The key did not sign.
    Signing(scheme::Error),
}

impl core::fmt::Display for RequestError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            RequestError::ChainMismatch => "its chain is not the one its parts name",
            RequestError::IdentityMismatch => "its identity is not the one its parts give",
            RequestError::ToSignMismatch => "the bytes it asks to have signed are not the ones its parts give",
        })
    }
}

impl core::fmt::Display for ResponseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ResponseError::Request(error) => write!(f, "the request is refused: {error}"),
            ResponseError::WrongRequest => f.write_str("the response answers another request"),
            ResponseError::WrongColdKey => f.write_str("the response is signed by another cold key than the request names"),
            ResponseError::BadSignature => f.write_str("the response's signature does not verify"),
        }
    }
}

impl core::fmt::Display for ColdSignError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ColdSignError::Request(error) => write!(f, "the request is refused: {error}"),
            ColdSignError::WrongColdKey => f.write_str("the request is for another cold key"),
            ColdSignError::WrongIdentity => f.write_str("the request is for another identity of this cold key"),
            ColdSignError::Signing(error) => write!(f, "the cold key did not sign: {error:?}"),
        }
    }
}

impl From<RequestError> for ColdSignError {
    fn from(error: RequestError) -> ColdSignError {
        ColdSignError::Request(error)
    }
}

impl From<RequestError> for ResponseError {
    fn from(error: RequestError) -> ResponseError {
        ResponseError::Request(error)
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, std::format!("invalid {what} in a cold sign request or response"))
}

impl ColdSignRequest {
    /// The request for `kind`, its chain, identity and bytes to sign made from its parts.
    pub fn new(kind: ColdSignKind) -> ColdSignRequest {
        ColdSignRequest { chain: kind.chain_id(), identity: kind.identity(), to_sign: kind.bytes_to_sign(), kind }
    }

    /// The request for the hot-key certificate these parts make.
    pub fn hot_key_certificate(unsigned: UnsignedHotKeyCertificate) -> ColdSignRequest {
        ColdSignRequest::new(ColdSignKind::HotKeyCertificate(unsigned))
    }

    /// Whether `chain`, `identity` and `to_sign` are what `kind`'s parts give.
    pub fn check(&self) -> Result<(), RequestError> {
        if self.chain != self.kind.chain_id() {
            return Err(RequestError::ChainMismatch);
        }
        if self.identity != self.kind.identity() {
            return Err(RequestError::IdentityMismatch);
        }
        if self.to_sign != self.kind.bytes_to_sign() {
            return Err(RequestError::ToSignMismatch);
        }
        Ok(())
    }

    /// The digest a response names the request by: [`derive`] of its bytes under
    /// [`REQUEST_DIGEST_CONTEXT`].
    pub fn digest(&self) -> [u8; 32] {
        let mut digest = [0u8; 32];
        derive(REQUEST_DIGEST_CONTEXT, &self.to_bytes(), &mut digest);
        digest
    }

    /// What a person is shown before the cold key signs: what it certifies, for which identity on
    /// which chain, and the request's digest, drawn from the parts the signature covers.
    pub fn summary(&self) -> String {
        /// The network a genesis block hash names, for a person: Zcash's mainnet, testnet (the
        /// Crosslink featurenet's genesis too) and regtest genesis blocks, in the byte order a
        /// request carries them.
        fn chain_name(chain_id: &[u8; 32]) -> &'static str {
            const NAMED: [([u8; 32], &str); 3] = [
                ([
                    0x08, 0xce, 0x3d, 0x97, 0x31, 0xb0, 0x00, 0xc0, 0x83, 0x38, 0x45, 0x5c, 0x8a, 0x4a, 0x6b, 0xd0,
                    0x5d, 0xa1, 0x6e, 0x26, 0xb1, 0x1d, 0xaa, 0x1b, 0x91, 0x71, 0x84, 0xec, 0xe8, 0x0f, 0x04, 0x00,
                ], "mainnet"),
                ([
                    0x38, 0x2c, 0x4a, 0x33, 0x26, 0x61, 0xc7, 0xed, 0x06, 0x71, 0xf3, 0x2a, 0x34, 0xd7, 0x24, 0x61,
                    0x9f, 0x08, 0x6c, 0x61, 0x87, 0x3b, 0xce, 0x7c, 0x99, 0x85, 0x9d, 0xd9, 0x92, 0x0a, 0xa6, 0x05,
                ], "testnet"),
                ([
                    0x27, 0xe3, 0x01, 0x34, 0xd6, 0x20, 0xe9, 0xfe, 0x61, 0xf7, 0x19, 0x93, 0x83, 0x20, 0xba, 0xb6,
                    0x3e, 0x7e, 0x72, 0xc9, 0x1b, 0x5e, 0x23, 0x02, 0x56, 0x76, 0xf9, 0x0e, 0xd8, 0x11, 0x9f, 0x02,
                ], "regtest"),
            ];
            NAMED.iter().find(|(genesis, _)| genesis == chain_id).map_or("an unknown network", |(_, name)| name)
        }
        let digest = hex::encode(self.digest());
        match &self.kind {
            ColdSignKind::HotKeyCertificate(unsigned) => {
                std::format!(
                    "Certify a hot key for a Crosslink finalizer\n  \
                     chain     {}, {}\n  \
                     identity  {}\n  \
                     version   {}\n  \
                     hot key   {:?}, fingerprint {}\n  \
                     request   {digest}",
                    chain_name(&unsigned.chain_id),
                    hex::encode(unsigned.chain_id),
                    PubKeyID(self.kind.identity()),
                    unsigned.key_version,
                    unsigned.hot_key.scheme(),
                    hex::encode(hot_key_fingerprint(&unsigned.hot_key)),
                )
            }
        }
    }

    /// Checks `response` against this request ([`ColdSignResponse::verify`]) and makes the artefact
    /// its signature completes, which the artefact's own checks (for a certificate,
    /// `HotKeyCertificate::check`) then judge as any other.
    pub fn complete(&self, response: &ColdSignResponse) -> Result<ColdSigned, ResponseError> {
        response.verify(self)?;
        Ok(match &self.kind {
            ColdSignKind::HotKeyCertificate(unsigned) => ColdSigned::HotKeyCertificate(unsigned.clone().assemble(response.sig.clone())),
        })
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        let to_sign_len = u32::try_from(self.to_sign.len())
            .ok()
            .filter(|len| *len as usize <= MAX_TO_SIGN_BYTES)
            .ok_or_else(|| invalid("length of the bytes to sign"))?;
        writer.write_all(&[REQUEST_FORMAT, self.kind.tag()])?;
        writer.write_all(&self.chain)?;
        writer.write_all(&self.identity)?;
        match &self.kind {
            ColdSignKind::HotKeyCertificate(unsigned) => unsigned.write(&mut writer)?,
        }
        writer.write_all(&to_sign_len.to_le_bytes())?;
        writer.write_all(&self.to_sign)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes).expect("a request made by `new` writes");
        bytes
    }

    /// Reads a request's bytes. Structural only: [`ColdSignRequest::check`] says whether its
    /// fields agree.
    pub fn read<R: Read>(mut reader: R) -> io::Result<ColdSignRequest> {
        let mut head = [0u8; 2];
        reader.read_exact(&mut head)?;
        if head[0] != REQUEST_FORMAT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown cold sign request format {}", head[0])));
        }
        let mut chain = [0u8; 32];
        let mut identity = [0u8; 32];
        reader.read_exact(&mut chain)?;
        reader.read_exact(&mut identity)?;
        let kind = match head[1] {
            HOT_KEY_CERTIFICATE_KIND => ColdSignKind::HotKeyCertificate(UnsignedHotKeyCertificate::read(&mut reader)?),
            other => return Err(io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown cold sign request kind {other}"))),
        };
        let mut to_sign_len = [0u8; 4];
        reader.read_exact(&mut to_sign_len)?;
        let to_sign_len = u32::from_le_bytes(to_sign_len) as usize;
        if to_sign_len > MAX_TO_SIGN_BYTES {
            return Err(invalid("length of the bytes to sign"));
        }
        let mut to_sign = std::vec![0u8; to_sign_len];
        reader.read_exact(&mut to_sign)?;
        Ok(ColdSignRequest { kind, chain, identity, to_sign })
    }

    /// The request these bytes are, with nothing after it.
    pub fn from_bytes(bytes: &[u8]) -> Option<ColdSignRequest> {
        let mut reader = bytes;
        let request = ColdSignRequest::read(&mut reader).ok()?;
        reader.is_empty().then_some(request)
    }
}

impl ColdSignResponse {
    /// Whether this answers `request`, which must itself pass [`ColdSignRequest::check`]: it names
    /// the request's digest, its key is the cold key the request names, and its signature
    /// verifies over the bytes the request's parts give.
    pub fn verify(&self, request: &ColdSignRequest) -> Result<(), ResponseError> {
        request.check()?;
        if self.request_digest != request.digest() {
            return Err(ResponseError::WrongRequest);
        }
        if self.cold != request.kind.cold_key() {
            return Err(ResponseError::WrongColdKey);
        }
        if !self.cold.verify(request.kind.context(), &request.kind.bytes_to_sign(), &self.sig) {
            return Err(ResponseError::BadSignature);
        }
        Ok(())
    }

    pub fn write<W: Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_all(&[RESPONSE_FORMAT])?;
        writer.write_all(&self.request_digest)?;
        writer.write_all(&self.cold.to_bytes())?;
        writer.write_all(&self.sig.to_bytes())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes).expect("writing to a Vec never fails");
        bytes
    }

    pub fn read<R: Read>(mut reader: R) -> io::Result<ColdSignResponse> {
        let mut format = [0u8; 1];
        reader.read_exact(&mut format)?;
        if format[0] != RESPONSE_FORMAT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, std::format!("unknown cold sign response format {}", format[0])));
        }
        let mut request_digest = [0u8; 32];
        reader.read_exact(&mut request_digest)?;
        let cold = ColdPublicKey::from_bytes(&read_tagged(&mut reader, ColdPublicKey::tagged_len, "a cold sign response's key")?)
            .ok_or_else(|| invalid("cold key"))?;
        let sig = ColdSignature::from_bytes(&read_tagged(&mut reader, ColdSignature::tagged_len, "a cold sign response's signature")?)
            .ok_or_else(|| invalid("cold signature"))?;
        Ok(ColdSignResponse { request_digest, cold, sig })
    }

    /// The response these bytes are, with nothing after it.
    pub fn from_bytes(bytes: &[u8]) -> Option<ColdSignResponse> {
        let mut reader = bytes;
        let response = ColdSignResponse::read(&mut reader).ok()?;
        reader.is_empty().then_some(response)
    }
}

/// A custody of a cold key that signs in the caller's process: a node's test signer, a wallet
/// holding the cold seed, an HSM's library. Custody outside the process (an offline tool, a
/// hardware signer) takes the request's bytes and gives back the response's instead.
pub trait ColdSigner {
    /// The cold key it signs with.
    fn cold_key(&self) -> ColdPublicKey;

    /// The response to `request`, signed only if the request passes [`ColdSignRequest::check`] and
    /// is for this signer's cold key and its identity on the request's chain. It signs the bytes
    /// recomputed from the request's parts.
    fn sign_request(&self, request: &ColdSignRequest) -> Result<ColdSignResponse, ColdSignError>;
}

/// A [`ColdSigner`] holding a cold seed: its BLINCS key, and its identity on each chain it is
/// asked to sign for, derived once. Its salt state file is re-initialised before every signature
/// (`ColdSecretKey::sign`).
#[cfg(any(test, feature = "blincs-signing"))]
pub struct SeedColdSigner {
    cold_seed: [u8; 32],
    key: ColdSecretKey,
    salt: PathBuf,
    identities: Mutex<Vec<([u8; 32], ColdIdentity)>>,
}

#[cfg(any(test, feature = "blincs-signing"))]
impl SeedColdSigner {
    /// The signer of `cold_seed`'s key (`ColdSecretKey::from_cold_seed`), its salt state in the
    /// file `salt`.
    pub fn new(cold_seed: [u8; 32], salt: PathBuf) -> SeedColdSigner {
        SeedColdSigner::with_key(cold_seed, ColdSecretKey::from_cold_seed(&cold_seed), salt)
    }

    /// The signer of `cold_seed`, whose key `key` is, given: for a caller that made the key
    /// already.
    pub fn with_key(cold_seed: [u8; 32], key: ColdSecretKey, salt: PathBuf) -> SeedColdSigner {
        SeedColdSigner { cold_seed, key, salt, identities: Mutex::new(Vec::new()) }
    }

    /// The cold key, for a caller that signs with it in another way (tests' fixed randomness).
    pub fn key(&self) -> &ColdSecretKey {
        &self.key
    }

    /// The signer's identity on the chain `chain_id`, derived the first time it is asked for
    /// (grinding its intent secret, about a fifth of a second) unless [`SeedColdSigner::knows_identity`]
    /// was given it.
    pub fn identity_on(&self, chain_id: &[u8; 32]) -> ColdIdentity {
        if let Some((_, identity)) = self.identities.lock().unwrap().iter().find(|(chain, _)| chain == chain_id) {
            return *identity;
        }
        let identity = ColdIdentity::derive(&self.cold_seed, chain_id, &self.key.public_key());
        self.identities.lock().unwrap().push((*chain_id, identity));
        identity
    }

    /// Takes `identity` as the signer's on the chain `chain_id`, in place of any it held there, if
    /// it is the one the cold seed gives there with its intent counter, so the signer need not
    /// grind for it. A counter that passes the stamp after the first that does gives another
    /// identity, which the signer then takes as its own.
    pub fn knows_identity(&self, chain_id: [u8; 32], identity: ColdIdentity) -> bool {
        let given = ColdIdentity::from_intent_counter(&self.cold_seed, &chain_id, &self.key.public_key(), identity.intent_counter);
        let known = given == Some(identity);
        if known {
            let mut identities = self.identities.lock().unwrap();
            identities.retain(|(chain, _)| *chain != chain_id);
            identities.push((chain_id, identity));
        }
        known
    }
}

#[cfg(any(test, feature = "blincs-signing"))]
impl ColdSigner for SeedColdSigner {
    fn cold_key(&self) -> ColdPublicKey {
        self.key.public_key()
    }

    fn sign_request(&self, request: &ColdSignRequest) -> Result<ColdSignResponse, ColdSignError> {
        request.check()?;
        let cold = self.key.public_key();
        if request.kind.cold_key() != cold {
            return Err(ColdSignError::WrongColdKey);
        }
        if request.kind.intent_commitment() != self.identity_on(&request.chain).intent_commitment {
            return Err(ColdSignError::WrongIdentity);
        }
        let sig = self.key.sign(&self.salt, request.kind.context(), &request.kind.bytes_to_sign()).map_err(ColdSignError::Signing)?;
        Ok(ColdSignResponse { request_digest: request.digest(), cold, sig })
    }
}

#[cfg(test)]
mod tests;
