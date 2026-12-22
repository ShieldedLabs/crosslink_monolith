//! The Commitment enum, used for the corresponding block header field.

use std::fmt;

use hex::{FromHex, ToHex};
use thiserror::Error;

use crate::{
    block::{self, merkle::AuthDataRoot, BftInfo, FatPointerToTFC},
    parameters::{
        Network,
        NetworkUpgrade::{self, *},
    },
    sapling,
    serialization::BytesInDisplayOrder,
};

/// Zcash blocks contain different kinds of commitments to their contents,
/// depending on the network and height.
///
/// The `Header.commitment_bytes` field is interpreted differently, based on the
/// network and height. The interpretation changes in the network upgrade
/// activation block, or in the block immediately after network upgrade
/// activation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Commitment {
    /// [Pre-Sapling] "A reserved field, to be ignored."
    ///
    /// This field is not verified.
    PreSaplingReserved([u8; 32]),

    /// [Sapling and Blossom] The final Sapling treestate of this block.
    ///
    /// The root LEBS2OSP256(rt) of the Sapling note commitment tree
    /// corresponding to the final Sapling treestate of this block.
    ///
    /// Subsequent `Commitment` variants also commit to the `FinalSaplingRoot`,
    /// via their `EarliestSaplingRoot` and `LatestSaplingRoot` fields.
    ///
    /// Since Zebra checkpoints on Canopy, we don't need to validate this
    /// field, but since it's included in the ChainHistoryRoot, we are
    /// already calculating it, so we might as well validate it.
    ///
    /// TODO: this field is verified during semantic verification
    FinalSaplingRoot(sapling::tree::Root),

    /// [Heartwood activation block] Reserved field.
    ///
    /// The value of this field MUST be all zeroes.
    ///
    /// This MUST NOT be interpreted as a root hash.
    /// See ZIP-221 for details.
    ///
    /// This field is verified in `Commitment::from_bytes`.
    ChainHistoryActivationReserved,

    /// [(Heartwood activation block + 1) to Canopy] The root of a Merkle
    /// Mountain Range chain history tree.
    ///
    /// This root hash commits to various features of the chain's history,
    /// including the Sapling commitment tree. This commitment supports the
    /// FlyClient protocol. See ZIP-221 for details.
    ///
    /// The commitment in each block covers the chain history from the most
    /// recent network upgrade, through to the previous block. In particular,
    /// an activation block commits to the entire previous network upgrade, and
    /// the block after activation commits only to the activation block. (And
    /// therefore transitively to all previous network upgrades covered by a
    /// chain history hash in their activation block, via the previous block
    /// hash field.)
    ///
    /// Since Zebra's mandatory checkpoint includes Canopy activation, we only
    /// need to verify the chain history root from `Canopy + 1 block` onwards,
    /// using a new history tree based on the `Canopy` activation block.
    ///
    /// NU5 and later upgrades use the [`Commitment::ChainHistoryBlockTxAuthCommitment`]
    /// variant.
    ///
    /// TODO: this field is verified during contextual verification
    ChainHistoryRoot(ChainHistoryMmrRootHash),

    /// [NU5 activation onwards] A commitment to:
    /// - the chain history Merkle Mountain Range tree, and
    /// - the auth data merkle tree covering this block.
    ///
    /// The chain history Merkle Mountain Range tree commits to the previous
    /// block and all ancestors in the current network upgrade. (A new chain
    /// history tree starts from each network upgrade's activation block.)
    ///
    /// The auth data merkle tree commits to this block.
    ///
    /// This commitment supports the FlyClient protocol and non-malleable
    /// transaction IDs. See ZIP-221 and ZIP-244 for details.
    ///
    /// See also the [`Commitment::ChainHistoryRoot`] variant.
    ///
    /// TODO: this field is verified during contextual verification
    ChainHistoryBlockTxAuthCommitment(ChainHistoryBlockTxAuthCommitmentHash),
}

/// The required value of reserved `Commitment`s.
pub const CHAIN_HISTORY_ACTIVATION_RESERVED: [u8; 32] = [0; 32];

