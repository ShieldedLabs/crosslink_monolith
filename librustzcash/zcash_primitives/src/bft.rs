//! Core Zcash Crosslink data structureserr//!
//! This crate deals only with in-memory state validation and excludes I/O, tokio, services, etc...
//!
//! This crate is named similarly to [zebra_chain] since it has a similar scope. In a mature crosslink-enabled Zebra these two crates may be merged.
// #![deny(unsafe_code, missing_docs)]

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use ed25519_zebra::{Signature, SigningKey, VerificationKeyBytes, VerificationKey};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use std::vec::Vec;
use crate::block::{ BlockHeaderData as BcBlockHeader, BlockHeader as BcBlockHeaderWrap };

// use zebra_chain::serialization::{
//     ReadZcashExt, SerializationError, ZcashDeserialize, ZcashSerialize,
// };

/// Debug and Display for a height newtype, as its plain number, so logs and test output that
/// printed the bare integer read the same.
macro_rules! height_newtype_fmt {
    ($t:ident) => {
        impl std::fmt::Display for $t { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { std::fmt::Display::fmt(&self.0, f) } }
        impl std::fmt::Debug   for $t { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { std::fmt::Debug::fmt(&self.0, f) } }
    };
}

/// A 0-based BFT height as a [BftBlock] and the decided-chain database hold it: u32, the width
/// `BftBlock`'s serialized height (u32 LE, 1-based in v1 blocks) and the database key (u32
/// big-endian) have always had. Where a BFT height is carried as u64 it is a [BftHeight64].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BftHeight(pub u32);
height_newtype_fmt!(BftHeight);

impl BftHeight {
    /// This height `n` heights lower, or 0.
    pub const fn saturating_sub(self, n: u32) -> Self { Self(self.0.saturating_sub(n)) }
}

/// A 0-based BFT height carried as u64: in votes and the fat pointer's vote template (signed as
/// u64 LE), throughout tenderlink (packets, WAL records and signed proposal chunks, u64 LE), and
/// in slashfork rules. The same height as a [BftHeight], at the width these encodings use.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BftHeight64(pub u64);
height_newtype_fmt!(BftHeight64);

impl BftHeight64 {
    /// The height whose 0-based index is `i` in a per-height list (decided blocks, voting
    /// rosters). usize to u64 is lossless on every supported target.
    pub const fn from_index(i: usize) -> Self { Self(i as u64) }
    /// This height as a 0-based index into a per-height list. u64 to usize is lossless on every
    /// supported (64-bit) target.
    pub const fn index(self) -> usize { self.0 as usize }
    /// The next height.
    pub const fn next(self) -> Self { Self(self.0 + 1) }
    /// The next height, or `None` past `u64::MAX`.
    pub const fn checked_next(self) -> Option<Self> { match self.0.checked_add(1) { Some(h) => Some(Self(h)), None => None } }
    /// This height `n` heights lower, or 0.
    pub const fn saturating_sub(self, n: u64) -> Self { Self(self.0.saturating_sub(n)) }
    /// This height `n` heights lower, or `None` below 0.
    pub const fn checked_sub(self, n: u64) -> Option<Self> { match self.0.checked_sub(n) { Some(h) => Some(Self(h)), None => None } }
}

impl From<BftHeight> for BftHeight64 {
    fn from(height: BftHeight) -> Self { Self(u64::from(height.0)) }
}
impl TryFrom<BftHeight64> for BftHeight {
    type Error = std::num::TryFromIntError;
    fn try_from(height: BftHeight64) -> Result<Self, Self::Error> { u32::try_from(height.0).map(Self) }
}

/// A PoW (best-chain) block height carried as u64: in slashfork rules and [BftBlock]'s
/// `do_not_include_until_bc_height` (both u64 LE in the hashed block bytes), and in the BFT code
/// that compares PoW heights against them. The same height as a [BlockHeight](zcash_protocol::consensus::BlockHeight),
/// at the width these encodings use.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlockHeight64(pub u64);
height_newtype_fmt!(BlockHeight64);

impl From<zcash_protocol::consensus::BlockHeight> for BlockHeight64 {
    fn from(height: zcash_protocol::consensus::BlockHeight) -> Self { Self(u64::from(u32::from(height))) }
}
impl TryFrom<BlockHeight64> for zcash_protocol::consensus::BlockHeight {
    type Error = std::num::TryFromIntError;
    fn try_from(height: BlockHeight64) -> Result<Self, Self::Error> { u32::try_from(height.0).map(Self::from_u32) }
}

/// A single user-led slashfork rule.
///
/// This is the canonical per-rule type, shared by node config (in `zebra-chain`,
/// which re-exports it) and by [`BftBlock`], which embeds an optional entry from
/// version 2 onward.
///
/// When carried in a [`BftBlock`] the byte layout produced by [`zcash_serialize`]
/// is consensus-critical: it is committed to by the block hash and therefore by
/// finalizer signatures (see [`BftBlock`] docs). Do not change the layout without
/// bumping the [`BftBlock`] version.
///
/// [`zcash_serialize`]: SlashForkConfig::zcash_serialize
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlashForkConfig {
    /// The PoW block height at which this slashfork activates.
    #[serde(deserialize_with = "deserialize_staking_aligned")]
    pub pow_activation_height: BlockHeight64,
    /// The BFT certificate height at which this slashfork activates, or
    /// [`SlashForkConfig::NEVER`] for a PoW-only slashfork.
    pub bft_certificate_height: BftHeight64,
    /// Finalizers terminated by this slashfork; must list at least one. Config
    /// accepts legacy 64-character hex keys or verified 134-character `zfinv1`
    /// addresses. Only the public keys are retained and serialized, and the
    /// schedule sorts them into canonical order.
    #[serde(deserialize_with = "deserialize_unique_finalizers")]
    pub terminated_finalizers: Vec<PubKeyID>,
}

impl SlashForkConfig {
    /// A `bft_certificate_height` of `NEVER` indicates that this is a PoW-only slashfork. A BFT
    /// height of 2 ** 64 - 1 will never occur even if the BFT block time is 1 second, since that is
    /// 584.9 billion years.
    pub const NEVER: BftHeight64 = BftHeight64(u64::MAX);
}

fn deserialize_staking_aligned<'de, D>(d: D) -> Result<BlockHeight64, D::Error> where D: serde::Deserializer<'de> {
    let n = u64::deserialize(d)?; // @Todo: should be u32
    let period = crate::transaction::STAKING_PERIOD as u64; // @Todo: u32
    if n == 0 {
        return Err(serde::de::Error::custom(format!("`pow_activation_height` must be greater than zero and a multiple of the staking period ({period})")));
    }
    if n % period != 0 {
        return Err(serde::de::Error::custom(format!("`pow_activation_height` must be a multiple of the staking period ({period}); got {n} (nearest valid: {} or {})",
                                                    n / period * period, (n / period + 1) * period)));
    }
    Ok(BlockHeight64(n))
}

fn deserialize_unique_finalizers<'de, D>(d: D) -> Result<Vec<PubKeyID>, D::Error> where D: serde::Deserializer<'de> {
    let entries = Vec::<std::string::String>::deserialize(d)?;
    if entries.is_empty() {
        return Err(serde::de::Error::custom("`terminated_finalizers` must list at least one finalizer"));
    }
    let mut finalizers = Vec::with_capacity(entries.len());
    let mut seen = std::collections::HashSet::with_capacity(entries.len());
    for entry in entries {
        let finalizer = match entry.len() {
            // Preserve the existing hex parsing and byte order exactly.
            64 => PubKeyID::deserialize(
                serde::de::value::StrDeserializer::<D::Error>::new(&entry),
            )?,
            134 => FinalizerAddress::decode_and_verify(&entry)
                .ok_or_else(|| serde::de::Error::custom(
                    "invalid finalizer address: expected a zfinv1 address with a valid signature",
                ))?,
            len => return Err(serde::de::Error::invalid_length(
                len,
                &"64 hex characters (legacy public key) or a 134-character zfinv1 finalizer address",
            )),
        };
        if !seen.insert(finalizer) {
            return Err(serde::de::Error::custom(format!("`terminated_finalizers` contains duplicate finalizer \"{finalizer}\", which was already specified")));
        }
        finalizers.push(finalizer);
    }
    Ok(finalizers)
}

impl SlashForkConfig {
    /// Upper bound on `terminated_finalizers` accepted by [`zcash_deserialize`],
    /// to bound allocation from untrusted input.
    ///
    /// [`zcash_deserialize`]: SlashForkConfig::zcash_deserialize
    const MAX_TERMINATED_FINALIZERS: u32 = 4096;

    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_u64::<LittleEndian>(self.pow_activation_height.0)?;
        writer.write_u64::<LittleEndian>(self.bft_certificate_height.0)?;
        writer.write_u32::<LittleEndian>(self.terminated_finalizers.len().try_into().unwrap())?;
        for finalizer in &self.terminated_finalizers {
            writer.write_all(&finalizer.0)?;
        }
        Ok(())
    }

    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> {
        let pow_activation_height = BlockHeight64(reader.read_u64::<LittleEndian>()?);
        let bft_certificate_height = BftHeight64(reader.read_u64::<LittleEndian>()?);
        let count = reader.read_u32::<LittleEndian>()?;
        if count > Self::MAX_TERMINATED_FINALIZERS {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "terminated_finalizers count exceeds maximum",
            ));
        }
        let mut terminated_finalizers = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let mut bytes = [0u8; 32];
            reader.read_exact(&mut bytes)?;
            terminated_finalizers.push(PubKeyID(bytes));
        }
        Ok(SlashForkConfig {
            pow_activation_height,
            bft_certificate_height,
            terminated_finalizers,
        })
    }
}

/// The BFT block content for Crosslink
///
/// # Constructing [BftBlock]s
///
/// A proposer builds one with [BftBlock::new] from exactly `bc_confirmation_depth_sigma` consecutive [BcBlockHeader] values in ascending height order, so that element zero is the deepest. The carried headers are the σ confirmations above the block being finalized (the `snapshot`): the snapshot is element zero's parent and is not carried, it is named by that parent hash. The specification requires these to be the tail of a bc-valid chain. The Zebra prototype does not always satisfy that: it clamps how far the snapshot may advance in a single step, and under that clamp it carries a mid-chain window instead of a tail.
///
/// A block from an unknown source comes from [BftBlock::zcash_deserialize], which checks only that it parses.
///
/// ## Validity
///
/// This type holds no validity invariant: its fields are public, and neither [BftBlock::new] nor deserialization checks the headers. Validity is decided by the node's BFT validation (`validate_with_hash` in `zebra-state`'s `new_network::bft`), which every proposal and decided block passes before it is voted on or committed.
///
/// ## Versioning
///
/// The serialized form is consensus-critical (it is blake3-hashed, and that hash
/// is the value finalizers sign — see [BftBlockHash] and [Vote]). New fields are
/// therefore gated on [version]: `version >= 2` blocks serialize the [slashforks]
/// and [do_not_include_until_bc_height] tail, while earlier versions serialize
/// byte-for-byte as before, leaving their hashes and signatures unchanged.
///
/// [version]: BftBlock::version
/// [slashforks]: BftBlock::slashforks
/// [do_not_include_until_bc_height]: BftBlock::do_not_include_until_bc_height
///
/// ## Design Notes
///
/// The in-memory header order *matches* the specification [^1]:
///
/// > Each bft‑proposal has, in addition to origbft‑proposal fields, a headers_bc field containing a sequence of exactly σ bc‑headers (zero‑indexed, deepest first).
///
/// That order is a property of the honest producer, not of this type; BFT validation checks it for every received block.
///
/// # References
///
/// [^1]: [Zcash Trailing Finality Layer §3.3.3 Structural Additions](https://electric-coin-company.github.io/tfl-book/design/crosslink/construction.html#structural-additions)
#[derive(Clone, Debug, PartialEq, Eq)]//, serde::Serialize, serde::Deserialize)]
pub struct BftBlock {
    /// The Version Number
    pub version: u32,
    /// The Height of this BFT Payload
    // @Zooko: possibly not unique, may be bug-prone, maybe remove...
    pub height: BftHeight,
    /// Hash of the previous BFT Block.
    pub previous_block_fat_ptr: FatPointerToBftBlock,
    /// The PoW Headers
    ///
    /// Exactly σ headers, deepest first: the confirmations built on top of the snapshot
    /// (see [snapshot_block_hash](BftBlock::snapshot_block_hash)). The snapshot is not among
    /// them; it is `headers[0]`'s parent, named by hash.
    // @Zooko: PoPoW?
    pub headers: Vec<BcBlockHeader>,
    /// The user-led slashfork rules activated by this block, in canonical schedule
    /// order (ascending `pow_activation_height`). Usually empty; multiple rules may
    /// share one BFT certificate height, so this is a list rather than an option.
    ///
    /// Serialized only in `version >= 2` blocks. For earlier versions this must
    /// be empty: it is not serialized and so not covered by the block hash or
    /// finalizer signatures.
    pub slashforks: Vec<SlashForkConfig>,
    /// BC height before which this BFT block must not be included.
    ///
    /// Serialized only in `version >= 2` blocks. For earlier versions this must
    /// be `0`: it is not serialized and so not covered by the block hash or
    /// finalizer signatures.
    pub do_not_include_until_bc_height: BlockHeight64,
}

