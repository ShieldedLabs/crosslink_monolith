use anyhow::{Result, ensure};
use native_blake3::engine::Triple;
use primitives::field::F192 as F;

/// Pack one group of Boolean gate values into three little-endian words.
pub fn pack(group: &[Triple; 32]) -> Result<[u32; 3]> {
    let mut xyz = [0u32; 3];
    for (i, g) in group.iter().enumerate() {
        for (z, v) in xyz.iter_mut().zip([g.x, g.y, g.z]) {
            ensure!(v == F::ZERO || v == F::ONE, "non-Boolean wire at bit {i}");
            *z |= u32::from(v == F::ONE) << i;
        }
    }
    Ok(xyz)
}