impl Commitment {
    /// Returns `bytes` as the Commitment variant for `network` and `height`.
    //
    // TODO: rename as from_bytes_in_serialized_order()
    pub(super) fn from_bytes(
        bytes: [u8; 32],
        network: &Network,
        height: block::Height,
    ) -> Result<Commitment, CommitmentError> {
        use Commitment::*;
        use CommitmentError::*;

        match NetworkUpgrade::current_with_activation_height(network, height) {
            (Genesis | BeforeOverwinter | Overwinter, _) => Ok(PreSaplingReserved(bytes)),
            (Sapling | Blossom, _) => match sapling::tree::Root::try_from(bytes) {
                Ok(root) => Ok(FinalSaplingRoot(root)),
                _ => Err(InvalidSapingRootBytes),
            },
            (Heartwood, activation_height) if height == activation_height => {
                if bytes == CHAIN_HISTORY_ACTIVATION_RESERVED {
                    Ok(ChainHistoryActivationReserved)
                } else {
                    Err(InvalidChainHistoryActivationReserved { actual: bytes })
                }
            }
            // It's possible for the current network upgrade to be Heartwood or any network upgrade after Heartwood at
            // the Heartwood activation height on Regtest or configured test networks. The reserved chain history root
            // activation bytes should still be used pre-NU5.
            //
            // `NetworkUpgrade::current()` returns the *latest* upgrade activated at this height, so on a network
            // that configures several upgrades at the same low height -- Regtest, and Crosslink's testnets, which
            // activate everything at height 0/1 -- it returns NU5+ here rather than Canopy. Upstream matches only
            // `Canopy`, which makes such a chain's reserved (all-zero) commitment fail validation at its first
            // block. Match every post-Heartwood upgrade *at the Heartwood activation height* instead.
            //
            // See <https://zips.z.cash/zip-0221> and the [protocol specification §7.6](https://zips.z.cash/protocol/protocol.pdf).
            (Canopy | Nu5 | Nu6 | Nu6_1 | Nu6_2 | Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2 | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 | Nu7, activation_height)
                if height == activation_height
                    && Some(height) == Heartwood.activation_height(network) =>
            {
                if bytes == CHAIN_HISTORY_ACTIVATION_RESERVED {
                    Ok(ChainHistoryActivationReserved)
                } else {
                    Err(InvalidChainHistoryActivationReserved { actual: bytes })
                }
            }
            (Heartwood | Canopy, _) => Ok(ChainHistoryRoot(ChainHistoryMmrRootHash(bytes))),
            (Nu5 | Nu6 | Nu6_1 | Nu6_2 | Nu6_3 | FeaturenetUpgrade1 | FeaturenetUpgrade2 | FeaturenetUpgrade3 | FeaturenetUpgrade4 | FeaturenetUpgrade5 | FeaturenetUpgrade6 | Nu7, _) => Ok(ChainHistoryBlockTxAuthCommitment(
                ChainHistoryBlockTxAuthCommitmentHash(bytes),
            )),

            #[cfg(zcash_unstable = "zfuture")]
            (ZFuture, _) => Ok(ChainHistoryBlockTxAuthCommitment(
                ChainHistoryBlockTxAuthCommitmentHash(bytes),
            )),

            #[cfg(zcash_unstable = "zfuture")]
            (ZFuture, _) => Ok(ChainHistoryBlockTxAuthCommitment(
                ChainHistoryBlockTxAuthCommitmentHash(bytes),
            )),
        }
    }

    /// Returns the serialized bytes for this Commitment.
    //
    // TODO: refactor as bytes_in_serialized_order(&self)
    #[cfg(test)]
    pub(super) fn to_bytes(self) -> [u8; 32] {
        use Commitment::*;

        match self {
            PreSaplingReserved(bytes) => bytes,
            FinalSaplingRoot(hash) => hash.0.into(),
            ChainHistoryActivationReserved => CHAIN_HISTORY_ACTIVATION_RESERVED,
            ChainHistoryRoot(hash) => hash.0,
            ChainHistoryBlockTxAuthCommitment(hash) => hash.0,
        }
    }
}

