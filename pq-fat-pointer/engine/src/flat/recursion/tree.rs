//! The parent witnesses only the children's WHIR authentication trees.
//! Positions, folds, missing-sibling slots and expected roots are public.
//! Build the same layout with and without access to the paths.
use super::super::{
    Call, Circuit, F, F64, HashLayout, ProverState, Transcript, eq_table_serial, links, samples,
    wiring::{IO, Row},
    words,
};
use anyhow::{Result, ensure};
use proof_hash::{LEAF, NODE, flags};
use rayon::prelude::*;
use verifier::{MerklePath, RowChecks, WhirRequest};

type Cv = [u32; 8];

fn compression(cv: Cv, msg: [u64; 8], flags: u32) -> Call {
    let mut call = [0; 36];
    call[..8].copy_from_slice(&cv);
    for (dst, word) in call[8..24].as_chunks_mut::<2>().0.iter_mut().zip(msg) {
        *dst = [word as u32, (word >> 32) as u32];
    }
    // The full image fits in one chunk, with chunk counter zero.
    call[26] = 64;
    call[27] = flags;
    // Use the same accelerated implementation as the commitment.
    // The witness builder checks these eight output words again.
    let out = proof_hash::full_block(cv, msg, flags);
    call[28..].copy_from_slice(&out);
    call
}

fn output(call: &Call) -> Cv {
    *call.last_chunk().unwrap()
}

fn pack(cv: Cv) -> [u64; 4] {
    std::array::from_fn(|i| u64::from(cv[2 * i]) | u64::from(cv[2 * i + 1]) << 32)
}

struct Index {
    position: u64,
    call: usize,
    query: usize,
}

pub(super) struct Tree {
    request: WhirRequest,
    // Each distinct position gets one multi-block leaf hash. The same
    // start can occur several times in the original order of the queries.
    starts: Vec<usize>,
    leaf_calls: usize,
    skip: usize,
    leaf_key: Cv,
    // For each parent, the call indices of the left and right digests.
    // None denotes a sibling that appears nowhere on a sampled path.
    nodes: Vec<[Option<usize>; 2]>,
}

impl Tree {
    pub(super) fn build(
        request: WhirRequest,
        paths: Option<&[MerklePath]>,
    ) -> Result<(Self, Vec<Call>)> {
        let width = request.word_weights.len();
        let n = request.positions.len();
        ensure!(
            n > 0 && matches!(width, 48 | 64) && (1..=width).contains(&request.row_words),
            "invalid WHIR request"
        );
        if let Some(paths) = paths {
            ensure!(
                paths.len() == n
                    && paths.iter().zip(&request.positions).all(|(p, &q)| {
                        p.leaf_index == q
                            && p.leaf.len() == width
                            && p.siblings.len() == request.depth
                    }),
                "unexpected Merkle paths"
            );
        }
        // Full leading zero blocks have a public CV. A partial block's
        // leading zero words are constrained in the circuit below.
        let skip = (width - request.row_words) / 8;
        let mut leaf_key = proof_hash::words(&LEAF);
        for j in 0..skip {
            leaf_key = output(&compression(leaf_key, [0; 8], flags(j == 0, false)));
        }
        let mut order: Vec<_> = (0..n).collect();
        order.sort_unstable_by_key(|&i| request.positions[i]);
        let mut starts = vec![0; n];
        let mut calls = Vec::new();
        let mut level = Vec::new();
        let mut total = 0;
        let blocks = width / 8 - skip;
        for query in order {
            let position = request.positions[query];
            if let Some(last) = level
                .last()
                .filter(|last: &&Index| last.position == position)
            {
                starts[query] = last.call + 1 - blocks;
                continue;
            }
            starts[query] = total;
            if let Some(paths) = paths {
                let mut cv = leaf_key;
                for (j, block) in paths[query]
                    .leaf
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .enumerate()
                    .skip(skip)
                {
                    let call =
                        compression(cv, block.map(|k| k.0), flags(j == 0, j + 1 == width / 8));
                    cv = output(&call);
                    calls.push(call);
                }
            }
            total += blocks;
            level.push(Index {
                position,
                call: total - 1,
                query,
            });
        }
        let leaf_calls = total;
        let mut nodes = Vec::new();
        for depth in 0..request.depth {
            let mut next = Vec::with_capacity(level.len());
            let mut iter = level.into_iter().peekable();
            while let Some(Index {
                position,
                call,
                query,
            }) = iter.next()
            {
                let side = position as usize & 1;
                let mut children = [None; 2];
                children[side] = Some(call);
                children[1 - side] = iter
                    .next_if(|idx| idx.position == position ^ 1)
                    .map(|i| i.call);
                if let Some(paths) = paths {
                    let halves = children.map(|c| match c {
                        Some(i) => pack(output(&calls[i])),
                        None => words(&paths[query].siblings[depth]),
                    });
                    calls.push(compression(
                        proof_hash::words(&NODE),
                        *halves.as_flattened().first_chunk().unwrap(),
                        flags(true, true),
                    ));
                }
                nodes.push(children);
                next.push(Index {
                    position: position >> 1,
                    call: total,
                    query,
                });
                total += 1;
            }
            level = next;
        }
        ensure!(
            level.len() == 1 && level[0].position == 0,
            "invalid sampled positions"
        );
        if paths.is_some() {
            ensure!(
                calls.len() == total && pack(output(&calls[total - 1])) == request.root.words(),
                "invalid authentication trace"
            );
        }
        Ok((
            Self {
                request,
                starts,
                leaf_calls,
                skip,
                leaf_key,
                nodes,
            },
            calls,
        ))
    }

