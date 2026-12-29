//! A list of certificates and the one proof that each of them has a quorum.

use super::*;
use pq_statement::Statement;

/// What a chain's list holds for one certificate: the hash of its vote, roster, signer bitmap and
/// seat count. Whoever checks a chain takes all of them from its own ledger.
pub fn line(st: &Statement) -> Result<Hash> {
    let root = quorum::root(st)?;
    let mut data = [root.claim.vote, st.roster, root.bitmap].concat();
    data.extend(cells::cell_bytes([
        cells::count(root.width),
        cells::count(root.claim.end),
    ]));
    Ok(keccak256::hash(&data))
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

    /// The list with this length and these roots, as sent by a peer.
    pub fn from_parts(len: u32, roots: [Hash; 32]) -> Self {
        Self { len, roots }
    }

    pub fn push(&mut self, line: Hash) -> Result<()> {
        self.push_subtree(0, line)
    }

    /// Add `2^height` lines by the root of their subtree, for a list that ends where one starts.
    pub fn push_subtree(&mut self, height: u32, mut root: Hash) -> Result<()> {
        ensure!(
            height < 32 && self.len.is_multiple_of(1 << height),
            "the list does not end at a subtree of this height"
        );
        let len = self.len.checked_add(1 << height).context("list too long")?;
        let mut h = height as usize;
        while self.len >> h & 1 == 1 {
            root = keccak256::hash(&[self.roots[h], root].concat());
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

pub(crate) fn claim(commitment: Hash) -> Claim {
    Claim {
        kind: Kind::Chain,
        vote: [0; 32],
        end: 0,
        digest: commitment,
    }
}

/// Check that every line of the list with this commitment is a certificate with a quorum.
pub fn verify_chain(commitment: Hash, proof: &[u8]) -> Result<()> {
    claim(commitment).verify(proof)?;
    Ok(())
}

/// A list of certificates with its proof.
#[derive(Clone, Debug)]
pub struct Chain {
    pub list: List,
    pub proof: Vec<u8>,
}

impl Chain {
    /// The chain with one more certificate, from the proof of its quorum. No chain before it starts a new one.
    pub fn extend(before: Option<&Chain>, st: &Statement, quorum: &[u8]) -> Result<Chain> {
        let mut children = vec![quorum::root(st)?.claim.verify(quorum)?];
        let old = match before {
            Some(chain) => {
                children.push(claim(chain.list.commitment()).verify(&chain.proof)?);
                chain.list.clone()
            }
            None => List::default(),
        };
        let mut list = old.clone();
        list.push(line(st)?)?;
        let proof = step(&old, st, &list, children)?.prove()?;
        Ok(Chain { list, proof })
    }
}

/// The children are the proof of the new line's quorum and, unless `old` is empty, the proof of `old`.
pub(crate) fn step(old: &List, st: &Statement, new: &List, children: Vec<Child>) -> Result<Job> {
    let root = quorum::root(st)?;
    let mut h = Hints::default();
    h.cells("line_vote", hash_to_scalars(&root.claim.vote).to_vec());
    h.cells("line_roster", hash_to_scalars(&st.roster).to_vec());
    h.cells("line_bitmap", hash_to_scalars(&root.bitmap).to_vec());
    h.cells("line_width", vec![cells::count(root.width)]);
    h.cells("line_end", vec![cells::count(root.claim.end)]);
    let mut cells = vec![F192::new(old.len.into(), 0, 0)];
    cells.extend(old.roots.iter().flat_map(hash_to_scalars));
    h.cells("list", cells);
    h.push("list_bits", (0..32).map(|i| u64::from(old.len >> i & 1)));
    Ok(Job {
        claim: claim(new.commitment()),
        hints: h,
        children,
    })
}