/// The root hash of a Merkle Mountain Range chain history tree.
// TODO:
//    - add methods for maintaining the MMR peaks, and calculating the root
//      hash from the current set of peaks
//    - move to a separate file
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize, Default)]
pub struct ChainHistoryMmrRootHash([u8; 32]);

impl fmt::Display for ChainHistoryMmrRootHash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.encode_hex::<String>())
    }
}

impl fmt::Debug for ChainHistoryMmrRootHash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_tuple("ChainHistoryMmrRootHash")
            .field(&self.encode_hex::<String>())
            .finish()
    }
}

impl From<[u8; 32]> for ChainHistoryMmrRootHash {
    fn from(hash: [u8; 32]) -> Self {
        ChainHistoryMmrRootHash(hash)
    }
}

impl From<ChainHistoryMmrRootHash> for [u8; 32] {
    fn from(hash: ChainHistoryMmrRootHash) -> Self {
        hash.0
    }
}

impl BytesInDisplayOrder<true> for ChainHistoryMmrRootHash {
    fn bytes_in_serialized_order(&self) -> [u8; 32] {
        self.0
    }

    fn from_bytes_in_serialized_order(bytes: [u8; 32]) -> Self {
        ChainHistoryMmrRootHash(bytes)
    }
}

impl ToHex for &ChainHistoryMmrRootHash {
    fn encode_hex<T: FromIterator<char>>(&self) -> T {
        self.bytes_in_display_order().encode_hex()
    }

    fn encode_hex_upper<T: FromIterator<char>>(&self) -> T {
        self.bytes_in_display_order().encode_hex_upper()
    }
}

impl ToHex for ChainHistoryMmrRootHash {
    fn encode_hex<T: FromIterator<char>>(&self) -> T {
        (&self).encode_hex()
    }

    fn encode_hex_upper<T: FromIterator<char>>(&self) -> T {
        (&self).encode_hex_upper()
    }
}

impl FromHex for ChainHistoryMmrRootHash {
    type Error = <[u8; 32] as FromHex>::Error;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        let mut hash = <[u8; 32]>::from_hex(hex)?;
        hash.reverse();

        Ok(hash.into())
    }
}

/// A block commitment to chain history and transaction auth.
/// - the chain history tree for all ancestors in the current network upgrade,
///   and
/// - the transaction authorising data in this block.
///
/// Introduced in NU5.
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChainHistoryBlockTxAuthCommitmentHash([u8; 32]);

impl fmt::Display for ChainHistoryBlockTxAuthCommitmentHash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.encode_hex::<String>())
    }
}

impl fmt::Debug for ChainHistoryBlockTxAuthCommitmentHash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_tuple("ChainHistoryBlockTxAuthCommitmentHash")
            .field(&self.encode_hex::<String>())
            .finish()
    }
}

impl From<[u8; 32]> for ChainHistoryBlockTxAuthCommitmentHash {
    fn from(hash: [u8; 32]) -> Self {
        ChainHistoryBlockTxAuthCommitmentHash(hash)
    }
}

impl From<ChainHistoryBlockTxAuthCommitmentHash> for [u8; 32] {
    fn from(hash: ChainHistoryBlockTxAuthCommitmentHash) -> Self {
        hash.0
    }
}

impl BytesInDisplayOrder<true> for ChainHistoryBlockTxAuthCommitmentHash {
    fn bytes_in_serialized_order(&self) -> [u8; 32] {
        self.0
    }

    fn from_bytes_in_serialized_order(bytes: [u8; 32]) -> Self {
        ChainHistoryBlockTxAuthCommitmentHash(bytes)
    }
}