    fn len(&self) -> usize {
        self.leaf_calls + self.nodes.len()
    }

    fn equations(&self) -> usize {
        match &self.request.checks {
            RowChecks::Batched { .. } => 1,
            RowChecks::Individual(values) => values.len(),
        }
    }

    // x[i,j] = constant, or x[i,j] = x[earlier,14+k]. Apply a
    // different multilinear weight to each output equation. In this
    // binary field both ends of an equality have a plus sign.
    fn constraints(
        &self,
        rows: &[F],
        columns: &Row,
        checks: &[F],
        mut add: impl FnMut(usize, usize, F),
    ) -> F {
        let leaf_key = pack(self.leaf_key);
        let blocks = self.request.word_weights.len() / 8 - self.skip;
        let partial = (self.request.word_weights.len() - self.request.row_words) % 8;
        let node_key: [u64; 4] = words(&NODE);
        let mut rhs = F::ZERO;
        for (i, &rho) in rows.iter().enumerate() {
            let leaf = i < self.leaf_calls;
            let block = i % blocks;
            let start = !leaf || block == 0;
            let end = !leaf || block + 1 == blocks;
            let tag = flags(!leaf || (start && self.skip == 0), end);
            let key = if leaf { leaf_key } else { node_key };
            for j in 0..4 {
                let w = rho * columns[j];
                add(i, j, w);
                if start {
                    rhs += w.mul_base(F64(key[j]));
                } else {
                    add(i - 1, 14 + j, w);
                }
            }
            if leaf && start {
                for j in 0..partial {
                    add(i, 4 + j, rho * columns[4 + j]);
                }
            }
            if !leaf {
                for (side, child) in self.nodes[i - self.leaf_calls].iter().enumerate() {
                    if let Some(k) = *child {
                        for j in 0..4 {
                            let idx = 4 + 4 * side + j;
                            let w = rho * columns[idx];
                            add(i, idx, w);
                            add(k, 14 + j, w);
                        }
                    }
                }
            }
            add(i, 12, rho * columns[12]);
            let w = rho * columns[13];
            add(i, 13, w);
            rhs += w.mul_base(F64(64 | u64::from(tag) << 32));
        }
        let root = self.len() - 1;
        for (j, k) in self.request.root.words().into_iter().enumerate() {
            let w = rows[root] * columns[14 + j];
            add(root, 14 + j, w);
            rhs += w.mul_base(F64(k));
        }
        // The hash's own message words supply every WHIR row equation.
        // A repeated query contributes again, with its own coefficient.
        let mut row = |index: usize, w: F| {
            let first = self.starts[index];
            for (j, &coef) in self.request.word_weights[8 * self.skip..]
                .iter()
                .enumerate()
            {
                add(first + j / 8, 4 + j % 8, w * F::from(coef));
            }
        };
        match &self.request.checks {
            RowChecks::Batched { weights, value } => {
                rhs += checks[0] * F::from(*value);
                for (i, &w) in weights.iter().enumerate() {
                    row(i, checks[0] * F::from(w));
                }
            }
            RowChecks::Individual(values) => {
                for (i, (&w, &v)) in checks.iter().zip(values).enumerate() {
                    rhs += w * F::from(v);
                    row(i, w);
                }
            }
        }
        rhs
    }
}

pub(super) struct Forest(pub Vec<Tree>);

impl Forest {
    fn randoms(&self) -> usize {
        self.log() + IO + self.0.iter().map(Tree::equations).sum::<usize>()
    }

