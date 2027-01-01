//! Core Crosslink data structureserr//!
//! This crate deals only with in-memory state validation and excludes I/O, tokio, services, etc...
//!
//! This crate is named similarly to [zebra_chain] since it has a similar scope. In a mature crosslink-enabled Zebra these two crates may be merged.
// #![deny(unsafe_code, missing_docs)]

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use ed25519_zebra::{Signature, SigningKey, VerificationKeyBytes, VerificationKey};
use serde::{Deserialize, Serialize};
use zcash_protocol::TxId;
use std::fmt::Debug;
use std::boxed::Box;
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

/// A 0-based BFT height as a [TFC] and the decided-chain database hold it: u32, the width
/// `TFC`'s serialized height (u32 LE) and the database key (u32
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

/// A PoW (best-chain) block height carried as u64: in slashfork rules and [TFC]'s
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
/// which re-exports it) and by [`TFC`], which embeds an optional entry from
/// version 2 onward.
///
/// When carried in a [`TFC`] the byte layout produced by [`zcash_serialize`]
/// is consensus-critical: it is committed to by the block hash and therefore by
/// finalizer signatures (see [`TFC`] docs). Do not change the layout without
/// bumping the [`TFC`] version.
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
    /// Finalizers terminated by this slashfork, by identity; must list at least one. Config
    /// takes each as 64 hex characters, byte-reversed as every RPC prints an identity. The
    /// schedule sorts them into canonical order.
    #[serde(deserialize_with = "deserialize_unique_finalizers")]
    pub terminated_finalizers: Vec<PubKeyID>,
}

impl SlashForkConfig {
    /// A `bft_certificate_height` of `NEVER` indicates that this is a PoW-only slashfork. A BFT
    /// height of 2 ** 64 - 1 will never occur even if the TFC time is 1 second, since that is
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
        // An identity, not a finalizer address: an address names an identity only on a chain
        // (its stamp and the identity hash the chain id), which this config does not know.
        let finalizer = match entry.len() {
            64 => PubKeyID::deserialize(
                serde::de::value::StrDeserializer::<D::Error>::new(&entry),
            )?,
            len => return Err(serde::de::Error::invalid_length(
                len,
                &"a finalizer's identity as 64 hex characters",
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

/// A trailing finality certificate (TFC): the content Crosslink's BFT layer decides
///
/// # Constructing [TFC]s
///
/// A proposer builds one with [TFC::new] from exactly `bc_confirmation_depth_sigma` consecutive [BcBlockHeader] values in ascending height order, so that element zero is the deepest. The carried headers are the σ confirmations above the block being finalized (the `snapshot`): the snapshot is element zero's parent and is not carried, it is named by that parent hash. The specification requires these to be the tail of a bc-valid chain. The Zebra prototype does not always satisfy that: it clamps how far the snapshot may advance in a single step, and under that clamp it carries a mid-chain window instead of a tail.
///
/// A block from an unknown source comes from [TFC::zcash_deserialize], which checks only that it parses.
///
/// ## Validity
///
/// This type holds no validity invariant: its fields are public, and neither [TFC::new] nor deserialization checks the headers. Validity is decided by the node's BFT validation (`validate_with_hash` in `zebra-state`'s `new_network::bft`), which every proposal and decided block passes before it is voted on or committed.
///
/// ## Versioning
///
/// The bytes of [`TFC::zcash_serialize`] are consensus-critical (they are blake3-hashed, and
/// that hash is the value finalizers sign, see [TFCHash] and [Vote]), so a new field takes a
/// new [version].
///
/// [version]: TFC::version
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
pub struct TFC {
    /// The Version Number
    pub version: u32,
    /// The Height of this BFT Payload
    // @Zooko: possibly not unique, may be bug-prone, maybe remove...
    pub height: BftHeight,
    /// The certificate of the previous TFC. This TFC's bytes, and so its hash, have the signers and
    /// the digest of their signatures ([`Certificate::write_digest`]). The signatures are here only
    /// if whoever read the TFC had them: a proposal carries them after the TFC, and the database keeps
    /// every certificate's in one column.
    pub previous_block_fat_ptr: FatPointerToTFC,
    /// The root of the BFT certificate history through the predecessor's certificate: the empty
    /// tree's at genesis.
    pub fat_pointer_history_root: [u8; 32],
    /// The PoW Headers
    ///
    /// Exactly σ headers, deepest first: the confirmations built on top of the snapshot
    /// (see [snapshot_block_hash](TFC::snapshot_block_hash)). The snapshot is not among
    /// them; it is `headers[0]`'s parent, named by hash.
    ///
    /// Carried headers end at the Equihash solution, as on the PoW chain.
    // @Zooko: PoPoW?
    pub headers: Vec<BcBlockHeader>,
    /// The user-led slashfork rules activated by this block, in canonical schedule
    /// order (ascending `pow_activation_height`). Usually empty; multiple rules may
    /// share one BFT certificate height, so this is a list rather than an option.
    pub slashforks: Vec<SlashForkConfig>,
    /// BC height before which this TFC must not be included.
    pub do_not_include_until_bc_height: BlockHeight64,
}

/// The name [TFC] had before TFCs were named.
#[deprecated(note = "renamed to TFC")]
pub type BftBlock = TFC;

impl TFC {
// impl ZcashSerialize for TFC {
    /// The TFC's one encoding, which its hash is over, so what finalizers vote for.
    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_u32::<LittleEndian>(self.version)?;
        writer.write_u32::<LittleEndian>(self.height.0)?;
        writer.write_all(&self.previous_block_fat_ptr.vote_for_block_without_finalizer_public_key)?;
        self.previous_block_fat_ptr.certificate.write_digest(&mut writer)?;
        writer.write_all(&self.fat_pointer_history_root)?;
        writer.write_u32::<LittleEndian>(self.headers.len().try_into().unwrap())?;
        for header in &self.headers {
            BcBlockHeaderWrap::write_data(header, &mut writer)?;
        }
        writer.write_u8(u8::try_from(self.slashforks.len()).expect("at most 255 slashforks per TFC"))?;
        for slashfork in &self.slashforks {
            slashfork.zcash_serialize(&mut writer)?;
        }
        writer.write_u64::<LittleEndian>(self.do_not_include_until_bc_height.0)
    }

// }

// impl ZcashDeserialize for TFC {
    /// The parent's certificate comes out without its signatures.
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let version = reader.read_u32::<LittleEndian>()?;
        let height = BftHeight(reader.read_u32::<LittleEndian>()?);
        let mut parent = [0; BFT_INFO_SIZE];
        reader.read_exact(&mut parent)?;
        let previous_block_fat_ptr = BftInfo(parent).with_certificate(Certificate::read_digest(&mut reader)?);
        let mut fat_pointer_history_root = [0; 32];
        reader.read_exact(&mut fat_pointer_history_root)?;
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
            array.push(BcBlockHeaderWrap::read_data(&mut reader)?);
        }

        let slashfork_count = reader.read_u8()?;
        let mut slashforks = Vec::with_capacity(slashfork_count as usize);
        for _ in 0..slashfork_count {
            slashforks.push(SlashForkConfig::zcash_deserialize(&mut reader)?);
        }
        let do_not_include_until_bc_height = BlockHeight64(reader.read_u64::<LittleEndian>()?);

        Ok(TFC {
            version,
            height,
            previous_block_fat_ptr,
            fat_pointer_history_root,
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

    /// The TFC `bytes` are, if they are all of its encoding and nothing else.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Option<Self> {
        let block = Self::zcash_deserialize(bytes).ok()?;
        (block.zcash_serialize_to_vec().ok()? == bytes).then_some(block)
    }

    /// The body of a proposal: the TFC, then the parent's signatures, by which finalizers check the
    /// parent's certificate. An error if this TFC is without them.
    pub fn to_proposal_bytes(&self) -> Result<Vec<u8>, std::io::Error> {
        let mut bytes = self.zcash_serialize_to_vec()?;
        self.previous_block_fat_ptr.certificate.write_signatures(&mut bytes)?;
        Ok(bytes)
    }

    /// Reads what [`Self::to_proposal_bytes`] wrote. An error if the signatures are not the ones the
    /// TFC has the digest of.
    pub fn read_proposal<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> {
        let mut block = Self::zcash_deserialize(&mut reader)?;
        block.previous_block_fat_ptr.certificate = block.previous_block_fat_ptr.certificate.read_signatures(&mut reader)?;
        Ok(block)
    }

    /// The TFC whose proposal body `bytes` are, with the parent's signatures. Two different byte
    /// strings that pass here have different hashes: the hash covers the TFC's bytes, and those have
    /// the digest of the signatures.
    pub fn from_proposal_bytes(bytes: &[u8]) -> Option<Self> {
        let block = Self::read_proposal(bytes).ok()?;
        (block.to_proposal_bytes().ok()? == bytes).then_some(block)
    }

    /// Puts `parent` in the place of the parent's fat pointer if it has its signatures. False,
    /// changing nothing, if this TFC has another certificate for its parent.
    pub fn give_parent(&mut self, parent: &FatPointerToTFC) -> bool {
        let is_it = self.previous_block_fat_ptr.is_same(parent);
        if is_it && parent.certificate.holds_signatures() {
            self.previous_block_fat_ptr = parent.clone();
        }
        is_it
    }

    /// Commit to `history`: the BFT chain's certificates through the parent's.
    pub fn set_parent_history(&mut self, history: &History) {
        self.fat_pointer_history_root = history.root();
    }

    /// The `snapshot`: the PoW block this TFC finalizes.
    ///
    /// The carried headers are the σ confirmations built on top of the snapshot, deepest
    /// first, so the snapshot is `headers[0]`'s parent, as the specification defines it. Only
    /// the hash is carried: a consumer that needs the height asks the chain.
    ///
    /// This is the one place that derives the snapshot. Every reader (the BFT decision and
    /// validation paths, restore, the test driver and the visualizer) calls it, so a second
    /// derivation would make the node, the GUI and the tests disagree about which block is final.
    /// Changing the derivation is a network-wide consensus change, and a database written under
    /// the old one is deleted rather than migrated: restore recomputes the roster from each
    /// stored block's snapshot, and a roster that disagreed with the stored votes would re-index
    /// them through seats that never voted.
    ///
    /// Panics if the block carries no headers, which the placeholder entries used during
    /// out-of-order BFT ingest do.
    pub fn snapshot_block_hash(&self) -> crate::block::BlockHash {
        self.headers.first().expect("Vec should never be empty").prev_block
    }

    /// Builds a [TFC], checking only that it carries exactly
    /// [bc_confirmation_depth_sigma](ZcashCrosslinkParameters::bc_confirmation_depth_sigma) headers.
    ///
    /// The caller sets the history with [`Self::set_parent_history`]; until then the root is zero.
    ///
    /// The header order is not checked here, and deserialization checks nothing either: code that
    /// reads `headers[0]` as the deepest header is sound only for a block that the BFT validation
    /// path has passed.
    ///
    /// # Errors
    ///
    /// [InvalidTFC::IncorrectConfirmationDepth] if the header count is not σ.
    pub fn new(
        params: &ZcashCrosslinkParameters,
        version: u32,
        height: BftHeight,
        previous_block_fat_ptr: FatPointerToTFC,
        headers: Vec<BcBlockHeader>,
        slashforks: Vec<SlashForkConfig>,
        do_not_include_until_bc_height: BlockHeight64,
    ) -> Result<Self, InvalidTFC> {
        let expected = params.bc_confirmation_depth_sigma;
        let actual = headers.len() as u64;
        if actual != expected {
            return Err(InvalidTFC::IncorrectConfirmationDepth { expected, actual });
        }
        Ok(TFC {
            version,
            height,
            previous_block_fat_ptr,
            fat_pointer_history_root: [0; 32],
            headers,
            slashforks,
            do_not_include_until_bc_height,
        })
    }

    /// Hash for the block
    /// ([TFC::hash]).
    pub fn blake3_hash(&self) -> TFCHash {
        self.into()
    }

    /// Just the hash of the previous block, which identifies it but does not provide any
    /// guarantees. Consider using the [`previous_block_fat_ptr`] instead
    pub fn previous_block_hash(&self) -> TFCHash {
        self.previous_block_fat_ptr.points_at_block_hash()
    }
}

impl<'a> From<&'a TFC> for TFCHash {
    fn from(block: &'a TFC) -> Self {
        let mut hasher = HashKeys::default().value_id.hasher();
        block
            .zcash_serialize(&mut hasher)
            .expect("a BLAKE3 hasher accepts every write, so serializing into it cannot fail");
        Self(hasher.finalize().into())
    }
}

/// The value id Tenderlink gives a proposal body: the TFC's hash when the body is
/// [`TFC::from_proposal_bytes`]. Any other body gets an id no TFC has, since taking the hash of a
/// TFC that comes with the wrong signatures would let one bad body stand for the good one.
pub fn tfc_body_id(body: &[u8]) -> TFCHash {
    match TFC::from_proposal_bytes(body) {
        Some(block) => block.blake3_hash(),
        None => TFCHash(blake3::derive_key("Crosslink BFT malformed proposal body v1", body)),
    }
}

/// Validation error for [TFC]
#[derive(Debug)]
pub enum InvalidTFC {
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
impl std::fmt::Display for InvalidTFC {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InvalidTFC::IncorrectConfirmationDepth{ expected, actual } => {
                write!(f, "invalid confirmation depth: Crosslink requires {expected} while {actual} were present")
            }
        }
    }
}
impl std::error::Error for InvalidTFC {}

/// How BFT comes into existence on a network.
///
/// On a real network BFT does not run from genesis. The Crosslink network upgrade's activation
/// height and two offsets from it define how it comes up, so that no node needs an
/// operator-supplied starting roster:
///
/// - `h0`, the upgrade's activation height: the first block that may carry a staking action.
///   Below it the chain's rules are those of the upgrade before Crosslink.
/// - `h1`, the roster height, `h0 + roster_offset`: the block whose aggregated stakes become the
///   roster that votes on BFT height 0.
/// - `h2`, the finality height, `h0 + finality_offset`: when a node accepts any PoW block at this
///   height it walks back that chain to its `h1` ancestor, finalizes it, and starts BFT with
///   `h1`'s roster.
///
/// Every PoW block at or below `h2` must carry a nil fat pointer; only blocks above `h2` may point
/// at a TFC. `h2 - h1` must exceed the network's [`ZcashCrosslinkParameters::finality_wait`]. Where
/// that is the reorg limit, the `h1` ancestor is the same on every chain by the time any `h2` block
/// is accepted. [`ZcashCrosslinkParameters::bootstrap_is_valid`] checks this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BftBootstrap {
    /// BFT is created from the chain, as described above.
    FromChain {
        /// `h0`
        activation_height: u32,
        /// `h1 - h0`
        roster_offset: u32,
        /// `h2 - h0`
        finality_offset: u32,
    },
    /// TFCs are supplied from outside from genesis, so there is no bootstrap: staking
    /// actions and fat pointers are legal at any height. Only the test-format harness does this.
    Supplied,
}

impl BftBootstrap {
    /// `h0`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn activation_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { activation_height, .. } => Some(activation_height),
            BftBootstrap::Supplied => None,
        }
    }

    /// `h1`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn roster_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { activation_height, roster_offset, .. } => Some(activation_height + roster_offset),
            BftBootstrap::Supplied => None,
        }
    }

    /// `h2`, or `None` when BFT is supplied rather than bootstrapped.
    pub const fn finality_height(&self) -> Option<u32> {
        match *self {
            BftBootstrap::FromChain { activation_height, finality_offset, .. } => Some(activation_height + finality_offset),
            BftBootstrap::Supplied => None,
        }
    }

    /// The [`ZcashCrosslinkParameters::finality_wait`] of a network described by its heights alone,
    /// as in a config file: the prototype's on the prototype's heights, the reorg limit on any others.
    pub fn finality_wait(&self) -> u32 {
        if *self == PROTOTYPE_PARAMETERS.bootstrap {
            PROTOTYPE_PARAMETERS.finality_wait
        } else {
            zcash_protocol::consensus::MAX_BLOCK_REORG_HEIGHT
        }
    }
}

