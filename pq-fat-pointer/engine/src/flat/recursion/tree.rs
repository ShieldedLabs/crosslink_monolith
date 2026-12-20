//! The parent witnesses only the children's WHIR authentication trees.
//! Positions, folds, missing-sibling slots and expected roots are public.
//! Build the same layout with and without access to the paths.
use super::super::{
    Call, Circuit, F, F64, ProverState, Transcript, eq_table_serial, links, samples,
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
    let out = native_blake3::compress(call.first_chunk().unwrap());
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

    fn constraints(&self, random: &[F], mut add: impl FnMut(usize, usize, F)) -> F {
        let (point, tail) = random.split_at(self.log());
        let (cols, mut checks) = tail.split_first_chunk().unwrap();
        let rows = eq_table_serial(point);
        let mut offset = 0;
        let mut rhs = F::ZERO;
        for tree in &self.0 {
            let (terms, rest) = checks.split_at(tree.equations());
            checks = rest;
            rhs += tree.constraints(
                &rows[offset..offset + tree.len()],
                cols,
                terms,
                |i, j, w| add(offset + i, j, w),
            );
            offset += tree.len();
        }
        rhs
    }
}

impl Circuit for Forest {
    fn active(&self) -> usize {
        self.0.iter().map(Tree::len).sum()
    }

    fn prove_links(&self, ps: &mut ProverState, rows: &[[u64; 64]], _: &mut [u64]) -> Vec<F> {
        let random = ps.sample_vec(self.randoms());
        let mut table = vec![[[F::ZERO; IO]; 2]; self.active()];
        self.constraints(&random, |i, j, w| table[i][0][j] += w);
        table.par_iter_mut().zip(rows).for_each(|(t, row)| {
            t[1] = std::array::from_fn(|i| F::from(F64(row[i])));
        });
        links::prove_dot(ps, self.log(), &mut table)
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
