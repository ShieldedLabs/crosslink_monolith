//! Native v5 tape prefix between the initial OOD and the first WHIR level.
//! Reads remain batched so any partial consumption belongs to the same
//! next_scalars call as in the native reader.

pub trait Reader {
    type Error;

    fn sample_one(&mut self);
    fn values(&mut self, count: usize) -> Result<(), Self::Error>;
}

// Keep the caller's first error and the state reached inside its failing read.
macro_rules! checked {
    ($read:expr) => {
        if let Err(error) = $read {
            return Err(error);
        }
    };
}

#[inline]
pub fn draw<R: Reader>(t: &mut R, mut count: usize) {
    while count > 0 {
        t.sample_one();
        count -= 1;
    }
}

#[inline]
pub fn rounds<R: Reader>(t: &mut R, mut count: usize, width: usize) -> Result<(), R::Error> {
    while count > 0 {
        checked!(t.values(width));
        t.sample_one();
        count -= 1;
    }
    Ok(())
}

#[inline]
pub fn run<R: Reader>(t: &mut R, log: usize, high: usize, groups: usize) -> Result<(), R::Error> {
    draw(t, 1 + log);
    checked!(rounds(t, log, 3));
    checked!(rounds(t, 14, 2));
    checked!(t.values(3));
    draw(t, 4);
    checked!(t.values(2));
    draw(t, 1);
    checked!(rounds(t, 8, 2));
    checked!(t.values(64));
    draw(t, 64);
    checked!(rounds(t, high, 2));
    checked!(t.values(64));
    draw(t, 18 + log);
    checked!(rounds(t, log, 2));
    checked!(t.values(32));
    draw(t, 5);
    checked!(t.values(groups));
    draw(t, 17);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[derive(Debug, PartialEq)]
    enum Call {
        Sample,
        Batch(usize),
    }

    #[derive(Debug, PartialEq)]
    struct Stop {
        call: usize,
        offset: usize,
    }

    #[derive(Debug, PartialEq)]
    struct Trace {
        calls: Vec<Call>,
        scalars: usize,
        limit: usize,
    }

    impl Trace {
        fn new(limit: usize) -> Self {
            Self {
                calls: Vec::new(),
                scalars: 0,
                limit,
            }
        }
    }

    impl Reader for Trace {
        type Error = Stop;

        fn sample_one(&mut self) {
            self.calls.push(Call::Sample);
        }

        fn values(&mut self, count: usize) -> Result<(), Self::Error> {
            self.calls.push(Call::Batch(count));
            for offset in 0..count {
                if self.scalars == self.limit {
                    return Err(Stop {
                        call: self.calls.len(),
                        offset,
                    });
                }
                self.scalars += 1;
            }
            Ok(())
        }
    }

    // Frozen call sequence from walk before extraction. Keep both loops
    // independent of the production helpers and the failure macro.
    fn original(t: &mut Trace, log: usize, high: usize, groups: usize) -> Result<(), Stop> {
        fn draw(t: &mut Trace, n: usize) {
            for _ in 0..n {
                t.sample_one();
            }
        }
        fn rounds(t: &mut Trace, n: usize, width: usize) -> Result<(), Stop> {
            for _ in 0..n {
                t.values(width)?;
                t.sample_one();
            }
            Ok(())
        }
        draw(t, 1 + log);
        rounds(t, log, 3)?;
        rounds(t, 14, 2)?;
        t.values(3)?;
        draw(t, 4);
        t.values(2)?;
        draw(t, 1);
        rounds(t, 8, 2)?;
        t.values(64)?;
        draw(t, 64);
        rounds(t, high, 2)?;
        t.values(64)?;
        draw(t, 18 + log);
        rounds(t, log, 2)?;
        t.values(32)?;
        draw(t, 5);
        t.values(groups)?;
        draw(t, 17);
        Ok(())
    }

    fn compare(log: usize, high: usize, groups: usize, limit: usize) -> Trace {
        let mut actual = Trace::new(limit);
        let mut expected = Trace::new(limit);
        let result = run(&mut actual, log, high, groups);
        let prior = original(&mut expected, log, high, groups);
        assert_eq!(result, prior);
        assert_eq!(actual, expected);
        assert_eq!(result.is_err(), limit < 209 + 5 * log + 2 * high + groups);
        actual
    }

    #[test]
    fn supported_inputs_and_every_scalar_failure() {
        let mut seen = BTreeSet::new();
        for signers in 1usize..=1024 {
            let calls = 561 * signers;
            let log = ((calls - 1).ilog2() as usize + 1).max(10);
            let block = (log - 4).max(10);
            let groups = calls.div_ceil(1 << block);
            let high = (3 * groups - 1).ilog2() as usize + 1;
            let complete = compare(log, high, groups, usize::MAX);
            let draws = complete
                .calls
                .iter()
                .filter(|c| **c == Call::Sample)
                .count();
            assert_eq!(draws, 132 + 4 * log + high);
            assert_eq!(complete.calls.len() - draws, 28 + 2 * log + high);
            assert_eq!(complete.scalars, 209 + 5 * log + 2 * high + groups);
            if seen.insert((log, high, groups)) {
                for limit in 0..complete.scalars {
                    assert_eq!(compare(log, high, groups, limit).scalars, limit);
                }
            }
        }
    }

    #[test]
    fn zero_counts_and_zero_widths() {
        compare(0, 0, 0, usize::MAX);
        let mut t = Trace::new(0);
        draw(&mut t, 0);
        rounds(&mut t, 0, 64).unwrap();
        assert!(t.calls.is_empty());
        rounds(&mut t, 1, 0).unwrap();
        assert_eq!(t.calls, [Call::Batch(0), Call::Sample]);
    }
}