impl BftBlock {
// impl ZcashSerialize for BftBlock {
    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_u32::<LittleEndian>(self.version)?;
        // v1 (and earlier) serialized `height` is 1-based, while the canonical
        // in-memory `height` is 0-based (the chain index). Re-add the +1 for
        // version < 2 so the bytes — and therefore the block hash and finalizer
        // signatures — are byte-for-byte identical to legacy v1 blocks. v2+
        // serializes the corrected 0-based height directly.
        let serialized_height = if self.version < 2 { self.height.0 + 1 } else { self.height.0 };
        writer.write_u32::<LittleEndian>(serialized_height)?;
        self.previous_block_fat_ptr.zcash_serialize(&mut writer)?;
        // The former `finalization_candidate_height` field was always 0 and has been
        // removed. Keep its 4-byte slot, written as zero, so v1 block bytes — and thus
        // hashes and finalizer signatures — are byte-for-byte identical to before.
        writer.write_u32::<LittleEndian>(0)?;
        writer.write_u32::<LittleEndian>(self.headers.len().try_into().unwrap())?;
        for header in &self.headers {
            // header_data.zcash_serialize(&mut writer)?;
            BcBlockHeaderWrap::write_data(header, &mut writer)?;
        }
        // Version 2 tail. Earlier versions end here, so their serialization (and
        // hence hash and signatures) is unchanged.
        if self.version >= 2 {
            writer.write_u8(u8::try_from(self.slashforks.len()).expect("at most 255 slashforks per BFT block"))?;
            for slashfork in &self.slashforks {
                slashfork.zcash_serialize(&mut writer)?;
            }
            writer.write_u64::<LittleEndian>(self.do_not_include_until_bc_height.0)?;
        } else {
            assert!(self.slashforks.is_empty());
            assert!(self.do_not_include_until_bc_height == BlockHeight64(0));
        }
        Ok(())
    }
// }

// impl ZcashDeserialize for BftBlock {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let version = reader.read_u32::<LittleEndian>()?;
        // See zcash_serialize: v1 stores a 1-based height; normalize it to the
        // canonical 0-based in-memory height. v2+ already stores 0-based. The
        // guard rejects a stored 0 (impossible for a real v1 block, where the
        // serialized height is >= 1) rather than wrapping.
        let raw_height = reader.read_u32::<LittleEndian>()?;
        let height = BftHeight(if version < 2 {
            raw_height.checked_sub(1).ok_or_else(|| std::io::Error::new(
                std::io::ErrorKind::Other,
                "v1 BFT block has a zero serialized height, which cannot be normalized",
            ))?
        } else {
            raw_height
        });
        let previous_block_fat_ptr = FatPointerToBftBlock::zcash_deserialize(&mut reader)?;
        // Consume and discard the former `finalization_candidate_height` slot (always 0);
        // see zcash_serialize. The wire format is unchanged.
        let _ = reader.read_u32::<LittleEndian>()?;
        let header_count = reader.read_u32::<LittleEndian>()?;
        if header_count > 2048 {
            // Fail on unreasonably large number.
            // return Err(SerializationError::Parse(
            //     "header_count was greater than 2048.",
            // ));
            return Err(std::io::Error::new(std::io::ErrorKind::Other,
                "header_count was greater than 2048.",
            ));
        }
        let mut array = Vec::new();
        for _ in 0..header_count {
            // array.push(zebra_chain::block::Header::zcash_deserialize(&mut reader)?);
            array.push(BcBlockHeaderWrap::read_data(&mut reader)?);
        }

        // Version 2 tail; see zcash_serialize. Earlier versions default to NIL.
        let (slashforks, do_not_include_until_bc_height) = if version >= 2 {
            let slashfork_count = reader.read_u8()?;
            let mut slashforks = Vec::with_capacity(slashfork_count as usize);
            for _ in 0..slashfork_count {
                slashforks.push(SlashForkConfig::zcash_deserialize(&mut reader)?);
            }
            let do_not_include_until_bc_height = BlockHeight64(reader.read_u64::<LittleEndian>()?);
            (slashforks, do_not_include_until_bc_height)
        } else {
            (Vec::new(), BlockHeight64(0))
        };

        Ok(BftBlock {
            version,
            height,
            previous_block_fat_ptr,
            headers: array,
            slashforks,
            do_not_include_until_bc_height,
        })
    }
// }

    pub fn zcash_serialize_to_vec(&self) -> Result<Vec<u8>, std::io::Error> {
        let mut data = Vec::new();
        self.zcash_serialize(&mut data)?;
        Ok(data)
    }


    /// The `snapshot`: the PoW block this BFT block finalizes.
    ///
    /// The carried headers are the σ confirmations built on top of the snapshot, deepest
    /// first, so the snapshot is `headers[0]`'s parent, as the specification defines it. Only
    /// the hash is carried: a consumer that needs the height asks the chain.
    ///
    /// Panics if the block carries no headers, which the placeholder entries used during
    /// out-of-order BFT ingest do.
    pub fn snapshot_block_hash(&self) -> crate::block::BlockHash {
        self.headers.first().expect("Vec should never be empty").prev_block
    }

    /// Builds a [BftBlock], checking only that it carries exactly
    /// [bc_confirmation_depth_sigma](ZcashCrosslinkParameters::bc_confirmation_depth_sigma) headers.
    ///
    /// For `version < 2`, `slashforks` must be empty and `do_not_include_until_bc_height` must be
    /// `0`, since those versions do not serialize them.
    ///
    /// # Errors
    ///
    /// [InvalidBftBlock::IncorrectConfirmationDepth] if the header count is not σ.
    pub fn new(
        params: &ZcashCrosslinkParameters,
        version: u32,
        height: BftHeight,
        previous_block_fat_ptr: FatPointerToBftBlock,
        headers: Vec<BcBlockHeader>,
        slashforks: Vec<SlashForkConfig>,
        do_not_include_until_bc_height: BlockHeight64,
    ) -> Result<Self, InvalidBftBlock> {
        let expected = params.bc_confirmation_depth_sigma;
        let actual = headers.len() as u64;
        if actual != expected {
            return Err(InvalidBftBlock::IncorrectConfirmationDepth { expected, actual });
        }
        assert!(version >= 2 || (slashforks.is_empty() && do_not_include_until_bc_height == BlockHeight64(0)));
        Ok(BftBlock {
            version,
            height,
            previous_block_fat_ptr,
            headers,
            slashforks,
            do_not_include_until_bc_height,
        })
    }

    /// Hash for the block
    /// ([BftBlock::hash]).
    pub fn blake3_hash(&self) -> BftBlockHash {
        self.into()
    }

    /// Just the hash of the previous block, which identifies it but does not provide any
    /// guarantees. Consider using the [`previous_block_fat_ptr`] instead
    pub fn previous_block_hash(&self) -> BftBlockHash {
        self.previous_block_fat_ptr.points_at_block_hash()
    }
}

impl<'a> From<&'a BftBlock> for BftBlockHash {
    fn from(block: &'a BftBlock) -> Self {
        let mut hasher = HashKeys::default().value_id.hasher();
        block
            .zcash_serialize(&mut hasher)
            .expect("a BLAKE3 hasher accepts every write, so serializing into it cannot fail");
        Self(hasher.finalize().into())
    }
}

/// Validation error for [BftBlock]
#[derive(Debug)]
pub enum InvalidBftBlock {
    /// An incorrect number of headers was present
    // #[error(
    //     "invalid confirmation depth: Crosslink requires {expected} while {actual} were present"
    // )]
    IncorrectConfirmationDepth {
        /// The expected number of headers, `bc_confirmation_depth_sigma`; see [bc_confirmation_depth_sigma](ZcashCrosslinkParameters::bc_confirmation_depth_sigma)
        expected: u64,
        /// The number of headers present
        actual: u64,
    },
}
impl std::fmt::Display for InvalidBftBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InvalidBftBlock::IncorrectConfirmationDepth{ expected, actual } => {
                write!(f, "invalid confirmation depth: Crosslink requires {expected} while {actual} were present")
            }
        }
    }
}
impl std::error::Error for InvalidBftBlock {}

/// How BFT comes into existence on a network.
///
/// On a real network BFT does not run from genesis. Three PoW heights define how it comes up, so
/// that no node needs an operator-supplied starting roster:
///
/// - `h0` (`staking_height`): the first block that may carry a staking action. Blocks below it
///   must not carry any.
/// - `h1` (`roster_height`): the block whose aggregated stakes become the roster that votes on BFT
///   height 0.
/// - `h2` (`activation_height`): when a node accepts any PoW block at this height it walks back
///   that chain to its `h1` ancestor, finalizes it, and starts BFT with `h1`'s roster.
///
/// Every PoW block at or below `h2` must carry a nil fat pointer; only blocks above `h2` may point
/// at a BFT block. `h0 <= h1`, and `h2 - h1` must exceed the reorg limit, so by the time any `h2`
/// block is accepted the `h1` ancestor is the same on every chain and its stakes are already in
/// the finalized state; [`ZcashCrosslinkParameters::bootstrap_is_valid`] checks this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BftBootstrap {
    /// BFT is created from the chain, as described above.
    FromChain {
        /// `h0`
        staking_height: u32,
        /// `h1`
        roster_height: u32,
        /// `h2`
        activation_height: u32,
    },
    /// BFT blocks are supplied from outside from genesis, so there is no bootstrap: staking
    /// actions and fat pointers are legal at any height. Only the test-format harness does this.
    Supplied,
}

impl BftBootstrap {
    /// `h0`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn staking_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { staking_height, .. } => Some(staking_height),
            BftBootstrap::Supplied => None,
        }
    }

    /// `h1`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn roster_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { roster_height, .. } => Some(roster_height),
            BftBootstrap::Supplied => None,
        }
    }

    /// `h2`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn activation_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { activation_height, .. } => Some(activation_height),
            BftBootstrap::Supplied => None,
        }
    }
}

