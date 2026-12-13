//! One logfmt record per tracing event, shared by the node and standalone tools.
//!
//! Use `tracing::info!(name: "sync.progress", height, peers)` for an event with
//! a stable identity. The first fields are always `ts`, `level` and `event`.
//! Unnamed tracing callsites use `tracing.message` and retain their original
//! target, message and fields. Parent spans are numbered from the root.

mod format;
pub use format::{event_with_fields, Logfmt, LogfmtFields};

use std::{
    error::Error,
    io::{self, IsTerminal},
};

use tracing::Level;
use tracing_subscriber::{
    fmt::{writer::MakeWriter, SubscriberBuilder},
    EnvFilter,
};

#[cfg(feature = "buffered")]
pub use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};

/// Queue complete records for a background writer. Keep the guard until shutdown
/// so that the worker drains the queue. A full queue drops incoming records.
#[cfg(feature = "buffered")]
pub fn buffered_writer(
    writer: impl io::Write + Send + 'static,
    line_limit: usize,
) -> (NonBlocking, WorkerGuard) {
    tracing_appender::non_blocking::NonBlockingBuilder::default()
        .buffered_lines_limit(line_limit.max(100))
        .finish(writer)
}

/// Construct the common subscriber, allowing the node to compose its optional layers.
pub fn filtered_subscriber<W>(
    writer: W,
    filter: impl Into<EnvFilter>,
    use_color: bool,
) -> SubscriberBuilder<LogfmtFields, Logfmt, EnvFilter, W>
where
    W: for<'a> MakeWriter<'a> + 'static,
{
    tracing_subscriber::fmt()
        .with_ansi(use_color)
        .fmt_fields(LogfmtFields)
        .event_format(Logfmt)
        .with_writer(writer)
        .with_env_filter(filter)
}

/// Install a synchronous logfmt subscriber for a standalone binary. Reads
/// `RUST_LOG` and defaults to INFO. Libraries emit events under their caller's subscriber.
pub fn init<W>(writer: W) -> Result<(), Box<dyn Error + Send + Sync>>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
    for<'a> <W as MakeWriter<'a>>::Writer: IsTerminal,
{
    let filter = EnvFilter::builder()
        .with_default_directive(Level::INFO.into())
        .from_env()?;
    let use_color = writer.make_writer().is_terminal();
    filtered_subscriber(writer, filter, use_color).try_init()
}

/// Report logging setup diagnostics before the subscriber is installed.
pub fn write_diagnostic(
    mut writer: impl io::Write,
    level: Level,
    event: &str,
    message: &str,
) -> io::Result<()> {
    let line = format::bootstrap_record(event, level, message);
    writer.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests;
