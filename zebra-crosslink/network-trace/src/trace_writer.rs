//! Bounded file recording with explicit producer closure.

use std::io::{self, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Duration;

pub(crate) const QUEUED_ROWS: usize = 128;
pub(crate) const MAX_ROW_BYTES: usize = 256 * 1024;

pub(crate) enum Footer {
    Count,
    Ordinal,
}

pub(crate) struct Writer {
    rows: Option<SyncSender<Vec<u8>>>,
    seal: Arc<AtomicBool>,
    complete: Receiver<io::Result<()>>,
}

impl Writer {
    pub(crate) fn start(
        mut output: impl Write + Send + 'static,
        capacity: usize,
        footer: Footer,
    ) -> io::Result<Self> {
        let (rows, pending) = mpsc::sync_channel::<Vec<u8>>(capacity);
        let (done, complete) = mpsc::channel();
        let seal = Arc::new(AtomicBool::new(false));
        let finish = seal.clone();
        std::thread::Builder::new()
            .name("fork-trace".into())
            .spawn(move || {
                let result = (|| {
                    let mut written = 0u64;
                    for row in &pending {
                        output.write_all(&row)?;
                        written += 1;
                    }
                    if finish.load(Ordering::Acquire) {
                        match footer {
                            Footer::Count => writeln!(output, "End {written}")?,
                            Footer::Ordinal => writeln!(output, "{} End", written + 1)?,
                        }
                    }
                    Ok(())
                })();
                let _ = done.send(result);
            })?;
        Ok(Self {
            rows: Some(rows),
            seal,
            complete,
        })
    }

    pub(crate) fn enqueue(&mut self, row: Vec<u8>) -> io::Result<()> {
        let rows = self
            .rows
            .as_ref()
            .ok_or_else(|| io::Error::other("fork trace closed"))?;
        let result = if row.len() > MAX_ROW_BYTES {
            Err(io::Error::other("fork trace row exceeds size limit"))
        } else {
            rows.try_send(row).map_err(io::Error::other)
        };
        if let Err(error) = result {
            self.rows.take();
            return match self.complete.try_recv() {
                Ok(Err(write_error)) => Err(write_error),
                _ => Err(error),
            };
        }
        Ok(())
    }

    pub(crate) fn cancel(&mut self) {
        self.rows.take();
    }

    pub(crate) fn seal(mut self) -> Option<Finish> {
        let rows = self.rows.take()?;
        self.seal.store(true, Ordering::Release);
        drop(rows);
        Some(Finish(self.complete))
    }
}

/// Wait for the trace file after its producer has sealed the observation horizon.
pub struct Finish(Receiver<io::Result<()>>);

impl Finish {
    /// Wait at most two seconds at shutdown. The trace writer owns the file.
    pub fn wait(self) -> io::Result<()> {
        self.0
            .recv_timeout(Duration::from_secs(2))
            .map_err(io::Error::other)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Gate {
        output: Arc<std::sync::Mutex<Vec<u8>>>,
        entered: Option<mpsc::Sender<()>>,
        resume: Receiver<()>,
        fail: bool,
    }

    impl Write for Gate {
        fn write(&mut self, row: &[u8]) -> io::Result<usize> {
            if let Some(entered) = self.entered.take() {
                entered.send(()).map_err(io::Error::other)?;
                self.resume
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(io::Error::other)?;
                if self.fail {
                    return Err(io::Error::other("injected write failure"));
                }
            }
            self.output.lock().unwrap().extend_from_slice(row);
            Ok(row.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn branch_feedback_seals_at_the_next_ordinal() -> io::Result<()> {
        let output = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (entered, writing) = mpsc::channel();
        let (resume, blocked) = mpsc::channel();
        let mut writer = Writer::start(
            Gate {
                output: output.clone(),
                entered: Some(entered),
                resume: blocked,
                fail: false,
            },
            1,
            Footer::Ordinal,
        )?;
        writer.enqueue(b"1 Begin\n".to_vec())?;
        writing
            .recv_timeout(Duration::from_secs(2))
            .map_err(io::Error::other)?;
        writer.enqueue(b"2 Writer\n".to_vec())?;
        let finished = writer.seal().expect("queue still open");
        resume.send(()).map_err(io::Error::other)?;
        finished.wait()?;
        assert_eq!(&*output.lock().unwrap(), b"1 Begin\n2 Writer\n3 End\n");
        Ok(())
    }

    #[test]
    fn stalled_writer_does_not_block_admission_of_trace_rows() -> io::Result<()> {
        for (overflow, fail) in [(false, false), (true, false), (false, true)] {
            let output = Arc::new(std::sync::Mutex::new(Vec::new()));
            let (entered, writing) = mpsc::channel();
            let (resume, blocked) = mpsc::channel();
            let mut writer = Writer::start(
                Gate {
                    output: output.clone(),
                    entered: Some(entered),
                    resume: blocked,
                    fail,
                },
                1,
                Footer::Count,
            )?;
            writer.enqueue(b"one\n".to_vec())?;
            writing
                .recv_timeout(Duration::from_secs(2))
                .map_err(io::Error::other)?;
            writer.enqueue(b"two\n".to_vec())?;
            if overflow {
                assert!(writer.enqueue(b"three\n".to_vec()).is_err());
                resume.send(()).map_err(io::Error::other)?;
                writer
                    .complete
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(io::Error::other)??;
                assert!(writer.seal().is_none());
                assert_eq!(&*output.lock().unwrap(), b"one\ntwo\n");
            } else {
                let finished = writer.seal().expect("queue still open");
                resume.send(()).map_err(io::Error::other)?;
                assert_eq!(finished.wait().is_err(), fail);
                let expected: &[u8] = if fail { b"" } else { b"one\ntwo\nEnd 2\n" };
                assert_eq!(&*output.lock().unwrap(), expected);
            }
        }
        Ok(())
    }
}