/// Crosslink protocol parameters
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

    /// The number of blocks that `h2 - h1` must exceed (see [`BftBootstrap`]). The design's value is
    /// the reorg limit, `MAX_BLOCK_REORG_HEIGHT`.
    pub finality_wait: u32,

    /// When staking actions may land, and how far apart.
    pub staking: StakingParameters,

    /// The active BFT roster is the top this-many finalizers by stake (ties broken by public
    /// key, larger first). Tenderlink votes with exactly this set, and PoS issuance credits
    /// commission only to finalizers inside it, so a bond pointed at a key outside the roster
    /// never opens a reward bank. At most [`CERTIFICATE_SEATS`], the seats a certificate's
    /// signer bitmap has.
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

    /// Staking actions other than Redelegate and ConvertFinalizerReward are valid only when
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
    /// `burn_bonds` treats as a broken invariant.
    pub const fn is_valid(&self) -> bool {
        self.day_window > 0 && self.day_window <= self.period && self.action_delay > self.day_window
    }
}

/// What the chain a withdrawal extends must have finalized before an unbonded bond can be
/// withdrawn (#287). Each asks that some block after the unbonding is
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

/// The withdrawal finality rule: keep exactly one of these lines. `None` leaves it off, so a
/// withdrawal waits only for the staking calendar.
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
    /// Whether a chain-built bootstrap is consistent: Crosslink activates at the start of a staking
    /// day on this network's calendar, `h2` is more than `finality_wait` blocks above `h1`, and `h2`
    /// is a height. Always true for [`BftBootstrap::Supplied`].
    ///
    /// A `const` assertion on `PROTOTYPE_PARAMETERS` checks this while compiling, so raising its
    /// `finality_wait` past the difference of the offsets stops the workspace building until the
    /// offsets move with it.
    pub const fn bootstrap_is_valid(&self) -> bool {
        match self.bootstrap {
            BftBootstrap::FromChain { activation_height, roster_offset, finality_offset } => {
                activation_height % self.staking.period == 0
                    && finality_offset > roster_offset
                    && finality_offset - roster_offset > self.finality_wait
                    && activation_height.checked_add(finality_offset).is_some()
            }
            BftBootstrap::Supplied => true,
        }
    }

    /// Whether the active roster cap is one a certificate can carry: at least one seat, and no
    /// more than its signer bitmap has ([`CERTIFICATE_SEATS`]).
    pub const fn active_roster_is_valid(&self) -> bool {
        self.active_roster_max_n > 0 && self.active_roster_max_n <= CERTIFICATE_SEATS
    }
}

/// Crosslink parameters chosed for prototyping / testing
///
/// Staking opens at the Crosslink upgrade's activation height, the stake at the roster height picks
/// the first voting roster, and BFT starts at the finality height, as [`BftBootstrap`] describes.
///
/// <div class="warning">No verification has been done on the security or performance of these parameters.</div>
pub const PROTOTYPE_PARAMETERS: ZcashCrosslinkParameters = ZcashCrosslinkParameters {
    bc_confirmation_depth_sigma: 30,
    bootstrap: BftBootstrap::FromChain {
        activation_height: zcash_protocol::consensus::CROSSLINK_ACTIVATION_HEIGHT,
        // The nightly calendar is too short for offsets derived from it, which fall within
        // `finality_wait` of each other. The @Nightly heights are the shortest that leave one staking
        // period to mine and shield the coinbase that funds the first bonds, one more, with its
        // staking day at its start, to bond and publish hot keys, and then the first gap wider
        // than `finality_wait`. A build uses either every @Nightly line or every @Featurenet line.
        roster_offset: 150, // @Nightly
        finality_offset: 251, // @Nightly
        // roster_offset: crate::transaction::STAKING_PERIOD + crate::transaction::STAKING_DAY_WINDOW, // @Featurenet
        // finality_offset: 3 * crate::transaction::STAKING_PERIOD / 2, // @Featurenet
    },
    // The @Nightly wait is a test value shorter than the reorg limit: under it, a reorganization
    // deeper than 100 blocks could change the first roster after finality has begun.
    finality_wait: 100, // @Nightly
    // finality_wait: zcash_protocol::consensus::MAX_BLOCK_REORG_HEIGHT, // @Featurenet
    staking: PROTOTYPE_STAKING,
    active_roster_max_n: 100,
};
const _: () = assert!(PROTOTYPE_PARAMETERS.active_roster_is_valid(), "the prototype roster cap must fit a fat pointer");
const _: () = assert!(
    PROTOTYPE_PARAMETERS.bootstrap_is_valid(),
    "the activation height must start a staking day, and the finality offset must exceed the roster offset by more than the finality wait"
);