impl ChainHistoryBlockTxAuthCommitmentHash {
    /// Compute the block commitment from the history tree root and the
    /// authorization data root, as specified in [ZIP-244].
    ///
    /// `history_tree_root` is the root of the history tree up to and including
    /// the *previous* block.
    /// `auth_data_root` is the root of the Merkle tree of authorizing data
    /// commmitments of each transaction in the *current* block.
    /// `fat_pointer_digest` takes the place of ZIP 244's zero terminator; it is
    /// [`fat_pointer_digest_at`] for this block, which is all zeroes wherever
    /// upstream's rule applies.
    ///
    ///  [ZIP-244]: https://zips.z.cash/zip-0244#block-header-changes
    pub fn from_commitments(
        history_tree_root: &ChainHistoryMmrRootHash,
        auth_data_root: &AuthDataRoot,
        fat_pointer_digest: &[u8; 32],
    ) -> Self {
        // > The value of this hash [hashBlockCommitments] is the BLAKE2b-256 hash personalized
        // > by the string "ZcashBlockCommit" of the following elements:
        // >   hashLightClientRoot (as described in ZIP 221)
        // >   hashAuthDataRoot    (as described below)
        // >   terminator          [0u8;32]
        let hash_block_commitments: [u8; 32] = blake2b_simd::Params::new()
            .hash_length(32)
            .personal(b"ZcashBlockCommit")
            .to_state()
            .update(&<[u8; 32]>::from(*history_tree_root)[..])
            .update(&<[u8; 32]>::from(*auth_data_root))
            .update(fat_pointer_digest)
            .finalize()
            .as_bytes()
            .try_into()
            .expect("32 byte array");
        Self(hash_block_commitments)
    }

    /// `hashBlockCommitments` of a block with a fat pointer: `H(zip_244 ‖ fat_pointer)`.
    ///
    /// `zip_244` is [`Self::from_commitments`] with ZIP 244's zero terminator, and `fat_pointer`
    /// is [`fat_pointer_commitment`].
    pub fn from_zip_244_and_fat_pointer(zip_244: &Self, fat_pointer: &[u8; 32]) -> Self {
        let hash: [u8; 32] = blake2b_simd::Params::new()
            .hash_length(32)
            .personal(b"ZcashCLBlkCommit")
            .to_state()
            .update(&zip_244.0)
            .update(fat_pointer)
            .finalize()
            .as_bytes()
            .try_into()
            .expect("32 byte array");
        Self(hash)
    }
}

pub use zcash_primitives::bft::{BFT_INFO_SIZE, SIGNER_BITMAP_LEN};

/// The fat pointer's half of `hashBlockCommitments`: `H(bft_info ‖ K ‖ S)`, with `K`
/// [`fat_pointer_signers_digest`] and `S` [`fat_pointer_signatures_digest`].
///
/// Who signed and what they signed are hashed apart, so a pointer stripped of its signatures,
/// carrying `bft_info`, its signer bitmap and `S`, still opens this commitment through
/// [`fat_pointer_commitment_from_parts`].
pub fn fat_pointer_commitment(fat_pointer: &FatPointerToTFC) -> [u8; 32] {
    fat_pointer_commitment_from_parts(
        &fat_pointer.bft_info(),
        fat_pointer.certificate.signer_bitmap(),
        &fat_pointer_signatures_digest(fat_pointer),
    )
}

/// [`fat_pointer_commitment`] of a pointer stripped of its signatures: its `bft_info`, its
/// signer bitmap, and `S`.
pub fn fat_pointer_commitment_from_parts(
    bft_info: &BftInfo,
    signer_bitmap: &[u8; SIGNER_BITMAP_LEN],
    signatures_digest: &[u8; 32],
) -> [u8; 32] {
    blake2b_simd::Params::new()
        .hash_length(32)
        .personal(b"ZcashCLFatPtrCmt")
        .to_state()
        .update(&bft_info.0)
        .update(&fat_pointer_signers_digest(signer_bitmap))
        .update(signatures_digest)
        .finalize()
        .as_bytes()
        .try_into()
        .expect("32 byte array")
}

