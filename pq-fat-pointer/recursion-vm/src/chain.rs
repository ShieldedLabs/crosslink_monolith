//! A list of certificates and the one proof that each of them has a quorum.

use super::*;
use pq_statement::Statement;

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
    let mut cells = vec![F192::new(old.len().into(), 0, 0)];
    cells.extend(old.roots().iter().flat_map(hash_to_scalars));
    h.cells("list", cells);
    h.push("list_bits", (0..32).map(|i| u64::from(old.len() >> i & 1)));
    Ok(Job {
        claim: claim(new.commitment()),
        hints: h,
        children,
    })
}
