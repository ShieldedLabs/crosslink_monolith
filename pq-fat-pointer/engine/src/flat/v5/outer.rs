//! Indexed WHIR traversal. Each schedule is requested immediately before
//! its phase, so a rejection suppresses all later callbacks.

pub trait Reader {
    type Error;
    type Root;
    type Schedule;

    fn schedule(
        &mut self,
        mu: usize,
        lanes: usize,
        index: usize,
        length: usize,
        count: usize,
    ) -> Result<Self::Schedule, Self::Error>;

    fn phase(
        &mut self,
        root: &Self::Root,
        schedule: Self::Schedule,
        count: usize,
    ) -> Result<Option<Self::Root>, Self::Error>;
}

#[inline]
pub fn run<R: Reader>(
    t: &mut R,
    mut root: R::Root,
    mu: usize,
    lanes: usize,
    counts: &[usize],
) -> Result<R::Root, R::Error> {
    let mut i = 0;
    while i < counts.len() {
        let count = counts[i];
        let schedule = match t.schedule(mu, lanes, i, counts.len(), count) {
            Ok(data) => data,
            Err(error) => return Err(error),
        };
        match t.phase(&root, schedule, count) {
            Ok(Some(next)) => root = next,
            Ok(None) => (),
            Err(error) => return Err(error),
        }
        i += 1;
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::{Reader, run};

    #[derive(Debug, PartialEq)]
    enum Event {
        Schedule(usize, usize, usize, usize, usize),
        Phase(usize, usize, usize),
    }

    #[derive(Debug, PartialEq)]
    struct Root(usize);

    #[derive(Debug, PartialEq)]
    struct Stop(usize);

    struct Trace {
        seen: Vec<Event>,
        replace: usize,
        stop: usize,
    }

    impl Trace {
        fn record(&mut self, event: Event) -> Result<(), Stop> {
            self.seen.push(event);
            if self.seen.len() == self.stop {
                Err(Stop(self.stop))
            } else {
                Ok(())
            }
        }
    }

    impl Reader for Trace {
        type Error = Stop;
        type Root = Root;
        type Schedule = usize;

        fn schedule(
            &mut self,
            mu: usize,
            lanes: usize,
            index: usize,
            length: usize,
            count: usize,
        ) -> Result<usize, Stop> {
            self.record(Event::Schedule(mu, lanes, index, length, count))?;
            Ok(!index)
        }

        fn phase(&mut self, root: &Root, token: usize, count: usize) -> Result<Option<Root>, Stop> {
            self.record(Event::Phase(root.0, token, count))?;
            let i = !token;
            Ok((self.replace & (1 << i) != 0).then_some(Root(i + 1)))
        }
    }

    #[test]
    fn every_root_transition_and_first_error() {
        // The controller must preserve even invalid or repeated count words.
        // The schedule callback alone decides whether a row is accepted.
        let words = [223, 56, 56, 0, usize::MAX, 14];
        for len in 0..=words.len() {
            let counts = &words[..len];
            for replace in 0..1 << len {
                let mut root = 99;
                let mut expected = Vec::new();
                for (i, &count) in counts.iter().enumerate() {
                    expected.push(Event::Schedule(29, 48, i, len, count));
                    expected.push(Event::Phase(root, !i, count));
                    if replace & (1 << i) != 0 {
                        root = i + 1;
                    }
                }
                // 0 is the only successful run. Every other case fails after
                // recording exactly the scheduled or executed call at stop.
                for stop in 0..=expected.len() {
                    let mut t = Trace {
                        seen: Vec::new(),
                        replace,
                        stop,
                    };
                    let answer = run(&mut t, Root(99), 29, 48, counts);
                    if stop == 0 {
                        assert_eq!(answer, Ok(Root(root)));
                        assert_eq!(t.seen, expected);
                    } else {
                        assert_eq!(answer, Err(Stop(stop)));
                        assert_eq!(t.seen, expected[..stop]);
                    }
                }
            }
        }
    }
}