/// How far finality may lag behind the chain and still earn PoS issuance, measured in PoW
/// blocks beyond the tightest possible gap.
///
/// PoS issuance is not paid per block. It is paid by a PoW block `P` that both *advances* the
/// certificate (its `context_bft` names a different TFC than its parent's does) and does
/// so *promptly*: with `F` the height of the PoW block that certificate finalizes,
///
/// ```text
/// payout(P)  iff  cert(P) != cert(parent(P))  and  height(P) - F <= σ + FINALITY_LIVENESS_ALLOWANCE
/// ```
///
/// This allowance is the slack above the σ carried headers: at `3`, a certificate carried more
/// than `σ + 3` blocks above the block it finalizes does not pay.
///
/// So issuance tracks finality liveness: a stalled or lagging BFT layer mints nothing, and
/// minting resumes only once certificates are both fresh and arriving.
pub const FINALITY_LIVENESS_ALLOWANCE: u64 = 3;

/// A TFC's hash: keyed BLAKE3 under [HashKeys]' `value_id` key over
/// [`TFC::zcash_serialize`], the value finalizers vote for. Tenderlink calls the same bytes a `ValueId`, and
/// converts with `From` both ways. Its JSON is the hex string its Display prints, in stored order;
/// the 32-number array it was serialized as before still parses.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Copy, Hash)]
pub struct TFCHash(pub [u8; 32]);

/// The domain separator a BFT height's votes and proposal chunks are signed under: a cumulative
/// BLAKE3 hash of the slashforks in effect at that height, and of the strict-quorum rule where it
/// applies. Its 32 bytes are appended to what is signed; a height with neither appends
/// [VoteNamespace::NIL], 32 zero bytes. It is computed for each height and never stored or sent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VoteNamespace(pub [u8; 32]);

impl VoteNamespace {
    /// No slashfork and no strict quorum.
    pub const NIL: Self = Self([0; 32]);

    /// What a prevote or precommit signature covers, under [`VOTE_SIGNATURE_CONTEXT`] through
    /// [`scheme`]: the vote's bytes, then this namespace, nil or not.
    pub fn signed_vote_bytes(&self, vote: &[u8; 76]) -> [u8; 108] {
        let mut bytes = [0; 108];
        bytes[..76].copy_from_slice(vote);
        bytes[76..].copy_from_slice(&self.0);
        bytes
    }
}

/// The context a finalizer's prevote and precommit signatures bind.
pub const VOTE_SIGNATURE_CONTEXT: &[u8] = b"Crosslink/BFT/vote/v1";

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

/// The name [TFCHash] had before it said what the hash is of.
#[deprecated(note = "renamed to TFCHash")]
pub type Blake3Hash = TFCHash;

/// The name [TFCHash] had before TFCs were named.
#[deprecated(note = "renamed to TFCHash")]
pub type BftBlockHash = TFCHash;

impl serde::Serialize for TFCHash {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_hex32(&self.0, false, serializer)
    }
}
impl<'de> serde::Deserialize<'de> for TFCHash {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_hex32_or_array(deserializer, false).map(Self)
    }
}

impl std::fmt::Display for TFCHash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for &b in self.0.iter() {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for TFCHash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for &b in self.0.iter() {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl TFCHash {
// impl ZcashSerialize for TFCHash {
    #[allow(clippy::unwrap_in_result)]
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_all(&self.0)?;
        Ok(())
    }
// }

// impl ZcashDeserialize for TFCHash {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let mut hash = TFCHash([0;32]);
        reader.read_exact(&mut hash.0)?;
        Ok(hash)
    }
// }
}

/// A TFC and the fat pointer that shows it has been signed
#[derive(Clone, Debug)]
pub struct TFCAndFatPointerToIt {
    /// A TFC
    pub block: TFC,
    /// The fat pointer to block, showing it has been signed
    pub fat_ptr: FatPointerToTFC,
}

/// The name [TFCAndFatPointerToIt] had before TFCs were named.
#[deprecated(note = "renamed to TFCAndFatPointerToIt")]
pub type BftBlockAndFatPointerToIt = TFCAndFatPointerToIt;

impl TFCAndFatPointerToIt {
// impl ZcashDeserialize for TFCAndFatPointerToIt {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        Ok(TFCAndFatPointerToIt {
            block: TFC::read_proposal(&mut reader)?,
            fat_ptr: FatPointerToTFC::zcash_deserialize(&mut reader)?,
        })
    }
// }

// impl ZcashSerialize for TFCAndFatPointerToIt {
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_all(&self.block.to_proposal_bytes()?)?;
        self.fat_ptr.zcash_serialize(&mut writer)?;
        Ok(())
    }
// }


    /// Generate a bundle of the block hash and signatures affirming its validity
    pub fn from_parts(block: TFC, height: BftHeight64, round: u32, certificate: Certificate) -> Self {
        let hash = block.blake3_hash();
        Self {
            block,
            fat_ptr: FatPointerToTFC::from_parts(hash, height, round, certificate),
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

pub use zcash_protocol::bft::{
    fmt_byte_str, fmt_byte_str_rev, fmt_prefixed_byte_str, fmt_prefixed_byte_str_rev, BondKey, BondKeyParseError, BondSalt, BondTag, PubKeyID,
};
use zcash_protocol::bft::{deserialize_hex32, deserialize_hex32_or_array, serialize_hex32};

/// What needs ed25519 to say about a [PubKeyID], which `zcash_protocol` defines without it.
pub trait PubKeyIDExt {
    /// Whether anyone can sign for this key. ed25519-zebra verifies as ZIP 215 does, which
    /// accepts small-order keys, and under such a key the all-zero signature verifies over every
    /// message. That property is the test. A key that does not decode is not one: nothing
    /// verifies under it.
    fn is_small_order(&self) -> bool;
}

impl PubKeyIDExt for PubKeyID {
    fn is_small_order(&self) -> bool {
        // Any message serves: under a small-order key the all-zero signature verifies over all.
        TMSig::NIL.verify(*self, b"small order").is_ok()
    }
}

pub mod scheme;
pub mod identity;
pub mod address;
pub mod hot_key;
pub mod cold_sign;
pub mod fat_pointer_history;
pub mod proof_input;

pub use address::{AddressError, FinalizerAddress};
use fat_pointer_history::History;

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
}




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

/// A staking action's bond signature: the [BondKey]'s tagged BLINCS signature over the
/// transaction's staking signature hash, in the context [BOND_SIGNATURE_CONTEXT]. Its bytes are
/// the tag [BondKey::BLINCS_TAG], then the 4,852-byte BLINCS signature of the bonds' shape
/// ([scheme::BLINCS_BOND_SHAPE]); no other tag makes one. An
/// action no bond key has signed yet holds none ([crate::transaction::StakingAction::unsigned]).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BondSignature(Box<[u8; BOND_SIGNATURE_BYTES]>);

/// A tagged bond signature's length: 4,853 bytes.
pub const BOND_SIGNATURE_BYTES: usize = 1 + scheme::BLINCS_BOND_SIGNATURE_BYTES;
const _: () = assert!(BondKey::BLINCS_TAG == scheme::BLINCS_BOND_TAG);
const _: () = assert!(BondKey::BLINCS_KEY_BYTES == scheme::BLINCS_PUBLIC_KEY_BYTES);

/// The context a bond key signs a staking action's signature hash in.
pub const BOND_SIGNATURE_CONTEXT: &[u8] = b"Crosslink bond v1";

impl BondSignature {
    /// The bond signature these tagged bytes are: `None` unless they are [BOND_SIGNATURE_BYTES]
    /// long and tagged [BondKey::BLINCS_TAG].
    pub fn from_bytes(bytes: &[u8]) -> Option<BondSignature> {
        let bytes: [u8; BOND_SIGNATURE_BYTES] = bytes.try_into().ok()?;
        (bytes[0] == BondKey::BLINCS_TAG).then(|| BondSignature(Box::new(bytes)))
    }

    /// The bond signature whose untagged BLINCS signature is `body`.
    pub fn from_blincs(body: &[u8; scheme::BLINCS_BOND_SIGNATURE_BYTES]) -> BondSignature {
        let mut bytes = Box::new([0u8; BOND_SIGNATURE_BYTES]);
        bytes[0] = BondKey::BLINCS_TAG;
        bytes[1..].copy_from_slice(body);
        BondSignature(bytes)
    }

    /// The tag, then the signature.
    pub fn as_bytes(&self) -> &[u8; BOND_SIGNATURE_BYTES] {
        &self.0
    }

    /// The signature's bytes after its tag: a change to them leaves a bond signature, which no
    /// longer verifies.
    pub fn body_mut(&mut self) -> &mut [u8] {
        &mut self.0[1..]
    }
}
impl std::fmt::Debug for BondSignature { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "BondSignature(")?; fmt_byte_str(f, &self.0[..9])?; write!(f, "..)") } }
/// Hex in stored order: a signature is never shown byte-reversed.
impl std::fmt::Display for BondSignature { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_byte_str(f, &self.0[..]) } }
/// A byte array, as every signature in a staking action's JSON is.
impl serde::Serialize for BondSignature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0[..].serialize(serializer)
    }
}
impl<'de> serde::Deserialize<'de> for BondSignature {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<BondSignature, D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        BondSignature::from_bytes(&bytes).ok_or_else(|| serde::de::Error::custom("not a tagged BLINCS bond signature"))
    }
}