/// Zcash Crosslink protocol parameters
///
/// These are consensus parameters: every node on a network must agree on them, so they belong to
/// the network's definition rather than to any one node's configuration.
///
/// Ref: [Zcash Trailing Finality Layer §3.3.3 Parameters](https://electric-coin-company.github.io/tfl-book/design/crosslink/construction.html#parameters)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZcashCrosslinkParameters {
    /// The best-chain confirmation depth, `σ`
    ///
    /// A certificate finalizing PoW height `F` carries the `σ` headers `F+1 ..= F+σ` and is
    /// proposed once the tip reaches `F+σ`. A PoW block carries it at `F+σ+1` or above.
    pub bc_confirmation_depth_sigma: u64,

    /// How BFT comes into existence on this network.
    pub bootstrap: BftBootstrap,

    /// When staking actions may land, and how far apart.
    pub staking: StakingParameters,

    /// The active BFT roster is the top this-many finalizers by stake (ties broken by public
    /// key, larger first). Tenderlink votes with exactly this set, and PoS issuance credits
    /// commission only to finalizers inside it, so a bond pointed at a key outside the roster
    /// never opens a reward bank. At most [`FAT_POINTER_SIGNATURES_MAX`], the bound fat
    /// pointers are parsed under.
    pub active_roster_max_n: usize,
}

/// The staking calendar of a network.
///
/// Real networks use [`PROTOTYPE_STAKING`]; a test network shrinks it so a bond lifecycle, which
/// crosses several staking days, takes tens of blocks rather than hundreds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StakingParameters {
    /// Blocks between the start of one staking day and the start of the next.
    pub period: u32,

    /// Staking actions other than retarget and conversion are valid only when
    /// `height % period < day_window`.
    pub day_window: u32,

    /// Blocks a bond must wait after its last action before it can be unbonded (counted from its
    /// creation) or withdrawn (counted from its unbonding).
    pub action_delay: u32,
}

impl StakingParameters {
    /// Blocks before a slashing slashfork's activation whose staking actions decide its burns.
    ///
    /// Derived rather than set, because the slash's guarantee that no burned bond was already
    /// withdrawn depends on this exact size; see `SLASH_ANALYSIS_WINDOW`.
    pub const fn slash_analysis_window(&self) -> u32 {
        2 * self.period - self.day_window
    }

    /// The height the chain a withdrawal extends must have finalized, at least, before a bond
    /// unbonded at `unbonded_at` can be withdrawn under `rule`.
    pub const fn withdrawal_required_finalized(&self, rule: WithdrawalFinality, unbonded_at: u32) -> u32 {
        match rule {
            WithdrawalFinality::PastUnbonding => unbonded_at.saturating_add(1),
            WithdrawalFinality::PeriodsPastUnbonding(n) => {
                unbonded_at.saturating_add(n.saturating_mul(self.period)).saturating_add(1)
            }
            WithdrawalFinality::NextStakingPeriod => (unbonded_at / self.period + 1).saturating_mul(self.period),
        }
    }

    /// Whether consensus can run on this calendar: a non-empty day window no longer than the
    /// period (which also keeps the `height % period` checks off zero), and an action delay longer
    /// than the day window.
    ///
    /// The delay rule is what the slash burn relies on: it puts a withdrawal in a later staking
    /// day than its unbond, so a bond still delegated at the start of the slash window cannot
    /// withdraw before the activation block. Without it the burn can meet a withdrawn bond, which
    /// `burn_delegation_bonds` treats as a broken invariant.
    pub const fn is_valid(&self) -> bool {
        self.day_window > 0 && self.day_window <= self.period && self.action_delay > self.day_window
    }
}

/// What the chain a withdrawal extends must have finalized before an unbonded bond can be
/// withdrawn, from FeaturenetUpgrade3 (#287). Each asks that some block after the unbonding is
/// final, which shows BFT stayed live after it: a withdrawal waits while finality is stalled, so
/// the stake stays slashable. See [`StakingParameters::withdrawal_required_finalized`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithdrawalFinality {
    /// The book's provisional B: the finalized height is past the unbonding.
    PastUnbonding,
    /// The book's provisional C: the finalized height is more than this many staking periods
    /// past the unbonding. An unbonding late in a staking day can then miss the next day's window
    /// and wait a further period.
    PeriodsPastUnbonding(u32),
    /// Option D (#287): the first block of the staking period after the unbonding's is final, so
    /// every unbonding in a staking day is withdrawable from the same point in the next one.
    NextStakingPeriod,
}

/// The withdrawal finality rule FeaturenetUpgrade4 applies: keep exactly one of these lines.
/// `None` leaves the rule off, so withdrawals follow the older rules even after the upgrade.
/// B is the provisional choice (#287).
// pub const WITHDRAWAL_FINALITY: Option<WithdrawalFinality> = None;
pub const WITHDRAWAL_FINALITY: Option<WithdrawalFinality> = Some(WithdrawalFinality::PastUnbonding); // B
// pub const WITHDRAWAL_FINALITY: Option<WithdrawalFinality> = Some(WithdrawalFinality::PeriodsPastUnbonding(1)); // C, N = 1
// pub const WITHDRAWAL_FINALITY: Option<WithdrawalFinality> = Some(WithdrawalFinality::NextStakingPeriod); // D

/// The staking calendar every real network uses.
pub const PROTOTYPE_STAKING: StakingParameters = StakingParameters {
    period: crate::transaction::STAKING_PERIOD,
    day_window: crate::transaction::STAKING_DAY_WINDOW,
    action_delay: crate::transaction::STAKING_ACTION_DELAY,
};
const _: () = assert!(PROTOTYPE_STAKING.is_valid(), "the prototype staking calendar must be valid");
const _: () = assert!(
    PROTOTYPE_STAKING.slash_analysis_window() == crate::transaction::SLASH_ANALYSIS_WINDOW,
    "the derived slash window must match the constant the slash guarantee was argued for"
);

impl ZcashCrosslinkParameters {
    /// Whether a chain-built bootstrap is consistent: `h0` is the start of a staking day on this
    /// network's calendar, the roster block is not before it, and `h1` is beyond reorg reach
    /// before any `h2` block can be accepted. Always true for [`BftBootstrap::Supplied`].
    pub const fn bootstrap_is_valid(&self) -> bool {
        match self.bootstrap {
            BftBootstrap::FromChain { staking_height, roster_height, activation_height } => {
                staking_height % self.staking.period == 0
                    && staking_height <= roster_height
                    && activation_height > roster_height
                    && activation_height - roster_height
                        > zcash_protocol::consensus::MAX_BLOCK_REORG_HEIGHT
            }
            BftBootstrap::Supplied => true,
        }
    }

    /// Whether the active roster cap is one a fat pointer can carry: at least one seat, and no
    /// more than a fat pointer may hold signatures.
    pub const fn active_roster_is_valid(&self) -> bool {
        self.active_roster_max_n > 0 && self.active_roster_max_n <= FAT_POINTER_SIGNATURES_MAX
    }
}

/// Crosslink parameters chosed for prototyping / testing
///
/// `h0` opens staking two periods after genesis. `h1` is the first block after the staking window
/// in the following period has closed. `h2` is halfway through that same period.
///
/// <div class="warning">No verification has been done on the security or performance of these parameters.</div>
pub const PROTOTYPE_PARAMETERS: ZcashCrosslinkParameters = ZcashCrosslinkParameters {
    bc_confirmation_depth_sigma: 4,
    bootstrap: BftBootstrap::FromChain {
        // The nightly calendar is too short for the derived heights, whose roster and activation
        // heights fall within the reorg limit of each other. The @Nightly heights give stakers five
        // staking days (heights 300 to 969) before the roster is fixed, then start BFT. A build
        // uses either every @Nightly line or every @Featurenet line.
        // staking_height: 300, // @Nightly
        // roster_height: 970, // @Nightly
        // activation_height: 1_100, // @Nightly
        staking_height: 2 * crate::transaction::STAKING_PERIOD, // @Featurenet
        roster_height: 3 * crate::transaction::STAKING_PERIOD // @Featurenet
            + crate::transaction::STAKING_DAY_WINDOW,
        activation_height: 7 * crate::transaction::STAKING_PERIOD / 2, // @Featurenet
    },
    staking: PROTOTYPE_STAKING,
    active_roster_max_n: 12,
};
const _: () = assert!(PROTOTYPE_PARAMETERS.active_roster_is_valid(), "the prototype roster cap must fit a fat pointer");
const _: () = assert!(
    PROTOTYPE_PARAMETERS.bootstrap_is_valid(),
    "h0 must start a staking day, h1 must not precede it, and the roster block must be below the reorg limit when any activation-height block is accepted"
);

/// How far finality may lag behind the chain and still earn PoS issuance, measured in PoW
/// blocks beyond the tightest possible gap.
///
/// PoS issuance is not paid per block. It is paid by a PoW block `P` that both *advances* the
/// certificate (its `context_bft` names a different BFT block than its parent's does) and does
/// so *promptly*: with `F` the height of the PoW block that certificate finalizes,
///
/// ```text
/// payout(P)  iff  cert(P) != cert(parent(P))  and  height(P) - F <= σ + FINALITY_LIVENESS_ALLOWANCE
/// ```
///
/// The fat-pointer check already refuses any `P` below `F + σ + 1`, so `height(P) - F` is at
/// least `σ + 1`: the σ carried headers plus the carrier itself. This allowance is the slack
/// above that floor: at `3`, the gaps `σ + 1`, `σ + 2` and `σ + 3` pay, and a certificate
/// carried any later than that does not.
///
/// So issuance tracks finality liveness: a stalled or lagging BFT layer mints nothing, and
/// minting resumes only once certificates are both fresh and arriving.
pub const FINALITY_LIVENESS_ALLOWANCE: u64 = 3;

/// A BFT block's hash: keyed BLAKE3 under [HashKeys]' `value_id` key over the block's
/// serialization, the value finalizers vote for. Tenderlink calls the same bytes a `ValueId`, and
/// converts with `From` both ways. Its JSON is the hex string its Display prints, in stored order;
/// the 32-number array it was serialized as before still parses.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Copy, Hash)]
pub struct BftBlockHash(pub [u8; 32]);

/// The domain separator a BFT height's votes and proposal chunks are signed under: a cumulative
/// BLAKE3 hash of the slashforks in effect at that height, and of the strict-quorum rule where it
/// applies. Its bytes are appended to what is signed, except [VoteNamespace::NIL], which appends
/// nothing, so a height with neither signs exactly as before vote namespacing. It is computed for
/// each height and never stored or sent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VoteNamespace(pub [u8; 32]);

impl VoteNamespace {
    /// No slashfork and no strict quorum: votes sign their bytes alone.
    pub const NIL: Self = Self([0; 32]);
}

impl std::fmt::Display for VoteNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for &b in self.0.iter() {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for VoteNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl AsRef<[u8]> for VoteNamespace {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// The name [BftBlockHash] had before it said what the hash is of.
#[deprecated(note = "renamed to BftBlockHash")]
pub type Blake3Hash = BftBlockHash;

impl serde::Serialize for BftBlockHash {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_hex32(&self.0, false, serializer)
    }
}
impl<'de> serde::Deserialize<'de> for BftBlockHash {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_hex32_or_array(deserializer, false).map(Self)
    }
}

impl std::fmt::Display for BftBlockHash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for &b in self.0.iter() {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for BftBlockHash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for &b in self.0.iter() {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl BftBlockHash {
// impl ZcashSerialize for BftBlockHash {
    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_all(&self.0)?;
        Ok(())
    }
// }

// impl ZcashDeserialize for BftBlockHash {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let mut hash = BftBlockHash([0;32]);
        reader.read_exact(&mut hash.0)?;
        Ok(hash)
    }
// }
}

