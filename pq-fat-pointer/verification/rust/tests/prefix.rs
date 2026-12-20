//! Small checks against the wire layout, including incomplete bitmap words.
//! No test result is used as a premise of the Lean correspondence theorem.

use rust_roster::prefix_len;

fn fixture(n: usize, voters: &[usize], weight: impl Fn(usize) -> u32) -> (Vec<u8>, Vec<u8>) {
    let mut s = vec![0; 238];
    s[64] = 1;
    s[75] = 128;
    s[76..78].copy_from_slice(&(n as u16).to_le_bytes());
    let mut p = vec![0; 52 * n + 80 * voters.len()];
    for &i in voters {
        s[78 + i / 8] |= 1 << (i % 8);
    }
    for i in 0..n {
        let row = &mut p[52 * i..52 * (i + 1)];
        row[..2].copy_from_slice(&(i as u16).to_le_bytes());
        row[48..].copy_from_slice(&weight(i).to_le_bytes());
    }
    (s, p)
}

#[test]
fn sparse_boundary_bits_and_maximum_stakes() {
    for n in [1, 7, 8, 9, 31, 32, 33, 255, 256, 257, 1023, 1024] {
        let (s, p) = fixture(n, &[n - 1], |i| if i == n - 1 { u32::MAX } else { 1 });
        assert_eq!(prefix_len(&s, &p), 52 * n + 80);
        let all: Vec<_> = (0..n).collect();
        let (s, p) = fixture(n, &all, |_| u32::MAX);
        assert_eq!(prefix_len(&s, &p), 132 * n);
    }
}

#[test]
fn strict_quorum_and_little_endian_stake() {
    for (signed, others, expected) in [
        (2, 1, 0),
        (3, 1, 184),
        (1, 1, 0),
        (1 << 24, 1, 184),
        (256, 128, 0),
        (257, 128, 184),
        (u32::MAX - 1, u32::MAX / 2, 0),
        (u32::MAX, u32::MAX / 2, 184),
    ] {
        let (s, p) = fixture(2, &[1], |i| if i == 1 { signed } else { others });
        assert_eq!(prefix_len(&s, &p), expected);
    }
    let (s, p) = fixture(3, &[], |_| 1);
    assert_eq!(prefix_len(&s, &p), 0);
}

#[test]
fn key_uniqueness_and_positive_stake_cover_non_signers() {
    let (s, mut p) = fixture(3, &[0], |i| if i == 0 { 5 } else { 1 });
    assert_eq!(prefix_len(&s, &p), p.len());
    p.copy_within(52..100, 104);
    assert_eq!(prefix_len(&s, &p), 0);
    p[151] ^= 1;
    assert_eq!(prefix_len(&s, &p), p.len());
    p[152..156].fill(0);
    assert_eq!(prefix_len(&s, &p), 0);
}

#[test]
fn dimensions_and_high_bits() {
    let (s, mut p) = fixture(33, &[32], |i| if i == 32 { 100 } else { 1 });
    p.resize(1 << 20, 0);
    for at in [33, 34, 63, 64, 1023] {
        let mut altered = s.clone();
        altered[78 + at / 8] |= 1 << (at % 8);
        assert_eq!(prefix_len(&altered, &p), 0);
    }
    for n in [0u16, 1025, u16::MAX] {
        let mut altered = s.clone();
        altered[76..78].copy_from_slice(&n.to_le_bytes());
        assert_eq!(prefix_len(&altered, &p), 0);
    }
}

#[test]
fn precommit_and_nonzero_height() {
    let (mut s, p) = fixture(1, &[0], |_| 1);
    s[64] = 0;
    assert_eq!(prefix_len(&s, &p), 0);
    for k in 64..72 {
        s[k] = 0x80;
        assert_eq!(prefix_len(&s, &p), 132);
        s[k] = 0;
    }
    s[71] = 1;
    s[72..76].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
    assert_eq!(prefix_len(&s, &p), 0);
}

#[test]
fn exact_statement_minimum_proof_and_maximum_size() {
    let (mut s, mut p) = fixture(1, &[0], |_| 1);
    for len in 0..s.len() {
        assert_eq!(prefix_len(&s[..len], &p), 0);
    }
    for len in 0..p.len() {
        assert_eq!(prefix_len(&s, &p[..len]), 0);
    }
    s.push(0);
    assert_eq!(prefix_len(&s, &p), 0);
    s.pop();
    // The downstream verifier checks the commitment, hints and tail.
    s[206..].fill(0x12);
    p[52..].fill(0x34);
    p.resize(1 << 20, 0x56);
    assert_eq!(prefix_len(&s, &p), 132);
    p.push(0);
    assert_eq!(prefix_len(&s, &p), 0);
}

#[test]
fn returned_regions_are_adjacent_borrowed_subslices() {
    for n in [1, 3, 31, 32, 33, 1023, 1024] {
        let (s, mut p) = fixture(n, &[n - 1], |i| if i + 1 == n { u32::MAX } else { 1 });
        let used = p.len();
        for (i, b) in p[52 * n..].iter_mut().enumerate() {
            *b = (i + 11) as u8;
        }
        for suffix in [0, 1, 173, (1 << 20) - used] {
            p.resize(used + suffix, 0xd7);
            let (rows, hints, tail) = rust_roster::admit(&s, &p).expect("admissible fixture");
            for (actual, expected) in [
                (rows, &p[..52 * n]),
                (hints, &p[52 * n..used]),
                (tail, &p[used..]),
            ] {
                assert_eq!(actual, expected);
                assert!(std::ptr::eq(actual, expected));
            }
        }
    }
}

#[test]
fn failed_admission_never_returns_a_partial_region() {
    let (s, mut p) = fixture(3, &[0, 2], |i| if i == 0 { 2 } else { 1 });
    for end in 0..p.len() {
        assert!(rust_roster::admit(&s, &p[..end]).is_none());
    }
    assert!(rust_roster::admit(&s, &p).is_some());
    p[48] = 1;
    assert!(rust_roster::admit(&s, &p).is_none());
    p[48] = 2;
    p[52..100].fill(0);
    assert!(rust_roster::admit(&s, &p).is_none());
    let (s, mut p) = fixture(1, &[0], |_| 1);
    p.resize((1 << 20) + 1, 0);
    assert!(rust_roster::admit(&s, &p).is_none());
}
