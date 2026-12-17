//! Per-call checks for synchronous code. Keep other producers (including the dispatcher)
//! stopped while using this observer. Production capture uses a writer thread instead.

use super::{write_row, Duration, Event, Receiver, STPAddress, SeedTrace};

/// Drains the real recorder queue after each operation, without file I/O or polling.
pub struct TraceProbe {
    observer: SeedTrace,
    rows: Receiver<(Duration, Event)>,
}

impl TraceProbe {
    /// Create a private recorder for one test and one seed.
    pub fn new(seed: &STPAddress) -> Self {
        let (observer, rows) = SeedTrace::channel(seed);
        Self { observer, rows }
    }

    /// Install this observer at the same site used by the node.
    pub fn observer(&self) -> SeedTrace {
        self.observer.clone()
    }

    /// Assert the exact ordered payloads emitted during one call, including duplicates.
    /// An empty slice requires silence. Timestamps must fall inside this call in order.
    #[track_caller]
    pub fn expect<T>(&self, expected: &[&str], call: impl FnOnce() -> T) -> T {
        assert!(
            self.rows.try_recv().is_err(),
            "event outside the expected call"
        );
        let origin = self.observer.stream.lock().unwrap().start;
        let begin = origin.elapsed();
        let result = call();
        let actual = self.drain(begin, origin.elapsed());
        assert_eq!(actual, expected, "unexpected trace from this call");
        result
    }

    /// Drain one synchronous virtual step. The driver supplies its simulation timestamp.
    pub fn take_events(&self) -> Vec<String> {
        self.drain(Duration::ZERO, Duration::MAX)
    }

    fn drain(&self, mut previous: Duration, end: Duration) -> Vec<String> {
        assert!(
            self.observer.stream.lock().unwrap().tx.is_some(),
            "recorder dropped events"
        );

        let mut actual = Vec::new();
        for (at, event) in self.rows.try_iter() {
            assert!(
                (previous..=end).contains(&at),
                "event outside call or out of order: {at:?}"
            );
            previous = at;
            let mut row = Vec::new();
            write_row(&mut row, at, event).unwrap();
            let row = String::from_utf8(row).unwrap();
            let prefix = format!("{}.{:09} ", at.as_secs(), at.subsec_nanos());
            actual.push(
                row.strip_prefix(&prefix)
                    .unwrap()
                    .strip_suffix('\n')
                    .unwrap()
                    .to_owned(),
            );
        }
        actual
    }
}
