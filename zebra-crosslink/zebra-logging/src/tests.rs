use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};
use tracing::{field::Empty, Level};

use super::*;

#[derive(Default, Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("write buffer poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Buffer {
    fn output(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn run(filter: &str, emit: impl FnOnce()) -> String {
    let buffer = Buffer::default();
    let writer = buffer.clone();
    let subscriber = filtered_subscriber(move || writer.clone(), filter, false);
    tracing::subscriber::with_default(subscriber.finish(), emit);
    buffer.output()
}

#[test]
fn records_named_events_and_escapes_fields_on_one_line() {
    let output = run("info", || {
        tracing::info!(name: "sync.progress", target: "sync", height = 42u32, synced = false,
            comment = "spaces = \"\\\n\r\t\x1b\0", empty = "", "bad key" = "v",
            "level" = 21, "field.level" = 22, "span.0.name" = "reserved");
    });
    assert_eq!(output.lines().count(), 1);
    let (stamp, payload) = output.trim_end_matches('\n').split_once(' ').unwrap();
    let timestamp = stamp.strip_prefix("ts=").unwrap();
    assert!(timestamp.ends_with('Z'));
    assert_eq!(timestamp.len(), 24);
    chrono::DateTime::parse_from_rfc3339(timestamp).unwrap();
    assert_eq!(
        payload,
        r#"level=INFO event=sync.progress target=sync height=42 synced=false comment="spaces = \"\\\n\r\t\u001b\u0000" empty="" bad%20key=v field.level=21 field.field.level=22 field.span.0.name=reserved"#
    );
}

#[test]
fn terminal_color_wraps_only_the_level_value() {
    let buffer = Buffer::default();
    let writer = buffer.clone();
    let subscriber = filtered_subscriber(move || writer.clone(), "info", true).finish();
    tracing::subscriber::with_default(subscriber, || {
        tracing::warn!(name: "peer.timeout", height = 3);
    });
    let output = buffer.output();
    assert!(output.contains(" level=\x1b[33mWARN\x1b[0m event=peer.timeout "));
    assert_eq!(output.matches('\x1b').count(), 2);
}

#[test]
fn preserves_message_and_target_for_existing_events_and_filters_debug() {
    let output = run("info", || {
        tracing::debug!(name: "block.committed", height = 42);
        tracing::info!(target: "state", height = 42u64, "loaded state");
        tracing::warn!(target: "net", event = "peer.timeout", peer = "node-two");
    });
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with(
        r#"level=INFO event=tracing.message target=state message="loaded state" height=42"#
    ));
    assert!(lines[1].ends_with("level=WARN event=peer.timeout target=net peer=node-two"));
}

#[test]
fn renders_explicit_parent_and_latest_recorded_span_fields() {
    let output = run("debug", || {
        let root = tracing::info_span!("sync", height = 41, pending = Empty);
        let peer = tracing::debug_span!(parent: &root, "peer", id = "a b");
        root.record("height", 42);
        root.record("pending", 3);
        let _unrelated = tracing::info_span!("other").entered();
        tracing::debug!(name: "peer.observed", target: "net", parent: &peer, count = 2);
    });
    assert!(output.ends_with("event=peer.observed target=net count=2 span.0.name=sync span.0.field.height=42 span.0.field.pending=3 span.1.name=peer span.1.field.id=\"a b\"\n"), "{output}");
}

#[test]
fn synchronous_bootstrap_uses_same_framing_and_propagates_io_errors() {
    let mut buffer = Buffer::default();
    write_diagnostic(&mut buffer, Level::WARN, "log.open", "failed\ntry again").unwrap();
    let output = buffer.output();
    assert!(output.starts_with("ts="));
    assert!(output.ends_with("level=WARN event=log.open message=\"failed\\ntry again\"\n"));
    assert_eq!(output.lines().count(), 1);

    let full: &mut [u8] = &mut [];
    assert!(write_diagnostic(full, Level::WARN, "log.open", "failed").is_err());
}

#[cfg(feature = "buffered")]
#[test]
fn buffered_output_drains_on_shutdown() {
    let buffer = Buffer::default();
    let (writer, guard) = buffered_writer(buffer.clone(), 100);
    let subscriber = filtered_subscriber(writer, "info", false).finish();
    tracing::subscriber::with_default(subscriber, || {
        for height in 1..=20 {
            tracing::info!(name: "test.progress", height);
        }
    });
    drop(guard);
    let output = buffer.output();
    assert_eq!(output.lines().count(), 20);
    assert!(output.lines().last().unwrap().ends_with("height=20"));
}

#[test]
fn reloading_filter_enables_debug_for_selected_target() {
    let output = Buffer::default();
    let writer = output.clone();
    let subscriber =
        filtered_subscriber(move || writer.clone(), "info", false).with_filter_reloading();
    let handle = subscriber.reload_handle();
    tracing::subscriber::with_default(subscriber.finish(), || {
        tracing::debug!(target: "sync", "before reload");
        handle.reload(EnvFilter::new("info,sync=debug")).unwrap();
        tracing::debug!(name: "sync.sample", target: "sync", height = 1);
        tracing::debug!(target: "network", "different target");
    });
    let lines = output.output();
    assert_eq!(lines.lines().count(), 1);
    assert!(lines.contains("level=DEBUG event=sync.sample target=sync height=1"));
}
