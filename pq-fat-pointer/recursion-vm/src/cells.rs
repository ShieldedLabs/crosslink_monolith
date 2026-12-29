//! Field-element encodings shared by the host and the guest.

use primitives::field::{F192, g_pow};

/// A count as the guest carries it: in the exponent, `g^n`.
pub(super) fn count(n: usize) -> F192 {
    F192::from(g_pow(n))
}

/// A run of cells as the byte string the hash takes: each cell's two low limbs little-endian, which is the order the
/// VM's hash instruction reads a memory cell in. A cell's top limb is zero.
pub(super) fn cell_bytes(cells: impl IntoIterator<Item = F192>) -> Vec<u8> {
    cells
        .into_iter()
        .flat_map(|cell| {
            assert_eq!(cell.c2, 0, "a hashed cell's top limb is zero");
            [cell.c0, cell.c1]
        })
        .flat_map(u64::to_le_bytes)
        .collect()
}

/// Words as the bytes they fill, 24 each, three limbs little-endian, zero-padded to whole cells: how the statement
/// hashes its deferred words (`pack_pair` in the guest).
pub(super) fn word_bytes(words: impl IntoIterator<Item = F192>) -> Vec<u8> {
    let mut bytes: Vec<u8> = words
        .into_iter()
        .flat_map(F192::to_limbs)
        .flat_map(u64::to_le_bytes)
        .collect();
    bytes.resize(bytes.len().next_multiple_of(16), 0);
    bytes
}

pub(super) fn pack_bytes(bytes: &[u8]) -> Vec<F192> {
    assert!(bytes.len().is_multiple_of(16));
    bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| {
            F192::new(
                u64::from_le_bytes(b[..8].try_into().unwrap()),
                u64::from_le_bytes(b[8..].try_into().unwrap()),
                0,
            )
        })
        .collect()
}
