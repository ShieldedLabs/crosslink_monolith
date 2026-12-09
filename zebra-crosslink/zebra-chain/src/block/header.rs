//! The block header.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use thiserror::Error;

use crate::{
    fmt::HexDebug,
    parameters::Network,
    serialization::{sha256d, TrustedPreallocate, MAX_HEADERS_PER_MESSAGE},
    work::{difficulty::CompactDifficulty, equihash::Solution},
};


use super::{merkle, Commitment, CommitmentError, Hash, Height};

#[cfg(any(test, feature = "proptest-impl"))]
use proptest_derive::Arbitrary;
pub use zcash_primitives::transaction::CommandBuf;
use zcash_primitives::bft;

/// `CommandBuf` wrapped so it can be stored in a header and serialized as its text.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CommandBuf2(pub CommandBuf);
impl serde::Serialize for CommandBuf2 {
    fn serialize<S>(&self, s: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        s.serialize_str(self.0.to_str())
    }
}
impl<'d> serde::Deserialize<'d> for CommandBuf2 {
    fn deserialize<S>(s: S) -> Result<Self, S::Error>
    where
        S: serde::Deserializer<'d>,
    {
        Ok(CommandBuf2(CommandBuf::from_str(<&str>::deserialize(s)?)))
    }
}

/// A block header, containing metadata about a block.
///
/// How are blocks chained together? They are chained together via the
/// backwards reference (previous header hash) present in the block
/// header. Each block points backwards to its parent, all the way
/// back to the genesis block (the first block in the blockchain).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Header {
    /// The block's version field. This is supposed to be `4`:
    ///
    /// > The current and only defined block version number for Zcash is 4.
    ///
    /// but this was not enforced by the consensus rules, and defective mining
    /// software created blocks with other versions, so instead it's effectively
    /// a free field. The only constraint is that it must be at least `4` when
    /// interpreted as an `i32`.
    pub version: u32,

    /// The hash of the previous block, used to create a chain of blocks back to
    /// the genesis block.
    ///
    /// This ensures no previous block can be changed without also changing this
    /// block's header.
    pub previous_block_hash: Hash,

    /// The root of the Bitcoin-inherited transaction Merkle tree, binding the
    /// block header to the transactions in the block.
    ///
    /// Note that because of a flaw in Bitcoin's design, the `merkle_root` does
    /// not always precisely bind the contents of the block (CVE-2012-2459). It
    /// is sometimes possible for an attacker to create multiple distinct sets of
    /// transactions with the same Merkle root, although only one set will be
    /// valid.
    pub merkle_root: merkle::Root,

    /// Zcash blocks contain different kinds of commitments to their contents,
    /// depending on the network and height.
    ///
    /// The interpretation of this field has been changed multiple times,
    /// without incrementing the block [`version`](Self::version). Therefore,
    /// this field cannot be parsed without the network and height. Use
    /// [`Block::commitment`](super::Block::commitment) to get the parsed
    /// [`Commitment`].
    pub commitment_bytes: HexDebug<[u8; 32]>,

    /// The block timestamp is a Unix epoch time (UTC) when the miner
    /// started hashing the header (according to the miner).
    pub time: DateTime<Utc>,

    /// An encoded version of the target threshold this block's header
    /// hash must be less than or equal to, in the same nBits format
    /// used by Bitcoin.
    ///
    /// For a block at block height `height`, bits MUST be equal to
    /// `ThresholdBits(height)`.
    ///
    /// [Bitcoin-nBits](https://bitcoin.org/en/developer-reference#target-nbits)
    pub difficulty_threshold: CompactDifficulty,

    /// An arbitrary field that miners can change to modify the header
    /// hash in order to produce a hash less than or equal to the
    /// target threshold.
    pub nonce: HexDebug<[u8; 32]>,

    /// The Equihash solution.
    pub solution: Solution,

    /// Crosslink fat pointer to PoS block.
    #[serde(rename = "fat_pointer_to_bft_block")]
    pub fat_pointer_to_tfc: bft::FatPointerToTFC,
    // A command string used during development.
    // pub temp_command_buf: CommandBuf2,
}


