//! The witness of guest/circuit.py: every compression of a certificate in one circuit, and the wires
//! between them, which the guest derives again from the public cells alone.

use super::*;
use crate::quorum::{LEAF_SEATS, Tree};
use native_blake3::{Call, Wire, Wires};
use signature::{CALLS, KEY, VOTE};

/// Rows of a seat, the first of them those of its signature.
const SEAT_ROWS: usize = 512;
/// The fewest rows native-blake3 proves.
const MIN_ROWS: usize = 1024;
const LEAF: usize = CALLS;
const NODE: usize = CALLS + 1;

/// First row and Merkle path height of each layer. Its 89 chain rows come first, then the quads.
const LAYERS: [(usize, usize); 2] = [(150, 14), (274, 20)];

fn copy(row: usize, cell: u8) -> Wire {
    Wire::Copy {
        row: row as u32,
        cell,
    }
}

/// The nodes the two WOTS layers sign, which the guest must know to know the chains' lengths.
fn signed_nodes(rows: &[Call]) -> [[u32; 4]; 2] {
    LAYERS.map(|(at, _)| rows[at - 1][28..32].try_into().unwrap())
}

/// The wires of one signature's rows, the first of which is `base` in the circuit.
fn signature_wires(rows: &[Call], base: usize) -> Vec<Wires> {
    use Wire::{Free, Public};
    // Everything public but the two nodes a path row or the four a quad row takes.
    const INPUT: Wires = [
        Public, Public, Public, Public, Public, Public, Public, Free, Free,
    ];
    let digest: [u32; 8] = rows[2][28..].try_into().unwrap();
    let bit = |i: usize| digest[i / 32] >> (i % 32) & 1 == 1;
    let from = |row: usize| copy(base + row, 7);
    let mut wires = vec![INPUT; CALLS];

    // The message key, the framed message and the digest. The salt goes into the first and the last.
    wires[0][2..4].fill(Free);
    for i in 0..2 {
        let side = i as u8;
        wires[1][i] = copy(base, 7 + side);
        wires[1][3 + i] = copy(base + VOTE, 7 + side);
        wires[2][2 + i] = copy(base + 1, 7 + side);
        wires[2][4 + i] = copy(base, 2 + side);
    }
    wires[2][7..].fill(Public);
    wires[KEY][7..].fill(Public);

    let mut path = |first: usize, height: usize, first_bit: usize| {
        for h in 0..height {
            let side = usize::from(bit(first_bit + h));
            wires[first + h][2 + side] = from(first + h - 1);
            wires[first + h][3 - side] = Free;
        }
    };
    for tree in 0..11 {
        path(4 + 13 * tree, 12, 16 * tree);
    }
    let mut first_bit = 192;
    for (at, height) in LAYERS {
        path(at + 110, height, first_bit);
        first_bit += height;
    }

    for tree in 0..11 {
        wires[3 + 13 * tree][2] = Free;
        wires[146 + tree / 4][2 + tree % 4] = from(15 + 13 * tree);
    }
    for i in 0..3 {
        wires[149][2 + i] = from(146 + i);
    }
    for ((at, height), node) in LAYERS.into_iter().zip(signed_nodes(rows)) {
        wires[at - 1][7] = Public;
        wires[at + 109 + height][7] = Public;
        let node = node.iter().rev().fold(0, |n, &w| n << 32 | u128::from(w));
        let mut row = at;
        for (chain, digit) in signature::digits(node).into_iter().enumerate() {
            let end = row + usize::from(digit);
            let slot = &mut wires[at + 89 + chain / 4][2 + chain % 4];
            *slot = if digit == 0 { Free } else { from(end - 1) };
            for r in row..end {
                wires[r][2] = if r == row { Free } else { from(r - 1) };
            }
            row = end;
        }
        for child in 0..20 {
            wires[at + 105 + child / 4][2 + child % 4] = from(at + 89 + child);
        }
    }
    wires
}

fn cells_of(words: &[u32]) -> Vec<F192> {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    cells::pack_bytes(&bytes)
}

/// A certificate as a circuit, before the compressions are proven.
pub(crate) struct Circuit {
    pub calls: Vec<Call>,
    pub wires: Vec<Wires>,
    hints: Hints,
    /// The digest of all public cells.
    seed: Hash,
    claim: Claim,
}

