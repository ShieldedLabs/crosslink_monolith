//! Independent byte-layout and routing oracle for signed test fixtures.
//! The test harness separately runs the two existing Rust verifiers.
use std::{env, fs};

type Pair<'a> = (&'a [u8], &'a [u8]);

fn read_u64(raw: &[u8]) -> u64 {
    u64::from_le_bytes(raw[..8].try_into().unwrap())
}

fn split(st: &[u8], packet: &[u8], batch: &[u8]) -> (Vec<u8>, usize) {
    assert_eq!(st.len(), 238);
    assert_eq!(&packet[..8], b"CFP\x04\x01\x01\x00\x00");
    let size = u32::from_le_bytes(packet[8..12].try_into().unwrap());
    assert_eq!(packet.len(), size as usize + 12);
    assert!(packet.len() <= 1_048_576);
    let seats = u16::from_le_bytes(st[76..78].try_into().unwrap()) as usize;
    assert!((1..=1024).contains(&seats));
    assert_eq!(batch[..206], st[..206]);
    assert_eq!(read_u64(&batch[206..]), seats as u64);
    let mut offset = 214;
    let mut slots = vec![];
    let mut count = 0;
    for i in 0..seats {
        let wire = 12 + 52 * i;
        assert_eq!(read_u64(&batch[offset..]), 48);
        offset += 8;
        assert_eq!(batch[offset..offset + 52], packet[wire..wire + 52]);
        offset += 52;
        let tag = batch[offset];
        assert_eq!(tag, (st[78 + i / 8] >> (i % 8)) & 1);
        slots.push(tag);
        offset += 1;
        if tag == 1 {
            assert_eq!(read_u64(&batch[offset..]), 6656);
            offset += 8;
            slots.extend_from_slice(&batch[offset..offset + 6656]);
            offset += 6656;
            count += 1;
        }
    }
    assert_eq!(offset, batch.len());
    assert_eq!(slots.len(), seats + 6656 * count);
    (slots, count)
}

// V is the checked batch, B is an invalid reply, F is a fallback marker,
// and - is a missing reply. The raw first-match test also covers logs that
// contain failed attempts, even though the checked recorder drops them.
fn route(st: &[u8], packet: &[u8]) -> String {
    let key: Pair<'_> = (st, packet);
    let first = |seen: &[(Pair<'_>, char)], n: usize, ask: Pair<'_>, fallback: char| {
        for (pair, result) in seen.iter().take(n) {
            if *pair == ask {
                return *result;
            }
        }
        fallback
    };
    let valid = (key, 'V');
    let prior = [valid];
    let mut answers = String::new();
    answers.push(first(&[], 0, key, '-'));
    answers.push(first(&[], 0, key, 'F'));
    answers.push(first(&prior, 0, key, 'F'));
    answers.push(first(&prior, 1, key, 'F'));
    answers.push(first(&[valid, (key, 'B')], 2, key, 'F'));
    answers.push(first(&[(key, 'B'), valid], 2, key, 'F'));
    answers.push(first(&[(key, '-'), valid], 2, key, 'F'));
    for i in [0, 78, 237] {
        let mut changed = st.to_owned();
        changed[i] ^= 1;
        answers.push(first(&prior, 1, (&changed, packet), 'F'));
    }
    for i in [3, 4, 5, 11, 12, packet.len() - 1] {
        let mut changed = packet.to_owned();
        changed[i] ^= 1;
        answers.push(first(&prior, 1, (st, &changed), 'F'));
    }
    let longer = [packet, &[0]].concat();
    answers.push(first(&prior, 1, (st, &longer), 'F'));
    answers.push(first(&prior, 1, (st, &packet[1..]), 'F'));
    answers.push(first(&[((st, &longer), 'B'), valid], 2, key, '-'));
    assert_eq!(answers, "-FFVVB-FFFFFFFFFFFV");
    answers
}

fn main() {
    let mut args = env::args().skip(1);
    let stem = args.next().expect("fixture stem");
    let out = args.next().expect("slot output file");
    assert!(args.next().is_none());
    let st = fs::read(format!("{stem}.public")).unwrap();
    let packet = fs::read(format!("{stem}.v4")).unwrap();
    let raw = fs::read(format!("{stem}.batch")).unwrap();
    let (slots, count) = split(&st, &packet, &raw);
    let results = route(&st, &packet);
    fs::write(out, &slots).unwrap();
    println!(
        "signers={count} frame={} slots={} batch={} routes={results}",
        packet.len(),
        slots.len(),
        raw.len()
    );
}
