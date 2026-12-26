// CREDIT: the pruning idea is scaraven's (https://github.com/scaraven).

//! Proof transport and Fiat-Shamir.
//!
//! A proof is bytes read by two cursors until they meet: 24 bytes a scalar, 32 a digest, 8 a word. The front cursor
//! reads every absorbed value, in transcript order. The back cursor reads the Merkle openings from the end, a token at
//! a time: a row, its words little-endian, or a 32-byte sibling, each the last bytes left. An opening is the rows at
//! the distinct positions, ascending, then each sibling no path gives, bottom level first, left to right.

use crate::field::{E, K};
use crate::hash::Digest;
use crate::merkle::{MerklePath, hash_leaf, hash_pair};
use crate::multilinear::poly_eval;
use crate::{VerifierError, require};

const DS_OBSERVE: u64 = 1;
const DS_POW_NONCE: u64 = 4;
/// Number of 32-byte observation slots in one BLAKE3 transcript step.
pub const RATE_SCALARS: usize = 4;

/// Transcript seeded by the public inputs. Each XOF advances the chaining digest.
pub struct Sponge {
    state: compact::TapeBuffer,
    ground: Option<E>,
}

impl std::fmt::Debug for Sponge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (blocks, pending) = self.state.snapshot();
        f.debug_struct("Sponge")
            .field("blocks", &blocks.as_chunks::<64>().0)
            .field("pending", &pending)
            .field("ground", &self.ground)
            .finish()
    }
}

impl Sponge {
    pub fn new(fiat_shamir_iv: Digest, public_input: Digest) -> Self {
        Self {
            state: compact::verifier_tape_init(fiat_shamir_iv.0, public_input.0),
            ground: None,
        }
    }

    pub fn observe(&mut self, value: E) {
        assert!(self.ground.is_none(), "a grind is followed by a challenge");
        let slot = compact::verifier_slot(value.c0, value.c1, value.c2, DS_OBSERVE);
        compact::verifier_tape_absorb(&mut self.state, &slot);
    }

    pub fn sample(&mut self) -> E {
        self.ground.take().unwrap_or_else(|| {
            let raw = compact::verifier_tape_squeeze(&mut self.state);
            let [a, b, c, d] = compact::verifier_words(&raw);
            E::new(a ^ d, b ^ d, c)
        })
    }

    fn absorb_nonce(&mut self, nonce: E) -> u64 {
        assert!(self.ground.is_none());
        let slot = compact::verifier_slot(nonce.c0, nonce.c1, nonce.c2, DS_POW_NONCE);
        compact::verifier_tape_absorb(&mut self.state, &slot);
        let raw = compact::verifier_tape_squeeze(&mut self.state);
        let [a, b, c, d] = compact::verifier_words(&raw);
        self.ground = Some(E::new(a ^ d, b ^ d, c));
        d
    }
}

/// Round-by-round target (bits): every verifier message's error is at most `2^-SECURITY_BITS`. Outside the PCS an
/// error is `N / |E|`, with no list factor as the root's OOD sample binds the commitment to one polynomial: `N < 2^64`
/// (at most the bus fingerprint's `2^mu`, `mu <= MAX_STACKED_LOG`) and `|E| = 2^192`, so no such message grinds.
pub const SECURITY_BITS: u32 = 128;

/// What a walk read of the proof: its scalars, and each Merkle opening as one whole path per query, in the order
/// the verifier sampled them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub scalars: Vec<E>,
    pub openings: Vec<Vec<MerklePath>>,
}

pub struct Transcript<'a> {
    /// The bytes between the cursors.
    proof: &'a [u8],
    sponge: Sponge,
    path_bytes: usize,
    read: Read,
    checked: bool, // false for a replay, which walks the proof and checks none of it
}

impl<'a> Transcript<'a> {
    pub fn new(proof: &'a [u8], fiat_shamir_iv: Digest, public_input: Digest, checked: bool) -> Self {
        Self {
            proof,
            sponge: Sponge::new(fiat_shamir_iv, public_input),
            path_bytes: 0,
            read: Read::default(),
            checked,
        }
    }

    /// Whether the proof's checks run. Every one a replay skips is behind this, and nothing else is but
    /// work only a check reads.
    pub fn checked(&self) -> bool {
        self.checked
    }

    pub fn sample(&mut self) -> E {
        self.sponge.sample()
    }

    /// Number of bytes consumed by the Merkle openings at the back.
    pub fn path_bytes(&self) -> usize {
        self.path_bytes
    }

    /// How many scalars have been read.
    pub fn scalars_read(&self) -> usize {
        self.read.scalars.len()
    }

    pub fn samples(&mut self, count: usize) -> Vec<E> {
        let mut values = Vec::with_capacity(count);
        let mut remaining = count;
        while remaining != 0 {
            values.push(self.sample());
            remaining -= 1;
        }
        values
    }

