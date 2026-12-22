//! Full Merkle verification inside the parent. A fixed switch network
//! sorts private positions and restores the original order after folding.
//! At each level, equal parent positions are consecutive. Equating both
//! inputs to each shared parent and the repeated rows makes the witness
//! serializable even without assuming collision resistance.
use super::*;
use hash::{Block, H};
use transcript::Reader;

struct Switch<'a> {
    a: usize,
    b: usize,
    swap: W<'a>,
}

impl<'a> Switch<'a> {
    fn apply(&self, v: &mut [W<'a>]) {
        let delta = self.swap * (v[self.a] + v[self.b]);
        v[self.a] = v[self.a] + delta;
        v[self.b] = v[self.b] + delta;
    }
}

/// Only swap advice is private. The bit constraints make each switch
/// an actual permutation. Its caller constrains the desired output order.
fn network<'a>(
    b: &'a Builder,
    padding: u64,
    q: &[W<'a>],
) -> (Vec<W<'a>>, Vec<usize>, Vec<Switch<'a>>) {
    let n = q.len().next_power_of_two();
    let mut sorted = q.to_vec();
    sorted.resize(n, b.num(padding));
    let mut permutation: Vec<_> = (0..n).collect();
    let mut switches = Vec::new();
    let mut k = 2;
    while k <= n {
        let mut j = k / 2;
        while j != 0 {
            for i in 0..n {
                let next = i ^ j;
                if next <= i {
                    continue;
                }
                let x = sorted[i].base();
                let y = sorted[next].base();
                let swap = if i & k == 0 { x > y } else { x < y };
                if swap {
                    permutation.swap(i, next);
                }
                let switch = Switch {
                    a: i,
                    b: next,
                    swap: b.bit(swap),
                };
                switch.apply(&mut sorted);
                switches.push(switch);
            }
            j /= 2;
        }
        k *= 2;
    }
    (sorted, permutation, switches)
}

/// The first padding slots must all contain zero. Deleting them leaves
/// exactly the input multiset even if a real key also projects to zero.
pub(super) fn permute_keys<'a>(b: &'a Builder, keys: &[W<'a>]) -> Vec<W<'a>> {
    let (sorted, _, _) = network(b, 0, keys);
    let (padding, retained) = sorted.split_at(sorted.len() - keys.len());
    for &x in padding {
        x.is_zero();
    }
    retained.to_vec()
}

struct Row<'a> {
    bits: Vec<W<'a>>,
    leaf: Vec<W<'a>>,
    pairs: Vec<Block<'a>>,
}

fn bits<'a>(b: &'a Builder, x: W<'a>, depth: usize) -> Vec<W<'a>> {
    let bits: Vec<_> = (0..depth).map(|i| b.bit(x.base() >> i & 1 != 0)).collect();
    x.equal(b.pack(&bits));
    bits
}

fn neighbours<'a>(b: &'a Builder, left: &Row<'a>, right: &Row<'a>) {
    // same denotes equal prefixes above j. At most one iteration has
    // a first different bit, so a nonzero comparison cannot cancel.
    let mut same = b.one();
    let mut greater = b.zero();
    for j in (0..left.bits.len()).rev() {
        for (&x, &y) in left.pairs[j].iter().zip(&right.pairs[j]) {
            b.gate(same, x + y, b.zero());
        }
        let different = same * (left.bits[j] + right.bits[j]);
        greater = greater + different * left.bits[j];
        same = same + different;
    }
    greater.is_zero();
    for (&x, &y) in left.leaf.iter().zip(&right.leaf) {
        b.gate(same, x + y, b.zero());
    }
}