/// `K`: BLAKE2b-256 of the certificate's 16-byte signer bitmap over the roster's positions.
pub fn fat_pointer_signers_digest(signer_bitmap: &[u8; SIGNER_BITMAP_LEN]) -> [u8; 32] {
    blake2b_simd::Params::new()
        .hash_length(32)
        .personal(b"ZcashCLFatPtrKey")
        .hash(signer_bitmap)
        .as_bytes()
        .try_into()
        .expect("32 byte array")
}

/// `S`: BLAKE2b-256 of the tagged signatures alone, in roster order. `K` fixes their count, and
/// each signature's tag fixes its length.
pub fn fat_pointer_signatures_digest(fat_pointer: &FatPointerToTFC) -> [u8; 32] {
    let mut state = blake2b_simd::Params::new()
        .hash_length(32)
        .personal(b"ZcashCLFatPtrSig")
        .to_state();
    for signature in fat_pointer.certificate.signatures() {
        state.update(signature.as_bytes());
    }
    state.finalize().as_bytes().try_into().expect("32 byte array")
}

/// Whether a block commits to its fat pointer beside ZIP 244's commitment, not inside it: from
/// `FeaturenetUpgrade5` until the certificate history replaces it, non-null pointers only.
pub fn uses_bft_info_commitment(
    network: &Network,
    height: block::Height,
    fat_pointer: &FatPointerToTFC,
) -> bool {
    beside_zip_244_at(network, height) && *fat_pointer != FatPointerToTFC::null()
}

/// Whether a block at `height` with a non-null fat pointer commits to it beside ZIP 244's
/// commitment.
fn beside_zip_244_at(network: &Network, height: block::Height) -> bool {
    use zcash_protocol::consensus::Parameters;

    network.is_nu_active(
        zcash_protocol::consensus::NetworkUpgrade::FeaturenetUpgrade5,
        height.0.into(),
    ) && !block::fat_pointer_history::active(network, height)
}

/// What a block's `hashBlockCommitments` takes of its fat pointer before the certificate history
/// replaces it: the pointer's `bft_info` and signer bitmap, and a digest of the rest. The digest
/// is `S` ([`fat_pointer_signatures_digest`]) where the block commits to its pointer beside ZIP
/// 244's commitment ([`uses_bft_info_commitment`]), and otherwise ZIP 244's terminator
/// ([`fat_pointer_digest_at`]), which is zero for the null pointer. With the header it is all
/// [`block_commitments_from_opening`] needs, so a header's commitment can be checked without the
/// signatures: a FlyClient proof carries it beside each header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FatPointerOpening {
    /// The pointer's `bft_info`.
    pub bft_info: BftInfo,
    /// The pointer's signer bitmap.
    pub signer_bitmap: [u8; SIGNER_BITMAP_LEN],
    /// `S`, or ZIP 244's terminator.
    pub digest: [u8; 32],
}

impl FatPointerOpening {
    /// The serialized size: `bft_info`, the signer bitmap and the digest.
    pub const SIZE: usize = BFT_INFO_SIZE + SIGNER_BITMAP_LEN + 32;

    /// The opening of the null pointer: what a block whose header is below version 5 commits to.
    pub const NULL: Self = Self {
        bft_info: BftInfo::NULL,
        signer_bitmap: [0; SIGNER_BITMAP_LEN],
        digest: [0; 32],
    };

    /// The opening of `fat_pointer` in a block at `height`.
    pub fn at(network: &Network, height: block::Height, fat_pointer: &FatPointerToTFC) -> Self {
        let digest = if uses_bft_info_commitment(network, height, fat_pointer) {
            fat_pointer_signatures_digest(fat_pointer)
        } else {
            fat_pointer_digest_at(network, height, fat_pointer)
        };
        Self {
            bft_info: fat_pointer.bft_info(),
            signer_bitmap: *fat_pointer.certificate.signer_bitmap(),
            digest,
        }
    }