/// A BFT block and the fat pointer that shows it has been signed
#[derive(Clone, Debug)]
pub struct BftBlockAndFatPointerToIt {
    /// A BFT block
    pub block: BftBlock,
    /// The fat pointer to block, showing it has been signed
    pub fat_ptr: FatPointerToBftBlock,
}

impl BftBlockAndFatPointerToIt {
// impl ZcashDeserialize for BftBlockAndFatPointerToIt {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        Ok(BftBlockAndFatPointerToIt {
            block: BftBlock::zcash_deserialize(&mut reader)?,
            fat_ptr: FatPointerToBftBlock::zcash_deserialize(&mut reader)?,
        })
    }
// }

// impl ZcashSerialize for BftBlockAndFatPointerToIt {
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        self.block.zcash_serialize(&mut writer)?;
        self.fat_ptr.zcash_serialize(&mut writer)?;
        Ok(())
    }
// }


    /// Generate a bundle of the block hash and signatures affirming its validity
    pub fn from_parts(block: BftBlock, height: BftHeight64, round: u32, signatures: &[FatPointerSignature]) -> Self {
        let hash = block.blake3_hash();
        Self {
            block,
            fat_ptr: FatPointerToBftBlock::from_parts(hash, height, round, signatures),
        }
    }
}

/*
FROM ZEBRA
DATA LAYOUT FOR VOTE
32 byte ed25519 public key of the finalizer who's vote this is
32 byte blake3 hash of value, or all zeroes to indicate Nil vote
8 byte height
4 byte round where MSB is used to indicate is_commit for the vote type. 1 bit is_commit, 31 bits round index
// TODO: do we want height, round, vote type?

TOTAL: 76 B

A signed vote will be this same layout followed by the 64 byte ed25519 signature of the previous 76 bytes.
*/

pub fn fmt_byte_str(f: &mut std::fmt::Formatter<'_>, bytes: &[u8]) -> std::fmt::Result {
    let n = usize::min(bytes.len(), f.precision().unwrap_or(bytes.len()));
    for i in 0..n { write!(f, "{:02x}", bytes[i])?; }
    Ok(())
}

/// Writes `bytes` as hex in reverse order. With a precision `n`, writes the first `n` bytes of
/// that reversed order (the last `n` stored bytes), so a truncated form is a prefix of the full one.
pub fn fmt_byte_str_rev(f: &mut std::fmt::Formatter<'_>, bytes: &[u8]) -> std::fmt::Result {
    let n = usize::min(bytes.len(), f.precision().unwrap_or(bytes.len()));
    for b in bytes.iter().rev().take(n) { write!(f, "{:02x}", b)?; }
    Ok(())
}

pub fn fmt_prefixed_byte_str(f: &mut std::fmt::Formatter<'_>, pre: &str, bytes: &[u8]) -> std::fmt::Result {
    write!(f, "{}", pre)?;
    fmt_byte_str(f, bytes)
}

pub fn fmt_prefixed_byte_str_rev(f: &mut std::fmt::Formatter<'_>, pre: &str, bytes: &[u8]) -> std::fmt::Result {
    write!(f, "{}", pre)?;
    fmt_byte_str_rev(f, bytes)
}


/// equivalent to [ed25519_zebra::VerificationKeyBytes]
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PubKeyID(pub [u8; 32]);
impl PubKeyID {
    pub const NIL: Self = Self([0; 32]);

    /// Whether anyone can sign for this key. ed25519-zebra verifies as ZIP 215 does, which
    /// accepts small-order keys, and under such a key the all-zero signature verifies over every
    /// message. That property is the test, as consensus tests bond keys
    /// (`staking_action_signature`). A key that does not decode is not one: nothing verifies
    /// under it.
    pub fn is_small_order(&self) -> bool {
        TMSig::NIL.verify(*self, FINALIZER_ADDRESS_MSG).is_ok()
    }
}

/// Whether consensus at `height` refuses a finalizer key anyone can sign for
/// ([PubKeyID::is_small_order]) as a stake target or a reward-conversion authorizer: from
/// FeaturenetUpgrade3 on. Before it such a key passed like any other.
pub fn small_order_finalizer_keys_refused_at<P: zcash_protocol::consensus::Parameters>(params: &P, height: u32) -> bool {
    params.is_nu_active(zcash_protocol::consensus::NetworkUpgrade::FeaturenetUpgrade3, zcash_protocol::consensus::BlockHeight::from_u32(height))
}
impl std::fmt::Display for PubKeyID { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_byte_str_rev(f, &self.0) } }
/// Reads the byte-reversed hex that [PubKeyID]'s Display and serde write.
impl std::str::FromStr for PubKeyID { type Err = hex::FromHexError; fn from_str(s: &str) -> Result<Self, Self::Err> { parse_hex32(s, true).map(Self) } }
/// The first 2 bytes of the Display form (the last 2 stored bytes), so it is a prefix of Display.
impl std::fmt::Debug   for PubKeyID { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_prefixed_byte_str_rev(f, "Pub{", &self.0[30..])?; write!(f, "}}") } }

impl serde::Serialize for PubKeyID {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer,
    {
        let mut le_bytes = self.0;
        le_bytes.reverse();

        let mut buf = [0u8; 64];
        hex::encode_to_slice(&le_bytes, &mut buf).map_err(serde::ser::Error::custom)?;
        let le_str = std::str::from_utf8(&buf).expect("encoding should be ASCII-only");
        le_str.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for PubKeyID {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let le_str = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        let le_str: &str = le_str.as_ref();
        if le_str.len() != 64 {
            return Err(serde::de::Error::invalid_length(le_str.len(), &"32 bytes => 64 hex characters"));
        }

        let mut buf = [0u8; 32];
        hex::decode_to_slice(le_str, &mut buf).map_err(serde::de::Error::custom)?;
        buf.reverse();

        Ok(PubKeyID(buf))
    }
}

fn parse_hex32(s: &str, rev: bool) -> Result<[u8; 32], hex::FromHexError> {
    let mut buf = [0u8; 32];
    hex::decode_to_slice(s, &mut buf)?;
    if rev { buf.reverse(); }
    Ok(buf)
}
fn serialize_hex32<S: serde::Serializer>(bytes: &[u8; 32], rev: bool, serializer: S) -> Result<S::Ok, S::Error> {
    let mut bytes = *bytes;
    if rev { bytes.reverse(); }
    let mut buf = [0u8; 64];
    hex::encode_to_slice(bytes, &mut buf).map_err(serde::ser::Error::custom)?;
    std::str::from_utf8(&buf).expect("encoding should be ASCII-only").serialize(serializer)
}
fn deserialize_hex32<'de, D: serde::Deserializer<'de>>(deserializer: D, rev: bool) -> Result<[u8; 32], D::Error> {
    let s = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
    if s.len() != 64 {
        return Err(serde::de::Error::invalid_length(s.len(), &"32 bytes => 64 hex characters"));
    }
    parse_hex32(&s, rev).map_err(serde::de::Error::custom)
}
/// [deserialize_hex32], also accepting the 32-number array a value was serialized as before it
/// was a hex string, so JSON written before then still reads.
fn deserialize_hex32_or_array<'de, D: serde::Deserializer<'de>>(deserializer: D, rev: bool) -> Result<[u8; 32], D::Error> {
    struct Hex32OrArray { rev: bool }
    impl<'de> serde::de::Visitor<'de> for Hex32OrArray {
        type Value = [u8; 32];
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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

/// Field serde, for `#[serde(with = "...")]`, for fields whose JSON is not their type's own:
/// a typed field whose JSON predates its type, or bytes with no type to give them one.
pub mod serde_as {
    use super::{deserialize_hex32, deserialize_hex32_or_array, serialize_hex32};
    use zcash_protocol::TxId;

    /// 32 bytes with no type of their own, such as a hash, as 64-char hex in stored order. Also
    /// reads the 32-number array such a field was serialized as before.
    pub mod bytes32_stored_hex {
        use super::*;
        pub fn serialize<S: serde::Serializer>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
            serialize_hex32(bytes, false, serializer)
        }
        pub fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
            deserialize_hex32_or_array(deserializer, false)
        }
    }

    /// A [TxId] as 64-char hex, byte-reversed as its Display writes it.
    pub mod txid_reversed_hex {
        use super::*;
        pub fn serialize<S: serde::Serializer>(txid: &TxId, serializer: S) -> Result<S::Ok, S::Error> {
            serialize_hex32(txid.as_ref(), true, serializer)
        }
        pub fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<TxId, D::Error> {
            deserialize_hex32(deserializer, true).map(TxId::from_bytes)
        }
    }

    /// An optional [TxId] as [txid_reversed_hex] writes it, or null.
    pub mod opt_txid_reversed_hex {
        use super::*;
        pub fn serialize<S: serde::Serializer>(txid: &Option<TxId>, serializer: S) -> Result<S::Ok, S::Error> {
            match txid {
                Some(txid) => serializer.serialize_some(&Hex(*txid)),
                None => serializer.serialize_none(),
            }
        }
        pub fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<TxId>, D::Error> {
            Ok(<Option<Hex> as serde::Deserialize>::deserialize(deserializer)?.map(|hex| hex.0))
        }
        struct Hex(TxId);
        impl serde::Serialize for Hex {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                txid_reversed_hex::serialize(&self.0, serializer)
            }
        }
        impl<'de> serde::Deserialize<'de> for Hex {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                txid_reversed_hex::deserialize(deserializer).map(Hex)
            }
        }
    }
}

/// Implements Display, FromStr, Debug and serde for a 32-byte newtype as a 64-char hex string:
/// byte-reversed when `rev`, as a txid or [PubKeyID] is shown, else in stored order.
macro_rules! hex32_newtype_impls {
    ($t:ident, $rev:expr) => {
        impl std::fmt::Display for $t { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { if $rev { fmt_byte_str_rev(f, &self.0) } else { fmt_byte_str(f, &self.0) } } }
        impl std::fmt::Debug   for $t { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, concat!(stringify!($t), "({})"), self) } }
        impl std::str::FromStr for $t { type Err = hex::FromHexError; fn from_str(s: &str) -> Result<Self, Self::Err> { parse_hex32(s, $rev).map(Self) } }
        impl serde::Serialize for $t { fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> { serialize_hex32(&self.0, $rev, serializer) } }
        impl<'de> serde::Deserialize<'de> for $t { fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> { deserialize_hex32(deserializer, $rev).map(Self) } }
    };
}

/// A delegation bond's unique public key: the key that signs every action on the bond, and the
/// bond's identity in state. Not a finalizer key and not a txid. Shown byte-reversed, as
/// [PubKeyID] is, so a bond key reads the same wherever an RPC or the GUI shows one.
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondKey(pub [u8; 32]);
hex32_newtype_impls!(BondKey, true);

/// The random salt in a bond's terms, which separates two bonds one account creates on the same
/// terms. Random bytes with no display convention, so shown in stored order.
#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondSalt(pub [u8; 32]);
hex32_newtype_impls!(BondSalt, false);



#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TMSig(pub [u8; 64]);
impl Default for TMSig { fn default() -> Self { Self::NIL } }
impl TMSig {
    pub const NIL: Self = Self([0; 64]);
    pub fn verify(&self, pub_key: PubKeyID, signed_data: &[u8]) -> Result<(), (ed25519_zebra::Error, &str)> {
        let signature = Signature::from_bytes(&self.0);
        let vk = match VerificationKey::try_from(pub_key.0) { Ok(v)=>v,       Err(err)=>{ return Err((err, "invalid public key")) }};
        match vk.verify(&signature, signed_data)            { Ok(())=>Ok(()), Err(err)=>{ Err((err, "invalid signature")) }}
    }

