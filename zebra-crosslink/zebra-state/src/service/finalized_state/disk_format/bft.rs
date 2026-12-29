//! Disk format for the decided BFT chain.
//!
//! One row per BFT height in each of two column families: the block and the fat pointer that
//! names it. The roster is deliberately not
//! stored: it is recomputed from the bonds at each block's snapshot, so a node can never load a
//! validator set that disagrees with the votes, which travel by roster index.

use zcash_primitives::bft::{TFC, FatPointerToTFC, FAT_POINTER_LEN};

use crate::service::finalized_state::disk_format::{FromDisk, IntoDisk};

/// A BFT height, used as the key of every BFT column family. Big-endian so a range scan walks
/// the chain in order.
pub use zcash_primitives::bft::BftHeight;

impl IntoDisk for BftHeight {
    type Bytes = [u8; 4];

    fn as_bytes(&self) -> Self::Bytes {
        self.0.to_be_bytes()
    }
}

impl FromDisk for BftHeight {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        BftHeight(u32::from_be_bytes(bytes.as_ref().try_into().expect("BFT height is 4 bytes")))
    }
}

/// A TFC with its parent's signatures after it, as [`TFC::to_proposal_bytes`] writes it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredProposal(pub TFC);

impl IntoDisk for StoredProposal {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        self.0.to_proposal_bytes().expect("the TFC has its parent's signatures")
    }
}

impl FromDisk for StoredProposal {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        StoredProposal(
            TFC::read_proposal(bytes.as_ref())
                .expect("deserialization format should match the serialization format used by IntoDisk"),
        )
    }
}

/// The fat pointer naming a decided TFC, in its network serialization.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredFatPointer(pub FatPointerToTFC);

impl IntoDisk for StoredFatPointer {
    type Bytes = Vec<u8>;

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = Vec::new();
        self.0.zcash_serialize(&mut bytes).expect("a fat pointer serializes");
        bytes
    }
}

impl FromDisk for StoredFatPointer {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        StoredFatPointer(
            FatPointerToTFC::zcash_deserialize(bytes.as_ref())
                .expect("deserialization format should match the serialization format used by IntoDisk"),
        )
    }
}

/// The key of a certificate's signatures: [`FatPointerToTFC::vote_and_signers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CertificateKey(pub [u8; FAT_POINTER_LEN]);

impl IntoDisk for CertificateKey {
    type Bytes = [u8; FAT_POINTER_LEN];

    fn as_bytes(&self) -> Self::Bytes {
        self.0
    }
}

impl FromDisk for CertificateKey {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        CertificateKey(bytes.as_ref().try_into().expect("a certificate key is 60 bytes"))
    }
}

/// The key of a conflicting certificate this node keeps: the BFT height, then the block the
/// certificate is for. Heights sort first, big-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BftConflictKey {
    pub height: u32,
    pub other: [u8; 32],
}

impl IntoDisk for BftConflictKey {
    type Bytes = [u8; 36];

    fn as_bytes(&self) -> Self::Bytes {
        let mut bytes = [0; 36];
        bytes[..4].copy_from_slice(&self.height.to_be_bytes());
        bytes[4..].copy_from_slice(&self.other);
        bytes
    }
}

impl FromDisk for BftConflictKey {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        BftConflictKey {
            height: u32::from_be_bytes(bytes[..4].try_into().expect("a conflict key is 36 bytes")),
            other: bytes[4..36].try_into().expect("a conflict key is 36 bytes"),
        }
    }
}
