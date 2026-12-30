//! A sumcheck that holds the cells of a batch of calls to a circuit: which are public, which repeat
//! the output of another call, and which are the prover's own.
//!
//! A cell is two 64-bit words of a call, `lo + Y*hi`. Cells 0 and 1 are the key, 2 to 5 the message,
//! 6 the counter with the length and flags, 7 and 8 the output. Every constraint is weighted by its
//! row's coordinate of an equality tensor and a random factor of its column. The guest computes the
//! public side itself, so nothing here compares against it.

use crate::{Call, F, WORDS};
use anyhow::{Result, ensure};
use primitives::multilinear::eq_table;
use rayon::prelude::*;

pub const CELLS: usize = 9;
/// Cells in the first 32 words of a row, a power of two that holds all of [`CELLS`].
pub(crate) const SENT: usize = 16;

/// What the circuit holds a cell to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wire {
    #[default]
    Free,
    Public,
    Output {
        row: u32,
        cell: u8,
    },
}

pub type Wires = [Wire; CELLS];

fn cell_words(call: &Call, cell: usize) -> &[u32] {
    &call[4 * cell..][..4]
}

/// Whether every repeated cell repeats what the wires say.
pub(crate) fn check(calls: &[Call], wires: &[Wires]) -> Result<()> {
    ensure!(calls.len() == wires.len(), "one row of wires a call");
    for (i, row) in wires.iter().enumerate() {
        for (m, wire) in row.iter().enumerate() {
            if let Wire::Output { row, cell } = *wire {
                let (row, cell) = (row as usize, usize::from(cell));
                ensure!(row < calls.len() && matches!(cell, 7 | 8), "no such output");
                ensure!(
                    cell_words(&calls[row], cell) == cell_words(&calls[i], m),
                    "cell {m} of call {i} differs from its source"
                );
            }
        }
    }
    Ok(())
}

/// The rounds, sent as the constant and the leading coefficient of each message, then the cells of
/// the first [`SENT`] columns at the point they end in.
pub(crate) fn prove(
    rows: &[[u64; WORDS]],
    wires: &[Wires],
    at: &[F],
    columns: &[F; CELLS],
    mut round: impl FnMut([F; 2]) -> F,
) -> (Vec<F>, Vec<F>) {
    let eq = eq_table(at);
    let mut weights = vec![vec![F::ZERO; rows.len()]; CELLS];
    for (i, row) in wires.iter().enumerate() {
        for (m, wire) in row.iter().enumerate() {
            if *wire != Wire::Free {
                let w = eq[i] * columns[m];
                weights[m][i] += w;
                if let Wire::Output { row, cell } = *wire {
                    weights[usize::from(cell)][row as usize] += w;
                }
            }
        }
    }
    let cell = |row: &[u64; WORDS], m: usize| F::new(row[2 * m], row[2 * m + 1], 0);
    let mut cells: Vec<Vec<F>> = (0..CELLS)
        .into_par_iter()
        .map(|m| rows.iter().map(|row| cell(row, m)).collect())
        .collect();
    let mut point = Vec::with_capacity(at.len());
    for _ in at {
        let message = weights
            .par_iter()
            .zip(&cells)
            .map(|(w, x)| {
                let pairs = w.as_chunks::<2>().0.iter().zip(x.as_chunks::<2>().0);
                pairs.fold([F::ZERO; 2], |[a, c], (w, x)| {
                    [a + w[0] * x[0], c + (w[0] + w[1]) * (x[0] + x[1])]
                })
            })
            .reduce(|| [F::ZERO; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
        let t = round(message);
        weights.par_iter_mut().chain(&mut cells).for_each(|v| {
            for i in 0..v.len() / 2 {
                v[i] = v[2 * i] + t * (v[2 * i] + v[2 * i + 1]);
            }
            v.truncate(v.len() / 2);
        });
        point.push(t);
    }
    let eq = eq_table(&point);
    let sent = (0..SENT)
        .into_par_iter()
        .map(|m| rows.iter().zip(&eq).map(|(row, &w)| w * cell(row, m)).sum())
        .collect();
    (point, sent)
}

/// The claim on the committed words that the sent cells and four more challenges come to.
pub(crate) fn claim(point: &[F], sent: &[F], select: &[F]) -> (Vec<F>, F) {
    let one = F::ONE;
    // A cell is its low word plus Y times its high one, an equality tensor at Y / (1 + Y) up to this factor.
    let scale = (one + F::Y).inv();
    let mut full = vec![F::Y * scale];
    full.extend_from_slice(select);
    full.extend([F::ZERO; 3]);
    full.extend_from_slice(point);
    let sum: F = eq_table(select)
        .into_iter()
        .zip(sent)
        .map(|(w, &x)| w * x)
        .sum();
    (full, sum * scale)
}
