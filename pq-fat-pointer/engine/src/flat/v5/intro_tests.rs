//! Differential checks of the real native transcript and v5 reader shim.
//! Synthetic front bytes suffice here. No test asserts proof validity.

use super::{intro, ood};
use std::collections::BTreeSet;
use verifier::{Digest, Transcript, VerifierError};

// Keep the original prelude independent of the extracted reader and its
// loops. All operations below call the upstream native transcript directly.
fn original(
    t: &mut Transcript<'_>,
    log: usize,
    high: usize,
    groups: usize,
) -> Result<(), VerifierError> {
    fn draw(t: &mut Transcript<'_>, count: usize) {
        for _ in 0..count {
            t.sample();
        }
    }
    fn rounds(t: &mut Transcript<'_>, n: usize, width: usize) -> Result<(), VerifierError> {
        for _ in 0..n {
            t.next_scalars(width)?;
            t.sample();
        }
        Ok(())
    }

    draw(t, 1 + log);
    rounds(t, log, 3)?;
    rounds(t, 14, 2)?;
    t.next_scalars(3)?;
    draw(t, 4);
    t.next_scalars(2)?;
    draw(t, 1);
    rounds(t, 8, 2)?;
    t.next_scalars(64)?;
    draw(t, 64);
    rounds(t, high, 2)?;
    t.next_scalars(64)?;
    draw(t, 18 + log);
    rounds(t, log, 2)?;
    t.next_scalars(32)?;
    draw(t, 5);
    t.next_scalars(groups)?;
    draw(t, 17);
    Ok(())
}

fn compare_all(exhaustive: bool) {
    let bytes: Vec<u8> = (0..16384usize)
        .map(|i| (i * 199 ^ (i >> 7)) as u8)
        .collect();
    let mut seen = BTreeSet::new();
    let mut cuts = 0;
    for n in 1usize..=1024 {
        // Independent original ilog2 geometry. No translated helper here.
        let calls = 561 * n;
        let log = ((calls - 1).ilog2() as usize + 1).max(10);
        let block = (log - 4).max(10);
        let groups = calls.div_ceil(1 << block);
        let high = (3 * groups - 1).ilog2() as usize + 1;
        let mu = block + 6 + high;
        let scalars = 209 + 5 * log + 2 * high + groups;
        let full = 24 * scalars;

        let compare = |available: usize| {
            // OOD is 32 digest bytes plus one 24-byte evaluation.
            let front = &bytes[..56 + available];
            let start = || Transcript::new(front, Digest([7; 32]), Digest([11; 32]), true);
            let mut before = start();
            let mut after = start();
            let root = before.next_digest().unwrap();
            for _ in 0..mu {
                before.sample();
            }
            before.next_scalar().unwrap();
            assert_eq!(ood::read(&mut after, mu), Ok(root));

            let expected = original(&mut before, log, high, groups);
            let got = intro::run(&mut after, log, high, groups);
            assert_eq!(expected, got, "signers={n} available={available}");
            assert_eq!(
                got,
                if available < full {
                    Err(VerifierError::ProofExhausted)
                } else {
                    Ok(())
                }
            );
            assert_eq!(before.scalars_read(), after.scalars_read());
            assert_eq!(after.scalars_read(), 3 + (available / 24).min(scalars));
            assert_eq!(before.path_bytes(), after.path_bytes());
            assert_eq!(before.samples(3), after.samples(3));
            let finished = after.finish();
            assert_eq!(before.finish(), finished);
            // A short scalar still consumes every complete eight-byte word.
            // Cursor exhaustion alone never converts that failure to success.
            assert_eq!(
                finished.is_ok(),
                available <= full && available.is_multiple_of(8)
            );
        };

        compare(full);
        if seen.insert((log, high, groups, mu)) {
            compare(full + 1);
            if exhaustive {
                for offset in 0..full {
                    compare(offset);
                    cuts += 1;
                }
            } else {
                for offset in [0, 7, 8, 15, 16, 23, full / 2, full - 24, full - 8, full - 1] {
                    compare(offset);
                    cuts += 1;
                }
            }
        }
    }
    assert_eq!(seen.len(), 57);
    assert_eq!(cuts, if exhaustive { 425496 } else { 570 });
}

#[test]
fn native_prelude() {
    compare_all(false);
}

#[test]
#[ignore = "exhaustive comparison of 425,496 short native transcripts"]
fn native_prelude_every_byte() {
    compare_all(true);
}
