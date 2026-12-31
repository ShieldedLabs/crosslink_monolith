//! Opt-in observations of seed networking and fork choice. Each writer owns its trace.
//! Never write addresses, keys, session hashes or packet contents to the output.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use shielded_transport_pigeon::stp::{ConnectionKey, STPAddress};

pub mod ancestry;
pub mod citation;
pub mod choice;
pub mod fin;
pub mod finality;
pub mod fork;
mod lines;
pub mod retention;
pub mod roster;
pub mod rounds;
pub mod signing;
pub mod snapshot;
pub mod staking;
pub mod status;
pub mod tally;
mod queued_trace;
mod trace_writer;
pub mod wallet;
mod wire;
pub use wire::WireTrace;

#[cfg(feature = "test-support")]
pub mod testing;

/// The caller of the shared transport, before its dial filters run.
#[derive(Clone, Copy, Debug)]
pub enum Caller {
    /// The base sync loop.
    Base,
    /// The BFT runtime.
    Bft,
}

#[derive(Debug)]
enum Event {
    Start,
    Selection { live: bool, requested: bool },
    DialRequested,
    BaseRequested,
    BftRequested,
    Queued,
    HandedOff,
    DialFailed,
    Authenticated,
    Disconnected,
    End,
    // Only the loopback receiver can make these observations.
    SendFresh,
    Retransmitted,
}

fn write_row(out: &mut impl Write, at: Duration, event: Event) -> io::Result<()> {
    write!(out, "{}.{:09} ", at.as_secs(), at.subsec_nanos())?;
    match event {
        Event::Selection { live, requested } => {
            writeln!(out, "Selection {} {}", u8::from(live), u8::from(requested))
        }
        other => writeln!(out, "{other:?}"),
    }
}

/// Held by the sync loop. Dropping it closes the trace even if a dispatcher is still alive.
pub struct Capture {
    trace: SeedTrace,
    writer: Option<JoinHandle<io::Result<()>>>,
}

/// A clone for each observation site. Timestamps and queue order share one lock.
#[derive(Clone)]
pub struct SeedTrace {
    seed: STPAddress,
    stream: Arc<Mutex<Stream>>,
}

struct Stream {
    start: Instant,
    live: bool,
    tx: Option<SyncSender<(Duration, Event)>>,
}

impl Stream {
    fn emit(&mut self, event: Event) {
        if let Some(tx) = &self.tx {
            if let Err(error) = tx.try_send((self.start.elapsed(), event)) {
                // Never block the transport on file I/O. A missing End invalidates the run.
                self.tx = None;
                tracing::error!(%error, "Incomplete seed trace, stopping capture");
            }
        }
    }
}

impl Capture {
    /// SEED_TRACE selects a new file. SEED_TRACE_INDEX selects a parsed seed, defaulting to 0.
    pub fn from_env(seeds: &[STPAddress]) -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("SEED_TRACE") else {
            return Ok(None);
        };
        let index = std::env::var_os("SEED_TRACE_INDEX")
            .map(|value| value.to_string_lossy().parse::<usize>())
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or(0);
        let seed = seeds
            .get(index)
            .ok_or_else(|| io::Error::other("no seed at SEED_TRACE_INDEX"))?;
        let capture = Self::open(path, seed)?;
        tracing::info!(index, "Recording seed trace");
        Ok(Some(capture))
    }

    /// Begin a new observation. Refuse to mix runs or overwrite an existing trace.
    pub fn open(path: impl AsRef<Path>, seed: &STPAddress) -> io::Result<Self> {
        Self::start(File::create_new(path)?, seed)
    }

    fn start(mut output: impl Write + Send + 'static, seed: &STPAddress) -> io::Result<Self> {
        write_row(&mut output, Duration::ZERO, Event::Start)?;
        let (trace, rx) = SeedTrace::channel(seed);
        let writer = std::thread::Builder::new()
            .name("seed-trace".into())
            .spawn(move || {
                let mut out = io::LineWriter::new(output);
                for (at, event) in rx {
                    write_row(&mut out, at, event)?;
                }
                out.flush()
            })?;
        Ok(Self {
            trace,
            writer: Some(writer),
        })
    }

    /// Get an observer for the selected seed.
    pub fn observer(&self) -> SeedTrace {
        self.trace.clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        {
            let mut stream = self.trace.stream.lock().unwrap();
            if !std::thread::panicking() {
                stream.emit(Event::End);
            }
            stream.tx = None;
        }
        if let Some(writer) = self.writer.take() {
            match writer.join() {
                Ok(Ok(())) => (),
                Ok(Err(error)) => tracing::error!(%error, "Seed trace write failed"),
                Err(_) => tracing::error!("Seed trace writer panicked"),
            }
        }
    }
}

