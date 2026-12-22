//! One WHIR level, using the validated tuple returned by level::schedule.
//! The entry root authenticates this level even when the next root is read first.

pub trait Reader {
    type Error;
    type Root;
    type Indices;

    fn rounds(&mut self, count: usize, width: usize) -> Result<(), Self::Error>;
    fn values(&mut self, count: usize) -> Result<(), Self::Error>;
    fn block(&mut self, remaining: usize) -> Result<Self::Root, Self::Error>;
    fn nonce(&mut self, bits: u32) -> Result<(), Self::Error>;
    fn positions(&mut self, depth: usize, count: usize) -> Result<Self::Indices, Self::Error>;
    fn draw_one(&mut self);
    fn open(
        &mut self,
        root: Self::Root,
        depth: usize,
        positions: Self::Indices,
        words: usize,
        padded: usize,
    ) -> Result<(), Self::Error>;
}

// Return the original error unchanged, with the state reached by the failing call.
macro_rules! read {
    ($call:expr) => {
        match $call {
            Ok(value) => value,
            Err(error) => return Err(error),
        }
    };
}

#[inline]
fn opening<R: Reader>(
    t: &mut R,
    root: R::Root,
    depth: usize,
    count: usize,
    words: usize,
    padded: usize,
    last: bool,
) -> Result<(), R::Error> {
    read!(t.nonce(17));
    let qs = read!(t.positions(depth, count));
    if !last {
        t.draw_one();
    }
    t.open(root, depth, qs, words, padded)
}

/// The caller uses a schedule from the same indexed table row as count.
/// The final level has at most five remaining variables. Earlier levels
/// return the next root only after the current opening succeeds.
#[inline]
pub fn run<R: Reader>(
    t: &mut R,
    root: R::Root,
    schedule: (usize, usize, usize, usize, usize, bool),
    count: usize,
) -> Result<Option<R::Root>, R::Error> {
    let (folds, remaining, depth, words, padded, last) = schedule;
    read!(t.rounds(folds, 2));
    if last {
        read!(t.values(1 << remaining));
        read!(opening(t, root, depth, count, words, padded, true));
        read!(t.rounds(remaining, 2));
        Ok(None)
    } else {
        let next = read!(t.block(remaining));
        read!(opening(t, root, depth, count, words, padded, false));
        Ok(Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::{Reader, run};

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        Rounds(usize, usize),
        Values(usize),
        Block(usize),
        Nonce(u32),
        Positions(usize, usize),
        Draw,
        Open(u8, usize, Vec<u64>, usize, usize),
    }
    use Call::*;

    struct Script {
        calls: Vec<Call>,
        stop: Option<usize>,
        cached: bool,
    }

    impl Script {
        fn record(&mut self, call: Call) -> Result<(), usize> {
            let i = self.calls.len();
            self.calls.push(call);
            if self.stop == Some(i) { Err(i) } else { Ok(()) }
        }
    }

    impl Reader for Script {
        type Error = usize;
        type Root = u8;
        type Indices = Vec<u64>;

        fn rounds(&mut self, n: usize, w: usize) -> Result<(), usize> {
            self.record(Rounds(n, w))
        }

        fn values(&mut self, n: usize) -> Result<(), usize> {
            self.record(Values(n))
        }

        fn block(&mut self, n: usize) -> Result<u8, usize> {
            self.record(Block(n))?;
            Ok(91)
        }

        fn nonce(&mut self, bits: u32) -> Result<(), usize> {
            self.record(Nonce(bits))?;
            self.cached = true;
            Ok(())
        }

        fn positions(&mut self, d: usize, c: usize) -> Result<Vec<u64>, usize> {
            assert!(std::mem::take(&mut self.cached));
            self.record(Positions(d, c))?;
            Ok((0..c).map(|i| [7, 3, 7][i % 3]).collect())
        }

        fn draw_one(&mut self) {
            assert!(!self.cached);
            self.calls.push(Draw);
        }

        fn open(
            &mut self,
            root: u8,
            d: usize,
            qs: Vec<u64>,
            w: usize,
            p: usize,
        ) -> Result<(), usize> {
            assert!(!self.cached);
            self.record(Open(root, d, qs, w, p))
        }
    }

    #[test]
    fn order_multiplicity_and_first_error() {
        // The three rows are from the rate-one table with mu = 18.
        for (f, n, d, count, words, padded, last) in [
            (6, 12, 13, 223, 49, 64, false),
            (4, 8, 12, 56, 48, 48, false),
            (4, 4, 11, 32, 48, 48, true),
        ] {
            let qs = [7, 3, 7].into_iter().cycle().take(count).collect();
            let mut calls = vec![Rounds(f, 2), if last { Values(16) } else { Block(n) }];
            calls.extend([Nonce(17), Positions(d, count)]);
            if !last {
                calls.push(Draw);
            }
            calls.push(Open(37, d, qs, words, padded));
            if last {
                calls.push(Rounds(n, 2));
            }
            let schedule = (f, n, d, words, padded, last);
            let mut t = Script {
                calls: vec![],
                stop: None,
                cached: false,
            };
            assert_eq!(
                run(&mut t, 37, schedule, count),
                Ok(if last { None } else { Some(91) })
            );
            assert_eq!(t.calls, calls);
            for (i, call) in calls.iter().enumerate() {
                if *call == Draw {
                    continue;
                }
                let mut t = Script {
                    calls: vec![],
                    stop: Some(i),
                    cached: false,
                };
                assert_eq!(run(&mut t, 37, schedule, count), Err(i));
                assert_eq!(t.calls, calls[..=i]);
            }
        }
    }
}
