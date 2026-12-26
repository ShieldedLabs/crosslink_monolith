//! Merkle hashing, and a query's whole path.

use crate::field::K;
use crate::hash::Digest;

pub fn hash_pair(left: &[u8], right: &[u8]) -> Digest {
    let mut left_word = [0; 32];
    let mut right_word = [0; 32];
    left_word.copy_from_slice(left);
    right_word.copy_from_slice(right);
    Digest(compact::whir_parent(left_word, right_word))
}

pub(crate) fn hash_leaf(image: &[K]) -> Digest {
    let bytes = leaf_bytes(image);
    Digest(match compact::whir_leaf(&bytes) {
        Some(value) => value,
        None => proof_hash::leaf(&bytes),
    })
}

fn append_word(bytes: &mut Vec<u8>, word: [u8; 8]) {
    let mut i = 0;
    while i < 8 {
        bytes.push(word[i]);
        i += 1;
    }
}

fn leaf_bytes(image: &[K]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(image.len() * 8);
    let mut i = 0;
    while i < image.len() {
        append_word(&mut bytes, image[i].to_bytes());
        i += 1;
    }
    bytes
}

/// One query's whole path, as a walk of an opening rebuilds it ([`crate::Read`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MerklePath {
    pub leaf_index: u64,
    /// The whole leaf image, its zero prefix included.
    pub leaf: Vec<K>,
    /// Bottom level first.
    pub siblings: Vec<[u8; 32]>,
}
