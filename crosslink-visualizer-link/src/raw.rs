//! Field serde, for `#[serde(with = "...")]`, for the zcash_primitives types the wire carries
//! that have no serde of their own ([BlockHash], [FinalizerAddress]) or whose own serde writes
//! a 64-character hex string ([TFCHash]): on the wire each is its raw bytes.

use serde::de::{Error, SeqAccess, Visitor};
use serde::{Deserializer, Serializer};
use std::fmt;
use zcash_primitives::bft::{FinalizerAddress, TFCHash};
use zcash_primitives::block::BlockHash;

/// A type that is 32 bytes and nothing else.
pub trait Raw32: Sized {
    fn to_raw(&self) -> [u8; 32];
    fn from_raw(bytes: [u8; 32]) -> Self;
}
impl Raw32 for BlockHash {
    fn to_raw(&self) -> [u8; 32] { self.0 }
    fn from_raw(bytes: [u8; 32]) -> Self { BlockHash(bytes) }
}
impl Raw32 for TFCHash {
    fn to_raw(&self) -> [u8; 32] { self.0 }
    fn from_raw(bytes: [u8; 32]) -> Self { TFCHash(bytes) }
}

/// Reads N bytes written as a byte string, or as a sequence of N numbers.
struct BytesN<const N: usize>;
impl<'de, const N: usize> Visitor<'de> for BytesN<N> {
    type Value = [u8; N];
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{N} bytes")
    }
    fn visit_bytes<E: Error>(self, v: &[u8]) -> Result<Self::Value, E> {
        v.try_into().map_err(|_| E::invalid_length(v.len(), &self))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut out = [0u8; N];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = seq.next_element()?.ok_or_else(|| A::Error::invalid_length(i, &self))?;
        }
        Ok(out)
    }
}
fn read_n<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[u8; N], D::Error> {
    d.deserialize_bytes(BytesN::<N>)
}

/// A [Raw32] type as 32 raw bytes.
pub mod raw32 {
    use super::*;
    pub fn serialize<T: Raw32, S: Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&v.to_raw())
    }
    pub fn deserialize<'de, T: Raw32, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
        read_n::<D, 32>(d).map(T::from_raw)
    }
}

/// `[u8; 32]` as a byte string (serde writes arrays over 32 elements not at all, and
/// shorter ones as a number per byte).
pub mod bytes32 {
    use super::*;
    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> { s.serialize_bytes(v) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> { read_n::<D, 32>(d) }
}

/// A [BondKey] as its tagged bytes, a byte string. Bytes of another scheme are no bond key.
pub mod bond_key {
    use super::*;
    use zcash_primitives::bft::BondKey;
    pub fn serialize<S: Serializer>(v: &BondKey, s: S) -> Result<S::Ok, S::Error> { s.serialize_bytes(v.as_bytes()) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BondKey, D::Error> {
        let bytes = read_n::<D, { BondKey::BYTES }>(d)?;
        BondKey::from_bytes(&bytes).ok_or_else(|| D::Error::custom("not a tagged BLINCS bond key"))
    }
}

/// `[u8; 16]` as a byte string.
pub mod bytes16 {
    use super::*;
    pub fn serialize<S: Serializer>(v: &[u8; 16], s: S) -> Result<S::Ok, S::Error> { s.serialize_bytes(v) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> { read_n::<D, 16>(d) }
}

/// `bc_attested`: (hash, claimed parent hash, claimed height), the hashes as raw bytes.
pub mod attested {
    use super::*;
    use serde::{Deserialize, Serialize};
    #[derive(Serialize, Deserialize)]
    struct Item(#[serde(with = "raw32")] BlockHash, #[serde(with = "raw32")] BlockHash, u64);
    pub fn serialize<S: Serializer>(v: &[(BlockHash, BlockHash, u64)], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|&(a, b, h)| Item(a, b, h)))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(BlockHash, BlockHash, u64)>, D::Error> {
        Ok(Vec::<Item>::deserialize(d)?.into_iter().map(|Item(a, b, h)| (a, b, h)).collect())
    }
}

/// An optional [FinalizerAddress] as `K`'s 32 bytes and `r`'s 16. Not checked here: what reads
/// one checks it as it would any other.
pub mod opt_finalizer_address {
    use super::*;
    use serde::{Deserialize, Serialize};
    #[derive(Serialize, Deserialize)]
    struct Raw(#[serde(with = "super::bytes32")] [u8; 32], #[serde(with = "super::bytes16")] [u8; 16]);
    pub fn serialize<S: Serializer>(v: &Option<FinalizerAddress>, s: S) -> Result<S::Ok, S::Error> {
        v.map(|a| Raw(a.cold_key_hash, a.intent_secret)).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FinalizerAddress>, D::Error> {
        Ok(Option::<Raw>::deserialize(d)?.map(|Raw(cold_key_hash, intent_secret)| FinalizerAddress { cold_key_hash, intent_secret }))
    }
}
