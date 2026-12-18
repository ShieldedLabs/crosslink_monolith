//! The certificate tree: one leaf per trailing finality certificate, in BFT-height order, in a
//! fixed-depth Merkle tree whose unused leaves are zero. The recursive proof's public output is
//! this tree's size and root.

use std::sync::OnceLock;

use ff::Field;

use crate::hash::{f_to_bytes, h2, F};

pub const TREE_DEPTH: usize = 32;

pub fn empty(level: usize) -> F {
    static EMPTY: OnceLock<Vec<F>> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let mut e = vec![F::ZERO];
        for l in 0..TREE_DEPTH {
            e.push(h2(e[l], e[l]));
        }
        e
    })[level]
}

/// `levels[l][i]` is the node over leaves `[i << l, (i + 1) << l)`, kept only once all of them exist.
#[derive(Clone, Default)]
pub struct CertTree {
    levels: Vec<Vec<F>>,
}

impl CertTree {
    pub fn from_leaves(leaves: &[F]) -> Self {
        let mut tree = CertTree::default();
        for leaf in leaves {
            tree.push(*leaf);
        }
        tree
    }

    pub fn len(&self) -> u64 {
        self.levels.first().map_or(0, |l| l.len() as u64)
    }

    pub fn leaves(&self) -> &[F] {
        self.levels.first().map_or(&[], |l| &l[..])
    }

    /// Every node a serving node keeps to answer range proofs: about two hashes per leaf.
    pub fn encode(&self, out: &mut Vec<u8>) {
        for level in &self.levels {
            for node in level {
                out.extend_from_slice(&f_to_bytes(node));
            }
        }
    }

    pub fn push(&mut self, leaf: F) {
        if self.levels.is_empty() {
            self.levels.push(Vec::new());
        }
        let mut idx = self.levels[0].len();
        self.levels[0].push(leaf);
        let mut l = 0;
        while idx & 1 == 1 {
            let node = h2(self.levels[l][idx - 1], self.levels[l][idx]);
            l += 1;
            idx >>= 1;
            if self.levels.len() == l {
                self.levels.push(Vec::new());
            }
            self.levels[l].push(node);
        }
    }

    /// The node at `(level, idx)` of the tree as it stood with only its first `n` leaves.
    pub fn node_as_of(&self, level: usize, idx: u64, n: u64) -> F {
        let lo = idx << level;
        let hi = lo + (1u64 << level);
        if lo >= n {
            return empty(level);
        }
        if hi <= n {
            return self.levels[level][idx as usize];
        }
        h2(self.node_as_of(level - 1, 2 * idx, n), self.node_as_of(level - 1, 2 * idx + 1, n))
    }

    pub fn root_as_of(&self, n: u64) -> F {
        assert!(n <= self.len());
        self.node_as_of(TREE_DEPTH, 0, n)
    }

    /// The hashes a verifier lacks to rebuild the root from leaves `[a, b)`, in `range_root`'s order.
    pub fn range_proof(&self, a: u64, b: u64, n: u64) -> Vec<F> {
        let mut out = Vec::new();
        self.range_walk(TREE_DEPTH, 0, a, b, n, &mut out);
        out
    }

    fn range_walk(&self, level: usize, idx: u64, a: u64, b: u64, n: u64, out: &mut Vec<F>) {
        let lo = idx << level;
        let hi = lo + (1u64 << level);
        if hi <= a || lo >= b {
            out.push(self.node_as_of(level, idx, n));
        } else if level > 0 {
            self.range_walk(level - 1, 2 * idx, a, b, n, out);
            self.range_walk(level - 1, 2 * idx + 1, a, b, n, out);
        }
    }
}

/// The root implied by `leaves` sitting at `[a, a + leaves.len())` and the proof's hashes for
/// everything else. `None` unless the proof holds exactly the hashes the walk needs.
pub fn range_root(leaves: &[F], a: u64, proof: &[F]) -> Option<F> {
    let b = a.checked_add(leaves.len() as u64)?;
    if leaves.is_empty() || b > 1u64 << TREE_DEPTH {
        return None;
    }
    let mut at = 0;
    let root = range_fold(TREE_DEPTH, 0, a, b, leaves, proof, &mut at)?;
    (at == proof.len()).then_some(root)
}

fn range_fold(level: usize, idx: u64, a: u64, b: u64, leaves: &[F], proof: &[F], at: &mut usize) -> Option<F> {
    let lo = idx << level;
    let hi = lo + (1u64 << level);
    if hi <= a || lo >= b {
        let node = *proof.get(*at)?;
        *at += 1;
        return Some(node);
    }
    if level == 0 {
        return Some(leaves[(lo - a) as usize]);
    }
    let left = range_fold(level - 1, 2 * idx, a, b, leaves, proof, at)?;
    let right = range_fold(level - 1, 2 * idx + 1, a, b, leaves, proof, at)?;
    Some(h2(left, right))
}