/// Whether `signature` is `bond_key`'s over the staking signature hash `sighash`.
pub fn verify_bond_signature(bond_key: &BondKey, sighash: &[u8; 32], signature: &BondSignature) -> bool {
    // Both tags are BondKey::BLINCS_TAG by construction; the body is checked for the bonds' shape.
    scheme::blincs_bond_verifies(&bond_key.blincs_key(), BOND_SIGNATURE_CONTEXT, sighash, &signature.as_bytes()[1..])
}

/// What signs staking actions for one bond: a [BondSigningKey], or a signer that keeps that key
/// elsewhere. The transaction builder asks it for the bond signature once it knows the sighash.
pub trait BondSigner: Send + Sync {
    /// The bond key whose signatures this gives.
    fn bond_key(&self) -> BondKey;
    /// The bond signature over the staking signature hash `sighash`.
    fn sign_bond(&self, sighash: &[u8; 32]) -> Result<BondSignature, scheme::Error>;
}

/// The BLAKE3 key-derivation context of a bond key's per-signature randomness.
pub const BOND_RANDOMNESS_CONTEXT: &str = "Crosslink bond key v2 BLINCS randomness";

/// A bond's BLINCS signing key, from the 32-byte BLINCS seed its owner derives
/// (`zcash_keys::keys::BondSpendingKey::derive_signing_key`). Making one takes tens of
/// milliseconds, and so does signing. Cheap to clone: clones share the key.
#[cfg(any(test, feature = "blincs-signing"))]
#[derive(Clone)]
pub struct BondSigningKey(std::sync::Arc<scheme::BlincsBondKey>);

#[cfg(any(test, feature = "blincs-signing"))]
impl BondSigningKey {
    /// The key whose BLINCS seed is `seed`, signing with randomness under
    /// [BOND_RANDOMNESS_CONTEXT].
    pub fn from_seed(seed: [u8; 32]) -> BondSigningKey {
        BondSigningKey(std::sync::Arc::new(scheme::BlincsBondKey::from_seed(seed, BOND_RANDOMNESS_CONTEXT)))
    }

    /// The key of [BondSigningKey::from_seed], at once from the tree it gave
    /// ([BondSigningKey::tree]); `None` if `tree` is plainly another key's.
    pub fn from_seed_and_tree(seed: [u8; 32], tree: &[u8]) -> Option<BondSigningKey> {
        scheme::BlincsBondKey::from_seed_and_tree(seed, tree, BOND_RANDOMNESS_CONTEXT).map(|key| BondSigningKey(std::sync::Arc::new(key)))
    }

    pub fn public_key(&self) -> BondKey {
        BondKey::from_blincs(self.0.public_key())
    }

    /// The nodes of the key's top tree, which are not secret.
    pub fn tree(&self) -> &[u8] {
        self.0.tree()
    }

    /// Signs the staking signature hash `sighash` in [BOND_SIGNATURE_CONTEXT].
    pub fn sign(&self, sighash: &[u8; 32]) -> Result<BondSignature, scheme::Error> {
        self.0.sign(BOND_SIGNATURE_CONTEXT, sighash).map(|body| BondSignature::from_blincs(&body))
    }
}

#[cfg(any(test, feature = "blincs-signing"))]
impl BondSigner for BondSigningKey {
    fn bond_key(&self) -> BondKey {
        self.public_key()
    }

    fn sign_bond(&self, sighash: &[u8; 32]) -> Result<BondSignature, scheme::Error> {
        self.sign(sighash)
    }
}

#[cfg(any(test, feature = "blincs-signing"))]
impl std::fmt::Debug for BondSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BondSigningKey({})", self.public_key())
    }
}

/// The seats a certificate's signer bitmap has under certificate format version 1, the only
/// version: so the most signatures a certificate holds, and the largest active roster a network
/// may have ([`ZcashCrosslinkParameters::active_roster_is_valid`]). The version is not on the
/// wire; the chain fixes it, and a larger roster needs a new version with a longer bitmap.
pub const CERTIFICATE_SEATS: usize = 128;

/// The context a finalizer's hot key signs a reward conversion under
/// (`StakingAction::ConvertFinalizerReward`).
pub const FINALIZER_REWARD_CONVERSION_CONTEXT: &[u8] = b"Crosslink/reward-conversion/v1";

/// The bytes a finalizer's hot key signs, under [`FINALIZER_REWARD_CONVERSION_CONTEXT`], to
/// release `amount_zats` of its reward bank into the bond `bond_key`: the chain's genesis block
/// hash, the finalizer's identity, the tagged bond key, the amount (u64 LE) and the txid of the
/// finalizer's last conversion ([`TxId::NULL`] for its first). Standalone on purpose (no sighash),
/// so the finalizer's node can authorize a conversion without seeing the transaction. Single-use
/// follows from `last_conversion`: consensus requires the finalizer's last conversion there, and
/// mining a conversion replaces it, so one authorization cannot fund two bonds.
pub fn finalizer_reward_conversion_msg(chain_id: &[u8; 32], finalizer: PubKeyID, bond_key: &BondKey, amount_zats: u64, last_conversion: TxId) -> [u8; FINALIZER_REWARD_CONVERSION_MSG_LEN] {
    let mut msg = [0u8; FINALIZER_REWARD_CONVERSION_MSG_LEN];
    msg[..32].copy_from_slice(chain_id);
    msg[32..64].copy_from_slice(&finalizer.0);
    msg[64..64 + BondKey::BYTES].copy_from_slice(bond_key.as_bytes());
    msg[64 + BondKey::BYTES..72 + BondKey::BYTES].copy_from_slice(&amount_zats.to_le_bytes());
    msg[72 + BondKey::BYTES..].copy_from_slice(last_conversion.as_ref());
    msg
}
pub const FINALIZER_REWARD_CONVERSION_MSG_LEN: usize = 32 + 32 + BondKey::BYTES + 8 + 32;
const _: () = assert!(FINALIZER_REWARD_CONVERSION_MSG_LEN == 129);

/// `finalizer`'s authorization, by its hot key `hot_key`, to convert `amount_zats` of its reward
/// bank into the bond `bond_key` on the chain whose genesis block hash is `chain_id`, as the
/// conversion after `last_conversion`.
pub fn sign_finalizer_reward_conversion(hot_key: &scheme::SecretKey, chain_id: &[u8; 32], finalizer: PubKeyID, bond_key: &BondKey, amount_zats: u64, last_conversion: TxId) -> Result<scheme::TaggedSignature, scheme::Error> {
    let msg = finalizer_reward_conversion_msg(chain_id, finalizer, bond_key, amount_zats, last_conversion);
    hot_key.sign(FINALIZER_REWARD_CONVERSION_CONTEXT, &msg).map(|signature| scheme::TaggedSignature::from(&signature))
}

/// Whether `signature` is `hot_key`'s authorization of the conversion
/// [`sign_finalizer_reward_conversion`] makes. Consensus passes the hot key `finalizer` last
/// published, as the chain the conversion's block extends holds it: a key it replaced authorizes
/// nothing.
pub fn verify_finalizer_reward_conversion(hot_key: &scheme::PublicKey, chain_id: &[u8; 32], finalizer: PubKeyID, bond_key: &BondKey, amount_zats: u64, last_conversion: TxId, signature: &scheme::TaggedSignature) -> bool {
    let msg = finalizer_reward_conversion_msg(chain_id, finalizer, bond_key, amount_zats, last_conversion);
    hot_key.verify_tagged(FINALIZER_REWARD_CONVERSION_CONTEXT, &msg, signature.as_bytes())
}

/// Generates a finalizer key from 8 x 32 = 256 bits of entropy.
pub fn finalizer_key_from_node_secret(secret: &[u8; 32]) -> (SigningKey, PubKeyID) {
    let hash = blake2b_simd::Params::new().hash_length(32).personal(b"Crosslink_FinKey").hash(secret);
    finalizer_key_from_bytes(hash.as_bytes().try_into().expect("hash_length is 32"))
}

fn finalizer_key_from_bytes(secret: [u8; 32]) -> (SigningKey, PubKeyID) {
    let private_key = SigningKey::from(secret);
    let pub_key = PubKeyID(<[u8; 32]>::from(VerificationKeyBytes::from(&private_key)));
    (private_key, pub_key)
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

/// The size of a fat pointer's `bft_info`: the 76-byte vote it certifies without the signer's
/// 32-byte identity, so the TFC hash (32), height (8) and round (4).
pub const BFT_INFO_SIZE: usize = 76 - 32;

/// A fat pointer's `bft_info`: the vote it certifies without the signer's identity, so the TFC
/// hash (32 bytes), height (u64 LE) and round with the precommit bit as its top bit (u32 LE). A
/// fat pointer is this, followed by its certificate.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BftInfo(pub [u8; BFT_INFO_SIZE]);

impl BftInfo {
    /// The `bft_info` of a pointer to no TFC: all zeroes.
    pub const NULL: Self = Self([0; BFT_INFO_SIZE]);

    /// The `bft_info` of a precommit for `tfc_hash` at `height` in `round`.
    pub fn from_parts(tfc_hash: TFCHash, height: BftHeight64, round: u32) -> Self {
        let mut bytes = [0_u8; BFT_INFO_SIZE];
        bytes[..32].copy_from_slice(&tfc_hash.0);
        bytes[32..40].copy_from_slice(&height.0.to_le_bytes());
        bytes[40..44].copy_from_slice(&(round | 0x80000000).to_le_bytes());
        Self(bytes)
    }

    pub fn is_null(&self) -> bool {
        *self == Self::NULL
    }

    pub fn points_at_block_hash(&self) -> TFCHash {
        TFCHash(self.0[0..32].try_into().unwrap())
    }

    /// The vote this names, with a zero signer identity.
    pub fn get_vote_template(&self) -> Vote {
        let mut vote_bytes = [0_u8; 76];
        vote_bytes[32..76].copy_from_slice(&self.0);
        Vote::from_bytes(&vote_bytes)
    }

    /// The fat pointer this names, certified by `certificate`.
    pub fn with_certificate(self, certificate: Certificate) -> FatPointerToTFC {
        FatPointerToTFC {
            vote_for_block_without_finalizer_public_key: self.0,
            certificate,
        }
    }

    fn fmt_fields(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "hash:")?;
        for b in &self.0[0..32] {
            write!(f, "{:02x}", b)?;
        }
        write!(f, " ovd:")?;
        for b in &self.0[32..] {
            write!(f, "{:02x}", b)?;
        }
        Ok(())
    }
}