pub(super) fn authenticate<'a>(
    t: &mut Reader<'a, '_>,
    root: H<'a>,
    depth: usize,
    positions: &[W<'a>],
    row_words: usize,
    first: bool,
    folds: &[W<'a>],
) -> Result<Vec<W<'a>>> {
    let b = t.b;
    let n = positions.len();
    let width = (if first { 1 } else { 3 }) << folds.len();
    assert!(n > 0 && row_words <= width && width % 8 == 0);
    let paths = t.openings(n, row_words, depth)?;
    let (sorted, permutation, switches) = network(b, 1 << depth, positions);
    let mut folded = Vec::with_capacity(sorted.len());
    let mut previous = None;
    for i in 0..n {
        let q = sorted[i];
        // All n retained positions are in range. This excludes the sentinel.
        let bits = bits(b, q, depth);
        let path = paths.map(|x| &x[permutation[i]]);
        if let Some(p) = path {
            ensure!(
                p.leaf_index == q.base() && p.leaf.len() == width && p.siblings.len() == depth,
                "inconsistent query advice"
            );
            ensure!(
                p.leaf[..width - row_words].iter().all(|v| v.0 == 0),
                "nonzero omitted lane"
            );
        }
        let mut leaf = vec![b.zero(); width - row_words];
        leaf.extend((width - row_words..width).map(|j| b.word(path.map_or(0, |p| p.leaf[j].0))));
        let mut x = hash::low(hash::keyed(&proof_hash::LEAF, leaf.as_chunks().0));
        let mut pairs = Vec::with_capacity(depth);
        for (j, &side) in bits.iter().enumerate() {
            let sibling = path
                .map_or([0; 4], |p| words(&p.siblings[j]))
                .map(|v| b.word(v));
            let delta: H<'_> = std::array::from_fn(|k| side * (x[k] + sibling[k]));
            let left = std::array::from_fn(|k| x[k] + delta[k]);
            let right = std::array::from_fn(|k| sibling[k] + delta[k]);
            let pair = hash::pair(left, right);
            x = hash::low(hash::keyed(&proof_hash::NODE, &[pair]));
            pairs.push(pair);
        }
        for (word, expected) in x.into_iter().zip(root) {
            word.equal(expected);
        }
        let lanes = if first {
            leaf.iter().rev().copied().collect()
        } else {
            leaf.as_chunks()
                .0
                .iter()
                .map(|&words| b.scalar(words))
                .collect()
        };
        folded.push(b.mle(lanes, folds));
        let row = Row { bits, leaf, pairs };
        if let Some(prev) = &previous {
            neighbours(b, prev, &row);
        }
        previous = Some(row);
    }
    folded.resize(sorted.len(), b.zero());
    for switch in switches.iter().rev() {
        switch.apply(&mut folded);
    }
    folded.truncate(n);
    Ok(folded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use verifier::{K, MerklePath, Read};

    const ORDER: [usize; 7] = [6, 3, 0, 1, 3, 5, 6];

    fn advice() -> (Read, [u8; 32]) {
        let leaves: Vec<_> = (0..8u64)
            .map(|i| [0, 0, i, 20 + i, 100 + i, i, 7 * i, 9])
            .collect();
        let mut levels: Vec<Vec<_>> = vec![
            leaves
                .iter()
                .map(|x| proof_hash::leaf(x.map(u64::to_le_bytes).as_flattened()))
                .collect(),
        ];
        for _ in 0..3 {
            let level = levels
                .last()
                .unwrap()
                .chunks_exact(2)
                .map(|p| proof_hash::hash_pair(&p[0], &p[1]))
                .collect();
            levels.push(level);
        }
        let paths = ORDER
            .iter()
            .map(|&i| MerklePath {
                leaf_index: i as u64,
                leaf: leaves[i].map(K).to_vec(),
                siblings: (0..3).map(|j| levels[j][(i >> j) ^ 1]).collect(),
            })
            .collect();
        (
            Read {
                scalars: vec![],
                openings: vec![paths],
            },
            levels[3][0],
        )
    }

    struct Tree {
        secret: Option<Read>,
        root: [u8; 32],
    }
    impl proof::Program for Tree {
        fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
            let root = hash::constant(b, &self.root);
            let mut r = Reader::new(b, self.secret.as_ref(), root, 0);
            let q = ORDER.map(|i| b.word(i as u64));
            // Select reversed lane 5, namely the original third word.
            let values = authenticate(&mut r, root, 3, &q, 6, true, &[b.one(), b.zero(), b.one()])?;
            for (i, word) in ORDER.into_iter().zip(values) {
                word.equal(b.num(i as u64));
            }
            r.finish()?;
            s.flush(b)
        }
    }

    #[test]
    fn private_sort_preserves_repetitions_order_and_padding() -> Result<()> {
        let (raw, root) = advice();
        let iv = Digest([155; 32]);
        let seed = Digest(root);
        let packet = proof::prove(
            &Tree {
                secret: Some(raw),
                root,
            },
            iv,
            seed,
        )?;
        proof::verify(&Tree { secret: None, root }, iv, seed, &packet)?;
        for j in 0..4 {
            let (mut r, _) = advice();
            let p = &mut r.openings[0][4];
            match j {
                0 => p.leaf[0] = K(7),
                1 => p.leaf[6] = K(777),
                2 => p.siblings[0][0] ^= 1,
                _ => p.siblings.swap(0, 1),
            }
            assert!(
                proof::prepare(
                    &Tree {
                        secret: Some(r),
                        root
                    },
                    arith::Mode::Witness
                )
                .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn neighbours_enforce_order_and_exact_overlap_without_hash_assumptions() {
        // Check equality of shared parent inputs directly, independently
        // of whether either input pair authenticates to a root.
        for good in [0, 1, 2, 3] {
            let b = Builder::new(arith::Mode::Witness);
            let row = |q| Row {
                bits: bits(&b, b.word(q), 3),
                leaf: vec![b.word(12); 8],
                pairs: vec![[b.word(0); 8]; 3],
            };
            let a = row(3);
            let mut r = row(if good == 1 { 2 } else { 3 });
            if good == 2 {
                r.leaf[7] = b.word(4);
            }
            if good == 3 {
                r.pairs[1][6] = b.word(4);
            }
            neighbours(&b, &a, &r);
            assert_eq!(b.take().is_ok(), good == 0);
        }
    }
}
