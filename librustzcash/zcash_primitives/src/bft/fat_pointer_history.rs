//! Branch-local Merkle history of cited certificates (#418).
//!
//! The path to the rightmost leaf is also a frontier. Appending carries through
//! its occupied left siblings and retains all larger subtrees. This keeps the
//! latest certificate available for checking repeated citations after restart.

use std::sync::LazyLock;
use std::vec::Vec;

use super::{Certificate, FatPointerToTFC, SIGNER_BITMAP_LEN};

#[cfg(test)]
mod tests;

/// A TFC has a 32-bit chain index. A branch can cite each index at most once.
pub const DEPTH: usize = 32;
type Digest = [u8; 32];

/// The two histories share a leaf encoding but have separate internal hash domains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Distinct citations in increasing order on this PoW branch.
    Pow,
    /// Each decided TFC's immediate predecessor certificate, in order.
    Bft,
}

fn hash(personal: &[u8; 16], parts: &[&[u8]]) -> Digest {
    let mut state = blake2b_simd::Params::new()
        .hash_length(32)
        .personal(personal)
        .to_state();
    for part in parts {
        state.update(part);
    }
    state
        .finalize()
        .as_bytes()
        .try_into()
        .expect("32-byte hash")
}

impl Layer {
    fn node(self, left: &Digest, right: &Digest) -> Digest {
        let personal = match self {
            Self::Pow => b"ZcashCLPoWFPNode",
            Self::Bft => b"ZcashCLBFTFPNode",
        };
        hash(personal, &[left, right])
    }

    fn empty_roots(self) -> &'static [Digest; DEPTH + 1] {
        fn build(layer: Layer) -> [Digest; DEPTH + 1] {
            let mut roots = [[0; 32]; DEPTH + 1];
            for i in 0..DEPTH {
                roots[i + 1] = layer.node(&roots[i], &roots[i]);
            }
            roots
        }
        static POW: LazyLock<[Digest; DEPTH + 1]> = LazyLock::new(|| build(Layer::Pow));
        static BFT: LazyLock<[Digest; DEPTH + 1]> = LazyLock::new(|| build(Layer::Bft));
        match self {
            Self::Pow => &POW,
            Self::Bft => &BFT,
        }
    }
}

/// The canonical opening of one occupied leaf. Bytes 0..44 are the exact vote
/// template, including the precommit bit in the round word. Next come the
/// little-endian seat bitmap, 32 bytes of which a certificate fills the first
/// [`SIGNER_BITMAP_LEN`], and the ordered signature digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaf([u8; 108]);

impl Leaf {
    /// The leaf of a cited pointer. Its certificate names its signers by their seats in the
    /// *cited height's* ordered voting roster. The caller separately validates the quorum and
    /// signatures.
    pub fn from_pointer(pointer: &FatPointerToTFC) -> Option<Self> {
        let mut bitmap = [0; 32];
        bitmap[..SIGNER_BITMAP_LEN].copy_from_slice(pointer.certificate.signer_bitmap());
        let mut bytes = [0; 108];
        bytes[..44].copy_from_slice(&pointer.vote_for_block_without_finalizer_public_key);
        bytes[44..76].copy_from_slice(&bitmap);
        bytes[76..].copy_from_slice(&pointer.certificate.signatures_digest());
        Self::from_bytes(bytes)
    }

    /// Rebuild a previously checked leaf from a local backup of an admitted block, whose
    /// cached bitmap must be the pointer's. This does not authenticate signers. Check the full
    /// pointer and the header commitment too.
    pub fn from_cached_bitmap(pointer: &FatPointerToTFC, bitmap: Digest) -> Option<Self> {
        let leaf = Self::from_pointer(pointer)?;
        (leaf.bitmap() == bitmap).then_some(leaf)
    }

    /// Parse an opening. This checks its structure only.
    pub fn from_bytes(bytes: [u8; 108]) -> Option<Self> {
        let leaf = Self(bytes);
        let word = u32::from_le_bytes(bytes[40..44].try_into().ok()?);
        let unsigned = bytes[44..76] == [0; 32];
        if bytes[..32] == [0; 32] || bytes[36..40] != [0; 4] || word >> 31 != 1 {
            return None;
        }
        if unsigned != (leaf.height() == 0)
            || (unsigned
                && (word != 1 << 31
                    || bytes[76..] != Certificate::EMPTY.signatures_digest()))
        {
            return None;
        }
        Some(leaf)
    }

    /// Voting positions in little-endian bit order.
    pub fn bitmap(&self) -> Digest {
        self.0[44..76].try_into().expect("fixed bitmap")
    }

    /// The exact hash preimage.
    pub fn bytes(&self) -> &[u8; 108] {
        &self.0
    }

    /// The cited TFC's zero-based height.
    pub fn height(&self) -> u32 {
        u32::from_le_bytes(self.0[32..36].try_into().expect("four bytes"))
    }

    /// One leaf per certificate, independent of any auxiliary proof.
    pub fn digest(&self) -> Digest {
        hash(b"ZcashCLFPLeafV01", &[&self.0])
    }
}

/// Constant-space state for one branch. Every unoccupied right subtree has the
/// canonical empty hash at its level. The path stores only occupied left siblings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    layer: Layer,
    count: u64,
    last: Option<Leaf>,
    left: [Digest; DEPTH],
}

