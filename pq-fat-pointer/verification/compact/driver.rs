// Appended to the unchanged portable roster crate by translate.py.
// The caller chooses the compact profile independently of the proof bytes.

fn u32_at(bytes: &[u8], offset: usize) -> usize {
    u16_at(bytes, offset) + 65_536 * u16_at(bytes, offset + 2)
}

fn supported(version: usize, profile: usize, parameters: &[u8]) -> bool {
    version == 4 && profile == 1 && parameters.len() == 4 && u32_at(parameters, 0) == 257
}

/// Check the two lengths before inspecting either input.
fn dimensions(statement_len: usize, proof_len: usize) -> bool {
    statement_len == 238 && proof_len <= 1_048_576 && proof_len >= 12
}

/// Check the eight marker bytes and the exact little-endian payload length.
fn payload(proof: &[u8]) -> Option<&[u8]> {
    if proof.len() < 12
        || u32_at(proof, 0) != 0x0450_4643
        || u32_at(proof, 4) != 257
        || u32_at(proof, 8) != proof.len() - 12
    {
        return None;
    }
    let (_, data) = proof.split_at(12);
    Some(data)
}

/// Compare the entire commitment field at the end of the public statement.
fn matches_root(statement: &[u8], root: &[u8; 32]) -> bool {
    let mut i = 0;
    while i < 32 {
        if statement[206 + i] != root[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// All cryptographic work has the same public inputs as the decision.
/// The transcript reader must authenticate openings and consume both ends.
/// The equation checker must exhaust the resulting event stream.
pub trait Kernel {
    type Tape;

    fn root(rows: &[u8]) -> [u8; 32];
    fn read(statement: &[u8], rows: &[u8], hints: &[u8], tail: &[u8]) -> Option<Self::Tape>;
    fn equations(statement: &[u8], rows: &[u8], hints: &[u8], events: Self::Tape) -> bool;
}

/// V4 candidate. All borrowed parts originate from this proof.
pub fn verify<K: Kernel>(
    version: usize,
    profile: usize,
    parameters: &[u8],
    statement: &[u8],
    proof: &[u8],
) -> bool {
    if !dimensions(statement.len(), proof.len()) || !supported(version, profile, parameters) {
        return false;
    }
    let Some(data) = payload(proof) else {
        return false;
    };
    let Some((rows, hints, tail)) = admit(statement, data) else {
        return false;
    };
    if !matches_root(statement, &K::root(rows)) {
        return false;
    }
    let Some(events) = K::read(statement, rows, hints, tail) else {
        return false;
    };
    K::equations(statement, rows, hints, events)
}
