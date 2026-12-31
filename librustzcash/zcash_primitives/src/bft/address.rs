//! The zfinv2 finalizer address: what a bond names its finalizer by (post-quantum plan, "zfinv2
//! address").

use bech32::{primitives::decode::CheckedHrpstring, Hrp};
use zcash_address::unified::Bech32mZip316;
use zcash_protocol::{
    consensus::NetworkType,
    constants::{mainnet, regtest, testnet},
};

use super::identity::{identity_of, intent_commitment, stamp_passes, ColdIdentity, IntentSecret, INTENT_SECRET_BYTES};
use super::PubKeyID;

/// A finalizer address, zfinv2: the hash `K` of a finalizer's cold key and its intent secret `r`,
/// from which a chain derives the finalizer's identity. Bonds carry these 48 bytes.
///
/// The text form is version byte [`FinalizerAddress::VERSION`] ‖ `K` ‖ `r` in bech32m, extended to
/// any length as ZIP 316 extends it, under the prefix of its network
/// ([`zcash_protocol::constants::mainnet::HRP_FINALIZER_ADDRESS`] and the others), which no other
/// kind of address uses. [`FinalizerAddress::decode`] checks the checksum, the prefix's network,
/// the version, the length and the work stamp.
///
/// **What it guarantees.** The bech32m checksum catches typos and corruption of the text (any 4
/// errors up to 90 characters; past that, with overwhelming probability); its length and case
/// rules catch truncation, padding and mixed case. The work stamp
/// ([`identity::stamp_passes`](super::identity::stamp_passes): `BLAKE3` of the chain, `K` and `r`
/// starts with 20 zero bits) catches all but about 1 in 2^20 of the corruptions no checksum covers
/// (binary forms in blocks, RPC, storage) and of garbage given as an address. The chain id is in
/// the stamp and the identity, so an address made for another chain fails; and since the identity
/// commits to `BLAKE3(r)` and `r` comes only from the cold seed, nobody without the cold seed can
/// make a valid address for an existing identity, a hot-key thief included.
///
/// **What it does not guarantee.** A stamp proves work, not a key: anyone can grind one for a made
/// up `K`, and stake bonded to such an address earns from the bond pool and can be unbonded, though
/// its identity is never seated, as no cold key hashes to that `K`. Nor does it say that a cold key
/// behind `K` exists, that its finalizer is operating (a hot-key certificate on chain for the
/// identity says that), or that the address is the one its reader meant: a lookalike costs more
/// than a plain stamp but is feasible, so wallets keep an address book and warn on near matches.
/// Software that computes `K` wrongly but grinds correctly passes; shared known answers for `K`,
/// the identity, the stamp and the text guard against it. An address cannot be revoked. All of it
/// rests on BLAKE3: were it weakened, a new address version would replace this one.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FinalizerAddress {
    /// `K`, the hash of the finalizer's tagged cold public key ([`identity::cold_key_hash`](super::identity::cold_key_hash)).
    pub cold_key_hash: [u8; 32],
    /// `r`, the intent secret ground for the stamp ([`identity::grind_intent_secret`](super::identity::grind_intent_secret)).
    pub intent_secret: IntentSecret,
}

/// Why a text form is not a finalizer address of the network asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// Not bech32m: a bad checksum (a typo), a character outside the alphabet, mixed case, no
    /// separator, or padding bits that are not zero.
    Encoding,
    /// A prefix that names no network's finalizer addresses.
    UnknownPrefix(std::string::String),
    /// Another network's finalizer address.
    WrongNetwork { expected: NetworkType, found: NetworkType },
    /// A payload whose first byte is not [`FinalizerAddress::VERSION`].
    Version(u8),
    /// A payload of another length than [`FinalizerAddress::TEXT_PAYLOAD_BYTES`].
    Length(usize),
    /// `K` and `r` whose work stamp fails on the chain asked for.
    Stamp,
}

