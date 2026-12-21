//! Check every coefficient of the Rust BLAKE3 wiring transpose and emit
//! the corresponding forward columns for formal/CheckWireMatrix.lean.
mod support;

use anyhow::{Result, ensure};
use native_blake3::engine::{FOLDED, TRIPLES, Triple, transpose, wires};
use primitives::field::F192 as F;
use std::io::{BufWriter, Write};

const GROUPS: usize = TRIPLES / 32;
const _: () = assert!(TRIPLES.is_multiple_of(64));

fn main() -> Result<()> {
    let mut q = vec![F::ZERO; FOLDED];
    let mut gates = vec![Triple::default(); TRIPLES];
    let mut matrix = Vec::with_capacity((FOLDED + 1) * GROUPS);
    // Every witness coordinate in order, followed by the IV selector.
    for j in 0..=FOLDED {
        let active = if j == FOLDED { F::ONE } else { F::ZERO };
        if j < FOLDED {
            q[j] = F::ONE;
        }
        gates.fill(Triple {
            x: F::Y,
            y: F::Y,
            z: F::Y,
        });
        wires(&q, active, &mut gates);
        for group in gates.as_chunks::<32>().0 {
            matrix.push(support::pack(group)?);
        }
        if j < FOLDED {
            q[j] = F::ZERO;
        }
    }
    // The transpose uses only field addition. Test 64 gates per pass,
    // assigning an independent bit to each x, y and z output. The three
    // 64-bit limbs therefore reveal all 192 coefficients without hashing.
    for first in (0..TRIPLES).step_by(64) {
        gates.fill(Triple::default());
        for (k, g) in gates[first..first + 64].iter_mut().enumerate() {
            let bit = 1 << k;
            *g = Triple {
                x: F::new(bit, 0, 0),
                y: F::new(0, bit, 0),
                z: F::new(0, 0, bit),
            };
        }
        let (coeffs, iv) = transpose(&gates);
        ensure!(coeffs.len() == FOLDED, "wrong transpose length");
        for (j, v) in coeffs.into_iter().chain([iv]).enumerate() {
            let off = j * GROUPS + first / 32;
            let expected = std::array::from_fn(|i| {
                u64::from(matrix[off][i]) | (u64::from(matrix[off + 1][i]) << 32)
            });
            ensure!(
                v.to_limbs() == expected,
                "transpose mismatch at column {j}, gate block {first}"
            );
        }
    }
    let mut out = BufWriter::new(std::io::stdout().lock());
    for column in matrix.as_chunks::<GROUPS>().0 {
        for &[x, y, z] in column {
            write!(out, "{x} {y} {z} ")?;
        }
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}