    /// Like [`TMSig::verify`], but for vote namespacing: the 32-byte `namespace`
    /// (a cumulative hash of the slashforks in effect) is appended to `signed_data`
    /// before verifying. A nil namespace (`[0; 32]`) appends nothing, so signatures
    /// made without namespacing verify byte-for-byte as before — backwards compatible.
    pub fn verify_with_namespace(&self, pub_key: PubKeyID, signed_data: &[u8], namespace: &VoteNamespace) -> Result<(), (ed25519_zebra::Error, &str)> {
        if *namespace == VoteNamespace::NIL {
            self.verify(pub_key, signed_data)
        } else {
            let mut buf = Vec::with_capacity(signed_data.len() + 32);
            buf.extend_from_slice(signed_data);
            buf.extend_from_slice(&namespace.0);
            self.verify(pub_key, &buf)
        }
    }
}
impl std::fmt::Debug for TMSig { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_prefixed_byte_str(f, "Sig{", &self.0[..2])?; write!(f, "}}") } }
/// Hex in stored order: a signature is never shown byte-reversed.
impl std::fmt::Display for TMSig { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_byte_str(f, &self.0) } }

/// A staking action's bond signature: the [BondKey]'s ed25519 signature over the transaction's
/// shielded sighash. Not a finalizer's [TMSig], which signs votes, addresses and reward
/// conversions under a [PubKeyID].
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondSignature(pub [u8; 64]);
impl BondSignature {
    pub const NIL: Self = Self([0; 64]);
}
impl std::fmt::Debug for BondSignature { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "BondSignature(")?; fmt_byte_str(f, &self.0)?; write!(f, ")") } }
/// Hex in stored order: a signature is never shown byte-reversed.
impl std::fmt::Display for BondSignature { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_byte_str(f, &self.0) } }

/// The fixed message every finalizer address signs.
pub const FINALIZER_ADDRESS_MSG: &[u8] = b"Zcash Crosslink Finalizer Address v1";

/// A self-certifying finalizer address: the finalizer's public key plus that key's
/// signature over [FINALIZER_ADDRESS_MSG]. The address is a cryptographic capability —
/// a valid signature proves the address was minted by the holder of the key, so a
/// mistyped or fabricated key can't be staked to.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FinalizerAddress {
    pub pub_key: PubKeyID,
    pub sig: TMSig,
}
// The in-memory cap is exactly its 96 payload bytes; everything else (signed
// message, prefix) is implicit. The string form inflates by a fixed amount only:
// "zfinv1" + 128 base64url chars = 134.
const _: () = assert!(std::mem::size_of::<FinalizerAddress>() == 96);

// base64url alphabet (RFC 4648 §5): '-' and '_' instead of '+' and '/', so the
// string survives URLs and double-click selection. No checksum on purpose — the
// payload carries an ed25519 signature over the whole capability, so any
// corruption already fails verify(); a checksum would only re-detect it.
// The prefix carries the format version so future encodings can coexist:
// a v2 address starts "zfinv2" and old software cleanly rejects it.
const FINALIZER_ADDRESS_PREFIX: &str = "zfinv1";
const PRE: usize = FINALIZER_ADDRESS_PREFIX.len();
const B64_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const B64_VALS: [u8; 256] = {
    let mut v = [0xff; 256];
    let mut i = 0;
    while i < 64 { v[B64_CHARS[i] as usize] = i as u8; i += 1; }
    v
};

impl FinalizerAddress {
    pub fn create(private_key: &SigningKey) -> Self {
        let pub_key = PubKeyID(<[u8; 32]>::from(VerificationKeyBytes::from(private_key)));
        let sig = TMSig(private_key.sign(FINALIZER_ADDRESS_MSG).to_bytes());
        Self { pub_key, sig }
    }

    /// Whether the signature verifies. A small-order key passes with a signature anyone can
    /// make; consensus uses [FinalizerAddress::verify_at], which refuses those keys from
    /// FeaturenetUpgrade3.
    pub fn verify(&self) -> bool {
        self.sig.verify(self.pub_key, FINALIZER_ADDRESS_MSG).is_ok()
    }

    /// [FinalizerAddress::verify] as consensus applies it at `height`: from FeaturenetUpgrade3 an
    /// address whose key is small order is refused too, since everyone can sign for that key, so
    /// stake pointed at it could be voted with and its commission converted by anyone.
    pub fn verify_at<P: zcash_protocol::consensus::Parameters>(&self, params: &P, height: u32) -> bool {
        self.verify() && !(small_order_finalizer_keys_refused_at(params, height) && self.pub_key.is_small_order())
    }

    /// `zfinv1` + 128 base64url chars = 134 chars, always. The payload is 96 bytes:
    /// 32-byte public key then 64-byte signature (so no '=' padding: 96 % 3 == 0).
    /// The prefix marks it as a finalizer address to human eyes, versions the
    /// encoding, and keeps it disjoint from every ZIP 316 encoding.
    pub fn encode(&self) -> std::string::String {
        let mut buf = [0u8; 96];
        buf[..32].copy_from_slice(&self.pub_key.0);
        buf[32..].copy_from_slice(&self.sig.0);

        let mut out = [0u8; PRE + 128];
        out[..PRE].copy_from_slice(FINALIZER_ADDRESS_PREFIX.as_bytes());
        for i in 0..32 {
            let g = &buf[3*i..3*i + 3];
            let o = &mut out[PRE + 4*i..PRE + 4*i + 4];
            o[0] = B64_CHARS[(g[0] >> 2) as usize];
            o[1] = B64_CHARS[((g[0] << 4 | g[1] >> 4) & 63) as usize];
            o[2] = B64_CHARS[((g[1] << 2 | g[2] >> 6) & 63) as usize];
            o[3] = B64_CHARS[(g[2] & 63) as usize];
        }
        std::string::String::from_utf8(out.to_vec()).expect("base64url output is ASCII")
    }

    /// Parses [FinalizerAddress::encode]'s format. Structural only — call
    /// [FinalizerAddress::verify] (or use [FinalizerAddress::decode_and_verify])
    /// to check the capability.
    pub fn decode(s: &str) -> Option<Self> {
        let s = s.as_bytes();
        if s.len() != PRE + 128 || &s[..PRE] != FINALIZER_ADDRESS_PREFIX.as_bytes() { return None; }

        let mut buf = [0u8; 96];
        for i in 0..32 {
            let c = &s[PRE + 4*i..PRE + 4*i + 4];
            let a = B64_VALS[c[0] as usize];
            let b = B64_VALS[c[1] as usize];
            let c2 = B64_VALS[c[2] as usize];
            let d = B64_VALS[c[3] as usize];
            if a | b | c2 | d == 0xff { return None; }
            let g = &mut buf[3*i..3*i + 3];
            g[0] = a << 2 | b >> 4;
            g[1] = b << 4 | c2 >> 2;
            g[2] = c2 << 6 | d;
        }
        let mut pk = [0u8; 32];
        let mut sig = [0u8; 64];
        pk.copy_from_slice(&buf[..32]);
        sig.copy_from_slice(&buf[32..]);
        Some(Self { pub_key: PubKeyID(pk), sig: TMSig(sig) })
    }

    /// The one-call path: decode + verify, handing back the proven key.
    pub fn decode_and_verify(s: &str) -> Option<PubKeyID> {
        let addr = Self::decode(s)?;
        if addr.verify() { Some(addr.pub_key) } else { None }
    }

    /// Raw wire form: 96 bytes, public key then signature. Structural only —
    /// consensus calls [FinalizerAddress::verify] separately.
    pub fn write<W: std::io::Write>(&self, mut writer: W) -> std::io::Result<()> {
        writer.write_all(&self.pub_key.0)?;
        writer.write_all(&self.sig.0)
    }

    pub fn read<R: std::io::Read>(mut reader: R) -> std::io::Result<Self> {
        let mut pk = [0u8; 32];
        let mut sig = [0u8; 64];
        reader.read_exact(&mut pk)?;
        reader.read_exact(&mut sig)?;
        Ok(Self { pub_key: PubKeyID(pk), sig: TMSig(sig) })
    }
}

/// The most signatures a fat pointer is parsed with. Parsing has no network to read the roster
/// cap from, so this is a fixed allocation bound, as `MAX_BLOCK_BYTES` is for blocks: a length
/// read off the wire is checked against it before anything is reserved. That a fat pointer has
/// no more signatures than its network's active roster is a consensus rule, checked where the
/// network is known (the PoW header check, and BFT validation).
pub const FAT_POINTER_SIGNATURES_MAX: usize = 256;

/// Domain prefix of the message a finalizer signs to release reward-bank value into a
/// bond (`StakingAction::ConvertFinalizerRewardToDelegationBond`).
pub const FINALIZER_REWARD_CONVERSION_MSG: &[u8] = b"Zcash Crosslink Finalizer Reward Conversion v1";

/// The exact bytes the finalizer signs: prefix, the new bond's key, the amount (LE).
/// Standalone on purpose — no sighash — so the finalizer node can authorize a
/// conversion without ever seeing the transaction. Single-use follows from the bond
/// key: consensus rejects a second bond under the same key, so the same
/// authorization cannot fund two bonds.
pub fn finalizer_reward_conversion_msg(bond_key: &BondKey, amount_zats: u64) -> [u8; FINALIZER_REWARD_CONVERSION_MSG_LEN] {
    let mut msg = [0u8; FINALIZER_REWARD_CONVERSION_MSG_LEN];
    let n = FINALIZER_REWARD_CONVERSION_MSG.len();
    msg[..n].copy_from_slice(FINALIZER_REWARD_CONVERSION_MSG);
    msg[n..n + 32].copy_from_slice(&bond_key.0);
    msg[n + 32..].copy_from_slice(&amount_zats.to_le_bytes());
    msg
}
pub const FINALIZER_REWARD_CONVERSION_MSG_LEN: usize = 46 + 32 + 8;
const _: () = assert!(FINALIZER_REWARD_CONVERSION_MSG.len() == 46);

pub fn sign_finalizer_reward_conversion(finalizer_key: &SigningKey, bond_key: &BondKey, amount_zats: u64) -> TMSig {
    TMSig(finalizer_key.sign(&finalizer_reward_conversion_msg(bond_key, amount_zats)).to_bytes())
}

pub fn verify_finalizer_reward_conversion(finalizer: PubKeyID, bond_key: &BondKey, amount_zats: u64, sig: &TMSig) -> bool {
    sig.verify(finalizer, &finalizer_reward_conversion_msg(bond_key, amount_zats)).is_ok()
}

/// [verify_finalizer_reward_conversion] as consensus applies it at `height`: from
/// FeaturenetUpgrade3 a finalizer key that is small order authorizes nothing, since anyone can
/// make its signature.
pub fn verify_finalizer_reward_conversion_at<P: zcash_protocol::consensus::Parameters>(params: &P, height: u32, finalizer: PubKeyID, bond_key: &BondKey, amount_zats: u64, sig: &TMSig) -> bool {
    verify_finalizer_reward_conversion(finalizer, bond_key, amount_zats, sig)
        && !(small_order_finalizer_keys_refused_at(params, height) && finalizer.is_small_order())
}