impl std::fmt::Display for AddressError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AddressError::Encoding => write!(f, "not bech32m: a typo, a character outside the alphabet, or mixed case"),
            AddressError::UnknownPrefix(prefix) => write!(f, "the prefix \"{prefix}\" is not a finalizer address's"),
            AddressError::WrongNetwork { expected, found } => write!(
                f, "a {} finalizer address, not a {} one", network_word(*found), network_word(*expected)
            ),
            AddressError::Version(version) => write!(f, "address version {version}, not {}", FinalizerAddress::VERSION),
            AddressError::Length(len) => write!(f, "a {len}-byte payload, not {}", FinalizerAddress::TEXT_PAYLOAD_BYTES),
            AddressError::Stamp => write!(f, "its work stamp fails on this chain: corrupted, or made for another chain"),
        }
    }
}

impl std::error::Error for AddressError {}

fn network_word(network: NetworkType) -> &'static str {
    match network {
        NetworkType::Main => "mainnet",
        NetworkType::Test => "testnet",
        NetworkType::Regtest => "regtest",
    }
}

/// The prefix of `network`'s finalizer addresses: `zfin`, `zfintest` or `zfinregtest`.
pub fn finalizer_address_prefix(network: NetworkType) -> &'static str {
    match network {
        NetworkType::Main => mainnet::HRP_FINALIZER_ADDRESS,
        NetworkType::Test => testnet::HRP_FINALIZER_ADDRESS,
        NetworkType::Regtest => regtest::HRP_FINALIZER_ADDRESS,
    }
}

fn network_of_prefix(prefix: &str) -> Option<NetworkType> {
    [NetworkType::Main, NetworkType::Test, NetworkType::Regtest]
        .into_iter()
        .find(|&network| finalizer_address_prefix(network) == prefix)
}

impl FinalizerAddress {
    /// The text form's version byte: 2, as the name zfinv2 says.
    pub const VERSION: u8 = 0x02;
    /// The bytes a staking action carries: `K` then `r`.
    pub const BYTES: usize = 32 + INTENT_SECRET_BYTES;
    /// The bytes the text form encodes: the version, `K` and `r`.
    pub const TEXT_PAYLOAD_BYTES: usize = 1 + Self::BYTES;

    /// The address of a cold identity, as its cold seed and key give it on one chain.
    pub fn of(cold: &ColdIdentity) -> FinalizerAddress {
        FinalizerAddress { cold_key_hash: cold.cold_key_hash, intent_secret: cold.intent_secret }
    }

    /// Whether the work stamp of this address passes on the chain whose genesis block hash is
    /// `chain_id`.
    pub fn stamp_passes(&self, chain_id: &[u8; 32]) -> bool {
        stamp_passes(chain_id, &self.cold_key_hash, &self.intent_secret)
    }

    /// The identity this address names on the chain `chain_id`, whether or not its stamp passes:
    /// for an address already checked, such as one a valid block carries.
    pub fn identity(&self, chain_id: &[u8; 32]) -> PubKeyID {
        PubKeyID(identity_of(chain_id, &self.cold_key_hash, &intent_commitment(&self.intent_secret)))
    }

    /// The identity this address names on the chain `chain_id`, or `None` when its stamp fails
    /// there. What consensus applies to an address a staking action carries.
    pub fn checked_identity(&self, chain_id: &[u8; 32]) -> Option<PubKeyID> {
        self.stamp_passes(chain_id).then(|| self.identity(chain_id))
    }

