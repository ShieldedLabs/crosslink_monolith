//! Crosslink's finalizer and bond identifiers: values with no logic of their own, kept
//! here so that crates below `zcash_primitives`, such as `zcash_keys`, can name them.
//! `zcash_primitives::bft` re-exports each of them, with the BFT and staking logic that uses them.
//!
//! Each is shown as hex, byte-reversed where noted, as RPCs and the GUI show it;
//! with the `serde` feature its JSON is that same string.

use core::fmt;

/// Writes `bytes` as hex in stored order. With a precision `n`, writes only the first `n` bytes.
pub fn fmt_byte_str(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    let n = usize::min(bytes.len(), f.precision().unwrap_or(bytes.len()));
    for i in 0..n { write!(f, "{:02x}", bytes[i])?; }
    Ok(())
}

/// Writes `bytes` as hex in reverse order. With a precision `n`, writes the first `n` bytes of
/// that reversed order (the last `n` stored bytes), so a truncated form is a prefix of the full one.
pub fn fmt_byte_str_rev(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    let n = usize::min(bytes.len(), f.precision().unwrap_or(bytes.len()));
    for b in bytes.iter().rev().take(n) { write!(f, "{:02x}", b)?; }
    Ok(())
}

/// [fmt_byte_str] after `pre`.
pub fn fmt_prefixed_byte_str(f: &mut fmt::Formatter<'_>, pre: &str, bytes: &[u8]) -> fmt::Result {
    write!(f, "{}", pre)?;
    fmt_byte_str(f, bytes)
}

/// [fmt_byte_str_rev] after `pre`.
pub fn fmt_prefixed_byte_str_rev(f: &mut fmt::Formatter<'_>, pre: &str, bytes: &[u8]) -> fmt::Result {
    write!(f, "{}", pre)?;
    fmt_byte_str_rev(f, bytes)
}

/// Reads 64 hex characters as 32 bytes, reversing them when `rev`.
pub fn parse_hex32(s: &str, rev: bool) -> Result<[u8; 32], hex::FromHexError> {
    let mut buf = [0u8; 32];
    hex::decode_to_slice(s, &mut buf)?;
    if rev { buf.reverse(); }
    Ok(buf)
}

/// Writes 32 bytes as a 64-character hex string, reversed when `rev`.
#[cfg(feature = "serde")]
pub fn serialize_hex32<S: serde::Serializer>(bytes: &[u8; 32], rev: bool, serializer: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize;
    let mut bytes = *bytes;
    if rev { bytes.reverse(); }
    let mut buf = [0u8; 64];
    hex::encode_to_slice(bytes, &mut buf).map_err(serde::ser::Error::custom)?;
    core::str::from_utf8(&buf).expect("encoding should be ASCII-only").serialize(serializer)
}

/// Reads what [serialize_hex32] writes.
#[cfg(feature = "serde")]
pub fn deserialize_hex32<'de, D: serde::Deserializer<'de>>(deserializer: D, rev: bool) -> Result<[u8; 32], D::Error> {
    use serde::Deserialize;
    let s = alloc::borrow::Cow::<'de, str>::deserialize(deserializer)?;
    if s.len() != 64 {
        return Err(serde::de::Error::invalid_length(s.len(), &"32 bytes => 64 hex characters"));
    }
    parse_hex32(&s, rev).map_err(serde::de::Error::custom)
}

/// [deserialize_hex32], also accepting the 32-number array a value was serialized as before it
/// was a hex string, so JSON written before then still reads.
#[cfg(feature = "serde")]
pub fn deserialize_hex32_or_array<'de, D: serde::Deserializer<'de>>(deserializer: D, rev: bool) -> Result<[u8; 32], D::Error> {
    struct Hex32OrArray { rev: bool }
    impl<'de> serde::de::Visitor<'de> for Hex32OrArray {
        type Value = [u8; 32];
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a 64-character hex string or an array of 32 bytes")
        }
        fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Self::Value, E> {
            if s.len() != 64 {
                return Err(E::invalid_length(s.len(), &"32 bytes => 64 hex characters"));
            }
            parse_hex32(s, self.rev).map_err(E::custom)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut bytes = [0u8; 32];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = seq.next_element()?.ok_or_else(|| serde::de::Error::invalid_length(i, &self))?;
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(serde::de::Error::invalid_length(33, &self));
            }
            Ok(bytes)
        }
    }
    deserializer.deserialize_any(Hex32OrArray { rev })
}

/// Implements Display, FromStr and Debug for a 32-byte newtype as a 64-char hex string:
/// byte-reversed when `rev`, as a txid or [PubKeyID] is shown, else in stored order.
macro_rules! hex32_newtype_impls {
    ($t:ident, $rev:expr) => {
        impl fmt::Display for $t { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { if $rev { fmt_byte_str_rev(f, &self.0) } else { fmt_byte_str(f, &self.0) } } }
        impl fmt::Debug   for $t { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, concat!(stringify!($t), "({})"), self) } }
        impl core::str::FromStr for $t { type Err = hex::FromHexError; fn from_str(s: &str) -> Result<Self, Self::Err> { parse_hex32(s, $rev).map(Self) } }
        #[cfg(feature = "serde")]
        impl serde::Serialize for $t { fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> { serialize_hex32(&self.0, $rev, serializer) } }
        #[cfg(feature = "serde")]
        impl<'de> serde::Deserialize<'de> for $t { fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> { deserialize_hex32(deserializer, $rev).map(Self) } }
    };
}