impl std::fmt::Display for BftInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{{")?;
        self.fmt_fields(f)?;
        write!(f, "}}")
    }
}

impl std::fmt::Debug for BftInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "BftInfo")?;
        std::fmt::Display::fmt(self, f)
    }
}

/// Its JSON is the 88-char hex string of its bytes.
impl serde::Serialize for BftInfo {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(self.0))
    }
}
impl<'de> serde::Deserialize<'de> for BftInfo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex_str = <std::string::String as serde::Deserialize>::deserialize(deserializer)?;
        let mut bytes = [0_u8; BFT_INFO_SIZE];
        hex::decode_to_slice(hex_str, &mut bytes).map_err(serde::de::Error::custom)?;
        Ok(Self(bytes))
    }
}

/// The length in bytes of a certificate's signer bitmap: one bit per seat of
/// [`CERTIFICATE_SEATS`]. Fixed by the certificate format's version, so it has no length prefix.
pub const SIGNER_BITMAP_LEN: usize = CERTIFICATE_SEATS / 8;
const _: () = assert!(CERTIFICATE_SEATS % 8 == 0, "the bitmap has no spare bits past the last seat");

/// The signatures that certify a fat pointer's vote: which positions of the height's roster
/// signed, as a bitmap, and each signer's tagged signature, in roster order.
///
/// Encoded (certificate format version 1) as the [`SIGNER_BITMAP_LEN`]-byte bitmap, then one
/// tagged signature for each set bit, lowest position first. Position `i` is bit `i % 8` of byte
/// `i / 8`, counting bits from the least significant. The roster is sorted by (stake, identity)
/// descending, so the lowest positions hold the largest stakes. Nobody signed is the all-zero
/// bitmap with no signatures.
///
/// A position means nothing without its height's roster, which a verifier needs anyway for the
/// hot keys: [`FatPointerToTFC::validate_signatures_with`] maps each position to its member's
/// identity (which the signed vote names) and hot key. A node with the wrong roster fails closed,
/// since the signatures do not verify; it cannot misattribute one.
///
/// Every value has one encoding, and the fields are private to keep it so: one signature per set
/// bit. That the bitmap names only seats the network has is checked where the network is known
/// ([`Certificate::fits_active_roster`]), and only positions the height's roster has where the
/// roster is known.
///
/// A certificate can also be without its signatures: it then has the bitmap, and the signatures'
/// digest where it came with one, as a TFC's parent does. It is never valid by signatures.
/// [`Self::write`] refuses it. `==` tells the forms of one certificate apart; [`Self::is_same`] does
/// not.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CertificateFields", into = "CertificateFields")]
pub struct Certificate {
    signers: [u8; SIGNER_BITMAP_LEN],
    signatures: Vec<scheme::TaggedSignature>,
    /// The digest of the signatures, of a certificate without them, if it is known. Then somebody
    /// signed, and `signatures` is empty.
    digest: Option<[u8; 32]>,
}

/// [`Certificate`]'s JSON: the bitmap as hex, and the signatures. One without its signatures has
/// their digest as hex too if it is known. It does not read back.
#[derive(serde::Serialize, serde::Deserialize)]
struct CertificateFields {
    signers: std::string::String,
    signatures: Vec<scheme::TaggedSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signatures_digest: Option<std::string::String>,
}

impl From<Certificate> for CertificateFields {
    fn from(certificate: Certificate) -> Self {
        Self {
            signers: hex::encode(certificate.signers),
            signatures: certificate.signatures,
            signatures_digest: certificate.digest.map(hex::encode),
        }
    }
}

impl TryFrom<CertificateFields> for Certificate {
    type Error = &'static str;
    fn try_from(fields: CertificateFields) -> Result<Self, Self::Error> {
        let mut signers = [0u8; SIGNER_BITMAP_LEN];
        hex::decode_to_slice(fields.signers, &mut signers).map_err(|_| "the signer bitmap is not 16 bytes of hex")?;
        if fields.signatures_digest.is_some() {
            return Err("a certificate without its signatures");
        }
        Certificate::from_parts(signers, fields.signatures).ok_or("one signature per signer")
    }
}

impl Certificate {
    /// Nobody signed: the certificate of the null pointer and of the genesis TFC.
    pub const EMPTY: Self = Self { signers: [0; SIGNER_BITMAP_LEN], signatures: Vec::new(), digest: None };

    /// The certificate in which the roster positions of `signed` signed, each with its signature;
    /// [`Self::EMPTY`] when `signed` is. `None` unless the positions strictly increase and are
    /// below [`CERTIFICATE_SEATS`].
    pub fn from_signers(signed: impl IntoIterator<Item = (usize, scheme::TaggedSignature)>) -> Option<Self> {
        let mut signers = [0u8; SIGNER_BITMAP_LEN];
        let mut signatures = Vec::new();
        let mut next = 0;
        for (position, signature) in signed {
            if position < next || position >= CERTIFICATE_SEATS {
                return None;
            }
            signers[position / 8] |= 1 << (position % 8);
            signatures.push(signature);
            next = position + 1;
        }
        Some(Self { signers, signatures, digest: None })
    }

    /// The certificate with this bitmap and these signatures, as they are encoded. `None` unless
    /// there is one signature per set bit.
    pub fn from_parts(signers: [u8; SIGNER_BITMAP_LEN], signatures: Vec<scheme::TaggedSignature>) -> Option<Self> {
        let set_bits: usize = signers.iter().map(|byte| byte.count_ones() as usize).sum();
        if set_bits != signatures.len() {
            return None;
        }
        Some(Self { signers, signatures, digest: None })
    }

    /// The signer bitmap: bit `i % 8` of byte `i / 8` is set when roster position `i` signed.
    pub fn signer_bitmap(&self) -> &[u8; SIGNER_BITMAP_LEN] {
        &self.signers
    }

    /// The certificate of these signers without their signatures, whose digest is not known.
    pub fn from_signer_bitmap(signers: [u8; SIGNER_BITMAP_LEN]) -> Self {
        Self { signers, signatures: Vec::new(), digest: None }
    }

    /// The signatures, in roster order; none if the certificate is without them.
    pub fn signatures(&self) -> &[scheme::TaggedSignature] {
        &self.signatures
    }

    /// How many signed.
    pub fn len(&self) -> usize {
        self.signers.iter().map(|byte| byte.count_ones() as usize).sum()
    }

    /// Whether nobody signed.
    pub fn is_empty(&self) -> bool {
        self.signers == [0; SIGNER_BITMAP_LEN]
    }

    /// BLAKE2b-256 of the tagged signatures alone, in roster order. The bitmap fixes their count,
    /// and each signature's tag fixes its length. `None` if the certificate is without them and came
    /// without their digest.
    pub fn signatures_digest(&self) -> Option<[u8; 32]> {
        if !self.holds_signatures() {
            return self.digest;
        }
        let mut state = blake2b_simd::Params::new().hash_length(32).personal(b"ZcashCLFatPtrSig").to_state();
        for signature in &self.signatures {
            state.update(signature.as_bytes());
        }
        Some(state.finalize().as_bytes().try_into().expect("hash_length is 32"))
    }