    /// `K` then `r`, as a staking action carries them.
    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut bytes = [0u8; Self::BYTES];
        bytes[..32].copy_from_slice(&self.cold_key_hash);
        bytes[32..].copy_from_slice(&self.intent_secret);
        bytes
    }

    /// The address of [`FinalizerAddress::to_bytes`]'s bytes. Any 48 bytes parse; consensus checks
    /// the stamp ([`FinalizerAddress::checked_identity`]).
    pub fn from_bytes(bytes: &[u8; Self::BYTES]) -> FinalizerAddress {
        FinalizerAddress {
            cold_key_hash: bytes[..32].try_into().expect("32 bytes"),
            intent_secret: bytes[32..].try_into().expect("16 bytes"),
        }
    }

    pub fn write<W: std::io::Write>(&self, mut writer: W) -> std::io::Result<()> {
        writer.write_all(&self.to_bytes())
    }

    pub fn read<R: std::io::Read>(mut reader: R) -> std::io::Result<FinalizerAddress> {
        let mut bytes = [0u8; Self::BYTES];
        reader.read_exact(&mut bytes)?;
        Ok(FinalizerAddress::from_bytes(&bytes))
    }

    /// The text form on `network`: its prefix, `1`, then the version, `K` and `r` in bech32m,
    /// lower case: 90 characters on mainnet, 94 on test networks, 97 on regtest.
    pub fn encode(&self, network: NetworkType) -> std::string::String {
        let mut payload = [0u8; Self::TEXT_PAYLOAD_BYTES];
        payload[0] = Self::VERSION;
        payload[1..].copy_from_slice(&self.to_bytes());
        bech32::encode::<Bech32mZip316>(Hrp::parse_unchecked(finalizer_address_prefix(network)), &payload)
            .expect("ZIP 316's code length covers 49 bytes")
    }

    /// The address `text` writes, checked as a finalizer address of `network` on the chain whose
    /// genesis block hash is `chain_id`: the checksum, the prefix's network, the version, the
    /// payload's length and the work stamp, in that order.
    pub fn decode(text: &str, network: NetworkType, chain_id: &[u8; 32]) -> Result<FinalizerAddress, AddressError> {
        let parsed = CheckedHrpstring::new::<Bech32mZip316>(text).map_err(|_| AddressError::Encoding)?;
        // Padding bits past the last byte must be zero and fewer than 5, so one address has one
        // text form.
        parsed.validate_segwit_padding().map_err(|_| AddressError::Encoding)?;
        let prefix = parsed.hrp().as_str().to_ascii_lowercase();
        let found = network_of_prefix(&prefix).ok_or(AddressError::UnknownPrefix(prefix))?;
        if found != network {
            return Err(AddressError::WrongNetwork { expected: network, found });
        }
        let payload: std::vec::Vec<u8> = parsed.byte_iter().collect();
        match payload.first() {
            Some(&Self::VERSION) => {}
            Some(&version) => return Err(AddressError::Version(version)),
            None => return Err(AddressError::Length(0)),
        }
        let bytes: &[u8; Self::BYTES] = payload[1..].try_into().map_err(|_| AddressError::Length(payload.len()))?;
        let address = FinalizerAddress::from_bytes(bytes);
        if !address.stamp_passes(chain_id) {
            return Err(AddressError::Stamp);
        }
        Ok(address)
    }
}

impl std::fmt::Debug for FinalizerAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FinalizerAddress(K {}, r {})", hex::encode(self.cold_key_hash), hex::encode(self.intent_secret))
    }
}

// JSON carries the 48 bytes a staking action does, `K` then `r`, as 96 hex characters: an address
// in JSON has no network to write its text form for. What shows an address to a person writes the
// text form ([`FinalizerAddress::encode`]) for its network.
impl serde::Serialize for FinalizerAddress {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        hex::encode(self.to_bytes()).serialize(serializer)
    }
}
impl<'de> serde::Deserialize<'de> for FinalizerAddress {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        let bytes: [u8; Self::BYTES] = hex::decode(text.as_ref())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| serde::de::Error::custom("a finalizer address in JSON is K then r, 96 hex characters"))?;
        Ok(FinalizerAddress::from_bytes(&bytes))
    }
}

#[cfg(test)]
mod tests;