/// A finalizer's public key: the bytes of an ed25519 verification key (`VerificationKeyBytes`
/// in `ed25519-zebra`). Shown byte-reversed. Its Debug is short: the first 2 bytes of the
/// Display form (the last 2 stored bytes), so it is a prefix of Display.
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PubKeyID(pub [u8; 32]);

impl PubKeyID {
    /// The all-zero key.
    pub const NIL: Self = Self([0; 32]);
}

impl fmt::Display for PubKeyID { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt_byte_str_rev(f, &self.0) } }
/// Reads the byte-reversed hex that [PubKeyID]'s Display and serde write.
impl core::str::FromStr for PubKeyID { type Err = hex::FromHexError; fn from_str(s: &str) -> Result<Self, Self::Err> { parse_hex32(s, true).map(Self) } }
impl fmt::Debug   for PubKeyID { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt_prefixed_byte_str_rev(f, "Pub{", &self.0[30..])?; write!(f, "}}") } }
#[cfg(feature = "serde")]
impl serde::Serialize for PubKeyID {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_hex32(&self.0, true, serializer)
    }
}
#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for PubKeyID {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_hex32(deserializer, true).map(Self)
    }
}

/// A bond's unique public key: the key that signs every action on the bond, and the
/// bond's identity in state. Not a finalizer key and not a txid. Its bytes are a tagged BLINCS
/// public key of the bonds' shape, two layers of 14: the tag [BondKey::BLINCS_TAG], then the
/// 24-byte verifying key. Every key and signature of the post-quantum design carries its scheme's
/// tag; a bond key may be of this scheme alone, so no other tag makes one, and no hot or cold key
/// has this tag. Shown as hex of the tagged bytes in stored order, as a key
/// and not a hash.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondKey([u8; BondKey::BYTES]);

impl BondKey {
    /// The scheme tag of BLINCS of the bonds' shape (`zcash_primitives::bft::scheme::BLINCS_BOND_TAG`).
    pub const BLINCS_TAG: u8 = 5;
    /// A BLINCS verifying key's length.
    pub const BLINCS_KEY_BYTES: usize = 24;
    /// The tagged key's length.
    pub const BYTES: usize = 1 + Self::BLINCS_KEY_BYTES;

    /// The bond key whose BLINCS verifying key is `key`.
    pub const fn from_blincs(key: [u8; Self::BLINCS_KEY_BYTES]) -> BondKey {
        let mut bytes = [0u8; Self::BYTES];
        bytes[0] = Self::BLINCS_TAG;
        let mut i = 0;
        while i < Self::BLINCS_KEY_BYTES {
            bytes[1 + i] = key[i];
            i += 1;
        }
        BondKey(bytes)
    }

    /// The bond key these tagged bytes are: `None` unless they are [BondKey::BYTES] long and
    /// tagged [BondKey::BLINCS_TAG].
    pub fn from_bytes(bytes: &[u8]) -> Option<BondKey> {
        let bytes: [u8; Self::BYTES] = bytes.try_into().ok()?;
        (bytes[0] == Self::BLINCS_TAG).then_some(BondKey(bytes))
    }

    /// The tag, then the key.
    pub const fn as_bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }

    /// The BLINCS verifying key, without its tag.
    pub fn blincs_key(&self) -> [u8; Self::BLINCS_KEY_BYTES] {
        self.0[1..].try_into().expect("a bond key is a tag and a BLINCS key")
    }
}

/// The bond key whose BLINCS key is all zero: a key no one holds.
impl Default for BondKey {
    fn default() -> Self {
        BondKey::from_blincs([0; Self::BLINCS_KEY_BYTES])
    }
}

/// Why text is not a [BondKey].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BondKeyParseError {
    /// Not [BondKey::BYTES] bytes of hex.
    Hex(hex::FromHexError),
    /// Bytes of the right length whose tag is not [BondKey::BLINCS_TAG].
    NotBlincs,
}

impl fmt::Display for BondKeyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BondKeyParseError::Hex(error) => write!(f, "a bond key is {} hex characters: {error}", 2 * BondKey::BYTES),
            BondKeyParseError::NotBlincs => write!(f, "a bond key's first byte is the BLINCS tag {:02x}", BondKey::BLINCS_TAG),
        }
    }
}

impl fmt::Display for BondKey { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt_byte_str(f, &self.0) } }
impl fmt::Debug   for BondKey { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "BondKey({})", self) } }
/// Reads the hex that [BondKey]'s Display writes.
impl core::str::FromStr for BondKey {
    type Err = BondKeyParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut bytes = [0u8; BondKey::BYTES];
        hex::decode_to_slice(s, &mut bytes).map_err(BondKeyParseError::Hex)?;
        BondKey::from_bytes(&bytes).ok_or(BondKeyParseError::NotBlincs)
    }
}
#[cfg(feature = "serde")]
impl serde::Serialize for BondKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for BondKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = <alloc::borrow::Cow<'de, str> as serde::Deserialize>::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// The random salt in a bond's terms, which separates two bonds one account creates on the same
/// terms. Random bytes with no display convention, so shown in stored order.
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondSalt(pub [u8; 32]);
hex32_newtype_impls!(BondSalt, false);

/// A bond's detection tag, which a creating action carries: a keyed hash of the bond under its
/// owner's bond viewing key, by which that key finds its bonds on chain with one hash each.
/// Nothing else can compute it, so consensus checks only its length. Shown in stored order.
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondTag(pub [u8; 32]);
hex32_newtype_impls!(BondTag, false);
