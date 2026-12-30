//! Extracted v5 signer mapping. Validate all lengths before the first
//! append. A selected seat consumes exactly one hint in bitmap order.

/// The key, the stake and the finalizer's name.
pub const ROW: usize = 64;
/// The hash key P, the salt R, the selector, the FORS root, the root of
/// the bottom layer and the top root.
pub const HINT: usize = 144;

pub enum Error {
    Roster,
    PartialHint,
    MissingHint,
    HintCount,
}

/// Every public word of one signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path {
    pub pk: [u64; 3],
    pub finalizer: [u64; 4],
    pub p: [u64; 4],
    pub salt: [u64; 4],
    pub digest: [u64; 4],
    /// What each layer signs: the FORS root, then the root below it.
    pub messages: [[u64; 2]; 2],
    pub root: [u64; 2],
}

pub trait Sink {
    fn push_path(&mut self, path: Path);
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
fn pair(bytes: &[u8], offset: usize) -> [u64; 2] {
    [word(bytes, offset), word(bytes, offset + 8)]
}

#[inline]
fn four(bytes: &[u8], offset: usize) -> [u64; 4] {
    [
        word(bytes, offset),
        word(bytes, offset + 8),
        word(bytes, offset + 16),
        word(bytes, offset + 24),
    ]
}

#[inline]
fn path(row: &[u8], slot: &[u8]) -> Path {
    Path {
        pk: [word(row, 0), word(row, 8), word(row, 16)],
        finalizer: four(row, 32),
        p: four(slot, 0),
        salt: four(slot, 32),
        digest: four(slot, 64),
        messages: [pair(slot, 96), pair(slot, 112)],
        root: pair(slot, 128),
    }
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
            out.push_path(path(row, slot));
            k += 1;
        }
        i += 1;
    }
    Ok(())
}

impl Sink for Vec<Path> {
    #[inline]
    fn push_path(&mut self, path: Path) {
        self.push(path);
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

    struct Trace(Vec<Path>);

    impl Sink for Trace {
        fn push_path(&mut self, path: Path) {
            self.0.push(path);
        }
    }

    // The words of a row without its stake, then of a hint, in wire order.
    fn flat(p: &Path) -> Vec<u64> {
        [
            &p.pk[..],
            &p.finalizer,
            &p.p,
            &p.salt,
            &p.digest,
            p.messages.as_flattened(),
            &p.root,
        ]
        .concat()
    }

    fn words(bytes: &[u8]) -> impl Iterator<Item = u64> {
        bytes
            .chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }

    #[test]
    fn seat_and_hint_order() {
        let rows: Vec<u8> = (0..1024 * ROW).map(|i| (i * 17 + i / ROW) as u8).collect();
        let hints: Vec<u8> = (0..1024 * HINT).map(|i| (i * 37 + i / HINT) as u8).collect();
        for seats in 1..=1024 {
            let mut expected = Vec::new();
            let mut bitmap = [0u32; 32];
            for i in 0..seats {
                if seats == 1024 || i % 32 == 0 || i % 32 == 31 || i + 1 == seats {
                    bitmap[i / 32] |= 1 << (i % 32);
                    let slot = &hints[expected.len() * HINT..][..HINT];
                    let row = &rows[i * ROW..][..ROW];
                    let entry: Vec<_> = words(&row[..24])
                        .chain(words(&row[32..]))
                        .chain(words(slot))
                        .collect();
                    expected.push(entry);
                }
            }
            let mut trace = Trace(Vec::new());
            let rows = &rows[..seats * ROW];
            let hints = &hints[..expected.len() * HINT];
            assert!(read(&mut trace, seats, &bitmap, rows, hints).is_ok());
            assert_eq!(trace.0.iter().map(flat).collect::<Vec<_>>(), expected);
            let paths = read_vec(seats, &bitmap, rows, hints).ok().unwrap();
            assert_eq!(paths, trace.0);
        }
    }

    #[test]
    fn errors_before_any_append() {
        let mut bitmap = [0; 32];
        bitmap[0] = 3;
        let previous = path(&[9; ROW], &[7; HINT]);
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
            assert!(matches!(check(2, &bitmap, len, HINT - 1), Err(Error::Roster)));
        }
        for len in [1, HINT - 1, HINT + 1, 2 * HINT - 1, 2 * HINT + 1] {
            assert!(matches!(
                check(2, &bitmap, 2 * ROW, len),
                Err(Error::PartialHint)
            ));
        }
        for len in [0, HINT] {
            assert!(matches!(
                check(2, &bitmap, 2 * ROW, len),
                Err(Error::MissingHint)
            ));
        }
        assert!(matches!(check(2, &bitmap, 2 * ROW, 3 * HINT), Err(Error::HintCount)));
        assert!(matches!(check(2, &[0; 32], 2 * ROW, 0), Err(Error::HintCount)));
        assert!(matches!(check(2, &[0; 32], 2 * ROW, HINT), Err(Error::HintCount)));
    }
}