    /// The roster positions that signed, lowest first.
    pub fn positions(&self) -> impl Iterator<Item = usize> + '_ {
        self.signers
            .iter()
            .enumerate()
            .flat_map(|(i, byte)| (0..8).filter(move |bit| byte & (1 << bit) != 0).map(move |bit| 8 * i + bit))
    }

    /// Each signer's roster position with its signature, lowest position first. Nothing if the
    /// certificate is without its signatures.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &scheme::TaggedSignature)> + '_ {
        self.positions().zip(&self.signatures)
    }

    /// The identities of the signers, taking position `i` to `identity_at(i)`; `None` if a
    /// position has none.
    pub fn signer_identities(&self, identity_at: impl Fn(usize) -> Option<PubKeyID>) -> Option<Vec<PubKeyID>> {
        self.positions().map(identity_at).collect()
    }

    /// Whether this certificate is one `params`' network can carry: no bit set at or past its
    /// active roster's last seat. So no certificate has more signatures than the roster has
    /// seats.
    pub fn fits_active_roster(&self, params: &ZcashCrosslinkParameters) -> bool {
        self.positions().all(|position| position < params.active_roster_max_n)
    }

    /// The size of what [`Self::write`] writes: the bitmap, then the signatures. A certificate
    /// without its signatures counts them as BLINCS signatures, the only ones a proof covers.
    pub fn serialized_size(&self) -> usize {
        if !self.holds_signatures() {
            return SIGNER_BITMAP_LEN + self.len() * (1 + scheme::BLINCS_SIGNATURE_BYTES);
        }
        SIGNER_BITMAP_LEN + self.signatures.iter().map(|signature| signature.as_bytes().len()).sum::<usize>()
    }

    /// Writes the certificate a fat pointer carries after its `bft_info`. An error, with nothing
    /// written, if it is without its signatures.
    pub fn write<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        if self.holds_signatures() {
            writer.write_all(&self.signers)?;
        }
        self.write_signatures(writer)
    }

    /// Writes the tagged signatures alone, in roster order. An error, with nothing written, if the
    /// certificate is without them.
    pub fn write_signatures<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        if !self.holds_signatures() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the certificate is without its signatures"));
        }
        for signature in &self.signatures {
            writer.write_all(signature.as_bytes())?;
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(self.serialized_size());
        self.write(&mut buf).expect("the certificate has its signatures");
        buf
    }

    /// Reads what [`Self::write`] wrote: the bitmap, then one signature per set bit, so at most
    /// [`CERTIFICATE_SEATS`] whatever the bytes say. A signature too many is left unread, and one
    /// too few reads past the section.
    pub fn read<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> {
        let mut signers = [0u8; SIGNER_BITMAP_LEN];
        reader.read_exact(&mut signers)?;
        Self::read_signatures_of(signers, reader)
    }

    /// This certificate with its signatures, read as [`Self::write_signatures`] wrote them. An error
    /// if this certificate's digest is known and is another than theirs.
    pub fn read_signatures<R: std::io::Read>(&self, reader: R) -> Result<Self, std::io::Error> {
        let read = Self::read_signatures_of(self.signers, reader)?;
        if !read.is_same(self) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "not the signatures the certificate has the digest of"));
        }
        Ok(read)
    }

    fn read_signatures_of<R: std::io::Read>(signers: [u8; SIGNER_BITMAP_LEN], mut reader: R) -> Result<Self, std::io::Error> {
        let invalid = |what: &'static str| std::io::Error::new(std::io::ErrorKind::InvalidData, what);
        let signers_n: usize = signers.iter().map(|byte| byte.count_ones() as usize).sum();
        let mut signatures = Vec::with_capacity(signers_n);
        for _ in 0..signers_n {
            let mut tag = [0u8; 1];
            reader.read_exact(&mut tag)?;
            let sig_len = scheme::Scheme::tagged_signature_len(tag[0]).ok_or_else(|| invalid("not a tagged signature"))?;
            let mut signature = vec![0u8; sig_len];
            signature[0] = tag[0];
            reader.read_exact(&mut signature[1..])?;
            signatures.push(scheme::TaggedSignature::from_bytes(&signature).ok_or_else(|| invalid("not a tagged signature"))?);
        }
        Ok(Self { signers, signatures, digest: None })
    }

    /// The certificate without its signatures of these signers, whose signatures have this
    /// [`Self::signatures_digest`]. `None` if nobody signed and the digest is another than
    /// [`Self::EMPTY`]'s, which is what it is otherwise.
    pub fn from_digest(signers: [u8; SIGNER_BITMAP_LEN], signatures_digest: [u8; 32]) -> Option<Self> {
        if signers == [0; SIGNER_BITMAP_LEN] {
            return (Some(signatures_digest) == Self::EMPTY.signatures_digest()).then_some(Self::EMPTY);
        }
        Some(Self { signers, signatures: Vec::new(), digest: Some(signatures_digest) })
    }

    /// Whether every signer's signature is here.
    pub fn holds_signatures(&self) -> bool {
        self.signatures.len() == self.len()
    }

    /// This certificate with the digest of its signatures, if that is known, in their place.
    pub fn without_signatures(&self) -> Self {
        let digest = if self.is_empty() { None } else { self.signatures_digest() };
        Self { signers: self.signers, signatures: Vec::new(), digest }
    }

    /// Whether these are one certificate: the same signers, and the same digest of their signatures
    /// where both digests are known.
    pub fn is_same(&self, other: &Self) -> bool {
        self.signers == other.signers
            && match (self.signatures_digest(), other.signatures_digest()) {
                (Some(digest), Some(other)) => digest == other,
                _ => true,
            }
    }

    /// Writes the bitmap and the digest of the signatures, whether or not the signatures are here. An
    /// error, with nothing written, if the digest is not known.
    pub fn write_digest<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        let digest = self.signatures_digest().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "the certificate is without its signatures' digest")
        })?;
        writer.write_all(&self.signers)?;
        writer.write_all(&digest)
    }

    /// Reads what [`Self::write_digest`] wrote, as a certificate without its signatures.
    pub fn read_digest<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> {
        let mut signers = [0u8; SIGNER_BITMAP_LEN];
        reader.read_exact(&mut signers)?;
        let mut digest = [0u8; 32];
        reader.read_exact(&mut digest)?;
        Self::from_digest(signers, digest)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "a digest of signatures nobody made"))
    }
}

impl std::fmt::Display for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "[")?;
        for (i, (position, signature)) in self.iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(f, "{{signer:{position} sig:{signature:?}}}")?;
        }
        if !self.holds_signatures() {
            write!(f, "{} signers without their signatures", self.len())?;
        }
        write!(f, "]")
    }
}

/// A bundle of signed votes for a block
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct FatPointerToTFC {
    #[serde(with = "serde_big_array::BigArray")]
    pub vote_for_block_without_finalizer_public_key: [u8; BFT_INFO_SIZE],
    pub certificate: Certificate,
}

/// The name [FatPointerToTFC] had before TFCs were named.
#[deprecated(note = "renamed to FatPointerToTFC")]
pub type FatPointerToBftBlock = FatPointerToTFC;

impl std::fmt::Display for FatPointerToTFC {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{{")?;
        self.bft_info().fmt_fields(f)?;
        write!(f, " signatures:{}}}", self.certificate)
    }
}

/// The bytes of a fat pointer's vote and signers.
pub const FAT_POINTER_LEN: usize = BFT_INFO_SIZE + SIGNER_BITMAP_LEN;

impl FatPointerToTFC {
    /// Panics if the certificate is without its signatures.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(BFT_INFO_SIZE + self.certificate.serialized_size());
        self.zcash_serialize(&mut buf).expect("the certificate has its signatures");
        buf
    }

    /// Everything of this pointer but its signatures: the vote, then the signer bitmap.
    pub fn vote_and_signers(&self) -> [u8; FAT_POINTER_LEN] {
        let mut out = [0; FAT_POINTER_LEN];
        out[..BFT_INFO_SIZE].copy_from_slice(&self.vote_for_block_without_finalizer_public_key);
        out[BFT_INFO_SIZE..].copy_from_slice(self.certificate.signer_bitmap());
        out
    }

    /// The pointer with this [`Self::vote_and_signers`], without its signatures or their digest.
    pub fn from_vote_and_signers(bytes: &[u8; FAT_POINTER_LEN]) -> Self {
        let mut bft_info = [0; BFT_INFO_SIZE];
        let mut signers = [0; SIGNER_BITMAP_LEN];
        bft_info.copy_from_slice(&bytes[..BFT_INFO_SIZE]);
        signers.copy_from_slice(&bytes[BFT_INFO_SIZE..]);
        BftInfo(bft_info).with_certificate(Certificate::from_signer_bitmap(signers))
    }

    /// Whether these are one fat pointer: the same vote, and certificates that are
    /// [the same](Certificate::is_same).
    pub fn is_same(&self, other: &Self) -> bool {
        self.vote_for_block_without_finalizer_public_key == other.vote_for_block_without_finalizer_public_key
            && self.certificate.is_same(&other.certificate)
    }

    /// Decodes exactly one fat pointer, returning `None` for truncated input, trailing
    /// bytes, or a certificate [`Certificate::read`] refuses.
    pub fn try_from_bytes(mut bytes: &[u8]) -> Option<Self> {
        let pointer = Self::zcash_deserialize(&mut bytes).ok()?;
        if !bytes.is_empty() {
            return None;
        }
        Some(pointer)
    }

    pub fn from_parts(tfc_hash: TFCHash, height: BftHeight64, round: u32, certificate: Certificate) -> Self {
        BftInfo::from_parts(tfc_hash, height, round).with_certificate(certificate)
    }

    pub fn null() -> Self {
        BftInfo::NULL.with_certificate(Certificate::EMPTY)
    }

    /// Everything of this pointer but its certificate.
    pub fn bft_info(&self) -> BftInfo {
        BftInfo(self.vote_for_block_without_finalizer_public_key)
    }

    pub fn get_vote_template(&self) -> Vote {
        self.bft_info().get_vote_template()
    }

    /// Each signer's vote, naming the identity `member` gives its position, with its signature;
    /// `None` if a position has no member. No votes if the certificate is without its signatures.
    pub fn votes<K>(&self, member: impl Fn(usize) -> Option<(PubKeyID, K)>) -> Option<Vec<(Vote, K, &scheme::TaggedSignature)>> {
        let template = self.get_vote_template();
        self.certificate
            .iter()
            .map(|(position, signature)| {
                let (identity, key) = member(position)?;
                Some((Vote { validator_address: identity, ..template.clone() }, key, signature))
            })
            .collect()
    }

    /// Whether somebody signed, and every signer's signature is here and verifies under the hot key
    /// of the roster member at its position, over that member's vote: `member` gives the identity
    /// and hot key at a position, and `None` past the roster's end, which fails. Each signs its
    /// vote's bytes and the namespace, under [`VOTE_SIGNATURE_CONTEXT`].
    pub fn validate_signatures_with<'a>(
        &self,
        vote_namespace: &VoteNamespace,
        member: impl Fn(usize) -> Option<(PubKeyID, &'a scheme::PublicKey)>,
    ) -> bool {
        // Only precommits certify a block. Prevotes for it sign the same bytes with the
        // precommit bit of the round clear, and would otherwise pass as a certificate.
        if !self.get_vote_template().typ {
            return false;
        }
        // `votes` pairs signers with signatures and `all` holds of no pairs, so a signer without a
        // signature would pass unseen.
        if self.certificate.is_empty() || self.certificate.positions().count() != self.certificate.signatures.len() {
            return false;
        }
        self.votes(member).is_some_and(|votes| {
            votes.into_iter().all(|(vote, key, signature)| {
                key.verify_tagged(VOTE_SIGNATURE_CONTEXT, &vote_namespace.signed_vote_bytes(&vote.to_bytes()), signature.as_bytes())
            })
        })
    }

    pub fn points_at_block_hash(&self) -> TFCHash {
        self.bft_info().points_at_block_hash()
    }

// impl ZcashSerialize for FatPointerToTFC {
    pub fn zcash_serialize<W: std::io::Write>(&self, mut writer: W) -> Result<(), std::io::Error> {
        writer.write_all(&self.vote_for_block_without_finalizer_public_key)?;
        self.certificate.write(writer)
    }
// }

// impl ZcashDeserialize for FatPointerToTFC {
    pub fn zcash_deserialize<R: std::io::Read>(mut reader: R) -> Result<Self, std::io::Error> { // SerializationError> {
        let mut vote_for_block_without_finalizer_public_key = [0u8; BFT_INFO_SIZE];
        reader.read_exact(&mut vote_for_block_without_finalizer_public_key)?;
        Ok(FatPointerToTFC {
            vote_for_block_without_finalizer_public_key,
            certificate: Certificate::read(reader)?,
        })
    }
// }
}

