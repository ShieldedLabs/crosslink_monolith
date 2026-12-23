//! Extracted v5 signer mapping. Validate all lengths before the first
//! append. A selected seat consumes exactly one hint in bitmap order.

pub const ROW: usize = 88;
pub const HINT: usize = 80;

pub enum Error {
    Roster,
    PartialHint,
    MissingHint,
    HintCount,
}

pub trait Sink {
    fn push_path(
        &mut self,
        pk: [u64; 6],
        finalizer: [u64; 4],
        digest: [u64; 4],
        messages: [[u64; 2]; 3],
    );
}

#[inline]
fn selected(bitmap: &[u32; 32], i: usize) -> bool {
    i < 1024 && (bitmap[i / 32] >> (i % 32)) & 1 == 1
}

fn count(bitmap: &[u32; 32], seats: usize) -> usize {
    let mut i = 0;
    let mut k = 0;
    while i < seats {
        if selected(bitmap, i) {
            k += 1;
        }
        i += 1;
    }
    k
}

#[inline]
fn word(bytes: &[u8], offset: usize) -> u64 {
    let (_, rest) = bytes.split_at(offset);
    let (front, _) = rest.split_at(8);
    let mut tmp = [0; 8];
    tmp.copy_from_slice(front);
    u64::from_le_bytes(tmp)
}

#[inline]
fn key(row: &[u8]) -> [u64; 6] {
    [
        word(row, 0),
        word(row, 8),
        word(row, 16),
        word(row, 24),
        word(row, 32),
        word(row, 40),
    ]
}

#[inline]
fn finalizer(row: &[u8]) -> [u64; 4] {
    [word(row, 56), word(row, 64), word(row, 72), word(row, 80)]
}

#[inline]
fn digest(slot: &[u8]) -> [u64; 4] {
    [word(slot, 0), word(slot, 8), word(slot, 16), word(slot, 24)]
}

#[inline]
fn messages(slot: &[u8]) -> [[u64; 2]; 3] {
    [
        [word(slot, 32), word(slot, 40)],
        [word(slot, 48), word(slot, 56)],
        [word(slot, 64), word(slot, 72)],
    ]
}