    fn sibling(&mut self) -> Result<Digest, VerifierError> {
        let (bytes, rest) = compact::tape_sibling(self.proof).ok_or(VerifierError::ProofExhausted)?;
        self.proof = rest;
        self.path_bytes += bytes.len();
        Ok(Digest(bytes))
    }

    /// The last `n` bytes left, for the back cursor.
    fn back(&mut self, n: usize) -> Result<&'a [u8], VerifierError> {
        let (token, rest) = compact::tape_back(self.proof, n).ok_or(VerifierError::ProofExhausted)?;
        self.proof = rest;
        self.path_bytes += n;
        Ok(token)
    }

    fn next(&mut self) -> Result<E, VerifierError> {
        let (words, rest) = compact::tape_scalar(self.proof);
        // The previous word-by-word reader consumed complete words even on truncation.
        self.proof = rest;
        let (a, b, c) = words.ok_or(VerifierError::ProofExhausted)?;
        let value = E::new(a, b, c);
        self.read.scalars.push(value);
        Ok(value)
    }

    /// A digest, its four words, observed and recorded as its two halves.
    pub fn next_digest(&mut self) -> Result<Digest, VerifierError> {
        let (bytes, (low, high), rest) = compact::tape_root(self.proof).ok_or(VerifierError::ProofExhausted)?;
        self.proof = rest;
        for (a, b, c) in [low, high] {
            let half = E::new(a, b, c);
            self.read.scalars.push(half);
            self.sponge.observe(half);
        }
        Ok(Digest(bytes))
    }

    pub fn next_scalar(&mut self) -> Result<E, VerifierError> {
        let value = self.next()?;
        self.sponge.observe(value);
        Ok(value)
    }

    pub fn next_scalars(&mut self, count: usize) -> Result<Vec<E>, VerifierError> {
        let mut values = Vec::new();
        let mut remaining = count;
        while remaining != 0 {
            values.push(self.next_scalar()?);
            remaining -= 1;
        }
        Ok(values)
    }

    /// The nonce is absorbed with its own tag, and the XOF that draws the next challenge must leave its fourth
    /// lane with the low `bits` bits zero. A grind of zero bits is nothing: no nonce, no extra hash.
    pub fn grind_check(&mut self, bits: u32) -> Result<(), VerifierError> {
        if bits == 0 {
            return Ok(());
        }
        let nonce = self.next()?;
        require(nonce.c1 == 0 && nonce.c2 == 0, VerifierError::GrindingNonce)?;
        let pow = self.sponge.absorb_nonce(nonce);
        if self.checked {
            let mask = 1u64.checked_shl(bits).map_or(u64::MAX, |bit| bit - 1);
            require(pow & mask == 0, VerifierError::GrindingNonce)?;
        }
        Ok(())
    }

    /// Expand in ascending order, using each available sibling before reading the proof.
    fn merkle_level(&mut self, nodes: &[(u64, Digest)]) -> Result<Vec<(u64, Digest)>, VerifierError> {
        let mut level = Vec::with_capacity(2 * nodes.len());
        let mut i = 0;
        while i < nodes.len() {
            let (index, node) = nodes[i];
            i += 1;
            let peer = index ^ 1;
            let sibling = if i < nodes.len() && nodes[i].0 == peer {
                let value = nodes[i].1;
                i += 1;
                value
            } else {
                self.sibling()?
            };
            if index % 2 == 0 {
                level.push((index, node));
                level.push((peer, sibling));
            } else {
                level.push((peer, sibling));
                level.push((index, node));
            }
        }
        Ok(level)
    }

    /// The leaves at `queries` in a tree of `2^height` leaves, authenticated against `root`: each leaf is
    /// `leaf_words - row_words` zeros, then the row the proof carries. A replay hashes too, to record the paths. Every
    /// query is below `2^height`, as sampling makes it: a larger one would open the leaf at its residue.
    pub fn merkle(
        &mut self,
        root: Digest,
        height: usize,
        queries: &[u64],
        row_words: usize,
        leaf_words: usize,
    ) -> Result<Vec<Vec<K>>, VerifierError> {
        let positions = Self::merkle_positions(queries);
        let leaves = self.merkle_leaves(positions, row_words, leaf_words)?;
        // Level by level, ascending, every node the paths climb through beside its sibling, read where no path gives it.
        let nodes = Self::merkle_nodes(&leaves);
        let (nodes, levels) = self.merkle_climb(nodes, height)?;
        Self::merkle_root(self.checked, &nodes, root)?;
        Ok(self.merkle_paths(queries, &leaves, &levels))
    }

    /// returns q(X) := c0 + c1X + c2X^2 + ...
    pub fn sumcheck_round_poly(
        &mut self,
        count: usize,
        claim: E,
        eq_factor: Option<E>,
    ) -> Result<Vec<E>, VerifierError> {
        Ok(match eq_factor {
            // `q(0) + q(1) == claim`. The transcript contains c0, c2, c3 ...
            None => {
                let constant = self.next_scalar()?;
                let tail = self.next_scalars(count - 2)?;
                [vec![constant, claim + tail.iter().sum()], tail].concat()
            }
            // `(1 + r) q(0) + r q(1) == claim`. The transcript contains c1, c2, c3 ... (r := eq_factor)
            Some(eq_factor) => {
                let tail = self.next_scalars(count - 1)?;
                [vec![claim + eq_factor * tail.iter().sum::<E>()], tail].concat()
            }
        })
    }

    /// Decode full words in wire order. A successful back read always
    /// supplies a whole number of words.
    fn merkle_words(leaf: &mut Vec<K>, mut row: &[u8]) {
        while row.len() >= 8 {
            let (part, rest) = row.split_at(8);
            let mut word = [0; 8];
            word.copy_from_slice(part);
            leaf.push(K(u64::from_le_bytes(word)));
            row = rest;
        }
    }

    fn merkle_leaves(
        &mut self,
        positions: Vec<u64>,
        row_words: usize,
        leaf_words: usize,
    ) -> Result<Vec<(u64, Vec<K>)>, VerifierError> {
        let mut leaves = Vec::with_capacity(positions.len());
        let mut i = 0;
        while i < positions.len() {
            let padding = leaf_words - row_words;
            let bytes = 8 * row_words;
            let mut leaf = Vec::with_capacity(leaf_words);
            leaf.resize(padding, K::ZERO);
            let row = self.back(bytes)?;
            Self::merkle_words(&mut leaf, row);
            leaves.push((positions[i], leaf));
            i += 1;
        }
        Ok(leaves)
    }

    fn merkle_find<T>(nodes: &[(u64, T)], index: u64) -> &T {
        let mut lo = 0;
        let mut hi = nodes.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if nodes[mid].0 < index {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        assert!(nodes[lo].0 == index);
        &nodes[lo].1
    }

    fn merkle_path(
        query: u64,
        leaves: &[(u64, Vec<K>)],
        levels: &[Vec<(u64, Digest)>],
    ) -> MerklePath {
        let leaf = Self::merkle_find(leaves, query).clone();
        let mut siblings = Vec::with_capacity(levels.len());
        let mut level = 0;
        while level < levels.len() {
            siblings.push(Self::merkle_find(&levels[level], query >> level ^ 1).0);
            level += 1;
        }
        MerklePath { leaf_index: query, leaf, siblings }
    }

    fn merkle_paths(
        &mut self,
        queries: &[u64],
        leaves: &[(u64, Vec<K>)],
        levels: &[Vec<(u64, Digest)>],
    ) -> Vec<Vec<K>> {
        let mut paths = Vec::with_capacity(queries.len());
        let mut rows = Vec::with_capacity(queries.len());
        let mut i = 0;
        while i < queries.len() {
            let path = Self::merkle_path(queries[i], leaves, levels);
            rows.push(path.leaf.clone());
            paths.push(path);
            i += 1;
        }
        self.read.openings.push(paths);
        rows
    }

    fn merkle_parent_nodes(paired: &[(u64, Digest)]) -> Vec<(u64, Digest)> {
        let mut parents = Vec::with_capacity(paired.len() / 2);
        let mut i = 0;
        while i < paired.len() {
            let (left_index, left) = paired[i];
            let (_, right) = paired[i + 1];
            parents.push((left_index >> 1, hash_pair(&left.0, &right.0)));
            i += 2;
        }
        parents
    }

    fn merkle_climb(
        &mut self,
        mut nodes: Vec<(u64, Digest)>,
        height: usize,
    ) -> Result<(Vec<(u64, Digest)>, Vec<Vec<(u64, Digest)>>), VerifierError> {
        let mut levels = Vec::with_capacity(height);
        let mut i = 0;
        while i < height {
            let paired = self.merkle_level(&nodes)?;
            nodes = Self::merkle_parent_nodes(&paired);
            levels.push(paired);
            i += 1;
        }
        Ok((nodes, levels))
    }

    fn merkle_digest_eq(a: Digest, b: Digest) -> bool {
        let mut i = 0;
        while i < 32 && a.0[i] == b.0[i] {
            i += 1;
        }
        i == 32
    }

    fn merkle_root(checked: bool, nodes: &[(u64, Digest)], root: Digest) -> Result<(), VerifierError> {
        if !checked {
            return Ok(());
        }
        let mut i = 0;
        while i < nodes.len() {
            let node = nodes[i].1;
            if !Self::merkle_digest_eq(node, root) {
                break;
            }
            i += 1;
        }
        require(i == nodes.len(), VerifierError::MerkleRootMismatch)
    }

    /// Lower bound on the sorted distinct positions seen so far.
    fn merkle_rank(positions: &[u64], query: u64) -> usize {
        let mut lo = 0;
        let mut hi = positions.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if positions[mid] < query {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn merkle_positions(queries: &[u64]) -> Vec<u64> {
        let mut positions = Vec::with_capacity(queries.len());
        let mut i = 0;
        while i < queries.len() {
            let query = queries[i];
            let rank = Self::merkle_rank(&positions, query);
            if rank == positions.len() {
                positions.push(query);
            } else if positions[rank] != query {
                positions.insert(rank, query);
            }
            i += 1;
        }
        positions
    }

    fn merkle_nodes(leaves: &[(u64, Vec<K>)]) -> Vec<(u64, Digest)> {
        let mut nodes = Vec::with_capacity(leaves.len());
        let mut i = 0;
        while i < leaves.len() {
            let (position, leaf) = &leaves[i];
            nodes.push((*position, hash_leaf(leaf)));
            i += 1;
        }
        nodes
    }

    /// The cursors meet, nothing of the proof left unread: what the walk read.
    pub fn finish(self) -> Result<Read, VerifierError> {
        require(self.proof.is_empty(), VerifierError::ProofNotConsumed)?;
        Ok(self.read)
    }
}

#[cfg(test)]
mod merkle_level_tests {
    use super::*;

    // The previous iterator, kept only to check the translated, indexed walk.
    fn reference(t: &mut Transcript<'_>, nodes: &[(u64, Digest)]) -> Result<Vec<(u64, Digest)>, VerifierError> {
        let mut level = Vec::with_capacity(2 * nodes.len());
        let mut rest = nodes.iter().copied().peekable();
        while let Some((index, node)) = rest.next() {
            let sibling = match rest.next_if(|&(next, _)| next == index ^ 1) {
                Some((_, sibling)) => sibling,
                None => t.sibling()?,
            };
            let pair = [(index, node), (index ^ 1, sibling)];
            level.extend(if index % 2 == 0 { pair } else { [pair[1], pair[0]] });
        }
        Ok(level)
    }

    fn compare(indices: &[u64], bytes: &[u8], checked: bool) {
        let nodes: Vec<_> = indices.iter().enumerate().map(|(j, &q)| (q, Digest([j as u8; 32]))).collect();
        let iv = Digest([27; 32]);
        let input = Digest([28; 32]);
        let mut oracle = Transcript::new(bytes, iv, input, checked);
        let mut actual = Transcript::new(bytes, iv, input, checked);
        for t in [&mut oracle, &mut actual] {
            t.next_scalar().unwrap();
            t.sibling().unwrap();
        }
        let got = actual.merkle_level(&nodes);
        let expected = reference(&mut oracle, &nodes);
        assert_eq!(got, expected, "bytes={} indices={indices:?}", bytes.len());
        assert_eq!(actual.proof, oracle.proof);
        assert_eq!(actual.path_bytes(), oracle.path_bytes());
        assert_eq!(actual.read, oracle.read);
        assert_eq!(actual.checked(), oracle.checked());
        assert_eq!(actual.sample(), oracle.sample());
    }

    #[test]
    fn indexed_level_agrees_with_peekable() {
        let bytes: Vec<u8> = (0..(56 + 32 * 226 + 1)).map(|j| (j * 113 + (j >> 8)) as u8).collect();
        for checked in [false, true] {
            for mask in 0..256u64 {
                let positions: Vec<_> = (0..8u64).filter(|q| mask >> q & 1 != 0).collect();
                for n in [0, 1, 31, 32, 33, 63, 64, 95, 96, 127, 128, 129] {
                    compare(&positions, &bytes[..56 + n], checked);
                }
            }
            let sparse: Vec<_> = (0..226u64).map(|i| 2 * i + i % 2).collect();
            for depth in 0..=226 {
                compare(&sparse, &bytes[..56 + 32 * depth], checked);
                if depth != 0 {
                    compare(&sparse, &bytes[..55 + 32 * depth], checked);
                }
            }
            for positions in [&[u64::MAX - 1, u64::MAX, 0], &[1, 1, 0], &[0, 3, 2]] {
                for n in 0..=97 {
                    compare(positions, &bytes[..56 + n], checked);
                }
            }
        }
    }
}

#[cfg(test)]
mod merkle_leaf_tests {
    use super::*;

    // The pre-extraction iterator and its as_chunks decoding.
    fn reference(
        t: &mut Transcript<'_>,
        positions: Vec<u64>,
        row_words: usize,
        leaf_words: usize,
    ) -> Result<Vec<(u64, Vec<K>)>, VerifierError> {
        let mut leaves = Vec::with_capacity(positions.len());
        for position in positions {
            let mut leaf = vec![K::ZERO; leaf_words - row_words];
            let (row, _) = t.back(8 * row_words)?.as_chunks();
            leaf.extend(row.iter().map(|&word| K(u64::from_le_bytes(word))));
            leaves.push((position, leaf));
        }
        Ok(leaves)
    }

    fn compare(keys: &[u64], words: usize, width: usize, bytes: &[u8], checked: bool) {
        let new = || Transcript::new(bytes, Digest([41; 32]), Digest([47; 32]), checked);
        let (mut actual, mut oracle) = (new(), new());
        for t in [&mut actual, &mut oracle] {
            t.next_scalar().unwrap();
            t.sibling().unwrap();
        }
        let got = actual.merkle_leaves(keys.to_vec(), words, width);
        let expected = reference(&mut oracle, keys.to_vec(), words, width);
        assert_eq!(got, expected, "bytes={} words={words} width={width}", bytes.len());
        if let Ok(leaves) = got {
            let mut end = bytes.len() - 32;
            for (q, leaf) in leaves {
                let start = end - 8 * words;
                assert_eq!(leaf.len(), width);
                assert!(leaf[..width - words].iter().all(|&w| w == K::ZERO));
                let wire: Vec<_> = leaf[width - words..].iter().flat_map(|w| w.to_bytes()).collect();
                assert_eq!(wire, bytes[start..end], "position={q}");
                end = start;
            }
        }
        assert_eq!(actual.proof, oracle.proof);
        assert_eq!(actual.path_bytes(), oracle.path_bytes());
        assert_eq!(actual.read, oracle.read);
        assert_eq!(actual.checked(), oracle.checked());
        assert_eq!(actual.sample(), oracle.sample());
    }

    #[test]
    fn indexed_leaves_preserve_wire_and_cursors() {
        let bytes: Vec<u8> = (0..(57 + 8 * 64 * 226)).map(|j| (j * 139 + (j >> 8)) as u8).collect();
        let sparse: Vec<_> = (0..226u64).map(|q| 2 * q + q % 2).collect();
        for checked in [false, true] {
            compare(&[], usize::MAX, 0, &bytes[..56], checked);
            for words in 0..=64 {
                let keys = &[u64::MAX, 2, 2, 0];
                let full = 8 * words * keys.len();
                for n in [0, 1, 7, 8, full.saturating_sub(1), full, full + 1] {
                    for width in [words, 64] {
                        compare(keys, words, width, &bytes[..56 + n], checked);
                    }
                }
            }
            for n in 0..=8 * 48 * 3 {
                compare(&sparse[..3], 48, 64, &bytes[..56 + n], checked);
            }
            for n in [bytes.len() - 2, bytes.len() - 1, bytes.len()] {
                compare(&sparse, 64, 64, &bytes[..n], checked);
            }
        }
        for n in 0..=8 * 64 + 7 {
            let mut decoded = vec![K(9)];
            Transcript::merkle_words(&mut decoded, &bytes[..n]);
            assert_eq!(decoded[0], K(9));
            let wire: Vec<_> = decoded[1..].iter().flat_map(|w| w.to_bytes()).collect();
            assert_eq!(wire, bytes[..n / 8 * 8]);
        }
    }
}

#[cfg(test)]
mod merkle_path_tests {
    use super::*;

    // The previous binary_search_by_key and iterator reconstruction.
    fn reference(
        queries: &[u64],
        leaves: &[(u64, Vec<K>)],
        levels: &[Vec<(u64, Digest)>],
    ) -> (Vec<MerklePath>, Vec<Vec<K>>) {
        fn find<T>(nodes: &[(u64, T)], index: u64) -> &T {
            &nodes[nodes.binary_search_by_key(&index, |node| node.0).unwrap()].1
        }
        let path = |&query: &u64| MerklePath {
            leaf_index: query,
            leaf: find(leaves, query).clone(),
            siblings: levels
                .iter()
                .enumerate()
                .map(|(level, nodes)| find(nodes, query >> level ^ 1).0)
                .collect(),
        };
        let paths: Vec<MerklePath> = queries.iter().map(path).collect();
        let rows = paths.iter().map(|path| path.leaf.clone()).collect();
        (paths, rows)
    }

    fn compare(queries: &[u64], depth: usize, width: usize, checked: bool) {
        let mut keys = queries.to_vec();
        keys.sort_unstable();
        keys.dedup();
        let leaves: Vec<_> = keys
            .iter()
            .map(|&q| (q, (0..width).map(|i| K(q ^ i as u64)).collect::<Vec<K>>()))
            .collect();
        let levels: Vec<_> = (0..depth)
            .map(|d| {
                let mut entries: Vec<_> = keys.iter().flat_map(|&q| [q >> d, (q >> d) ^ 1]).collect();
                entries.sort_unstable();
                entries.dedup();
                entries
                    .into_iter()
                    .map(|i| {
                        let mut digest = [d as u8; 32];
                        digest[..8].copy_from_slice(&i.to_le_bytes());
                        (i, Digest(digest))
                    })
                    .collect()
            })
            .collect();
        let new = || Transcript::new(&[51; 60], Digest([43; 32]), Digest([48; 32]), checked);
        let (mut actual, mut oracle) = (new(), new());
        for t in [&mut actual, &mut oracle] {
            t.next_scalar().unwrap();
            t.sibling().unwrap();
            t.read.openings.push(Vec::new());
        }
        let rows = actual.merkle_paths(queries, &leaves, &levels);
        let (paths, expected) = reference(queries, &leaves, &levels);
        oracle.read.openings.push(paths);
        assert_eq!(rows, expected);
        assert_eq!(actual.read, oracle.read);
        assert_eq!(actual.proof, oracle.proof);
        assert_eq!(actual.path_bytes(), oracle.path_bytes());
        assert_eq!(actual.checked(), oracle.checked());
        assert_eq!(actual.sample(), oracle.sample());
    }

    #[test]
    fn indexed_paths_preserve_every_occurrence() {
        for checked in [false, true] {
            for mask in 0..256u64 {
                let mut qs: Vec<_> = (0..8u64).rev().filter(|q| mask >> q & 1 != 0).collect();
                qs.extend_from_within(..);
                for depth in [0, 1, 3, 5] {
                    compare(&qs, depth, 3, checked);
                }
            }
            let mut sparse: Vec<_> = (0..226u64).rev().map(|q| 257 * q + q % 2).collect();
            compare(&sparse, 25, 64, checked);
            sparse.fill(9);
            compare(&sparse, 25, 48, checked);
            compare(&[u64::MAX, 0, 1 << 63, u64::MAX], 64, 0, checked);
        }
    }
}

#[cfg(test)]
mod merkle_open_tests {
    use super::*;

    impl Transcript<'_> {
        // Original implementation retained as the differential oracle.
        fn previous(
            &mut self,
            root: Digest,
            height: usize,
            queries: &[u64],
            row_words: usize,
            leaf_words: usize,
        ) -> Result<Vec<Vec<K>>, VerifierError> {
            let mut positions = queries.to_vec();
            positions.sort_unstable();
            positions.dedup();
            let leaves = self.merkle_leaves(positions, row_words, leaf_words)?;
            // Level by level, ascending, every node the paths climb through beside its sibling, read where no path gives it.
            let nodes: Vec<(u64, Digest)> = leaves.iter().map(|(q, leaf)| (*q, hash_leaf(leaf))).collect();
            let (nodes, levels) = self.merkle_climb(nodes, height)?;
            Self::merkle_root(self.checked, &nodes, root)?;
            Ok(self.merkle_paths(queries, &leaves, &levels))
        }
    }

    fn compare(bytes: &[u8], depth: usize, queries: &[u64], words: usize, width: usize, checked: bool) {
        let (iv, input, root) = (Digest([7; 32]), Digest([14; 32]), Digest([29; 32]));
        let mut actual = Transcript::new(bytes, iv, input, checked);
        let mut oracle = Transcript::new(bytes, iv, input, checked);
        for t in [&mut actual, &mut oracle] {
            t.next_scalar().unwrap();
            t.sibling().unwrap();
            t.read.openings.push(Vec::new());
        }
        let got = actual.merkle(root, depth, queries, words, width);
        let expected = oracle.previous(root, depth, queries, words, width);
        assert_eq!(got, expected);
        assert_eq!(actual.read, oracle.read);
        assert_eq!(actual.proof, oracle.proof);
        assert_eq!(actual.path_bytes(), oracle.path_bytes());
        assert_eq!(actual.checked(), oracle.checked());
        assert_eq!(actual.sample(), oracle.sample());
    }

    #[test]
    fn indexed_opening_agrees_with_iterator() {
        let bytes: Vec<u8> = (0..(56 + (512 + 25 * 32) * 226))
            .map(|j| (j * 149 + (j >> 9)) as u8)
            .collect();
        for checked in [false, true] {
            for mask in 0..256u64 {
                let mut qs: Vec<_> = (0..8u64).rev().filter(|q| mask >> q & 1 != 0).collect();
                qs.extend_from_within(..);
                for amount in [0, 15, 16, 31, 32, 63, 64, 127, 128, 257, 512] {
                    compare(&bytes[..56 + amount], 3, &qs, 2, 3, checked);
                }
            }
            let keys: Vec<_> = (0..226u64).rev().map(|q| q * 37 + q % 3).collect();
            compare(&bytes, 25, &keys, 48, 64, checked);
            compare(&bytes, 25, &[17; 226], 48, 48, checked);
        }
    }

    #[test]
    fn binary_insertion_matches_sort_dedup() {
        let choices = [u64::MAX, 0, 3, 1 << 63, 2];
        for mut code in 0..5usize.pow(6) {
            let queries = std::array::from_fn::<_, 6, _>(|_| {
                let q = choices[code % choices.len()];
                code /= choices.len();
                q
            });
            let mut sorted = queries.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(Transcript::merkle_positions(&queries), sorted);
        }
    }
}

pub fn sumcheck(
    transcript: &mut Transcript,
    mut claim: E,
    count: usize,
    equalities: &[Option<E>],
) -> Result<(Vec<E>, E), VerifierError> {
    let mut point = Vec::with_capacity(equalities.len());
    for &equality in equalities {
        let message = transcript.sumcheck_round_poly(count, claim, equality)?;
        let challenge = transcript.sample();
        point.push(challenge);
        claim = poly_eval(&message, challenge);
    }
    Ok((point, claim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every query set of trees of up to 8 leaves: the opening reads back, and a changed, short or long one fails.
    #[test]
    fn merkle_reads_the_opening_the_doc_gives() {
        let (row_words, leaf_words) = (2, 3);
        let leaf = |q: u64| vec![K(0), K(q + 1), K(7 * q + 3)];
        for height in 0..=3 {
            let n = 1u64 << height;
            let mut levels = vec![(0..n).map(|q| hash_leaf(&leaf(q))).collect::<Vec<_>>()];
            for level in 0..height {
                let up = levels[level]
                    .chunks(2)
                    .map(|pair| hash_pair(&pair[0].0, &pair[1].0))
                    .collect();
                levels.push(up);
            }
            for mask in 1u64..1 << n {
                let set: Vec<u64> = (0..n).filter(|q| mask >> q & 1 == 1).collect();
                let queries: Vec<u64> = set.iter().rev().chain(&set[..1]).copied().collect();
                // The tokens in the order they are read, then the proof that carries them last first.
                let mut tokens: Vec<Vec<u8>> = set
                    .iter()
                    .map(|&q| leaf(q)[1..].iter().flat_map(|word| word.to_bytes()).collect())
                    .collect();
                let mut known: BTreeSet<u64> = set.iter().copied().collect();
                for level in &levels[..height] {
                    let missing: BTreeSet<u64> = known.iter().map(|i| i ^ 1).filter(|i| !known.contains(i)).collect();
                    tokens.extend(missing.iter().map(|&i| level[i as usize].0.to_vec()));
                    known = known.iter().map(|i| i >> 1).collect();
                }
                let proof: Vec<u8> = tokens.into_iter().rev().flatten().collect();
                let open = |proof: &[u8], checked: bool| {
                    let mut transcript = Transcript::new(proof, Digest([0; 32]), Digest([0; 32]), checked);
                    let rows = transcript.merkle(levels[height][0], height, &queries, row_words, leaf_words)?;
                    Ok::<_, VerifierError>((rows, transcript.finish()?))
                };
                let (rows, read) = open(&proof, true).expect("an honest opening");
                for ((&q, row), path) in queries.iter().zip(&rows).zip(&read.openings[0]) {
                    let siblings: Vec<_> = (0..height)
                        .map(|level| levels[level][(q >> level ^ 1) as usize].0)
                        .collect();
                    assert_eq!((row, path.leaf_index, &path.siblings), (&leaf(q), q, &siblings));
                }
                for at in 0..proof.len() {
                    let mut bad = proof.clone();
                    bad[at] ^= 1;
                    assert_eq!(open(&bad, true).err(), Some(VerifierError::MerkleRootMismatch));
                    assert!(open(&bad, false).is_ok());
                }
                assert_eq!(open(&proof[1..], true).err(), Some(VerifierError::ProofExhausted));
                assert_eq!(
                    open(&[&[0], &proof[..]].concat(), true).err(),
                    Some(VerifierError::ProofNotConsumed)
                );
            }
        }
    }

    #[test]
    fn samples_agree_with_collect_including_cached_challenge() {
        let proof: Vec<u8> = (0..256).map(|i| (i * 17 + 29) as u8).collect();
        for checked in [false, true] {
            for cached in [false, true] {
                for before in 0..=5 {
                    for count in (0..=33).chain([63, 64, 65, 128, 257, 1024]) {
                        let make = || Transcript::new(&proof, Digest([31; 32]), Digest([32; 32]), checked);
                        let (mut actual, mut oracle) = (make(), make());
                        for t in [&mut actual, &mut oracle] {
                            for _ in 0..before {
                                t.next_scalar().unwrap();
                            }
                            t.sibling().unwrap();
                            if cached {
                                t.sponge.absorb_nonce(E::new(42, 0, 0));
                            }
                        }
                        let pending = actual.sponge.ground;
                        let expected: Vec<_> = (0..count).map(|_| oracle.sample()).collect();
                        let got = actual.samples(count);
                        assert_eq!(got, expected);
                        if cached && count != 0 {
                            assert_eq!(got.first().copied(), pending);
                        }
                        assert_eq!(actual.sponge.ground, if count == 0 { pending } else { None });
                        assert_eq!(actual.read, oracle.read);
                        assert_eq!(actual.proof, oracle.proof);
                        assert_eq!(actual.scalars_read(), before);
                        assert_eq!(actual.path_bytes(), 32);
                        assert_eq!(actual.checked(), checked);
                        for _ in 0..3 {
                            assert_eq!(actual.sample(), oracle.sample());
                        }
                    }
                }
            }
        }
    }

    /// A leaf with a nonzero word where the opening puts a zero does not open.
    #[test]
    fn merkle_rejects_a_leaf_with_a_nonzero_left_out_word() {
        let leaf = |q: u64, head: u64| vec![K(head), K(q + 1), K(7 * q + 3)];
        let leaves: Vec<Digest> = (0..2).map(|q| hash_leaf(&leaf(q, u64::from(q == 1)))).collect();
        let root = hash_pair(&leaves[0].0, &leaves[1].0);
        let open = |q: u64| {
            let mut proof = leaves[(q ^ 1) as usize].0.to_vec();
            proof.extend(leaf(q, 0)[1..].iter().flat_map(|word| word.to_bytes()));
            let mut transcript = Transcript::new(&proof, Digest([0; 32]), Digest([0; 32]), true);
            transcript.merkle(root, 1, &[q], 2, 3).map(drop)
        };
        assert_eq!(open(0), Ok(()));
        assert_eq!(open(1), Err(VerifierError::MerkleRootMismatch));
    }
}

#[cfg(test)]
mod bulk_tests {
    use super::*;

    #[test]
    fn next_scalars_agrees_with_collect() {
        let iv = Digest([0x5a; 32]);
        let input = Digest([0xf3; 32]);
        let proof: Vec<u8> = (0..2400usize).map(|i| (i * 11 + (i >> 4) * 97 + 255) as u8).collect();
        for checked in [false, true] {
            for n in [0usize, 1, 2, 3, 5, 9, 32, 64, usize::MAX] {
                for len in (0usize..=123).chain([215, 216, 217, 767, 768, 769, 1535, 1536, 1537]) {
                    let window = &proof[..24 + len + 32];
                    let mut bulk = Transcript::new(window, iv, input, checked);
                    let mut reference = Transcript::new(window, iv, input, checked);
                    for t in [&mut bulk, &mut reference] {
                        t.next_scalar().unwrap();
                        t.sibling().unwrap();
                    }
                    let expected: Result<Vec<_>, _> = (0..n).map(|_| reference.next_scalar()).collect();
                    let actual = bulk.next_scalars(n);
                    assert_eq!(actual, expected, "checked={checked} count={n} bytes={len}");
                    assert_eq!(actual.is_ok(), n <= len / 24);
                    assert_eq!(bulk.proof, reference.proof);
                    assert_eq!(bulk.proof.len(), if actual.is_ok() { len - n * 24 } else { len % 8 });
                    assert_eq!(bulk.read, reference.read);
                    assert_eq!(bulk.path_bytes, reference.path_bytes);
                    assert_eq!(bulk.path_bytes(), 32);
                    assert_eq!(bulk.checked(), checked);
                    assert_eq!(bulk.scalars_read(), 1 + n.min(len / 24));
                    assert_eq!(bulk.samples(3), reference.samples(3));
                    assert_eq!(bulk.finish(), reference.finish());
                }
            }
        }
    }
}

#[cfg(test)]
mod merkle_root_tests {
    use super::*;

    #[test]
    fn exact_root_decision_in_both_modes() {
        let root = Digest([16u8; 32]);
        for checked in [false, true] {
            for n in [0, 1, 3, 8] {
                let mut nodes = vec![(0, root); n];
                let reference = |nodes: &[(u64, Digest)]| {
                    !checked || nodes.iter().all(|&(_, value)| value == root)
                };
                assert!(Transcript::merkle_root(checked, &nodes, root).is_ok());
                for j in 0..n {
                    for k in 0..32 {
                        nodes[j].1.0[k] ^= 1;
                        let actual = Transcript::merkle_root(checked, &nodes, root);
                        assert_eq!(actual.is_ok(), reference(&nodes));
                        if checked {
                            assert!(matches!(actual, Err(VerifierError::MerkleRootMismatch)));
                        }
                        nodes[j].1.0[k] ^= 1;
                    }
                }
            }
        }
    }
}
