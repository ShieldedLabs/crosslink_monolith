//! Portable admission check for a single flat certificate's roster prefix.
//!
//! The public entry point has two byte-slice inputs and no external dependencies.
//! Its output only describes the structurally admissible prefix. It does not
//! check the commitment, signatures, hints or remaining proof.

#![no_std]
#![forbid(unsafe_code)]

fn u16_at(bytes: &[u8], offset: usize) -> usize {
    bytes[offset] as usize + 256 * bytes[offset + 1] as usize
}

fn stake(proof: &[u8], i: usize) -> u64 {
    let offset = 52 * i + 48;
    u16_at(proof, offset) as u64 + 65536 * u16_at(proof, offset + 2) as u64
}

fn nonzero_height(statement: &[u8]) -> bool {
    let mut j = 0;
    while j < 8 {
        if statement[64 + j] != 0 {
            return true;
        }
        j += 1;
    }
    false
}

fn selected(statement: &[u8], i: usize) -> bool {
    (statement[78 + i / 8] >> (i % 8)) & 1 == 1
}

fn clean_tail(statement: &[u8], mut i: usize) -> bool {
    while i < 1024 {
        if selected(statement, i) {
            return false;
        }
        i += 1;
    }
    true
}

fn same_key(proof: &[u8], i: usize, j: usize) -> bool {
    let mut k = 0;
    while k < 48 {
        if proof[52 * i + k] != proof[52 * j + k] {
            return false;
        }
        k += 1;
    }
    true
}

fn fresh_key(proof: &[u8], i: usize) -> bool {
    let mut j = 0;
    while j < i {
        if same_key(proof, i, j) {
            return false;
        }
        j += 1;
    }
    true
}

fn valid_rows(proof: &[u8], n: usize) -> bool {
    let mut i = 0;
    while i < n {
        if stake(proof, i) == 0 || !fresh_key(proof, i) {
            return false;
        }
        i += 1;
    }
    true
}

fn tally(statement: &[u8], proof: &[u8], n: usize) -> (u64, u64, usize) {
    let mut total = 0;
    let mut signed = 0;
    let mut count = 0;
    let mut i = 0;
    while i < n {
        let weight = stake(proof, i);
        total += weight;
        if selected(statement, i) {
            signed += weight;
            count += 1;
        }
        i += 1;
    }
    (total, signed, count)
}

/// Return zero on rejection. On success return the byte offset immediately
/// after the roster and one 80-byte hint slot per selected position.
/// The caller still has to authenticate that data and check the proof body.
pub fn prefix_len(statement: &[u8], proof: &[u8]) -> usize {
    if statement.len() != 238 || proof.len() > 1_048_576 {
        return 0;
    }
    if !nonzero_height(statement) || statement[75] < 128 {
        return 0;
    }
    let n = u16_at(statement, 76);
    if n == 0 || n > 1024 || proof.len() < 52 * n {
        return 0;
    }
    if !clean_tail(statement, n) || !valid_rows(proof, n) {
        return 0;
    }
    let (total, signed, count) = tally(statement, proof, n);
    if 3 * signed <= 2 * total {
        return 0;
    }
    let used = 52 * n + 80 * count;
    if used > proof.len() {
        return 0;
    }
    used
}

/// The borrowed roster bytes, the reserved hints and the untouched proof body.
/// Admission authorises no vote. The caller still needs all three slices.
pub type Admitted<'a> = (&'a [u8], &'a [u8], &'a [u8]);

/// Return three adjacent subslices on success. Reject without producing a
/// partial result. No allocation or copy of the proof is needed.
pub fn admit<'p>(statement: &[u8], proof: &'p [u8]) -> Option<Admitted<'p>> {
    let used = prefix_len(statement, proof);
    if used == 0 {
        return None;
    }
    let (prefix, body) = proof.split_at(used);
    let (roster, hints) = prefix.split_at(52 * u16_at(statement, 76));
    Some((roster, hints, body))
}