/// TODO: Use this error as the source for zebra_consensus::error::BlockError::Time,
/// and make `BlockError::Time` add additional context.
/// See <https://github.com/ZcashFoundation/zebra/issues/1021> for more details.
#[allow(missing_docs)]
#[derive(Error, Debug)]
pub enum BlockTimeError {
    #[error("invalid time {0:?} in block header {1:?} {2:?}: block time is more than 2 hours in the future ({3:?}). Hint: check your machine's date, time, and time zone.")]
    InvalidBlockTime(
        DateTime<Utc>,
        crate::block::Height,
        crate::block::Hash,
        DateTime<Utc>,
    ),
}

impl Header {
    /// TODO: Inline this function into zebra_consensus::block::check::time_is_valid_at.
    /// See <https://github.com/ZcashFoundation/zebra/issues/1021> for more details.
    #[allow(clippy::unwrap_in_result)]
    pub fn time_is_valid_at(
        &self,
        now: DateTime<Utc>,
        height: &Height,
        hash: &Hash,
    ) -> Result<(), BlockTimeError> {
        let two_hours_in_the_future = now
            .checked_add_signed(Duration::hours(2))
            .expect("calculating 2 hours in the future does not overflow");
        if self.time <= two_hours_in_the_future {
            Ok(())
        } else {
            Err(BlockTimeError::InvalidBlockTime(
                self.time,
                *height,
                *hash,
                two_hours_in_the_future,
            ))?
        }
    }

    /// Get the parsed block [`Commitment`] for this header.
    /// Its interpretation depends on the given `network` and block `height`.
    pub fn commitment(
        &self,
        network: &Network,
        height: Height,
    ) -> Result<Commitment, CommitmentError> {
        Commitment::from_bytes(*self.commitment_bytes, network, height)
    }

    /// Compute the hash of this header.
    pub fn hash(&self) -> Hash {
        Hash::from(self)
    }

    /// The version as serialization reads it: bit-reversed if any of its upper 16 bits is set.
    pub fn logical_version(&self) -> u32 {
        if self.version & 0xffff_0000 != 0 {
            self.version.reverse_bits()
        } else {
            self.version
        }
    }

    /// Whether the block hash leaves out the fat pointer, as it does from version 7 (#417).
    /// One proof of work then has one block hash, whatever pointer is served with it.
    pub fn hash_omits_fat_pointer(&self) -> bool {
        self.logical_version() >= HASH_OMITS_FAT_POINTER_BLOCK_VERSION
    }

    /// The version a block template uses at `height`: 7 from FeaturenetUpgrade5, 6 before it.
    pub fn version_for_height(network: &Network, height: Height) -> u32 {
        use zcash_protocol::consensus::{NetworkUpgrade, Parameters};
        if network.is_nu_active(NetworkUpgrade::FeaturenetUpgrade5, height.0.into()) {
            HASH_OMITS_FAT_POINTER_BLOCK_VERSION
        } else {
            ZCASH_BLOCK_VERSION + 2
        }
    }

    /// Whether this header's version is allowed at `height`. From FeaturenetUpgrade5 the hash
    /// must omit the fat pointer, and before it the hash must cover it.
    pub fn version_is_valid_for_height(&self, network: &Network, height: Height) -> bool {
        use zcash_protocol::consensus::{NetworkUpgrade, Parameters};
        let upgraded = network.is_nu_active(NetworkUpgrade::FeaturenetUpgrade5, height.0.into());
        self.hash_omits_fat_pointer() == upgraded
    }

    /// `sha256d` over the header without its fat pointer: the hash a standard Equihash miner
    /// computes, since its firmware knows nothing past the solution.
    pub fn hash_without_fat_pointer(&self) -> Hash {
        let mut writer = sha256d::Writer::default();
        self.zcash_serialize_without_fat_pointer(&mut writer)
            .expect("Sha256dWriter is infallible");
        Hash(writer.finish())
    }

    /// Whether the difficulty filter at `height` compares [`Self::hash_without_fat_pointer`]
    /// instead of the block hash. It does from FeaturenetUpgrade2, where the block commitment
    /// binds the fat pointer (`fat_pointer_digest_at`): the pointer is then inside the Equihash
    /// input, so leaving it out of the filter's hash frees no grinding.
    pub fn proof_of_work_omits_fat_pointer(network: &Network, height: Height) -> bool {
        use zcash_protocol::consensus::{NetworkUpgrade, Parameters};
        network.is_nu_active(NetworkUpgrade::FeaturenetUpgrade2, height.0.into())
    }