/// A finalizer key from an `explicit_bft_key_seed` string, the node's default identity string,
/// or a test fixture name. Lives here rather than in the node so a wallet holding the same seed
/// derives the same key.
///
/// The seed is squeezed through one u64, so these keys have only 64 bits of entropy (#254).
/// Explicit seeds are a development feature due for removal; default identities move to
/// [finalizer_key_from_node_secret] on the next featurenet's new chain.
///
/// This was once `DefaultHasher::new()` feeding `rand` 0.8's `StdRng::seed_from_u64`, then
/// `SigningKey::new`. Neither std nor rand promises those outputs across versions, and a change
/// would silently move every existing finalizer to a key nobody holds, so the three steps are
/// copied here: SipHash-1-3 with zero keys, PCG32 expanding the u64 into a ChaCha12 key, and the
/// first 32 bytes of ChaCha12 keystream (block 0, zero nonce) as the signing key.
pub fn finalizer_key_from_seed(seed: &[u8]) -> (SigningKey, PubKeyID) {
    let mut state = siphash13_zero_keys(seed);
    let mut chacha_key = [0u32; 8];
    for word in chacha_key.iter_mut() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(11634580027462260723);
        let xorshifted = (((state >> 18) ^ state) >> 27) as u32;
        *word = xorshifted.rotate_right((state >> 59) as u32);
    }
    let block = chacha12_block_zero(&chacha_key);
    let mut secret = [0u8; 32];
    for (dst, word) in secret.chunks_exact_mut(4).zip(block.iter()) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    finalizer_key_from_bytes(secret)
}

/// The default finalizer identity from the next featurenet's chain on: the 256-bit node secret
/// (`secret.seed`) through BLAKE2b-256, personalized so the key is unrelated to anything else
/// derived from the same secret.
pub fn finalizer_key_from_node_secret(secret: &[u8; 32]) -> (SigningKey, PubKeyID) {
    let hash = blake2b_simd::Params::new().hash_length(32).personal(b"Crosslink_FinKey").hash(secret);
    finalizer_key_from_bytes(hash.as_bytes().try_into().expect("hash_length is 32"))
}

fn finalizer_key_from_bytes(secret: [u8; 32]) -> (SigningKey, PubKeyID) {
    let private_key = SigningKey::from(secret);
    let pub_key = PubKeyID(<[u8; 32]>::from(VerificationKeyBytes::from(&private_key)));
    (private_key, pub_key)
}

fn siphash13_zero_keys(data: &[u8]) -> u64 {
    let mut v = [0x736f6d6570736575u64, 0x646f72616e646f6d, 0x6c7967656e657261, 0x7465646279746573];
    fn round(v: &mut [u64; 4]) {
        v[0] = v[0].wrapping_add(v[1]); v[1] = v[1].rotate_left(13); v[1] ^= v[0]; v[0] = v[0].rotate_left(32);
        v[2] = v[2].wrapping_add(v[3]); v[3] = v[3].rotate_left(16); v[3] ^= v[2];
        v[0] = v[0].wrapping_add(v[3]); v[3] = v[3].rotate_left(21); v[3] ^= v[0];
        v[2] = v[2].wrapping_add(v[1]); v[1] = v[1].rotate_left(17); v[1] ^= v[2]; v[2] = v[2].rotate_left(32);
    }
    let mut blocks = data.chunks_exact(8);
    for block in &mut blocks {
        let m = u64::from_le_bytes(block.try_into().unwrap());
        v[3] ^= m; round(&mut v); v[0] ^= m;
    }
    let mut tail = [0u8; 8];
    tail[..blocks.remainder().len()].copy_from_slice(blocks.remainder());
    let b = ((data.len() as u64) << 56) | u64::from_le_bytes(tail);
    v[3] ^= b; round(&mut v); v[0] ^= b;
    v[2] ^= 0xff;
    round(&mut v); round(&mut v); round(&mut v);
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

fn chacha12_block_zero(key: &[u32; 8]) -> [u32; 16] {
    let mut s = [0u32; 16];
    s[..4].copy_from_slice(&[0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
    s[4..12].copy_from_slice(key);
    let mut x = s;
    fn quarter(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        x[a] = x[a].wrapping_add(x[b]); x[d] = (x[d] ^ x[a]).rotate_left(16);
        x[c] = x[c].wrapping_add(x[d]); x[b] = (x[b] ^ x[c]).rotate_left(12);
        x[a] = x[a].wrapping_add(x[b]); x[d] = (x[d] ^ x[a]).rotate_left(8);
        x[c] = x[c].wrapping_add(x[d]); x[b] = (x[b] ^ x[c]).rotate_left(7);
    }
    for _ in 0..6 {
        quarter(&mut x, 0, 4, 8, 12); quarter(&mut x, 1, 5, 9, 13); quarter(&mut x, 2, 6, 10, 14); quarter(&mut x, 3, 7, 11, 15);
        quarter(&mut x, 0, 5, 10, 15); quarter(&mut x, 1, 6, 11, 12); quarter(&mut x, 2, 7, 8, 13); quarter(&mut x, 3, 4, 9, 14);
    }
    for (xi, si) in x.iter_mut().zip(s.iter()) {
        *xi = xi.wrapping_add(*si);
    }
    x
}

// Serde uses the zfin string form, so JSON carrying a finalizer address (e.g. a
// staking RPC request) looks like the address a human copies around. Parse is
// structural; consumers still call verify().
impl serde::Serialize for FinalizerAddress {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.encode().serialize(serializer)
    }
}
impl<'de> serde::Deserialize<'de> for FinalizerAddress {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        Self::decode(s.as_ref()).ok_or_else(|| serde::de::Error::custom("invalid finalizer address (want zfinv1 + 128 base64url chars)"))
    }
}

#[derive(PartialEq, Debug, Clone, Copy)]
pub struct HashKey(pub [u8; 32]);
impl HashKey { #[allow(dead_code)] const NIL: Self = Self([0;32]); }
impl HashKey {
    pub fn hasher(&self)            -> blake3::Hasher { blake3::Hasher::new_keyed(&self.0) }
    pub fn hash(&self, data: &[u8]) -> [u8; 32]       { *blake3::keyed_hash(&self.0, data).as_bytes() }
}

#[derive(Debug)]
pub struct HashKeys {
    pub proposer: HashKey,
    pub value_id: HashKey,
    pub connect_contention: HashKey,
    pub proposal_sig: HashKey,
}
impl Default for HashKeys {
    fn default() -> Self {
        Self {
            proposer:           HashKey(blake3::Hasher::new_derive_key("BFT Proposer")          .finalize().into()),
            value_id:           HashKey(blake3::Hasher::new_derive_key("BFT Value ID")          .finalize().into()),
            connect_contention: HashKey(blake3::Hasher::new_derive_key("BFT Connect Contention").finalize().into()), // NOTE(azmr): skipping update
            proposal_sig:       HashKey(blake3::Hasher::new_derive_key("BFT Proposal Signature").finalize().into()),
        }
    }
}

/// A vote signature for a block
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct FatPointerSignature {
    pub pub_key: PubKeyID,
    #[serde(with = "serde_big_array::BigArray")]
    pub vote_signature: [u8; 64], // TMSig
}

impl FatPointerSignature {
    pub fn to_bytes(&self) -> [u8; 32 + 64] {
        let mut buf = [0_u8; 32 + 64];
        buf[0..32].copy_from_slice(&self.pub_key.0);
        buf[32..32 + 64].copy_from_slice(&self.vote_signature);
        buf
    }
    pub fn from_bytes(bytes: &[u8; 32 + 64]) -> FatPointerSignature {
        Self {
            pub_key: PubKeyID(bytes[0..32].try_into().unwrap()),
            vote_signature: bytes[32..32 + 64].try_into().unwrap(),
        }
    }
}

/// A bundle of signed votes for a block
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct FatPointerToBftBlock {
    #[serde(with = "serde_big_array::BigArray")]
    pub vote_for_block_without_finalizer_public_key: [u8; 76 - 32],
    pub signatures: Vec<FatPointerSignature>,
}

impl std::fmt::Display for FatPointerToBftBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{{hash:")?;
        for b in &self.vote_for_block_without_finalizer_public_key[0..32] {
            write!(f, "{:02x}", b)?;
        }
        write!(f, " ovd:")?;
        for b in &self.vote_for_block_without_finalizer_public_key[32..] {
            write!(f, "{:02x}", b)?;
        }
        write!(f, " signatures:[")?;
        for (i, s) in self.signatures.iter().enumerate() {
            write!(f, "{{pk:{}", s.pub_key)?;
            write!(f, " sig:")?;
            for b in s.vote_signature {
                write!(f, "{:02x}", b)?;
            }
            write!(f, "}}")?;
            if i + 1 < self.signatures.len() {
                write!(f, " ")?;
            }
        }
        write!(f, "]}}")?;
        Ok(())
    }
}

impl FatPointerToBftBlock {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&self.vote_for_block_without_finalizer_public_key);
        buf.extend_from_slice(&(self.signatures.len() as u16).to_le_bytes());
        for s in &self.signatures {
            buf.extend_from_slice(&s.to_bytes());
        }
        buf
    }

    /// Decodes exactly one fat pointer, returning `None` for truncated input, trailing
    /// bytes, or a signature count exceeding [`FAT_POINTER_SIGNATURES_MAX`].
    pub fn try_from_bytes(mut bytes: &[u8]) -> Option<Self> {
        let pointer = Self::zcash_deserialize(&mut bytes).ok()?;
        if !bytes.is_empty() {
            return None;
        }
        Some(pointer)
    }

    pub fn from_parts(bft_block_hash: BftBlockHash, height: BftHeight64, round: u32, signatures: &[FatPointerSignature]) -> Self {
        let mut vote_for_block_without_finalizer_public_key = [0_u8; 76 - 32]; // 76-32 = 44
        vote_for_block_without_finalizer_public_key[..32].copy_from_slice(&bft_block_hash.0);
        vote_for_block_without_finalizer_public_key[32..40].copy_from_slice(&height.0.to_le_bytes());
        vote_for_block_without_finalizer_public_key[40..44].copy_from_slice(&(round | 0x80000000).to_le_bytes());
        Self {
            vote_for_block_without_finalizer_public_key,
            signatures: signatures.to_vec(),
        }
    }

    pub fn null() -> Self {
        Self {
            vote_for_block_without_finalizer_public_key: [0_u8; 76 - 32],
            signatures: Vec::new(),
        }
    }

    pub fn get_vote_template(&self) -> Vote {
        let mut vote_bytes = [0_u8; 76];
        vote_bytes[32..76].copy_from_slice(&self.vote_for_block_without_finalizer_public_key);
        Vote::from_bytes(&vote_bytes)
    }

    pub fn inflate(&self) -> Vec<(Vote, ed25519_zebra::ed25519::SignatureBytes)> {
        let vote_template = self.get_vote_template();
        self.signatures
            .iter()
            .map(|s| {
                let mut vote = vote_template.clone();
                vote.validator_address = s.pub_key;
                (vote, s.vote_signature)
            })
            .collect()
    }

    /// Whether this pointer carries no more signatures than `params`' active roster has seats.
    pub fn fits_active_roster(&self, params: &ZcashCrosslinkParameters) -> bool {
        self.signatures.len() <= params.active_roster_max_n
    }

    pub fn validate_signatures(&self, vote_namespace: &VoteNamespace) -> bool {
        // Only precommits certify a block. Prevotes for it sign the same bytes with the
        // precommit bit of the round clear, and would otherwise pass as a certificate.
        if !self.get_vote_template().typ {
            return false;
        }
        let mut batch = ed25519_zebra::batch::Verifier::new();
        for (vote, signature) in self.inflate() {
            let vk_bytes = ed25519_zebra::VerificationKeyBytes::from(vote.validator_address.0);
            let sig = ed25519_zebra::Signature::from_bytes(&signature);
            let msg = vote.to_bytes();

            // Vote namespacing: these precommit votes were signed over `msg || namespace`
            // (a nil namespace appends nothing), so verify against the same bytes. Mirrors
            // `sign_with_namespace` / `TMSig::verify_with_namespace`.
            if *vote_namespace == VoteNamespace::NIL {
                batch.queue((vk_bytes, sig, &msg[..]));
            } else {
                let mut buf = Vec::with_capacity(msg.len() + 32);
                buf.extend_from_slice(&msg[..]);
                buf.extend_from_slice(&vote_namespace.0);
                batch.queue((vk_bytes, sig, buf.as_slice()));
            }
        }
        batch.verify(rand::thread_rng()).is_ok()
    }
    pub fn points_at_block_hash(&self) -> BftBlockHash {
        BftBlockHash(
            self.vote_for_block_without_finalizer_public_key[0..32]
                .try_into()
                .unwrap(),
        )
    }

// impl ZcashSerialize for FatPointerToBftBlock {
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_all(&self.vote_for_block_without_finalizer_public_key)?;
        writer.write_u16::<LittleEndian>(self.signatures.len() as u16)?;
        for signature in &self.signatures {
            writer.write_all(&signature.to_bytes())?;
        }
        Ok(())
    }