    // Both sides use transcript order for the tree offsets and their
    // random coefficients. Repeated queries keep their multiplicity.
    fn segments<'a>(
        &'a self,
        random: &'a [F],
    ) -> (
        Vec<F>,
        &'a Row,
        impl Iterator<Item = (usize, &'a Tree, &'a [F])>,
    ) {
        let (point, tail) = random.split_at(self.log());
        let (cols, mut checks) = tail.split_first_chunk().unwrap();
        let mut offset = 0;
        let segments = self.0.iter().map(move |tree| {
            let (terms, rest) = checks.split_at(tree.equations());
            checks = rest;
            let start = offset;
            offset += tree.len();
            (start, tree, terms)
        });
        (eq_table_serial(point), cols, segments)
    }

    fn constraints(&self, random: &[F], mut add: impl FnMut(usize, usize, F)) -> F {
        let (rows, cols, segments) = self.segments(random);
        let mut rhs = F::ZERO;
        for (offset, tree, terms) in segments {
            rhs += tree.constraints(
                &rows[offset..offset + tree.len()],
                cols,
                terms,
                |i, j, w| add(offset + i, j, w),
            );
        }
        rhs
    }

    // Each authentication tree writes only its own rows. Its output
    // equations may reach earlier nodes in that tree, so parallelize
    // between trees and preserve the sequential updates within each.
    fn fill_links(&self, random: &[F], rows: &[[u64; 64]], table: &mut [[Row; 2]]) {
        let (weights, cols, segments) = self.segments(random);
        let mut rest = table;
        let mut parts = Vec::with_capacity(self.0.len());
        for (start, tree, terms) in segments {
            let (dst, next) = rest.split_at_mut(tree.len());
            rest = next;
            let span = start..start + tree.len();
            parts.push((tree, terms, &weights[span.clone()], &rows[span], dst));
        }
        parts
            .into_par_iter()
            .for_each(|(tree, terms, weights, values, dst)| {
                tree.constraints(weights, cols, terms, |i, j, w| dst[i][0][j] += w);
                for (pair, row) in dst.iter_mut().zip(values) {
                    pair[1] = std::array::from_fn(|i| F::from(F64(row[i])));
                }
            });
    }
}

impl HashLayout for Forest {
    fn active(&self) -> usize {
        self.0.iter().map(Tree::len).sum()
    }
}

impl Circuit for Forest {
    fn prove_links(&self, ps: &mut ProverState, rows: &[[u64; 64]], scratch: &mut [u64]) -> Vec<F> {
        let random = ps.sample_vec(self.randoms());
        // prove_dot splits at half the padded domain. Unallocated entries
        // above the split are implicit zeros.
        let len = self.active().max(1 << (self.log() - 1));
        // The dense pass has finished. Reuse its storage, clearing
        // every field before accumulating coefficients, including padding.
        let words = len * (size_of::<[Row; 2]>() / size_of::<u64>());
        let mut local;
        let table: &mut [[Row; 2]] = if let Some(buf) = scratch.get_mut(..words) {
            let rows: &mut [[Row; 2]] = primitives::cast_slice_mut(buf);
            rows.par_iter_mut()
                .for_each(|row| *row = [[F::ZERO; IO]; 2]);
            rows
        } else {
            local = super::super::zeroed_words(words);
            primitives::cast_slice_mut(&mut local)
        };
        self.fill_links(&random, rows, table);
        links::prove_dot(ps, self.log(), table, None)
    }