    /// The serialized bytes: `bft_info`, the signer bitmap, then the digest.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        bytes[..BFT_INFO_SIZE].copy_from_slice(&self.bft_info.0);
        bytes[BFT_INFO_SIZE..BFT_INFO_SIZE + SIGNER_BITMAP_LEN].copy_from_slice(&self.signer_bitmap);
        bytes[BFT_INFO_SIZE + SIGNER_BITMAP_LEN..].copy_from_slice(&self.digest);
        bytes
    }

    /// Reads what [`Self::to_bytes`] wrote.
    pub fn from_bytes(bytes: &[u8; Self::SIZE]) -> Self {
        let mut opening = Self::NULL;
        opening.bft_info.0.copy_from_slice(&bytes[..BFT_INFO_SIZE]);
        opening.signer_bitmap.copy_from_slice(&bytes[BFT_INFO_SIZE..BFT_INFO_SIZE + SIGNER_BITMAP_LEN]);
        opening.digest.copy_from_slice(&bytes[BFT_INFO_SIZE + SIGNER_BITMAP_LEN..]);
        opening
    }

    /// Whether this opens the null pointer: a null `bft_info`, nobody signed, and a zero digest.
    /// A null pointer's terminator is zero, and a non-null pointer's `S` is a hash, zero only by a
    /// preimage of zero.
    pub fn is_null(&self) -> bool {
        *self == Self::NULL
    }
}

/// Compute the commitment for the active upgrade. From FeaturenetUpgrade6
/// the caller supplies the branch's already extended certificate root. Failing
/// to supply it must never fall back to the previous commitment.
pub fn block_commitments_at(
    network: &Network,
    height: block::Height,
    history_tree_root: &ChainHistoryMmrRootHash,
    auth_data_root: &AuthDataRoot,
    fat_pointer: &FatPointerToTFC,
    pointer_history_root: Option<[u8; 32]>,
) -> Result<ChainHistoryBlockTxAuthCommitmentHash, CommitmentError> {
    if block::fat_pointer_history::active(network, height) != pointer_history_root.is_some() {
        return Err(CommitmentError::InvalidPointerHistory);
    }
    Ok(if let Some(root) = pointer_history_root {
        ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
            history_tree_root,
            auth_data_root,
            &block::fat_pointer_history::crosslink(&root),
        )
    } else {
        block_commitments_from_opening(
            network,
            height,
            history_tree_root,
            auth_data_root,
            &FatPointerOpening::at(network, height, fat_pointer),
        )
    })
}

/// [`block_commitments_at`] below FeaturenetUpgrade6, from the [`FatPointerOpening`] of a block's
/// pointer rather than the pointer itself.
pub fn block_commitments_from_opening(
    network: &Network,
    height: block::Height,
    history_tree_root: &ChainHistoryMmrRootHash,
    auth_data_root: &AuthDataRoot,
    opening: &FatPointerOpening,
) -> ChainHistoryBlockTxAuthCommitmentHash {
    if beside_zip_244_at(network, height) && !opening.is_null() {
        let zip_244 = ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
            history_tree_root,
            auth_data_root,
            &[0; 32],
        );
        ChainHistoryBlockTxAuthCommitmentHash::from_zip_244_and_fat_pointer(
            &zip_244,
            &fat_pointer_commitment_from_parts(&opening.bft_info, &opening.signer_bitmap, &opening.digest),
        )
    } else {
        ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
            history_tree_root,
            auth_data_root,
            &opening.digest,
        )
    }
}

/// BLAKE2b-256 of the serialized fat pointer (`bft_info`, then its certificate),
/// or all zeroes for the null pointer.
///
/// The header serialization used for the block hash excludes the pointer (#417).
/// From FeaturenetUpgrade2 until FeaturenetUpgrade5, `hashBlockCommitments`
/// includes this digest in the Equihash input. Later non-null pointers use
/// [`fat_pointer_commitment`]. A null pointer keeps ZIP 244's zero terminator.
pub fn fat_pointer_digest(fat_pointer: &FatPointerToTFC) -> [u8; 32] {
    if *fat_pointer == FatPointerToTFC::null() {
        return [0; 32];
    }
    let mut bytes = Vec::new();
    fat_pointer
        .zcash_serialize(&mut bytes)
        .expect("serialization into a vec can't fail");
    blake2b_simd::Params::new()
        .hash_length(32)
        .personal(b"ZcashCLFatPtrHsh")
        .hash(&bytes)
        .as_bytes()
        .try_into()
        .expect("32 byte array")
}