impl History {
    /// No citations have been recorded yet.
    pub fn new(layer: Layer) -> Self {
        Self {
            layer,
            count: 0,
            last: None,
            left: [[0; 32]; DEPTH],
        }
    }

    /// Number of occupied leaves. This is not the last cited height plus one
    /// when citations skip heights.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// The latest committed certificate opening.
    pub fn last(&self) -> Option<&Leaf> {
        self.last.as_ref()
    }

    /// Extend this branch. A repeated PoW citation must match exactly. A null
    /// citation is legal only before the first certificate. BFT has no skips.
    /// An invalid extension leaves the frontier unchanged.
    pub fn extend(&mut self, next: Option<Leaf>) -> Result<(), InvalidExtension> {
        let Some(next) = next else {
            return self.last.is_none().then_some(()).ok_or(InvalidExtension);
        };
        if let Some(last) = self.last() {
            if self.layer == Layer::Pow && last == &next {
                return Ok(());
            }
            if next.0[..32] == last.0[..32]
                || next.height() <= last.height()
                || (self.layer == Layer::Bft && last.height().checked_add(1) != Some(next.height()))
                || self.count == 1_u64 << DEPTH
            {
                return Err(InvalidExtension);
            }
            let carry = self.count.trailing_zeros() as usize;
            let mut subtree = last.digest();
            for sibling in &mut self.left[..carry] {
                subtree = self.layer.node(sibling, &subtree);
                *sibling = [0; 32];
            }
            self.left[carry] = subtree;
        }
        self.count += 1;
        self.last = Some(next);
        Ok(())
    }

    /// Padded Merkle root, including the most recent citation.
    pub fn root(&self) -> Digest {
        let empty = self.layer.empty_roots();
        let Some(last) = self.last() else {
            return empty[DEPTH];
        };
        let index = self.count - 1;
        let mut node = last.digest();
        for (level, sibling) in self.left.iter().enumerate() {
            node = if index & (1 << level) == 0 {
                self.layer.node(&node, &empty[level])
            } else {
                self.layer.node(sibling, &node)
            };
        }
        node
    }

    /// The occupied left siblings of the newest leaf, lowest first: what [`root_from_path`] needs
    /// beside that leaf to rebuild [`Self::root`]. Empty before the first leaf.
    pub fn path(&self) -> Vec<Digest> {
        let index = self.count.saturating_sub(1);
        (0..DEPTH).filter(|&level| (index >> level) & 1 == 1).map(|level| self.left[level]).collect()
    }

    /// Compact local checkpoint. The count determines exactly which siblings
    /// follow the last leaf. No wire or consensus rule depends on this encoding.
    pub fn checkpoint(&self) -> Vec<u8> {
        let mut bytes = self.count.to_le_bytes().to_vec();
        if let Some(last) = self.last() {
            bytes.extend_from_slice(last.bytes());
            for (level, sibling) in self.left.iter().enumerate() {
                if (self.count - 1) & (1 << level) != 0 {
                    bytes.extend_from_slice(sibling);
                }
            }
        }
        bytes
    }

    /// Reconstruct the frontier and check it against a separately stored root.
    pub fn restore(layer: Layer, mut bytes: &[u8], expected: Digest) -> Option<Self> {
        fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
            let (part, rest) = bytes.split_first_chunk::<N>()?;
            *bytes = rest;
            Some(*part)
        }
        let mut tree = Self::new(layer);
        tree.count = u64::from_le_bytes(take(&mut bytes)?);
        if tree.count > 1_u64 << DEPTH {
            return None;
        }
        if tree.count != 0 {
            let leaf = Leaf::from_bytes(take(&mut bytes)?)?;
            if tree.count > u64::from(leaf.height()) + 1 {
                return None;
            }
            tree.last = Some(leaf);
            for (level, sibling) in tree.left.iter_mut().enumerate() {
                if (tree.count - 1) & (1 << level) != 0 {
                    *sibling = take(&mut bytes)?;
                }
            }
        }
        (bytes.is_empty() && tree.root() == expected).then_some(tree)
    }
}

/// The root of the history whose newest leaf is `leaf` at `index`, with `path` its occupied left
/// siblings ([`History::path`]). `None` unless `path` has exactly the siblings `index` has. For one
/// root and index, no second leaf or path can be found that gives the same root.
pub fn root_from_path(layer: Layer, index: u32, leaf: &Leaf, path: &[Digest]) -> Option<Digest> {
    if path.len() != index.count_ones() as usize {
        return None;
    }
    let mut siblings = path.iter();
    let mut node = leaf.digest();
    for (level, empty) in layer.empty_roots()[..DEPTH].iter().enumerate() {
        node = if index & (1 << level) == 0 {
            layer.node(&node, empty)
        } else {
            layer.node(siblings.next()?, &node)
        };
    }
    Some(node)
}

/// A repeated citation changed, the history went backwards or a BFT link skipped a height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidExtension;

/// The ZIP 244 extension commits to the PoW history and its own zero terminator.
pub fn crosslink(root: &Digest) -> Digest {
    hash(b"ZcashCLHistoryV1", &[root, &[0; 32]])
}