/// A vote for a value in a round
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Vote {
    pub validator_address: PubKeyID,
    pub value: TFCHash,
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
            value: TFCHash(value_hash_bytes),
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
    pub stored: TFCHash,
    /// The other block.
    pub other: TFCHash,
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
    /// node validated the proposal. Or one its database would not take, until it does.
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
    /// Transparent value, which `wallet_basic_send` does not spend from, without `maturing_zats`.
    pub unshielded_zats: u64,
    /// Mined coins too young for consensus to let anything spend them, shielding included.
    pub maturing_zats: u64,
    /// Blocks until the next of `maturing_zats` can be spent, 0 if there are none.
    pub maturing_blocks: u32,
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
    /// The action's kind by name, such as `Create`. Absent only if the sent
    /// transaction somehow carries no action; it was still sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::transaction::StakingActionKind>,
    /// The bond the action created or acted on, as `wallet_staking_positions` shows it as `pk`.
    /// Absent when `kind` is, and for a hot-key certificate, which names no bond.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bond_key: Option<BondKey>,
}
impl WalletStakingActionReply {
    /// The reply for `action`, sent in the transaction `txid`.
    pub fn new(txid: zcash_protocol::TxId, action: &crate::transaction::StakingAction) -> Self {
        Self { txid, kind: Some(action.kind()), bond_key: action.bond_key() }
    }

    /// The reply for a sent transaction that carries no staking action: only its txid. Not
    /// reported as a failure, since the transaction was sent and a retry could act twice.
    pub fn without_action(txid: zcash_protocol::TxId) -> Self {
        Self { txid, kind: None, bond_key: None }
    }
}

