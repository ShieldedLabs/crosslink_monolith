//! Test the native struct conversion against the unmodified bincode reader.
use super::{decode_statement, wire};

fn check(bytes: &[u8]) {
    let decoded = decode_statement(bytes);
    assert_eq!(decoded.is_some(), bytes.len() == wire::STATEMENT);
    assert_eq!(decoded, wire::decode(bytes).ok());
    if let Some(st) = decoded {
        assert_eq!(wire::encode(&st).as_slice(), bytes);
    }
}

#[test]
fn bincode_agrees_on_every_single_bit_and_all_field_boundaries() {
    let mut raw = [0; wire::STATEMENT];
    check(&raw);
    for i in 0..raw.len() {
        for j in 0..8 {
            raw[i] = 1 << j;
            check(&raw);
        }
        raw[i] = 0;
    }
    raw.fill(0xff);
    check(&raw);
    for shift in 0..=255u8 {
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte = shift.wrapping_add((i as u8).wrapping_mul(73));
        }
        check(&raw);
    }
}

#[test]
fn reject_truncated_and_trailing_statements() {
    let mut raw = [0; wire::STATEMENT + 8];
    for (i, byte) in raw.iter_mut().enumerate() {
        *byte = i as u8;
    }
    for n in 0..=raw.len() {
        check(&raw[..n]);
    }
}