impl SeedTrace {
    fn channel(seed: &STPAddress) -> (Self, Receiver<(Duration, Event)>) {
        let (tx, rx) = sync_channel(4096);
        let stream = Stream {
            start: Instant::now(),
            live: false,
            tx: Some(tx),
        };
        let trace = Self {
            seed: seed.clone(),
            stream: Arc::new(Mutex::new(stream)),
        };
        (trace, rx)
    }

    /// Record the actual input and newly appended output of one reconnect_seeds call.
    pub fn selection(&self, snapshot: &[(STPAddress, [u8; 64])], appended: &[STPAddress]) {
        let live = snapshot.iter().any(|(address, _)| address == &self.seed);
        let requested = appended.contains(&self.seed);
        self.emit(Event::Selection { live, requested });
    }

    /// Record a consumer's request even if backoff or coalescing will suppress it.
    pub fn requested(&self, caller: Caller, dials: &[STPAddress]) {
        if dials.contains(&self.seed) {
            self.emit(match caller {
                Caller::Base => Event::BaseRequested,
                Caller::Bft => Event::BftRequested,
            });
        }
    }

    /// Observe the admitted, visible session after a transport state change.
    pub fn session<S>(
        &self,
        peers: &HashMap<ConnectionKey, S>,
        visible: impl FnOnce(&S) -> Option<&STPAddress>,
    ) {
        let live = peers.get(&self.seed.connection_key()).and_then(visible) == Some(&self.seed);
        let mut stream = self.stream.lock().unwrap();
        if live != stream.live {
            stream.live = live;
            stream.emit(if live {
                Event::Authenticated
            } else {
                Event::Disconnected
            });
        }
    }

    /// The transport reserved a slot and queued the dial locally.
    pub fn queued(&self, address: &STPAddress) {
        if address == &self.seed {
            self.emit(Event::Queued);
        }
    }

    /// STP accepted a control command. This says nothing about packet transmission.
    pub fn handed_off(&self, address: &STPAddress) {
        if address == &self.seed {
            self.emit(Event::HandedOff);
        }
    }

    /// STP reported a failed attempt.
    pub fn failed(&self, address: &STPAddress) {
        if address == &self.seed {
            self.emit(Event::DialFailed);
        }
    }

    fn emit(&self, event: Event) {
        self.stream.lock().unwrap().emit(event);
    }
}

#[cfg(test)]
mod seed_capture_tests {
    use super::*;

    struct FailAfterQueued(Arc<Mutex<Vec<u8>>>);

    impl Write for FailAfterQueued {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut bytes = self.0.lock().unwrap();
            if bytes.ends_with(b" Queued\n") {
                return Err(io::Error::other("injected midstream write failure"));
            }
            bytes.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn seed_writer_failure_cannot_leave_a_complete_capture() {
        let seed = STPAddress {
            ip: std::net::Ipv6Addr::LOCALHOST,
            port: 12000,
            magic1: 0,
            key: vec![1; 32],
        };
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let mut capture = Capture::start(FailAfterQueued(bytes.clone()), &seed).unwrap();
        let observer = capture.observer();
        observer.queued(&seed);
        observer.handed_off(&seed);
        let error = capture.writer.take().unwrap().join().unwrap().unwrap_err();
        assert_eq!(error.to_string(), "injected midstream write failure");
        observer.failed(&seed);
        assert!(observer.stream.lock().unwrap().tx.is_none());
        drop(capture);
        let prefix = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert_eq!(
            prefix
                .lines()
                .map(|row| row.split_once(' ').unwrap().1)
                .collect::<Vec<_>>(),
            ["Start", "Queued"]
        );
    }
}
