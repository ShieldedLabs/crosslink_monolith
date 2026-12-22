use rust_roster::{tape_back, tape_front, tape_root, tape_scalar, tape_sibling};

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

#[test]
fn digest_reads_match_both_ends_and_little_endian_halves() {
    let data: Vec<u8> = (0..1032).map(|i| (i * 113 + 5) as u8).collect();
    let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap());
    for offset in 0..8 {
        for len in 0..=1024 {
            let p = &data[offset..offset + len];
            let root = p.split_first_chunk::<32>().map(|(d, rest)| {
                let a = (word(&d[..8]), word(&d[8..16]), 0);
                let b = (word(&d[16..24]), word(&d[24..]), 0);
                (*d, (a, b), rest)
            });
            let sibling = p.split_last_chunk::<32>().map(|(rest, d)| (*d, rest));
            assert_eq!(tape_root(p), root);
            assert_eq!(tape_sibling(p), sibling);
        }
    }
}

#[test]
fn opening_propagates_errors_and_stops_at_the_failing_operation() {
    use rust_roster::{OodReader, read_ood};

    #[derive(Debug, PartialEq, Eq, Clone, Copy)]
    enum Failure {
        Root,
        Value,
    }

    struct Recorder {
        fail: Option<Failure>,
        trace: Vec<u8>,
    }

    impl OodReader for Recorder {
        type Error = Failure;

        fn root(&mut self) -> Result<[u8; 32], Self::Error> {
            self.trace.push(b'R');
            if self.fail == Some(Failure::Root) {
                Err(Failure::Root)
            } else {
                Ok([0xa7; 32])
            }
        }

        fn draw(&mut self) {
            self.trace.push(b'D');
        }

        fn value(&mut self) -> Result<(), Self::Error> {
            self.trace.push(b'V');
            if self.fail == Some(Failure::Value) {
                Err(Failure::Value)
            } else {
                Ok(())
            }
        }
    }

    for fail in [None, Some(Failure::Root), Some(Failure::Value)] {
        for count in 0..=30 {
            let mut reader = Recorder {
                fail,
                trace: Vec::new(),
            };
            let result = read_ood(&mut reader, count);
            assert_eq!(result, fail.map_or(Ok([0xa7; 32]), Err));
            let mut trace = vec![b'R'];
            if fail != Some(Failure::Root) {
                trace.extend(std::iter::repeat_n(b'D', count));
                trace.push(b'V');
            }
            assert_eq!(reader.trace, trace);
        }
    }
    let mut reader = Recorder {
        fail: Some(Failure::Root),
        trace: Vec::new(),
    };
    assert_eq!(read_ood(&mut reader, usize::MAX), Err(Failure::Root));
    assert_eq!(reader.trace, b"R");
}

#[test]
fn transcript_writes_and_rollover_preserve_every_slot() {
    use rust_roster::{TapeXof, tape_absorb, tape_buffer, tape_squeeze};
    struct Inspect;
    impl TapeXof for Inspect {
        fn output(frame: &[u8]) -> ([u8; 32], [u8; 32]) {
            let count = frame[32..]
                .chunks_exact(32)
                .take_while(|s| s[24] == 1)
                .count();
            assert_eq!(frame.len(), (count / 2 + 1) * 64);
            assert!(count <= 4);
            for (i, slot) in frame[32..].chunks_exact(32).enumerate() {
                if i < count {
                    assert_eq!(&slot[..24], &[i as u8 + 1; 24]);
                    assert_eq!(&slot[24..], &1u64.to_le_bytes());
                } else {
                    assert_eq!(slot, &[0; 32]);
                }
            }
            ([count as u8; 32], [frame[0] + 1; 32])
        }
    }
    let mut t = tape_buffer(&[21; 32]);
    for i in 0..=12usize {
        let used = i.saturating_sub(1) % 4 + usize::from(i > 0);
        let round = i.saturating_sub(1) / 4;
        let mut probe = t.clone();
        let (data, count) = probe.snapshot();
        assert_eq!(count, used);
        assert_eq!(&data[..32], &[21 + round as u8; 32]);
        assert!(data[32 * (used + 1)..].iter().all(|&b| b == 0));
        assert_eq!(tape_squeeze::<Inspect>(&mut probe), [used as u8; 32]);
        assert_eq!(
            probe.snapshot(),
            tape_buffer(&[22 + round as u8; 32]).snapshot()
        );
        let mut slot = [0; 32];
        slot[..24].fill((i % 4 + 1) as u8);
        slot[24..].copy_from_slice(&1u64.to_le_bytes());
        tape_absorb::<Inspect>(&mut t, &slot);
    }
}
