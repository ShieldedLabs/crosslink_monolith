//! Dependency-free decoding of the existing fixed-width public statement.
//! Every byte string of this length describes fields. Vote, roster and
//! bitmap validity are checked separately by the caller.

pub const BYTES: usize = 238;

pub struct Fields {
    pub namespace: [u8; 32],
    pub tfc_hash: [u8; 32],
    pub height: u64,
    pub round: u32,
    pub seats: u16,
    pub bitmap: [u32; 32],
    pub roster: [u8; 32],
}

// The fixed-length guard in statement covers all field ranges.
fn block<const N: usize>(raw: &[u8], start: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&raw[start..start + N]);
    out
}

fn bitmap(raw: &[u8]) -> [u32; 32] {
    let mut words = [0; 32];
    let mut i = 0;
    while i < 32 {
        words[i] = u32::from_le_bytes(block(raw, 78 + 4 * i));
        i += 1;
    }
    words
}

pub fn statement(raw: &[u8]) -> Option<Fields> {
    if raw.len() != BYTES {
        return None;
    }
    Some(Fields {
        namespace: block(raw, 0),
        tfc_hash: block(raw, 32),
        height: u64::from_le_bytes(block(raw, 64)),
        round: u32::from_le_bytes(block(raw, 72)),
        seats: u16::from_le_bytes(block(raw, 76)),
        bitmap: bitmap(raw),
        roster: block(raw, 206),
    })
}

#[cfg(test)]
mod tests {
    use super::{BYTES, statement};

    #[test]
    fn field_endpoints_and_order() {
        let raw: [u8; BYTES] = std::array::from_fn(|i| i as u8);
        let fields = statement(&raw).unwrap();
        assert_eq!(fields.namespace, raw[..32]);
        assert_eq!(fields.tfc_hash, raw[32..64]);
        assert_eq!(fields.height, 0x4746454443424140);
        assert_eq!(fields.round, 0x4b4a4948);
        assert_eq!(fields.seats, 0x4d4c);
        assert_eq!(fields.bitmap[0], 0x51504f4e);
        assert_eq!(fields.bitmap[31], 0xcdcccbca);
        assert_eq!(fields.roster, raw[206..]);
    }

    #[test]
    fn lengths_and_syntactically_valid_extremes() {
        let raw = [u8::MAX; BYTES + 16];
        for n in 0..=raw.len() {
            assert_eq!(statement(&raw[..n]).is_some(), n == BYTES);
        }
        let ones = statement(&raw[..BYTES]).unwrap();
        assert_eq!(ones.height, u64::MAX);
        assert_eq!(ones.round, u32::MAX);
        assert_eq!(ones.seats, u16::MAX);
        assert_eq!(ones.bitmap, [u32::MAX; 32]);
        let zero = statement(&[0; BYTES]).unwrap();
        assert_eq!(zero.bitmap, [0; 32]);
    }
}