// }

// impl ZcashDeserialize for FatPointerToBftBlock {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let mut vote_for_block_without_finalizer_public_key = [0u8; 76 - 32];
        reader.read_exact(&mut vote_for_block_without_finalizer_public_key)?;

        let len = reader.read_u16::<LittleEndian>()?;
        // Checked before allocating: len comes off the wire, and unchecked it would reserve up to
        // 65535 * 96 bytes (~6 MiB). The network's own, smaller cap is a consensus rule checked
        // where the network is known; see FAT_POINTER_SIGNATURES_MAX.
        if usize::from(len) > FAT_POINTER_SIGNATURES_MAX {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "fat pointer signature count exceeds the most a fat pointer is parsed with",
            ));
        }
        let mut signatures: Vec<FatPointerSignature> = Vec::with_capacity(len.into());
        for _ in 0..len {
            let mut signature_bytes = [0u8; 32 + 64];
            reader.read_exact(&mut signature_bytes)?;
            signatures.push(FatPointerSignature::from_bytes(&signature_bytes));
        }

        Ok(FatPointerToBftBlock {
            vote_for_block_without_finalizer_public_key,
            signatures,
        })
    }
// }
}

/// A vote for a value in a round
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Vote {
    pub validator_address: PubKeyID,
    pub value: BftBlockHash,
    pub height: BftHeight64,
    pub typ: bool, // true is commit
    pub round: i32,
}

/*
DATA LAYOUT FOR VOTE
32 byte ed25519 public key of the finalizer who's vote this is
32 byte blake3 hash of value, or all zeroes to indicate Nil vote
8 byte height
4 byte round where MSB is used to indicate is_commit for the vote type. 1 bit is_commit, 31 bits round index

TOTAL: 76 B

A signed vote will be this same layout followed by the 64 byte ed25519 signature of the previous 76 bytes.
*/

impl Vote {
    pub fn to_bytes(&self) -> [u8; 76] {
        let mut buf = [0_u8; 76];
        buf[0..32].copy_from_slice(self.validator_address.0.as_ref());
        buf[32..64].copy_from_slice(&self.value.0);
        buf[64..72].copy_from_slice(&self.height.0.to_le_bytes());

        let mut merged_round_val: u32 = (self.round & 0x7fff_ffff) as u32;
        if self.typ {
            merged_round_val |= 0x8000_0000;
        }
        buf[72..76].copy_from_slice(&merged_round_val.to_le_bytes());
        buf
    }

    pub fn from_bytes(bytes: &[u8; 76]) -> Vote {
        let value_hash_bytes = bytes[32..64].try_into().unwrap();
        let height = BftHeight64(u64::from_le_bytes(bytes[64..72].try_into().unwrap()));

        let merged_round_val = u32::from_le_bytes(bytes[72..76].try_into().unwrap());

        let typ = merged_round_val & 0x8000_0000 != 0;
        let round = (merged_round_val & 0x7fff_ffff) as i32;

        Vote {
            validator_address: PubKeyID(bytes[0..32].try_into().unwrap()),
            value: BftBlockHash(value_hash_bytes),
            height,
            typ,
            round,
        }
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FinalizerRecencyStatus {
    pub no_yes_votes_in_my_height: [[u64; 2]; 2], // prevote, precommit
    pub highest_round_vote: u32,
    pub last_seen_new_info_utc: i64,
    pub last_direct_connection_utc: Option<i64>,
    // TODO: locked, valid
}

/// A quorum certificate for a block other than the one this node decided at that height: at
/// least a third of that height's stake signed both. The node keeps the other certificate as
/// evidence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConflictingQuorum {
    pub height: BftHeight64,
    /// The block this node decided at `height`.
    pub stored: BftBlockHash,
    /// The other block.
    pub other: BftBlockHash,
    /// Where this node saw the other certificate.
    pub seen_as: alloc::string::String,
    /// Who signed the other block's certificate.
    pub other_signers: Vec<PubKeyID>,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TFLRecencyStatus {
    /// reference point for other absolute times
    pub now_utc: i64,
    pub my_height: BftHeight64,
    pub my_round: u32,
    pub my_step: u8, // propose, prevote, precommit
    pub my_locked_round: i64,
    pub my_valid_round: i64,

    // TODO: pub proposal_parts: Vec<bool>,
    pub finalizer_statuses: Vec<(PubKeyID, FinalizerRecencyStatus)>,
    /// A decided BFT height this node holds back, and BFT with it, until the PoW block its next
    /// roster comes from is back: that block was dropped from the non-finalized state after this
    /// node validated the proposal.
    #[serde(default)]
    pub parked_decision_height: Option<BftHeight64>,
    /// How many times this node has run its restore of the decided BFT chain since it started:
    /// once at every start, an empty store included, so 1 in every life. More would mean it
    /// rebuilt the chain while running.
    #[serde(default)]
    pub bft_restores: u32,
    /// Tenderlink is held back while this node catches up (a node without WAL records only).
    #[serde(default)]
    pub tenderlink_held: bool,
    /// How many distinct quorums this node has seen for a block other than the one it decided at
    /// that height: finalizers signed two blocks at one height. Not 0 is a reason to alert.
    #[serde(default)]
    pub conflicting_quorums: u32,
    /// The newest conflicting quorums this node knows of, kept since it first saw each (its
    /// state stores their certificates).
    #[serde(default)]
    pub conflicts: Vec<ConflictingQuorum>,
    // pub round_step_utc_rngs: Vec<[(u32, u32); 3]>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScanBond {
    pub pk: BondKey,
    pub initial_val: u64,
    pub create_height: u32,
    /// Byte-reversed hex in JSON, as a txid is shown.
    #[serde(with = "serde_as::txid_reversed_hex")]
    pub create_txid: zcash_protocol::TxId,
}

/// What `wallet_basic_send` can draw on right now, and where to send it.
///
/// A note is spendable once it has `SPENDABLE_CONFIRMATIONS` (3) confirmations, counted inclusively
/// (a note in the tip block has 1) against the lower of the chain tip and the wallet's scanned
/// height. Eligible notes also need a known tree position, must be worth more than their marginal
/// fee, and must not be reserved by an in-flight transaction. `spendable_zats` is their total;
/// `max_send_zats` and `max_stake_zats` additionally account for the per-transaction input cap and fee.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WalletSpendableFunds {
    /// The wallet's own unified address, the destination other wallets pay to.
    pub address: std::string::String,
    /// Total eligible shielded value, before per-transaction fees and input limits.
    pub spendable_zats: u64,
    /// Largest shielded send fundable in one transaction, after its fee.
    pub max_send_zats: u64,
    /// Largest bond fundable in one transaction, after its fee (not quantized to bond sizes).
    pub max_stake_zats: u64,
    /// Number of eligible notes, before applying the per-transaction limit.
    pub eligible_note_count: usize,
    /// Maximum shielded notes consumed by one transaction.
    pub max_notes_per_tx: usize,
    /// Shielded value with too few confirmations to spend yet.
    pub pending_zats: u64,
    /// Shielded value whose notes are already consumed by a send of ours that has been built
    /// or broadcast but not yet seen in a block. Counted here rather than in `spendable_zats`
    /// or `pending_zats`, because spending those notes again is rejected as a double spend.
    pub committed_zats: u64,
    /// Transparent value, which `wallet_basic_send` does not spend from.
    pub unshielded_zats: u64,
    /// The wallet's view of the chain tip, so a caller can tell a stale answer from a real one.
    pub tip_height: u32,
}

/// What `wallet_basic_send` answers once the wallet has sent the transaction.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct WalletSendReply {
    /// Byte-reversed hex in JSON, as a txid is shown.
    #[serde(with = "serde_as::txid_reversed_hex")]
    pub txid: zcash_protocol::TxId,
}

/// What `wallet_staking_action` answers once the wallet has sent the action's transaction: the
/// bond key is what the next action on the bond names.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct WalletStakingActionReply {
    /// Byte-reversed hex in JSON, as a txid is shown.
    #[serde(with = "serde_as::txid_reversed_hex")]
    pub txid: zcash_protocol::TxId,
    /// The action's kind by name, such as `CreateNewDelegationBond`. Absent only if the sent
    /// transaction somehow carries no action; it was still sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::transaction::StakingActionKind>,
    /// The bond the action created or acted on, as `wallet_staking_positions` shows it as `pk`.
    /// Absent exactly when `kind` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bond_key: Option<BondKey>,
}
impl WalletStakingActionReply {
    /// The reply for `action`, sent in the transaction `txid`.
    pub fn new(txid: zcash_protocol::TxId, action: &crate::transaction::StakingAction) -> Self {
        Self { txid, kind: Some(action.kind()), bond_key: Some(action.bond_key()) }
    }

    /// The reply for a sent transaction that carries no staking action: only its txid. Not
    /// reported as a failure, since the transaction was sent and a retry could act twice.
    pub fn without_action(txid: zcash_protocol::TxId) -> Self {
        Self { txid, kind: None, bond_key: None }
    }
}

/// Wallet staking positions. The u64 paired with each bond is its last-observed on-chain
/// value in zats, incl. accumulated rewards (initial_val until refreshed).
/// Withdrawable bonds are no longer targeted at a finalizer, so they are a flat list.
/// BTreeMap so serialized order is deterministic.
pub type WalletStakingPositions = (
    std::collections::BTreeMap<PubKeyID, Vec<(ScanBond, u64)>>, // active, by target finalizer
    Vec<(ScanBond, u64)>,                                       // withdrawable
);

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ScanInfo {
    pub ufvk: std::string::String,
    pub coinbases_c: usize,
    pub coinbases_value: u64,
    pub coinbase_max_height: u32,

    /// Bonds that are not burned; `bonds_value` is their accumulated rewards.
    pub bonds: Vec<ScanBond>,
    pub bonds_value: u64,

    /// Bonds burned by a slashfork slash, kept out of `bonds`, `bonds_value` and `total_value`
    /// until it is decided how burned stake counts toward issuance.
    #[serde(default)]
    pub burned_bonds: Vec<ScanBond>,
    /// The burned bonds' principal, which the burn destroyed.
    #[serde(default)]
    pub burned_bonds_initial_value: u64,
    /// The rewards the burned bonds had accumulated up to and including their burn block.
    #[serde(default)]
    pub burned_bonds_value: u64,

    pub max_height_seen: u32,
    /// `coinbases_value + bonds_value`; burned bonds are not included.
    pub total_value: u64,
}