    /// The hash the difficulty filter compares with this header's threshold at `height`.
    pub fn proof_of_work_hash(&self, network: &Network, height: Height) -> Hash {
        if Self::proof_of_work_omits_fat_pointer(network, height) {
            self.hash_without_fat_pointer()
        } else {
            self.hash()
        }
    }

    /// The serialized size of a block header on Mainnet and Testnet (except Regtest), in bytes:
    /// the fields before the nonce, the 32-byte nonce, and the length-prefixed solution.
    pub const SERIALIZED_SIZE: usize =
        Solution::INPUT_LENGTH + 32 + Solution::SERIALIZED_SIZE + FAT_POINTER_MAX_SERIALIZED_SIZE;

    /// The serialized size of a block header on Regtest, in bytes:
    /// the fields before the nonce, the 32-byte nonce, and the length-prefixed solution.
    pub const REGTEST_SERIALIZED_SIZE: usize = Solution::INPUT_LENGTH
        + 32
        + Solution::REGTEST_SERIALIZED_SIZE
        + FAT_POINTER_MAX_SERIALIZED_SIZE;

    /// Returns the size of a serialized block header on `network`, in bytes.
    ///
    /// Every header field has a fixed size, except the Equihash solution,
    /// whose size is constant per network, so this is also constant per network:
    /// [`Self::REGTEST_SERIALIZED_SIZE`] on Regtest, [`Self::SERIALIZED_SIZE`] everywhere else.
    pub fn serialized_size(network: &Network) -> usize {
        if network.is_regtest() {
            Self::REGTEST_SERIALIZED_SIZE
        } else {
            Self::SERIALIZED_SIZE
        }
    }
}

/// A header with a count of the number of transactions in its block.
/// This structure is used in the Bitcoin network protocol.
///
/// The transaction count field is always zero, so we don't store it in the struct.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(test, feature = "proptest-impl"), derive(Arbitrary))]
pub struct CountedHeader {
    /// The header for a block
    pub header: Arc<Header>,
}

/// An upper bound on the serialized size of the Crosslink [`bft::FatPointerToTFC`]
/// carried in every block header.
///
/// Unlike every other header field, the fat pointer is *not* fixed-size: it is a 44-byte
/// vote (`[u8; 76 - 32]`), a compact-size count, and a `Vec<FatPointerSignature>` whose
/// length varies with the finalizer roster. Upstream's header-size API assumes a header
/// whose size is constant per network, so we bound the variable part instead of measuring
/// it, and the constants below become an over-estimate rather than an exact size.
///
/// Over-estimating is the safe direction for the one consensus-relevant caller,
/// `zip317::block_production_fee_weight`, which subtracts the header size from the block
/// byte budget: too large wastes a few bytes of block space, too small can build a block
/// over `MAX_BLOCK_BYTES`. The 128-byte signature allowance is inherited from the previous
/// `BLOCK_HEADER_LENGTH` and is an assumption, not a proof -- a roster large enough to
/// exceed it would make this bound wrong.
///
/// @todo(crosslink): derive this from the roster size limit instead of assuming 128 bytes.
pub const FAT_POINTER_MAX_SERIALIZED_SIZE: usize = (76 - 32) + 2 + 128;

/// The Zcash accepted block version.
///
/// The consensus rules do not force the block version to be this value but just equal or greater than it.
/// However, it is suggested that submitted block versions to be of this exact value.
pub const ZCASH_BLOCK_VERSION: u32 = 4;

/// The first block version whose block hash leaves out the fat pointer (#417).
pub const HASH_OMITS_FAT_POINTER_BLOCK_VERSION: u32 =
    zcash_primitives::block::BLOCK_VERSION_HASH_OMITS_FAT_POINTER;

impl TrustedPreallocate for CountedHeader {
    /// Cap `CountedHeader` preallocation at the existing protocol-level
    /// constant `MAX_HEADERS_PER_MESSAGE = 160`. The previous return value was
    /// derived from `MAX_PROTOCOL_MESSAGE_LEN`, allowing peer-controlled
    /// preallocation amplification — same shape as GHSA-xr93-pcq3-pxf8 for
    /// `AddrV1`/`AddrV2` (PR #10494).
    fn max_allocation() -> u64 {
        // Cast safe: MAX_HEADERS_PER_MESSAGE is the constant 160, which fits
        // trivially in u64 on every platform.
        MAX_HEADERS_PER_MESSAGE as u64
    }
}
