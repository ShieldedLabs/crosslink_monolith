use std::io;
use std::time::Duration;

use super::{write_row, Event};

/// Buffer observations by a loopback receiver until the experiment finishes.
/// A node cannot make packet-level observations through STP's public API.
pub struct WireTrace(Vec<u8>);

impl WireTrace {
    /// Start at the observed loss.
    pub fn disconnected() -> Self {
        let mut trace = Self(Vec::new());
        trace.record(Duration::ZERO, Event::Disconnected);
        trace
    }

    /// Observe the base consumer requesting a dial.
    pub fn requested(&mut self, at: Duration) {
        self.record(at, Event::DialRequested);
    }

    /// Observe a client hello at the receiver.
    pub fn hello(&mut self, at: Duration, repeated: bool) {
        self.record(
            at,
            if repeated {
                Event::Retransmitted
            } else {
                Event::SendFresh
            },
        );
    }

    /// Preserve the observation horizon even when no final packet arrived.
    pub fn finish(mut self, at: Duration) -> io::Result<()> {
        self.record(at, Event::End);
        if let Some(path) = std::env::var_os("SEED_TRACE") {
            std::fs::write(path, self.0)?;
        }
        Ok(())
    }

    fn record(&mut self, at: Duration, event: Event) {
        write_row(&mut self.0, at, event).expect("writing to a vector cannot fail");
    }
}