    fn verify_links(&self, t: &mut Transcript<'_>) -> Result<(Vec<F>, F)> {
        let random = samples(t, self.randoms());
        links::verify_dot(t, self.log(), |point| {
            let eq = eq_table_serial(point);
            let mut coefficients = [F::ZERO; IO];
            let rhs = self.constraints(&random, |i, j, w| coefficients[j] += eq[i] * w);
            Ok((rhs, coefficients))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use verifier::{Digest, E, K};

    fn word(i: usize) -> u32 {
        ((i + 1) as u32).wrapping_mul(0x9e3779b9)
    }
    fn limb(i: usize) -> u64 {
        ((i + 1) as u64).wrapping_mul(0x9e3779b97f4a7c15)
    }
    fn hash(words: Cv) -> proof_hash::Hash {
        words
            .map(u32::to_le_bytes)
            .as_flattened()
            .try_into()
            .unwrap()
    }

    #[test]
    fn full_blocks_match_the_circuit() {
        for first in [true, false] {
            for last in [true, false] {
                for i in 0..32 {
                    let cv = core::array::from_fn(|j| word(i * 8 + j));
                    let msg = core::array::from_fn(|j| limb(i * 8 + j));
                    let call = compression(cv, msg, flags(first, last));
                    assert_eq!(
                        output(&call),
                        native_blake3::compress(call.first_chunk().unwrap())
                    );
                }
            }
        }
    }

    #[test]
    fn authentication_agrees_with_lean() -> Result<()> {
        let mut vectors = 0;
        for line in include_str!("../../../../formal/merge.tsv").lines() {
            let parts: Vec<_> = line.split('\t').collect();
            let n = parts[0].parse::<usize>()?;
            let skip = parts[1].parse::<usize>()?;
            let index = parts[2].parse::<u64>()?;
            let decode = |src: &str| -> Cv {
                src.split(',')
                    .map(|s| s.parse().unwrap())
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap()
            };
            let image: Vec<_> = (0..16 * n)
                .flat_map(|i| if i < 16 * skip { 0 } else { word(i) }.to_le_bytes())
                .collect();
            let leaf = proof_hash::leaf(&image);
            assert_eq!(proof_hash::words(&leaf), decode(parts[3]));
            let siblings: Vec<_> = (0..3)
                .map(|j| hash(std::array::from_fn(|k| word(128 + 8 * j + k))))
                .collect();
            let mut root = leaf;
            for (j, sibling) in siblings.iter().enumerate() {
                root = if index >> j & 1 == 0 {
                    proof_hash::hash_pair(&root, sibling)
                } else {
                    proof_hash::hash_pair(sibling, &root)
                };
            }
            assert_eq!(proof_hash::words(&root), decode(parts[4]));
            let req = WhirRequest {
                root: Digest(root),
                depth: 3,
                positions: vec![index],
                row_words: (n - skip) * 8,
                word_weights: vec![E::ONE; n * 8],
                checks: RowChecks::Individual(vec![E::ZERO]),
            };
            let path = MerklePath {
                leaf_index: index,
                leaf: image
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&w| K(u64::from_le_bytes(w)))
                    .collect(),
                siblings,
            };
            let (_, calls) = Tree::build(req, Some(&[path]))?;
            assert_eq!(calls.len(), n - skip + 3);
            assert_eq!(hash(output(&calls[n - skip - 1])), leaf);
            assert_eq!(hash(output(calls.last().unwrap())), root);
            let expected: Vec<_> = (0..n - 3)
                .map(|i| E::new(limb(i * 3), limb(i * 3 + 1), limb(i * 3 + 2)))
                .collect();
            let bytes: Vec<u8> = parts[5].split(',').map(|x| x.parse().unwrap()).collect();
            let mut input = &bytes[..];
            assert_eq!(super::super::read_batches(&mut input, n - 3)?, expected);
            assert!(input.is_empty());
            assert_eq!(
                bytes,
                expected
                    .iter()
                    .flat_map(|v| v.to_bytes())
                    .collect::<Vec<_>>()
            );
            vectors += 1;
        }
        assert_eq!(vectors, 5);
        Ok(())
    }

    fn check_link_table(req: &WhirRequest) -> Result<()> {
        // Three trees exercise disjoint writes and zero padding.
        let many = Forest(
            (0..3)
                .map(|_| Tree::build(req.clone(), None).map(|v| v.0))
                .collect::<Result<_>>()?,
        );
        let random: Vec<_> = (0..many.randoms())
            .map(|i| F::new(limb(i), limb(i + 1), limb(i + 2)))
            .collect();
        let mut expected = vec![[[F::ZERO; IO]; 2]; 1 << many.log()];
        many.constraints(&random, |i, j, w| expected[i][0][j] += w);
        let data: Vec<[u64; 64]> = (0..many.active())
            .map(|i| std::array::from_fn(|j| limb(64 * i + j)))
            .collect();
        for (dst, row) in expected.iter_mut().zip(&data) {
            dst[1] = std::array::from_fn(|i| F::from(F64(row[i])));
        }
        let mut actual = vec![[[F::ZERO; IO]; 2]; expected.len()];
        many.fill_links(&random, &data, &mut actual);
        assert_eq!(actual, expected);
        // The reused region can still contain arbitrary dense witness data.
        // Check both the challenges and the messages, including the padded rows.
        let prove = |scratch: &mut [u64]| {
            let mut ps = ProverState::from_label(b"forest link scratch");
            let point = many.prove_links(&mut ps, &data, scratch);
            (point, ps.into_proof())
        };
        let words = expected.len() * size_of::<[Row; 2]>() / size_of::<u64>();
        assert_eq!(prove(&mut []), prove(&mut vec![u64::MAX; words]));
        Ok(())
    }

    // Exercise the linear equations independently of both the child
    // verifier and sumcheck. Repeated, unsorted queries share a subtree.
    #[test]
    fn constraints_cover_shared_paths_padding_and_both_row_checks() -> Result<()> {
        let rows: Vec<Vec<K>> = (0..4)
            .map(|r| {
                (0..64)
                    .map(|i| K(if i < 11 { 0 } else { limb(64 * r + i) }))
                    .collect()
            })
            .collect();
        let leaves: Vec<_> = rows
            .iter()
            .map(|row| {
                proof_hash::leaf(
                    &row.iter()
                        .flat_map(|k| k.0.to_le_bytes())
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let parents = [
            proof_hash::hash_pair(&leaves[0], &leaves[1]),
            proof_hash::hash_pair(&leaves[2], &leaves[3]),
        ];
        let root = proof_hash::hash_pair(&parents[0], &parents[1]);
        let positions = vec![2u64, 0, 3, 2];
        let paths: Vec<_> = positions
            .iter()
            .map(|&q| {
                let i = q as usize;
                MerklePath {
                    leaf_index: q,
                    leaf: rows[i].clone(),
                    siblings: vec![leaves[i ^ 1], parents[(i / 2) ^ 1]],
                }
            })
            .collect();
        let elem = |i| E::new(limb(i), limb(i + 1), limb(i + 2));
        let word_weights: Vec<_> = (0..64).map(elem).collect();
        let values: Vec<E> = paths
            .iter()
            .map(|p| p.leaf.iter().zip(&word_weights).map(|(&x, &w)| w * x).sum())
            .collect();
        let weights: Vec<_> = (80..84).map(elem).collect();
        let batch = weights.iter().zip(&values).map(|(&w, &x)| w * x).sum();
        for checks in [
            RowChecks::Batched {
                weights,
                value: batch,
            },
            RowChecks::Individual(values),
        ] {
            let req = WhirRequest {
                root: Digest(root),
                depth: 2,
                positions: positions.clone(),
                row_words: 53,
                word_weights: word_weights.clone(),
                checks,
            };
            let (tree, calls) = Tree::build(req.clone(), Some(&paths))?;
            check_link_table(&req)?;
            let (public, empty) = Tree::build(req, None)?;
            assert!(empty.is_empty());
            assert_eq!(tree.len(), 3 * 7 + 3);
            assert_eq!(tree.starts, vec![7, 0, 14, 7]);
            assert_eq!(tree.starts, public.starts);
            assert_eq!(tree.nodes, public.nodes);
            // This many shared paths needs fewer than 512 actual calls.
            // Exercise the entire padded reduction, including the final WHIR check.
            let mut forest = super::super::forest(vec![public])?;
            let seed = Digest([42; 32]);
            let iv = super::super::domain(1);
            let stride = forest.groups() << forest.block_log();
            let stack = super::super::witness_with(calls.len(), stride, |i| &calls[i])?;
            let mut proof = Vec::new();
            super::super::prove_stack(
                &forest,
                iv,
                seed,
                1,
                stack,
                &mut proof,
                None,
                std::time::Instant::now(),
            )?;
            let opening = super::super::reduce_stack(&forest, &proof, iv, seed)?;
            super::super::super::verify_opening(opening, 1)?;
            let random: Vec<_> = (0..forest.randoms())
                .map(|i| F::from(elem(i + 130)))
                .collect();
            let residual = |forest: &Forest, calls: &[Call]| {
                let mut lhs = F::ZERO;
                let rhs = forest.constraints(&random, |i, j, w| {
                    let k = u64::from(calls[i][2 * j]) | u64::from(calls[i][2 * j + 1]) << 32;
                    lhs += w.mul_base(F64(k));
                });
                lhs + rhs
            };
            assert_eq!(residual(&forest, &calls), F::ZERO);
            for (i, j) in [
                (0, 0),
                (0, 4),
                (0, 7),
                (0, 12),
                (0, 13),
                (0, 14),
                (1, 0),
                (21, 0),
                (21, 4),
                (22, 8),
                (23, 17),
            ] {
                let mut bad = calls.clone();
                bad[i][2 * j] ^= 1;
                assert_ne!(residual(&forest, &bad), F::ZERO, "row {i}, word {j}");
            }
            match &mut forest.0[0].request.checks {
                RowChecks::Batched { value, .. } => *value += E::ONE,
                RowChecks::Individual(values) => values[3] += E::ONE,
            }
            assert_ne!(residual(&forest, &calls), F::ZERO);
        }
        Ok(())
    }
}
