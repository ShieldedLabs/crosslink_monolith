// Copied to engine/examples by native.sh so the adapter is the production source.
#[path = "../src/flat/v5/ood.rs"]
mod ood;

use std::io::{self, Write};
use verifier::{Digest, Transcript, VerifierError};

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let iv = Digest([0x41; 32]);
    let seed = Digest([0x73; 32]);
    for (len, n) in [
        (0usize, 30usize),
        (31, 18),
        (32, 1),
        (39, 3),
        (40, 0),
        (47, 2),
        (48, 6),
        (55, 7),
        (56, 0),
        (56, 1),
        (56, 2),
        (56, 18),
        (56, 30),
        (57, 5),
        (80, 9),
        (88, 25),
        // All opening counts in a 1,024-signer schedule.
        (90, 27),
        (90, 21),
        (90, 17),
        (90, 13),
        (90, 9),
    ] {
        let tail: Vec<u8> = (0..len).map(|i| (i * 113 + 5) as u8).collect();
        let mut tape = Transcript::new(&tail, iv, seed, true);
        let mut original = Transcript::new(&tail, iv, seed, true);
        let expected = original.next_digest().and_then(|d| {
            for _ in 0..n {
                original.sample();
            }
            original.next_scalar()?;
            Ok(d)
        });
        let got = ood::read(&mut tape, n);
        assert_eq!(got, expected);
        assert_eq!(tape.path_bytes(), 0);
        assert_eq!(tape.scalars_read(), original.scalars_read());
        out.write_all(&len.to_le_bytes())?;
        out.write_all(&n.to_le_bytes())?;
        match got {
            Ok(root) => {
                out.write_all(&[1])?;
                out.write_all(&root.0)?;
            }
            Err(VerifierError::ProofExhausted) => out.write_all(&[0])?,
            Err(e) => panic!("unexpected opening error: {e:?}"),
        }
        out.write_all(&tape.scalars_read().to_le_bytes())?;
        // Read two more challenges even after an error to detect a missing,
        // extra or reordered observation or draw. Production stops on error.
        for _ in 0..2 {
            let challenge = tape.sample();
            assert_eq!(challenge, original.sample());
            out.write_all(&challenge.to_bytes())?;
        }
        let finished = tape.finish();
        assert_eq!(finished, original.finish());
        out.write_all(&[u8::from(finished.is_ok())])?;
    }
    out.flush()
}
