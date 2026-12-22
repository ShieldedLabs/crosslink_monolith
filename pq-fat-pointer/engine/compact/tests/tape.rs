use rust_roster::{tape_back, tape_front, tape_scalar};

#[test]
fn scalars_match_three_successive_little_endian_words() {
    for mode in 0..4 {
        let data = (0..=1024)
            .map(|i| match mode {
                0 => (i * 113 + 5) as u8,
                1 => 255,
                2 if i < 8 => 255,
                _ => 0,
            })
            .collect::<Vec<_>>();
        for len in 0..=data.len() {
            let mut rest = &data[..len];
            let mut word = || {
                let (bytes, tail) = rest.split_first_chunk::<8>()?;
                rest = tail;
                Some(u64::from_le_bytes(*bytes))
            };
            let expected = (|| Some((word()?, word()?, word()?)))();
            assert_eq!(tape_scalar(&data[..len]), (expected, rest));
        }
    }
}

#[test]
fn arbitrary_windows_and_boundary_sizes() {
    let data: Vec<u8> = (0..=1024).map(|i| (i * 113 + 5) as u8).collect();
    for len in 0..=data.len() {
        let p = &data[..len];
        for n in [
            0,
            1,
            8,
            16,
            24,
            32,
            48 * 8,
            64 * 8,
            len,
            len + 1,
            usize::MAX,
        ] {
            let (front, back) = (tape_front(p, n), tape_back(p, n));
            if n > len {
                assert_eq!((front, back), (None, None));
            } else {
                assert_eq!(front, Some((&p[..n], &p[n..])));
                assert_eq!(back, Some((&p[len - n..], &p[..len - n])));
            }
        }
    }
}

#[test]
fn interleaving_matches_the_pre_split_reference() {
    // Two 8-byte words, a 32-byte sibling, a scalar and a 48-word row.
    // Place siblings and rows in the reverse *token* order on the wire.
    let wire: Vec<u8> = (0..457).map(|i| (i * 73 + 19) as u8).collect();
    let sizes = [(true, 8), (false, 32), (true, 8), (true, 24), (false, 384)];
    for len in 0..=wire.len() {
        let mut p = &wire[..len];
        let mut chunks = Vec::new();
        for (front, n) in sizes {
            let Some((token, rest)) = (if front {
                tape_front(p, n)
            } else {
                tape_back(p, n)
            }) else {
                break;
            };
            chunks.push(token);
            p = rest;
        }
        assert_eq!(chunks.len() == sizes.len() && p.is_empty(), len == 456);
        if len == 456 {
            assert_eq!(
                chunks,
                [
                    &wire[..8],
                    &wire[424..456],
                    &wire[8..16],
                    &wire[16..40],
                    &wire[40..424]
                ]
            );
        }
    }
}
