// Offline differential harness for the exact extracted library artifact.
use rust_roster::{tape_back, tape_front};
use std::io::{self, Write};

type Reader = fn(&[u8], usize) -> Option<(&[u8], &[u8])>;

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for len in [
        0usize, 1, 7, 8, 9, 15, 16, 23, 24, 25, 31, 32, 33, 383, 384, 385, 431, 432, 433, 511, 512,
        513, 1024, 1025,
    ] {
        let input = (0..len).map(|i| (i * 113 + 5) as u8).collect::<Vec<_>>();
        for n in [0, 1, 8, 16, 24, 32, 384, 432, 512, len, len + 1, usize::MAX] {
            for (direction, f) in [(0u8, tape_front as Reader), (1, tape_back)] {
                out.write_all(&[direction])?;
                out.write_all(&len.to_le_bytes())?;
                out.write_all(&n.to_le_bytes())?;
                if let Some((token, rest)) = f(&input, n) {
                    out.write_all(&[1])?;
                    out.write_all(&token.len().to_le_bytes())?;
                    out.write_all(token)?;
                    out.write_all(&rest.len().to_le_bytes())?;
                    out.write_all(rest)?;
                } else {
                    out.write_all(&[0])?;
                }
            }
        }
    }
    out.flush()
}