/// Wallet staking positions. The u64 paired with each bond is its last-observed on-chain
/// value in zats, incl. accumulated rewards (initial_val until refreshed).
/// Unbonded bonds are no longer targeted at a finalizer, so they are flat lists.
/// BTreeMap so serialized order is deterministic.
pub type WalletStakingPositions = (
    std::collections::BTreeMap<PubKeyID, Vec<(ScanBond, u64)>>, // active, by target finalizer
    Vec<(ScanBond, u64, u32)>, // unbonding: the staking calendar allows a withdrawal from this height
    Vec<(ScanBond, u64)>,      // withdrawable: the staking calendar allows it in the next block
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
pub(crate) mod tests {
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
        let bond_key = BondKey::from_blincs(bytes[..24].try_into().unwrap());
        assert!(format!("{}", bond_key).starts_with(&format!("{:.4}", bond_key)));
        assert_eq!(format!("{}", bond_key), "05000102030405060708090a0b0c0d0e0f1011121314151617", "tagged, in stored order");
        let bond_txid = zcash_protocol::TxId::from_bytes(bytes);
        assert!(format!("{}", bond_txid).starts_with(&format!("{:.4}", bond_txid)));
    }

    /// Signatures print in stored order, each with its signer's roster position.
    #[test]
    fn fat_pointer_display_shows_signer_positions_and_signatures_in_stored_order() {
        let (pointer, _) = signed_fat_pointer(true);
        let shown = format!("{}", pointer);
        for (position, signature) in pointer.certificate.iter() {
            assert!(shown.contains(&format!("{{signer:{position} sig:{signature:?}}}")));
        }
        assert_eq!(format!("{}", TMSig([0xab; 64])), "ab".repeat(64));
        let mut sig = [0u8; scheme::BLINCS_BOND_SIGNATURE_BYTES];
        sig[0] = 1;
        assert!(format!("{}", BondSignature::from_blincs(&sig)).starts_with("050100"));
    }

    /// A bond's BLINCS signing key, made once a run.
    pub(crate) fn bond_signing_key(seed: [u8; 32]) -> BondSigningKey {
        static KEYS: std::sync::Mutex<Vec<([u8; 32], BondSigningKey)>> = std::sync::Mutex::new(Vec::new());
        let mut keys = KEYS.lock().unwrap();
        if let Some((_, key)) = keys.iter().find(|(known, _)| *known == seed) {
            return key.clone();
        }
        let key = BondSigningKey::from_seed(seed);
        keys.push((seed, key.clone()));
        key
    }

    const SIGHASH: [u8; 32] = [0x42; 32];

    /// A bond signature verifies only under its own key, over its own sighash, in the bond
    /// context, whole and untouched.
    #[test]
    fn bond_signature_is_refused_unless_it_is_the_keys_over_the_sighash() {
        let key = bond_signing_key([1; 32]);
        let signature = key.sign(&SIGHASH).unwrap();
        assert!(!verify_bond_signature(&BondKey::from_blincs([0x3d; 24]), &SIGHASH, &signature), "another key");
        assert!(!verify_bond_signature(&key.public_key(), &[0x43; 32], &signature), "another sighash");
        let other_context = BondSignature::from_blincs(&key.0.sign(b"Crosslink bond v2", &SIGHASH).unwrap());
        assert!(!verify_bond_signature(&key.public_key(), &SIGHASH, &other_context), "another context");
        let mut damaged = signature.clone();
        damaged.body_mut()[100] ^= 1;
        assert!(!verify_bond_signature(&key.public_key(), &SIGHASH, &damaged), "a changed byte");
    }

    #[test]
    fn bond_signature_is_refused_unless_it_is_the_keys_over_the_sighash_control() {
        let key = bond_signing_key([1; 32]);
        let signature = key.sign(&SIGHASH).unwrap();
        assert!(verify_bond_signature(&key.public_key(), &SIGHASH, &signature));
        assert_eq!(key.sign(&SIGHASH).unwrap(), signature, "deterministic");
        let kept = BondSigningKey::from_seed_and_tree([1; 32], key.tree()).unwrap();
        assert_eq!(kept.public_key(), key.public_key());
        assert_eq!(kept.sign(&SIGHASH).unwrap(), signature);
    }

    /// A bond key or bond signature of any scheme but the bonds' BLINCS, or of the wrong length, is
    /// none.
    #[test]
    fn bond_key_and_signature_of_another_scheme_or_length_are_refused() {
        let key = *BondKey::from_blincs([7; 24]).as_bytes();
        let signature = *BondSignature::from_blincs(&[7; scheme::BLINCS_BOND_SIGNATURE_BYTES]).as_bytes();
        for tag in [0, scheme::Scheme::Ed25519 as u8, scheme::Scheme::MlDsa44Ed25519 as u8, scheme::Scheme::Blincs as u8, 0xff] {
            let mut other = key;
            other[0] = tag;
            assert_eq!(BondKey::from_bytes(&other), None, "key tag {tag}");
            assert!(hex::encode(other).parse::<BondKey>().is_err(), "key tag {tag}");
            let mut other = signature;
            other[0] = tag;
            assert_eq!(BondSignature::from_bytes(&other), None, "signature tag {tag}");
        }
        assert_eq!(BondKey::from_bytes(&key[..24]), None);
        assert_eq!(BondKey::from_bytes(&[&key[..], &[0]].concat()), None);
        assert_eq!(BondSignature::from_bytes(&signature[..BOND_SIGNATURE_BYTES - 1]), None);
        assert_eq!(BondSignature::from_bytes(&[&signature[..], &[0]].concat()), None);
        // A hybrid hot key's signature is no bond signature, though tagged and whole.
        let hybrid = scheme::SecretKey::derive(scheme::Scheme::MlDsa44Ed25519, &[7; 32], 0).unwrap();
        let tagged = scheme::TaggedSignature::from(&hybrid.sign(BOND_SIGNATURE_CONTEXT, &SIGHASH).unwrap());
        assert_eq!(BondSignature::from_bytes(tagged.as_bytes()), None);
    }

    #[test]
    fn bond_key_and_signature_of_another_scheme_or_length_are_refused_control() {
        let key = BondKey::from_blincs([7; 24]);
        let signature = BondSignature::from_blincs(&[7; scheme::BLINCS_BOND_SIGNATURE_BYTES]);
        assert_eq!(BondKey::from_bytes(key.as_bytes()), Some(key));
        assert_eq!(format!("{key}").parse::<BondKey>(), Ok(key));
        assert_eq!(format!("{key}").len(), 50);
        assert_eq!(BondSignature::from_bytes(signature.as_bytes()), Some(signature.clone()));
        assert_eq!(signature.as_bytes().len(), 4_853);
        assert_eq!(serde_json::from_str::<BondSignature>(&serde_json::to_string(&signature).unwrap()).unwrap(), signature);
        assert_eq!(serde_json::from_str::<BondKey>(&serde_json::to_string(&key).unwrap()).unwrap(), key);
    }

    /// A certificate whose `n` signers sit at every `stride`th position, each with the first test
    /// signature.
    fn spread_certificate(n: usize, stride: usize) -> Certificate {
        let (template, _) = signed_fat_pointer(true);
        let signature = template.certificate.signatures()[0].clone();
        Certificate::from_signers((0..n).map(|i| (i * stride, signature.clone()))).unwrap()
    }

    #[test]
    fn fat_pointer_try_from_bytes_roundtrips() {
        let (template, _) = signed_fat_pointer(true);
        for (count, stride) in [(0, 1), (1, 1), (3, 1), (1, 127), (2, 100), (CERTIFICATE_SEATS, 1)] {
            let mut pointer = template.clone();
            pointer.certificate = spread_certificate(count, stride);
            assert_eq!(pointer.certificate.len(), count);
            assert_eq!(pointer.certificate.positions().collect::<Vec<_>>(), (0..count).map(|i| i * stride).collect::<Vec<_>>());
            let bytes = pointer.to_bytes();
            let mut canonical = Vec::new();
            pointer.zcash_serialize(&mut canonical).unwrap();
            assert_eq!(bytes, canonical);
            assert_eq!(bytes.len(), BFT_INFO_SIZE + pointer.certificate.serialized_size());
            assert_eq!(FatPointerToTFC::try_from_bytes(&bytes), Some(pointer));
        }
        let null = FatPointerToTFC::null();
        assert_eq!(
            FatPointerToTFC::try_from_bytes(&null.to_bytes()),
            Some(null)
        );
    }

    #[test]
    fn fat_pointer_try_from_bytes_rejects_truncated_input() {
        let bytes = signed_fat_pointer(true).0.to_bytes();
        for end in 0..bytes.len() {
            assert_eq!(FatPointerToTFC::try_from_bytes(&bytes[..end]), None);
        }
    }

    #[test]
    fn fat_pointer_try_from_bytes_rejects_trailing_bytes() {
        let (pointer, _) = signed_fat_pointer(true);
        let signature_bytes = pointer.certificate.signatures()[0].as_bytes().to_vec();
        for tail_len in 1..=signature_bytes.len() {
            let mut bytes = pointer.to_bytes();
            bytes.extend_from_slice(&signature_bytes[..tail_len]);
            assert_eq!(FatPointerToTFC::try_from_bytes(&bytes), None);

            // Stream decoding remains compositional: only the byte-slice helper
            // requires the input to contain exactly one object.
            let mut remaining = bytes.as_slice();
            assert_eq!(
                FatPointerToTFC::zcash_deserialize(&mut remaining).unwrap(),
                pointer
            );
            assert_eq!(remaining, &signature_bytes[..tail_len]);
        }
    }

    /// A bitmap whose set bits do not count its signatures: a bit too many reads past the end, and
    /// a bit too few leaves a whole signature behind.
    #[test]
    fn fat_pointer_try_from_bytes_rejects_a_bit_count_other_than_the_signatures() {
        let (pointer, _) = signed_fat_pointer(true);
        let bytes = pointer.to_bytes();
        let bitmap = BFT_INFO_SIZE;
        assert_eq!(bytes[bitmap], 0b111);
        for (bits, what) in [(0b1111, "one bit too many"), (0b11, "one bit too few")] {
            let mut changed = bytes.clone();
            changed[bitmap] = bits;
            assert_eq!(FatPointerToTFC::try_from_bytes(&changed), None, "{what}");
        }
        let bits = |first: u8| std::array::from_fn(|i| if i == 0 { first } else { 0 });
        assert!(Certificate::from_parts(bits(0b111), pointer.certificate.signatures()[..2].to_vec()).is_none());
        assert!(Certificate::from_parts(bits(0b1), pointer.certificate.signatures().to_vec()).is_none());
    }

    /// The bitmap is always 16 bytes with no length before it, and nobody signed is the all-zero
    /// bitmap: the null pointer is its `bft_info` and 16 zero bytes, and a pointer cut inside the
    /// bitmap does not parse.
    #[test]
    fn a_certificate_is_a_fixed_bitmap_and_nobody_signed_is_all_zero() {
        let null = FatPointerToTFC::null().to_bytes();
        assert_eq!(null.len(), BFT_INFO_SIZE + SIGNER_BITMAP_LEN);
        assert!(null[BFT_INFO_SIZE..].iter().all(|&byte| byte == 0));
        assert_eq!(Certificate::EMPTY.to_bytes(), [0u8; SIGNER_BITMAP_LEN]);
        assert_eq!(Certificate::from_signers([]), Some(Certificate::EMPTY));
        assert_eq!(Certificate::from_parts([0; SIGNER_BITMAP_LEN], Vec::new()), Some(Certificate::EMPTY));
        assert_eq!(FatPointerToTFC::try_from_bytes(&null[..null.len() - 1]), None);
    }

    /// Positions go in strictly increasing and within the bitmap's 128 seats.
    #[test]
    fn certificate_from_signers_takes_increasing_positions_inside_its_bitmap() {
        let signature = || scheme::TaggedSignature::ed25519([1; 64]);
        assert!(Certificate::from_signers([(0, signature()), (127, signature())]).is_some());
        assert!(Certificate::from_signers([(128, signature())]).is_none());
        assert!(Certificate::from_signers([(3, signature()), (3, signature())]).is_none());
        assert!(Certificate::from_signers([(3, signature()), (2, signature())]).is_none());
    }

    /// A network's certificate has no bit at or past its active roster's last seat, and a
    /// network's active roster has at most the bitmap's 128 seats.
    #[test]
    fn certificate_fits_its_networks_seats() {
        let signature = || scheme::TaggedSignature::ed25519([1; 64]);
        let twelve = ZcashCrosslinkParameters { active_roster_max_n: 12, ..PROTOTYPE_PARAMETERS };
        let sixteen = ZcashCrosslinkParameters { active_roster_max_n: 16, ..PROTOTYPE_PARAMETERS };
        assert!(Certificate::EMPTY.fits_active_roster(&twelve));
        let last_seat = Certificate::from_signers([(11, signature())]).unwrap();
        let past_it = Certificate::from_signers([(12, signature())]).unwrap();
        let far_past_it = Certificate::from_signers([(0, signature()), (127, signature())]).unwrap();
        assert!(last_seat.fits_active_roster(&twelve));
        assert!(!past_it.fits_active_roster(&twelve));
        assert!(past_it.fits_active_roster(&sixteen));
        assert!(!far_past_it.fits_active_roster(&sixteen));
        let seats = |active_roster_max_n| ZcashCrosslinkParameters { active_roster_max_n, ..PROTOTYPE_PARAMETERS };
        assert!(seats(128).active_roster_is_valid());
        assert!(!seats(129).active_roster_is_valid());
        assert!(!seats(0).active_roster_is_valid());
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

    #[test]
    fn finalizer_key_from_node_secret_is_personalized_blake2b() {
        assert_eq!(
            hex::encode(finalizer_key_from_node_secret(&[7; 32]).1 .0),
            "cd73fdc2dd5a7a359c663a999c66a977b4af46c3698e2522325933d6f692a954"
        );
    }

    /// A roster for these tests: each signer named by its Ed25519 key, with that key as its hot
    /// key; a node's roster names the key.
    pub(crate) type TestRoster = Vec<(PubKeyID, scheme::PublicKey)>;

    /// The identity and hot key at each position of `roster`.
    pub(crate) fn member_of<'a>(roster: &'a TestRoster) -> impl Fn(usize) -> Option<(PubKeyID, &'a scheme::PublicKey)> + 'a {
        |position| roster.get(position).map(|(identity, key)| (*identity, key))
    }

    /// Three signers at positions 0 to 2, and their roster.
    fn signed_fat_pointer(typ: bool) -> (FatPointerToTFC, TestRoster) {
        let template = Vote {
            validator_address: PubKeyID([0; 32]),
            value: TFCHash([5; 32]),
            height: BftHeight64(7),
            typ,
            round: 2,
        };
        let mut roster = TestRoster::new();
        let mut signed = Vec::new();
        for i in 1..=3u8 {
            let key = SigningKey::from([i; 32]);
            let pub_key = PubKeyID(<[u8; 32]>::from(VerificationKeyBytes::from(&key)));
            let vote = Vote { validator_address: pub_key, ..template.clone() };
            let signature = scheme::SecretKey::Ed25519(key)
                .sign(VOTE_SIGNATURE_CONTEXT, &VoteNamespace::NIL.signed_vote_bytes(&vote.to_bytes()))
                .unwrap();
            signed.push((roster.len(), (&signature).into()));
            roster.push((pub_key, scheme::PublicKey::Ed25519(pub_key.0)));
        }
        let certificate = Certificate::from_signers(signed).unwrap();
        let mut fat_pointer = FatPointerToTFC::from_parts(template.value, template.height, template.round as u32, certificate);
        fat_pointer.vote_for_block_without_finalizer_public_key.copy_from_slice(&template.to_bytes()[32..]);
        (fat_pointer, roster)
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
        let (precommits, roster) = signed_fat_pointer(true);
        assert_eq!(precommits, FatPointerToTFC::from_parts(TFCHash([5; 32]), BftHeight64(7), 2, precommits.certificate.clone()));
        assert!(precommits.validate_signatures_with(&VoteNamespace::NIL, member_of(&roster)));

        let (prevotes, roster) = signed_fat_pointer(false);
        assert_eq!(prevotes.votes(member_of(&roster)).map(|votes| votes.len()), Some(3));
        assert!(!prevotes.validate_signatures_with(&VoteNamespace::NIL, member_of(&roster)));
    }

    /// Each set bit names the roster member at its position, whose identity the signed vote
    /// carries: a bit past the roster's end, or a roster in another order, fails.
    #[test]
    fn signatures_verify_under_the_member_at_each_set_bit() {
        let (pointer, roster) = signed_fat_pointer(true);
        assert!(pointer.validate_signatures_with(&VoteNamespace::NIL, member_of(&roster)));
        let short: TestRoster = roster[..2].to_vec();
        assert!(!pointer.validate_signatures_with(&VoteNamespace::NIL, member_of(&short)));
        let mut swapped = roster.clone();
        swapped.swap(0, 1);
        assert!(!pointer.validate_signatures_with(&VoteNamespace::NIL, member_of(&swapped)));
    }

    /// A TFCHash's JSON is hex now, and the byte array it was before still reads.
    #[test]
    fn blake3_hash_json_reads_hex_and_the_old_byte_array() {
        let hash = TFCHash(std::array::from_fn(|i| i as u8));
        let hex = serde_json::to_string(&hash).unwrap();
        assert_eq!(hex, r#""000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f""#);
        let array = serde_json::to_string(&hash.0).unwrap();
        assert_eq!(serde_json::from_str::<TFCHash>(&hex).unwrap(), hash);
        assert_eq!(serde_json::from_str::<TFCHash>(&array).unwrap(), hash);
        for bad in [r#""0001""#, "[0,1]", &format!("[{}]", ["7"; 33].join(",")), "[256]", "1"] {
            assert!(serde_json::from_str::<TFCHash>(bad).is_err(), "{bad} should not parse");
        }
    }
}

#[cfg(test)] #[path = "bft_kat_tests.rs"] mod kat_tests;