/// The digest of `fat_pointer` that a block at `height` binds into `hashBlockCommitments`: from
/// `FeaturenetUpgrade2` on, [`fat_pointer_digest`]; before it, ZIP 244's zero terminator whatever
/// the pointer, so every earlier block keeps its commitment and its hash.
pub fn fat_pointer_digest_at(
    network: &Network,
    height: block::Height,
    fat_pointer: &FatPointerToTFC,
) -> [u8; 32] {
    use zcash_protocol::consensus::Parameters;

    if network.is_nu_active(
        zcash_protocol::consensus::NetworkUpgrade::FeaturenetUpgrade2,
        height.0.into(),
    ) {
        fat_pointer_digest(fat_pointer)
    } else {
        [0; 32]
    }
}

impl ToHex for &ChainHistoryBlockTxAuthCommitmentHash {
    fn encode_hex<T: FromIterator<char>>(&self) -> T {
        self.bytes_in_display_order().encode_hex()
    }

    fn encode_hex_upper<T: FromIterator<char>>(&self) -> T {
        self.bytes_in_display_order().encode_hex_upper()
    }
}

impl ToHex for ChainHistoryBlockTxAuthCommitmentHash {
    fn encode_hex<T: FromIterator<char>>(&self) -> T {
        (&self).encode_hex()
    }

    fn encode_hex_upper<T: FromIterator<char>>(&self) -> T {
        (&self).encode_hex_upper()
    }
}

impl FromHex for ChainHistoryBlockTxAuthCommitmentHash {
    type Error = <[u8; 32] as FromHex>::Error;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        let mut hash = <[u8; 32]>::from_hex(hex)?;
        hash.reverse();

        Ok(hash.into())
    }
}

/// Errors that can occur when checking RootHash consensus rules.
///
/// Each error variant corresponds to a consensus rule, so enumerating
/// all possible verification failures enumerates the consensus rules we
/// implement, and ensures that we don't reject blocks or transactions
/// for a non-enumerated reason.
#[allow(missing_docs)]
#[derive(Error, Clone, Debug, PartialEq, Eq)]
pub enum CommitmentError {
    #[error(
        "invalid final sapling root: expected {:?}, actual: {:?}",
        hex::encode(expected),
        hex::encode(actual)
    )]
    InvalidFinalSaplingRoot {
        // TODO: are these fields a security risk? If so, open a ticket to remove
        // similar fields across Zebra
        expected: [u8; 32],
        actual: [u8; 32],
    },

    #[error("invalid chain history activation reserved block commitment: expected all zeroes, actual: {:?}",  hex::encode(actual))]
    InvalidChainHistoryActivationReserved { actual: [u8; 32] },

    #[error(
        "invalid chain history root: expected {:?}, actual: {:?}",
        hex::encode(expected),
        hex::encode(actual)
    )]
    InvalidChainHistoryRoot {
        expected: [u8; 32],
        actual: [u8; 32],
    },

    #[error(
        "invalid block commitment root: expected {:?}, actual: {:?}",
        hex::encode(expected),
        hex::encode(actual)
    )]
    InvalidChainHistoryBlockTxAuthCommitment {
        expected: [u8; 32],
        actual: [u8; 32],
    },

    #[error("missing required block height: block commitments can't be parsed without a block height, block hash: {block_hash:?}")]
    MissingBlockHeight { block_hash: block::Hash },

    #[error("provided bytes are not a valid sapling root")]
    InvalidSapingRootBytes,

    #[error("a block whose commitment cannot bind a fat pointer carries a non-null one")]
    FatPointerWithoutCommitment,

    #[error("the parent certificate history or cited TFC is not available yet")]
    UnavailablePointerHistory,

    #[error("invalid certificate history or signer bitmap")]
    InvalidPointerHistory,
}
