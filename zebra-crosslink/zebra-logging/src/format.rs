use std::fmt::{self, Write};

use chrono::{SecondsFormat, Utc};
use tracing::{
    field::{Field, Visit},
    span::Record,
    Event, Level, Subscriber,
};
use tracing_subscriber::{
    field::RecordFields,
    fmt::{
        format::{FormatEvent, FormatFields, Writer},
        FmtContext, FormattedFields,
    },
    registry::LookupSpan,
};

/// Formats an event and its explicit or current parent spans as a single logfmt line.
#[derive(Clone, Copy, Debug)]
pub struct Logfmt;

/// Stores span fields for [`Logfmt`]. Newlines delimit the cached fields internally;
/// newlines in their values are always escaped.
#[derive(Clone, Copy, Debug)]
pub struct LogfmtFields;

fn write_value(out: &mut impl Write, value: &str) -> fmt::Result {
    if !value.is_empty()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '=' | '"' | '\\'))
    {
        return out.write_str(value);
    }

    out.write_char('"')?;
    for c in value.chars() {
        match c {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            '\n' => out.write_str("\\n")?,
            '\r' => out.write_str("\\r")?,
            '\t' => out.write_str("\\t")?,
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                write!(out, "\\u{:04x}", u32::from(c))?
            }
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')
}

// Field names are normally Rust identifiers, but tracing also accepts arbitrary string literals.
fn write_key(out: &mut impl Write, key: &str) -> fmt::Result {
    if key.is_empty() {
        return out.write_char('%');
    }
    let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    if key.bytes().all(allowed) {
        return out.write_str(key);
    }
    for b in key.bytes() {
        if allowed(b) {
            out.write_char(char::from(b))?;
        } else {
            write!(out, "%{b:02X}")?;
        }
    }
    Ok(())
}

fn header(out: &mut impl Write, level: &Level, event: &str, use_color: bool) -> fmt::Result {
    write!(
        out,
        "ts={} level=",
        Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
    )?;
    if use_color {
        let color = match *level {
            Level::ERROR => "\x1b[31m",
            Level::WARN => "\x1b[33m",
            Level::INFO => "\x1b[32m",
            Level::DEBUG => "\x1b[34m",
            Level::TRACE => "\x1b[35m",
        };
        write!(out, "{color}{level}\x1b[0m")?;
    } else {
        write!(out, "{level}")?;
    }
    out.write_str(" event=")?;
    write_value(out, event)
}

pub(super) fn bootstrap_record(event: &str, level: Level, message: &str) -> String {
    let mut line = String::new();
    header(&mut line, &level, event, false).expect("writing to a String is infallible");
    line.push_str(" message=");
    write_value(&mut line, message).expect("writing to a String is infallible");
    line.push('\n');
    line
}

// Accumulate the encoded payload in one buffer. Formatting a busy event with
// several numeric or Debug fields reuses one scratch string for their values.
#[derive(Default)]
struct Fields {
    payload: String,
    scratch: String,
    is_event: bool,
    event_name: Option<String>,
    log_target: Option<String>,
}

impl Fields {
    fn from_event(event: &Event<'_>) -> Self {
        let mut fields = Self {
            is_event: true,
            ..Default::default()
        };
        event.record(&mut fields);
        fields
    }

    fn event_name<'a>(&'a self, meta: &'a tracing::Metadata<'_>) -> &'a str {
        self.event_name
            .as_deref()
            .unwrap_or_else(|| match meta.name() {
                "log event" => "log.message",
                name if name.starts_with("event ") => "tracing.message",
                name => name,
            })
    }
}

/// Describe a field-only event for consumers such as the `getinfo` RPC.
pub fn event_with_fields(event: &Event<'_>) -> String {
    let fields = Fields::from_event(event);
    let mut summary = fields.event_name(event.metadata()).to_owned();
    summary.push_str(&fields.payload);
    summary
}

fn write_field(out: &mut String, key: &str, value: &str, is_event: bool) -> fmt::Result {
    if is_event {
        out.push(' ');
        // Preserve user fields even when their names collide with our framing.
        if matches!(key, "ts" | "level" | "event" | "target")
            || key.starts_with("span.")
            || key.starts_with("field.")
        {
            out.push_str("field.");
        }
    }
    write_key(out, key)?;
    out.push('=');
    write_value(out, value)?;
    if !is_event {
        out.push('\n');
    }
    Ok(())
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.scratch.clear();
        if write!(self.scratch, "{value:?}").is_err() {
            self.scratch.clear();
            self.scratch.push_str("<formatting error>");
        }
        write_field(
            &mut self.payload,
            field.name(),
            &self.scratch,
            self.is_event,
        )
        .expect("writing to a String is infallible");
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if self.is_event && field.name() == "event" {
            self.event_name = Some(value.to_owned());
            return;
        }
        if self.is_event && field.name() == "log.target" {
            self.log_target = Some(value.to_owned());
        }
        write_field(&mut self.payload, field.name(), value, self.is_event)
            .expect("writing to a String is infallible");
    }
}

impl FormatFields<'_> for LogfmtFields {
    fn format_fields<R: RecordFields>(&self, mut writer: Writer<'_>, fields: R) -> fmt::Result {
        let mut captured = Fields::default();
        fields.record(&mut captured);
        writer.write_str(&captured.payload)
    }

    fn add_fields(&self, current: &mut FormattedFields<Self>, fields: &Record<'_>) -> fmt::Result {
        Self::update(&mut current.fields, fields)
    }
}

impl LogfmtFields {
    /// Records `fields` over the span fields already stored in `current`.
    pub fn update(current: &mut String, fields: &Record<'_>) -> fmt::Result {
        let mut updates = String::new();
        LogfmtFields.format_fields(Writer::new(&mut updates), fields)?;
        if updates.is_empty() {
            return Ok(());
        }
        // A span may be recorded repeatedly. Keep the latest value for each key
        // and bound the stored data by the number of declared fields.
        let mut merged = String::new();
        for line in current.lines() {
            let key = line.split_once('=').map(|(key, _)| key);
            if !updates
                .lines()
                .any(|new| new.split_once('=').map(|(key, _)| key) == key)
            {
                writeln!(merged, "{line}")?;
            }
        }
        merged.push_str(&updates);
        *current = merged;
        Ok(())
    }
}

/// `N` stores span fields as [`LogfmtFields`] does, or wraps it.
impl<S, N> FormatEvent<S, N> for Logfmt
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let fields = Fields::from_event(event);
        let name = fields.event_name(meta);
        let use_color = writer.has_ansi_escapes();
        header(&mut writer, meta.level(), name, use_color)?;

        let target = match meta.name() {
            "log event" => fields.log_target.as_deref().unwrap_or(meta.target()),
            _ => meta.target(),
        };
        writer.write_str(" target=")?;
        write_value(&mut writer, target)?;
        writer.write_str(&fields.payload)?;

        if let Some(scope) = ctx.event_scope() {
            for (depth, span) in scope.from_root().enumerate() {
                write!(writer, " span.{depth}.name=")?;
                write_value(&mut writer, span.name())?;
                if let Some(fields) = span.extensions().get::<FormattedFields<N>>() {
                    for pair in fields.fields.lines() {
                        write!(writer, " span.{depth}.field.{pair}")?;
                    }
                }
            }
        }
        writeln!(writer)
    }
}