impl Circuit {
    pub(crate) fn job(mut self) -> Result<Job> {
        let (stream, paths) = native_blake3::wired_witness(&self.calls, &self.wires, self.seed)?;
        let log = 8 + self.calls.len().ilog2() as usize;
        child::compression_hints(&mut self.hints, stream, &paths, log)?;
        Ok(Job {
            claim: self.claim,
            hints: self.hints,
            children: vec![],
        })
    }
}

impl Tree<'_> {
    /// The circuit of the seats under a node.
    pub(crate) fn circuit(&self, index: usize) -> Result<Circuit> {
        let width = self.width(index);
        ensure!(width <= LEAF_SEATS, "too many seats for one proof");
        let first = index * width - self.seats();
        let real = self.batch.rows.len();
        let mut h = self.start(index);
        h.cells("depth", vec![cells::count(width.ilog2() as usize)]);
        let mut calls = vec![quorum::dummy(); MIN_ROWS.max(width * SEAT_ROWS)];
        let mut wires = vec![Wires::default(); calls.len()];
        let mut hashes = Vec::with_capacity(32 * width + 64);
        for (local, seat) in (first..first + width).enumerate() {
            let base = local * SEAT_ROWS;
            let selected = self.batch.context.selected(seat as u16);
            let mut record = vec![F192::new(u64::from(selected), 0, 0)];
            if let Some(row) = self.batch.rows.get(seat) {
                let member = row.member().map_err(anyhow::Error::msg)?;
                record.push(F192::new(member.stake, 0, 0));
                let mut key = [0; 32];
                key[..24].copy_from_slice(&member.key);
                record.extend(cells::pack_bytes(&key));
                record.extend(cells::pack_bytes(&member.finalizer));
                h.digits("stake_digits", &member.stake.to_le_bytes()[..7]);
                calls[base + LEAF] = self.calls[self.seats() + seat];
                wires[base + LEAF][..7].fill(Wire::Public);
                if let Some(sig) = &row.signature {
                    let rows =
                        signature::trace(&mut h, &self.vote, &member.finalizer, &member.key, sig)?;
                    let digest = &rows[2][28..];
                    let nibbles: Vec<u8> = (0..64)
                        .map(|i| (digest[i / 8] >> (4 * (i % 8)) & 15) as u8)
                        .collect();
                    h.digits("nibbles", &nibbles);
                    record[3] = cells_of(&rows[KEY][32..])[0];
                    record.extend(cells_of(digest));
                    record.extend(cells_of(signed_nodes(&rows).as_flattened()));
                    record.extend(cells_of(&rows[KEY][11..23]));
                    wires[base..][..CALLS].copy_from_slice(&signature_wires(&rows, base));
                    calls[base..][..CALLS].copy_from_slice(&rows);
                }
            }
            record.resize(13, F192::ZERO);
            hashes.extend(keccak256::hash(&cells::cell_bytes(record.iter().copied())));
            h.cells("seat", record);
        }
        for node in 1..width {
            let row = node * SEAT_ROWS + NODE;
            // The same node counted from the root of the whole tree.
            calls[row] = self.calls[node + ((index - 1) << node.ilog2())];
            wires[row][..7].fill(Wire::Public);
            for side in 0..2 {
                let child = 2 * node + side;
                let source = if child < width {
                    child * SEAT_ROWS + NODE
                } else if first + child - width < real {
                    (child - width) * SEAT_ROWS + LEAF
                } else {
                    continue;
                };
                wires[row][2 + 2 * side] = copy(source, 7);
                wires[row][3 + 2 * side] = copy(source, 8);
            }
        }
        let top = if width == 1 { LEAF } else { SEAT_ROWS + NODE };
        wires[top][7..].fill(Wire::Public);

        let root = &self.nodes[index];
        h.cells("roster_root", hash_to_scalars(&root.root).to_vec());
        hashes.extend(root.root);
        hashes.extend(self.vote);
        h.push("totals", [root.total, root.signed]);
        for v in [root.total, root.signed] {
            h.digits("weight", &v.to_le_bytes());
        }
        self.certify(&mut h, index);

        native_blake3::check_wires(&calls, &wires)?;
        Ok(Circuit {
            calls,
            wires,
            hints: h,
            seed: keccak256::hash(&hashes),
            claim: self.claim(index),
        })
    }
}
