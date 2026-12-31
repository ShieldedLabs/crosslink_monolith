//! The list of certificates that a chain's proof is of, as whoever checks the proof computes it from
//! its own ledger. The proofs themselves are `recursion-vm`'s.
#![forbid(unsafe_code)]

use pq_statement::compact::{STATEMENT, decode};
use pq_statement::{Context, Statement};
use std::fmt;

pub use pq_statement::Hash;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}

/// `n` as the guest carries a count: `x^n` in GF(2^64), in a cell of 16 bytes.
fn count(n: usize) -> [u8; 16] {
    let power = (0..n).fold(1u64, |power, _| power << 1 ^ (power >> 63) * 0x1b);
    u128::from(power).to_le_bytes()
}

/// The digest of the signer bitmap over `width` seats from `start`, a tree of the same shape as the roster's.
pub fn bitmap_digest(context: &Context, start: u16, width: u16) -> Hash {
    if width == 1 {
        return keccak256::hash(&u128::from(context.selected(start)).to_le_bytes());
    }
    let half = width / 2;
    let (left, right) = (bitmap_digest(context, start, half), bitmap_digest(context, start + half, half));
    keccak256::hash_pair(&left, &right)
}

/// What a chain's list holds for one certificate: the hash of its vote, roster, signer bitmap and
/// seat count.
pub fn line_of(statement: &Statement) -> Result<Hash, Error> {
    let context = &statement.context;
    context.check().map_err(Error)?;
    let width = context.seats.next_power_of_two();
    let mut data = [context.vote.identity(), statement.roster, bitmap_digest(context, 0, width)].concat();
    data.extend(count(width.into()));
    data.extend(count(usize::from(width) + usize::from(context.seats)));
    Ok(keccak256::hash(&data))
}

/// [`line_of`] a statement in its wire form.
pub fn line(statement: &[u8; STATEMENT]) -> Result<Hash, Error> {
    line_of(&decode(statement).map_err(Error)?)
}

/// A Merkle list that only grows, held as the roots of its full subtrees. Bit `h` of the length says
/// whether there is one of `2^h` lines, and the largest come first in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    len: u32,
    roots: [Hash; 32],
}

impl List {
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u32 {
        self.len
    }

    /// The roots of the full subtrees by height, zero for those the length leaves out.
    pub fn roots(&self) -> &[Hash; 32] {
        &self.roots
    }

    /// The list with this length and these roots, whatever they are of.
    pub fn from_parts(len: u32, roots: [Hash; 32]) -> Self {
        Self { len, roots }
    }

    pub fn push(&mut self, line: Hash) -> Result<(), Error> {
        self.push_subtree(0, line)
    }

    /// Add `2^height` lines by the root of their subtree, for a list that ends where one starts.
    pub fn push_subtree(&mut self, height: u32, mut root: Hash) -> Result<(), Error> {
        if height >= 32 || !self.len.is_multiple_of(1 << height) {
            return Err(Error("the list does not end at a subtree of this height"));
        }
        let len = self.len.checked_add(1 << height).ok_or(Error("list too long"))?;
        let mut h = height as usize;
        while self.len >> h & 1 == 1 {
            root = keccak256::hash_pair(&self.roots[h], &root);
            self.roots[h] = [0; 32];
            h += 1;
        }
        self.roots[h] = root;
        self.len = len;
        Ok(())
    }

    /// The public part of a chain's proof.
    pub fn commitment(&self) -> Hash {
        let mut data = u128::from(self.len).to_le_bytes().to_vec();
        data.extend_from_slice(self.roots.as_flattened());
        keccak256::hash(&data)
    }
}

/// Lines in a block, whose root [`List::push_subtree`] takes at [`BLOCK_HEIGHT`].
pub const BLOCK: usize = 1 << BLOCK_HEIGHT;
pub const BLOCK_HEIGHT: u32 = 10;

/// The root of a full block.
pub fn block_root(lines: &[Hash; BLOCK]) -> Hash {
    let mut level = lines.to_vec();
    while level.len() > 1 {
        level = level.as_chunks::<2>().0.iter().map(|[left, right]| keccak256::hash_pair(left, right)).collect();
    }
    level[0]
}