impl Debug for ScanInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Omits the viewing key to prevent leaks.
        f.debug_struct("ScanInfo")
            .field("coinbases_c", &self.coinbases_c)
            .field("coinbases_value", &self.coinbases_value)
            .field("coinbase_max_height", &self.coinbase_max_height)
            .field("bonds", &self.bonds)
            .field("bonds_value", &self.bonds_value)
            .field("burned_bonds", &self.burned_bonds)
            .field("burned_bonds_initial_value", &self.burned_bonds_initial_value)
            .field("burned_bonds_value", &self.burned_bonds_value)
            .field("max_height_seen", &self.max_height_seen)
            .field("total_value", &self.total_value)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key, bond key or txid shown truncated reads as the start of its full form.
    #[test]
    fn truncated_reversed_display_is_a_prefix_of_the_full_display() {
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() { *b = i as u8; }
        let key = PubKeyID(bytes);
        let full = format!("{}", key);
        assert_eq!(full, "1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100");
        for n in [0, 1, 4, 31, 32, 40] {
            let short = format!("{:.*}", n, key);
            assert_eq!(short.len(), 2 * usize::min(n, 32));
            assert!(full.starts_with(&short), "{:.*} = {short} is not a prefix of {full}", n, key);
        }
        assert_eq!(format!("{:?}", key), "Pub{1f1e}");
        assert!(full.starts_with(&format!("{:?}", key)["Pub{".len().."Pub{1f1e".len()]));
        let bond_key = BondKey(bytes);
        assert!(format!("{}", bond_key).starts_with(&format!("{:.4}", bond_key)));
        let bond_txid = zcash_protocol::TxId::from_bytes(bytes);
        assert!(format!("{}", bond_txid).starts_with(&format!("{:.4}", bond_txid)));
    }

    /// Signatures print in stored order; signer keys in a fat pointer print as [PubKeyID] does.
    #[test]
    fn fat_pointer_display_shows_signer_keys_as_pub_key_id_and_signatures_in_stored_order() {
        let pointer = signed_fat_pointer(true);
        let shown = format!("{}", pointer);
        for s in &pointer.signatures {
            assert!(shown.contains(&format!("{{pk:{} sig:{}}}", s.pub_key, TMSig(s.vote_signature))));
        }
        assert_eq!(format!("{}", TMSig([0xab; 64])), "ab".repeat(64));
        let mut sig = [0u8; 64];
        sig[0] = 1;
        assert!(format!("{}", BondSignature(sig)).starts_with("0100"));
    }

    #[test]
    fn fat_pointer_try_from_bytes_roundtrips() {
        let template = signed_fat_pointer(true);
        for count in [0, 1, template.signatures.len(), FAT_POINTER_SIGNATURES_MAX] {
            let mut pointer = template.clone();
            pointer
                .signatures
                .resize(count, template.signatures[0].clone());
            let bytes = pointer.to_bytes();
            let mut canonical = Vec::new();
            pointer.zcash_serialize(&mut canonical).unwrap();
            assert_eq!(bytes, canonical);
            assert_eq!(FatPointerToBftBlock::try_from_bytes(&bytes), Some(pointer));
        }
        let null = FatPointerToBftBlock::null();
        assert_eq!(
            FatPointerToBftBlock::try_from_bytes(&null.to_bytes()),
            Some(null)
        );
    }

    #[test]
    fn fat_pointer_try_from_bytes_rejects_truncated_input() {
        let bytes = signed_fat_pointer(true).to_bytes();
        for end in 0..bytes.len() {
            assert_eq!(FatPointerToBftBlock::try_from_bytes(&bytes[..end]), None);
        }
    }

    #[test]
    fn fat_pointer_try_from_bytes_rejects_trailing_bytes() {
        let pointer = signed_fat_pointer(true);
        let signature_bytes = pointer.signatures[0].to_bytes();
        for tail_len in 1..=signature_bytes.len() {
            let mut bytes = pointer.to_bytes();
            bytes.extend_from_slice(&signature_bytes[..tail_len]);
            assert_eq!(FatPointerToBftBlock::try_from_bytes(&bytes), None);

            // Stream decoding remains compositional: only the byte-slice helper
            // requires the input to contain exactly one object.
            let mut remaining = bytes.as_slice();
            assert_eq!(
                FatPointerToBftBlock::zcash_deserialize(&mut remaining).unwrap(),
                pointer
            );
            assert_eq!(remaining, &signature_bytes[..tail_len]);
        }
    }

    #[test]
    fn fat_pointer_try_from_bytes_rejects_excess_signatures() {
        let mut pointer = signed_fat_pointer(true);
        pointer.signatures.resize(
            FAT_POINTER_SIGNATURES_MAX + 1,
            pointer.signatures[0].clone(),
        );
        // Supply the complete payload so rejection tests the count bound, not truncation.
        assert_eq!(
            FatPointerToBftBlock::try_from_bytes(&pointer.to_bytes()),
            None
        );
    }

    /// Each withdrawal finality rule's threshold for an unbonding at the start and at the end of
    /// a staking day. Only the selected rule runs end to end, so this keeps the others checked.
    #[test]
    fn withdrawal_finality_rules_name_their_thresholds() {
        use WithdrawalFinality::*;
        let s = PROTOTYPE_STAKING;
        let (first, last) = (2 * s.period, 2 * s.period + s.day_window - 1);
        let required = |rule, unbonded_at| s.withdrawal_required_finalized(rule, unbonded_at);

        assert_eq!(required(PastUnbonding, first), first + 1);
        assert_eq!(required(PastUnbonding, last), last + 1);
        assert_eq!(required(PeriodsPastUnbonding(1), first), first + s.period + 1);
        assert_eq!(required(PeriodsPastUnbonding(1), last), last + s.period + 1);
        // C with one period puts a late unbonding past the next staking day's window.
        assert!(required(PeriodsPastUnbonding(1), last) >= 3 * s.period + s.day_window);
        // D gives every unbonding in a staking day the first block of the next period.
        assert_eq!(required(NextStakingPeriod, first), 3 * s.period);
        assert_eq!(required(NextStakingPeriod, last), 3 * s.period);
    }

    // The Nightly network's live finalizers, from their `explicit_bft_key_seed` strings.
    #[test]
    fn finalizer_key_from_seed_keeps_live_identities() {
        for (seed, address) in [
            ("64.177.122.73:12301", "zfinv13U71PPf2nfFvxajjRIbWoq7Cdn5lqOopH_CbP-hJCZTVX5seDeXU-SroOi2arJQ3IMiGkFq00vg-_fw6C5DdMdsbbGD5yrP7o9Yz3RpJsc6uzh9DP1u1jY1Ro2nDFVwJ"),
            ("45.32.186.234:12301", "zfinv1XyBqy7TI36OmthAnK2sgFNjuSOEqTMkUziDbyY_p_-sONTrwkIetPKETwa3c8Xhkbg2ej_ToChbjEDl8cHuwX5mdQKCIdMCXx1bFhLWonMWyo12nOFxq3QYutz5M84UM"),
        ] {
            assert_eq!(FinalizerAddress::create(&finalizer_key_from_seed(seed.as_bytes()).0).encode(), address);
        }
    }

    // Holds only while the toolchain's std and rand 0.8 still compute what the copied steps
    // were taken from. If it fails while the pinned vectors above pass, std or rand changed.
    proptest::proptest! {
        #[test]
        fn finalizer_key_from_seed_matches_its_std_rand_origin(seed in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..80)) {
            use rand::SeedableRng;
            use std::hash::Hasher;
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            hasher.write(&seed);
            let original = SigningKey::new(rand::rngs::StdRng::seed_from_u64(hasher.finish()));
            proptest::prop_assert_eq!(finalizer_key_from_seed(&seed).0, original);
        }
    }

    #[test]
    fn finalizer_key_from_node_secret_is_personalized_blake2b() {
        assert_eq!(
            hex::encode(finalizer_key_from_node_secret(&[7; 32]).1 .0),
            "cd73fdc2dd5a7a359c663a999c66a977b4af46c3698e2522325933d6f692a954"
        );
    }

    fn signed_fat_pointer(typ: bool) -> FatPointerToBftBlock {
        let template = Vote {
            validator_address: PubKeyID([0; 32]),
            value: BftBlockHash([5; 32]),
            height: BftHeight64(7),
            typ,
            round: 2,
        };
        let signatures: Vec<FatPointerSignature> = (1..=3u8)
            .map(|i| {
                let key = SigningKey::from([i; 32]);
                let pub_key = PubKeyID(<[u8; 32]>::from(VerificationKeyBytes::from(&key)));
                let vote = Vote { validator_address: pub_key, ..template.clone() };
                FatPointerSignature { pub_key, vote_signature: key.sign(&vote.to_bytes()).to_bytes() }
            })
            .collect();
        let mut fat_pointer = FatPointerToBftBlock::from_parts(template.value, template.height, template.round as u32, &signatures);
        fat_pointer.vote_for_block_without_finalizer_public_key.copy_from_slice(&template.to_bytes()[32..]);
        fat_pointer
    }

    /// The height newtypes print and serialize as their bare number, and narrow only when the
    /// value fits.
    #[test]
    fn height_newtypes_print_as_numbers_and_narrow_checked() {
        assert_eq!(format!("{} {:?} {:>4}", BftHeight64(42), BftHeight64(42), BftHeight(7)), "42 42    7");
        assert_eq!(serde_json::to_string(&(BftHeight(1), BftHeight64(2), BlockHeight64(3))).unwrap(), "[1,2,3]");
        let max32 = BftHeight64(u64::from(u32::MAX));
        assert_eq!(BftHeight::try_from(max32).map(BftHeight64::from), Ok(max32));
        assert!(BftHeight::try_from(max32.next()).is_err());
        let block_max = BlockHeight64(u64::from(u32::MAX));
        assert_eq!(zcash_protocol::consensus::BlockHeight::try_from(block_max).map(BlockHeight64::from), Ok(block_max));
        assert!(zcash_protocol::consensus::BlockHeight::try_from(BlockHeight64(u64::from(u32::MAX) + 1)).is_err());
    }

    #[test]
    fn prevotes_do_not_certify_a_block() {
        let precommits = signed_fat_pointer(true);
        assert_eq!(precommits, FatPointerToBftBlock::from_parts(BftBlockHash([5; 32]), BftHeight64(7), 2, &precommits.signatures));
        assert!(precommits.validate_signatures(&VoteNamespace::NIL));

        let prevotes = signed_fat_pointer(false);
        assert_eq!(prevotes.inflate().len(), 3);
        assert!(!prevotes.validate_signatures(&VoteNamespace::NIL));
    }

    /// A BftBlockHash's JSON is hex now, and the byte array it was before still reads.
    #[test]
    fn blake3_hash_json_reads_hex_and_the_old_byte_array() {
        let hash = BftBlockHash(std::array::from_fn(|i| i as u8));
        let hex = serde_json::to_string(&hash).unwrap();
        assert_eq!(hex, r#""000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f""#);
        let array = serde_json::to_string(&hash.0).unwrap();
        assert_eq!(serde_json::from_str::<BftBlockHash>(&hex).unwrap(), hash);
        assert_eq!(serde_json::from_str::<BftBlockHash>(&array).unwrap(), hash);
        for bad in [r#""0001""#, "[0,1]", &format!("[{}]", ["7"; 33].join(",")), "[256]", "1"] {
            assert!(serde_json::from_str::<BftBlockHash>(bad).is_err(), "{bad} should not parse");
        }
    }
}

#[cfg(test)] #[path = "bft_kat_tests.rs"] mod kat_tests;