#[inline]
pub fn read<S: Sink>(
    out: &mut S,
    seats: usize,
    bitmap: &[u32; 32],
    rows: &[u8],
    hints: &[u8],
) -> Result<(), Error> {
    if seats == 0 || seats > 1024 || rows.len() != ROW * seats {
        return Err(Error::Roster);
    }
    if hints.len() % HINT != 0 {
        return Err(Error::PartialHint);
    }
    let required = HINT * count(bitmap, seats);
    if hints.len() < required {
        return Err(Error::MissingHint);
    }
    if required == 0 || hints.len() != required {
        return Err(Error::HintCount);
    }
    let mut i = 0;
    let mut k = 0;
    while i < seats {
        if selected(bitmap, i) {
            let (_, row) = rows.split_at(ROW * i);
            let (_, slot) = hints.split_at(HINT * k);
            out.push_path(key(row), finalizer(row), digest(slot), messages(slot));
            k += 1;
        }
        i += 1;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Path {
    pub pk: [u64; 6],
    /// What the vote's own message names. The historical u32 batches name
    /// no finalizer and hash the 48-byte key there.
    pub finalizer: Option<[u64; 4]>,
    pub digest: [u64; 4],
    pub messages: [[u64; 2]; 3],
}

impl Sink for Vec<Path> {
    #[inline]
    fn push_path(
        &mut self,
        pk: [u64; 6],
        finalizer: [u64; 4],
        digest: [u64; 4],
        messages: [[u64; 2]; 3],
    ) {
        self.push(Path {
            pk,
            finalizer: Some(finalizer),
            digest,
            messages,
        });
    }
}

/// The production vector starts empty. Every failure is returned
/// before the first append, with a maximum of 1,024 successful pushes.
#[inline]
pub fn read_vec(
    seats: usize,
    bitmap: &[u32; 32],
    rows: &[u8],
    hints: &[u8],
) -> Result<Vec<Path>, Error> {
    let mut paths = Vec::new();
    match read(&mut paths, seats, bitmap, rows, hints) {
        Ok(()) => Ok(paths),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Entry = ([u64; 6], [u64; 4], [u64; 4], [[u64; 2]; 3]);

    #[derive(Default)]
    struct Trace(Vec<Entry>);

    impl Sink for Trace {
        fn push_path(
            &mut self,
            pk: [u64; 6],
            finalizer: [u64; 4],
            digest: [u64; 4],
            messages: [[u64; 2]; 3],
        ) {
            self.0.push((pk, finalizer, digest, messages));
        }
    }

    fn words<const N: usize>(bytes: &[u8]) -> [u64; N] {
        let mut it = bytes.chunks_exact(8);
        std::array::from_fn(|_| u64::from_le_bytes(it.next().unwrap().try_into().unwrap()))
    }

    #[test]
    fn seat_and_hint_order() {
        let rows: Vec<u8> = (0..1024 * ROW).map(|i| (i * 17 + i / ROW) as u8).collect();
        let hints: Vec<u8> = (0..1024 * 80).map(|i| (i * 37 + i / 80) as u8).collect();
        for seats in 1..=1024 {
            let mut expected = Vec::new();
            let mut bitmap = [0u32; 32];
            for i in 0..seats {
                if seats == 1024 || i % 32 == 0 || i % 32 == 31 || i + 1 == seats {
                    bitmap[i / 32] |= 1 << (i % 32);
                    let slot = &hints[expected.len() * 80..][..80];
                    let row = &rows[i * ROW..][..ROW];
                    expected.push((
                        words::<6>(&row[..48]),
                        words::<4>(&row[56..]),
                        words::<4>(&slot[..32]),
                        [
                            words::<2>(&slot[32..48]),
                            words(&slot[48..64]),
                            words(&slot[64..]),
                        ],
                    ));
                }
            }
            let mut trace = Trace::default();
            let rows = &rows[..seats * ROW];
            let hints = &hints[..expected.len() * 80];
            assert!(read(&mut trace, seats, &bitmap, rows, hints).is_ok());
            assert_eq!(trace.0, expected);
            let paths = read_vec(seats, &bitmap, rows, hints).ok().unwrap();
            assert_eq!(paths.len(), expected.len());
            for (path, entry) in paths.iter().zip(expected) {
                let finalizer = path.finalizer.unwrap();
                assert_eq!((path.pk, finalizer, path.digest, path.messages), entry);
            }
        }
    }

    #[test]
    fn errors_before_any_append() {
        let mut bitmap = [0; 32];
        bitmap[0] = 3;
        let previous = ([9; 6], [6; 4], [8; 4], [[7; 2]; 3]);
        let mut trace = Trace(vec![previous]);
        let mut check = |seats, mask: &[u32; 32], r, h| {
            let rows = vec![0; r];
            let hints = vec![0; h];
            let result = read(&mut trace, seats, mask, &rows, &hints);
            let e = read_vec(seats, mask, &rows, &hints).err().unwrap();
            assert_eq!(
                std::mem::discriminant(&e),
                std::mem::discriminant(result.as_ref().err().unwrap())
            );
            assert_eq!(trace.0, [previous]);
            result
        };
        for seats in [0, 1025, usize::MAX] {
            assert!(matches!(check(seats, &bitmap, 0, 0), Err(Error::Roster)));
        }
        for len in [0, ROW, 2 * ROW - 1, 2 * ROW + 1, 3 * ROW] {
            assert!(matches!(check(2, &bitmap, len, 79), Err(Error::Roster)));
        }
        for len in [1, 79, 81, 159, 161] {
            assert!(matches!(
                check(2, &bitmap, 2 * ROW, len),
                Err(Error::PartialHint)
            ));
        }
        for len in [0, 80] {
            assert!(matches!(
                check(2, &bitmap, 2 * ROW, len),
                Err(Error::MissingHint)
            ));
        }
        assert!(matches!(check(2, &bitmap, 2 * ROW, 240), Err(Error::HintCount)));
        assert!(matches!(check(2, &[0; 32], 2 * ROW, 0), Err(Error::HintCount)));
        assert!(matches!(check(2, &[0; 32], 2 * ROW, 80), Err(Error::HintCount)));
    }
}
