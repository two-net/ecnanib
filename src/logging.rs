//! Structured logging (LOG-001 to LOG-006).
//!
//! The library is `tracing`. An entry is written with its macros, and what
//! applies to a piece of work is given once, as the fields of a span:
//!
//! ```ignore
//! let cycle = tracing::info_span!("cycle", user = 7, agent = 12, cycle = 345,
//!     correlation_id = %logging::correlation_id());
//! async { tracing::info!(action = "hold", "decision made") }.instrument(cycle).await;
//! ```
//!
//! This module turns every event into one [`Entry`] and writes it to each
//! output that the configuration file enables (LOG-002): the console, and
//! files that roll by day or hour and are deleted beyond a number.
//!
//! **Properties.** An entry carries its UTC time, level, module and message,
//! then its own fields, then the fields of every span it was written in, all
//! as named properties of one flat entry (LOG-001, LOG-003). The names for
//! what an entry is about are `user`, `agent`, `cycle`, `order`, `provider`,
//! `model` and `correlation_id`. Open such a span with `info_span!`: a span of
//! the service at info or above is on whatever the level, so that a warning
//! still carries its context. In JSON the entry's own `time`, `level`,
//! `target` and `message` win over a property of the same name.
//!
//! **Secrets.** Every value passes the [`Redactor`] while its entry is built,
//! and nothing reaches an output another way (LOG-004). It masks a property
//! by its name, a configuration secret wherever it appears, and the common
//! shapes of a credential in text. A secret is still held in a
//! [`Secret`](crate::config::Secret), which cannot be written out at all.
//!
//! **Levels.** A decision, an order and a change of state are logged at info;
//! a failure of a provider or of the exchange at warn or error (LOG-005).
//!
//! **Prompts and provider outputs** belong in the decision record. Log them
//! with `tracing::debug!`, as the properties `prompt` and `provider_output`:
//! in an entry of any other level their value is withheld (LOG-006).

use std::{
    borrow::Cow,
    cmp::Reverse,
    fmt::{self, Write as _},
    fs,
    io::{self, IsTerminal, Write as _},
    path::Path,
    sync::LazyLock,
};

use anyhow::{Context as _, anyhow};
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use serde::ser::{SerializeMap, Serializer as _};
use serde_json::Value;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
};
use tracing_appender::{
    non_blocking::{NonBlocking, WorkerGuard},
    rolling,
};
use tracing_log::NormalizeEvent;
use tracing_subscriber::{
    Layer,
    filter::{Targets, filter_fn},
    layer::{Context, SubscriberExt},
    registry::LookupSpan,
    util::SubscriberInitExt,
};
use uuid::Uuid;

use crate::config::{FileSettings, LogFormat, LoggingSettings, Rotation};

/// What stands in for a secret.
const MASK: &str = "***";

/// What stands in for a prompt or a provider output above debug level.
const WITHHELD: &str = "<debug only>";

/// The properties that hold a full prompt or provider output (LOG-006).
const DEBUG_ONLY: [&str; 2] = ["prompt", "provider_output"];

/// A property holds a secret if its name ends in one of these, whatever the
/// case, with `-` and `.` read as `_`. So `session_token`, `x-api-key` and
/// `listenKey` are secrets, and `input_tokens` is not.
const SECRET_NAMES: [&str; 15] = [
    "password",
    "passwd",
    "secret",
    "token",
    "key",
    "recovery_code",
    "sign_up_code",
    "apikey",
    "signature",
    "credential",
    "credentials",
    "session",
    "session_id",
    "authorization",
    "cookie",
];

/// The secret names whose value in text runs to the end of the line: a
/// header holds several words or pairs.
const HEADER_NAMES: [&str; 2] = ["authorization", "cookie"];

/// A configuration secret shorter than this is not searched for: it would
/// mask ordinary words, and protects nothing.
const SHORTEST_SECRET: usize = 8;

/// The module path of the service's own entries.
const SERVICE: &str = env!("CARGO_CRATE_NAME");

/// Files are named `ecnanib.DATE.log`.
const FILE_PREFIX: &str = SERVICE;
const FILE_SUFFIX: &str = "log";

/// In JSON these are the entry itself, so no property takes their name.
const ENTRY_NAMES: [&str; 4] = ["time", "level", "target", "message"];

/// A new identifier for one piece of work, such as a request or a decision
/// cycle. Give it to the span of that work as `correlation_id` (LOG-003).
pub fn correlation_id() -> Uuid {
    Uuid::new_v4()
}

/// Keeps the file output writing. Drop it last: that writes out what is
/// still waiting.
#[must_use = "entries stop reaching the file when this is dropped"]
pub struct Guard {
    _file: Option<WorkerGuard>,
}

/// Sets up logging for the process, from the configuration file (LOG-002).
/// `secrets` are the secrets of that file.
pub fn init(settings: &LoggingSettings, secrets: Vec<String>) -> anyhow::Result<Guard> {
    let mut outputs = Vec::new();
    let mut file = None;
    if settings.console.enabled {
        outputs.push(Output::console(settings.console.format));
    }
    if settings.file.enabled {
        let (writer, guard) = file_writer(&settings.file)?;
        outputs.push(Output::file(settings.file.format, writer));
        file = Some(guard);
    }
    subscriber(settings, secrets, outputs)
        .try_init()
        .context("cannot set up logging")?;
    Ok(Guard { _file: file })
}

/// Everything between an event and the outputs.
fn subscriber(
    settings: &LoggingSettings,
    secrets: Vec<String>,
    outputs: Vec<Output>,
) -> impl Subscriber + Send + Sync + 'static {
    let level = settings.level.0;
    // A library can write what it sends and receives, which no rule here can
    // vet. So it is logged from info, unless an override says otherwise.
    let library_level = level.min(Level::INFO);
    let overrides = settings.overrides.iter();
    let most_verbose = overrides
        .clone()
        .map(|(_, level)| level.0)
        .fold(level.max(Level::INFO), Level::max);
    let levels = Targets::new()
        .with_default(library_level)
        .with_target(SERVICE, level)
        .with_targets(overrides.map(|(module, level)| (module.clone(), level.0)));
    let filter = filter_fn(move |metadata| {
        is_context(metadata) || levels.would_enable(metadata.target(), metadata.level())
    })
    .with_max_level_hint(most_verbose);
    tracing_subscriber::registry().with(filter).with(Entries {
        redactor: Redactor::new(secrets),
        outputs,
    })
}

/// A span of the service at info or above is on whatever the level: it
/// writes nothing itself, and its properties belong to every entry within.
fn is_context(metadata: &Metadata<'_>) -> bool {
    metadata.is_span() && metadata.target().starts_with(SERVICE) && *metadata.level() <= Level::INFO
}

/// The rolling files, written by a thread of their own. If the disk stalls,
/// entries are dropped once 128,000 are waiting: logging never stalls the
/// service.
fn file_writer(settings: &FileSettings) -> anyhow::Result<(NonBlocking, WorkerGuard)> {
    // The setting is named, never its value (CFG-005).
    let refused = |reason: &dyn fmt::Display| {
        anyhow!("setting `logging.file.directory`: cannot write log files there: {reason}")
    };
    create_private(&settings.directory).map_err(|error| refused(&error.kind()))?;
    let appender = rolling::Builder::new()
        .rotation(match settings.rotation {
            Rotation::Daily => rolling::Rotation::DAILY,
            Rotation::Hourly => rolling::Rotation::HOURLY,
        })
        .filename_prefix(FILE_PREFIX)
        .filename_suffix(FILE_SUFFIX)
        .max_log_files(usize::try_from(settings.keep_files.get()).unwrap_or(usize::MAX))
        .build(&settings.directory)
        .map_err(|error| refused(&error))?;
    Ok(tracing_appender::non_blocking(appender))
}

/// Creates the directory if it is missing, for the service's account only:
/// at debug level the files hold prompts. An existing directory is left as
/// its owner set it up.
fn create_private(directory: &Path) -> io::Result<()> {
    if directory.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory)
}

/// The one place where secrets are taken out of what is logged (LOG-004).
struct Redactor {
    /// The secrets of the configuration file, longest first.
    secrets: Vec<String>,
}

/// The shapes of a credential in text, each with what replaces it. In order:
/// a bearer token; the user part of a URL; a header that holds a credential,
/// to the end of its line; and a `name=value` or `name: value` pair with a
/// secret name, as in a query string, a header dump or JSON. A value that
/// is quoted inside something, as `Some("…")` and `b"…"` are when a value
/// is logged in its `Debug` form, is taken with what it is in.
static SHAPES: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
    let names = |list: &[&str]| {
        let names: Vec<String> = list
            .iter()
            .map(|name| name.replace('_', "[_.-]?"))
            .collect();
        names.join("|")
    };
    let other_names: Vec<&str> = SECRET_NAMES
        .into_iter()
        .filter(|name| !HEADER_NAMES.contains(name))
        .collect();
    let quoted = r#""(?:[^"\\]|\\.)*"|'[^']*'"#;
    let pair = |names: String, unquoted: &str| {
        let value = format!("(?:{quoted}|{unquoted}(?:{quoted})?)");
        let pattern = format!(r#"(?i)([a-z0-9_.-]*(?:{names})["']?\s*[=:]\s*){value}"#);
        Regex::new(&pattern).expect("the pattern is valid")
    };
    let rule = |pattern: &str| Regex::new(pattern).expect("the pattern is valid");
    [
        (rule(r"(?i)\b(bearer\s+)[a-z0-9._~+/=-]+"), "${1}***"),
        (rule(r"://[^\s/@]+@"), "://***@"),
        (pair(names(&HEADER_NAMES), r#"[^\r\n"']+"#), "${1}***"),
        (pair(names(&other_names), r#"[^\s"'&,;)}\]]+"#), "${1}***"),
    ]
});

impl Redactor {
    fn new(secrets: Vec<String>) -> Self {
        let mut searched = Vec::new();
        for secret in &secrets {
            let secret = secret.trim();
            if secret.chars().count() < SHORTEST_SECRET {
                continue;
            }
            // A value that is logged in its `Debug` form, or inside JSON, has
            // its quotes and backslashes escaped: the secret is searched for
            // as it is written there too.
            let escaped = format!("{secret:?}");
            let escaped = &escaped[1..escaped.len() - 1];
            if escaped != secret {
                searched.push(escaped.to_owned());
            }
            searched.push(secret.to_owned());
        }
        // Longest first, so that a secret which contains another is masked
        // whole. Equal ones lie together, and are one.
        searched.sort_by(|one, other| {
            Reverse(one.len())
                .cmp(&Reverse(other.len()))
                .then_with(|| one.cmp(other))
        });
        searched.dedup();
        Self { secrets: searched }
    }

    /// Whether a property of this name holds a secret.
    fn is_secret(name: &str) -> bool {
        let name = name.to_ascii_lowercase().replace(['-', '.'], "_");
        SECRET_NAMES.iter().any(|secret| name.ends_with(secret))
    }

    /// `text` without the secrets in it.
    fn text(&self, text: &str) -> String {
        let mut text = Cow::Borrowed(text);
        for secret in &self.secrets {
            if text.contains(secret.as_str()) {
                text = Cow::Owned(text.replace(secret.as_str(), MASK));
            }
        }
        for (shape, replacement) in SHAPES.iter() {
            if let Cow::Owned(masked) = shape.replace_all(&text, *replacement) {
                text = Cow::Owned(masked);
            }
        }
        text.into_owned()
    }

    /// The value to log for the property `name`.
    fn value(&self, name: &str, value: Value) -> Value {
        if Self::is_secret(name) {
            return Value::from(MASK);
        }
        match value {
            Value::String(text) => Value::String(self.text(&text)),
            other => other,
        }
    }
}

/// Named values, in the order they were given.
type Properties = Vec<(&'static str, Value)>;

/// The properties of a span, kept with the span.
struct SpanProperties(Properties);

/// Reads the fields of an event or of a span. Each value is redacted here,
/// before it is kept.
struct Reader<'a> {
    redactor: &'a Redactor,
    properties: Properties,
}

impl Reader<'_> {
    fn set(&mut self, field: &Field, value: Value) {
        let name = field.name();
        let value = self.redactor.value(name, value);
        match self.properties.iter_mut().find(|(known, _)| *known == name) {
            Some((_, known)) => *known = value,
            None => self.properties.push((name, value)),
        }
    }
}

impl Visit for Reader<'_> {
    fn record_f64(&mut self, field: &Field, value: f64) {
        // JSON has no number for infinity or NaN.
        let number = serde_json::Number::from_f64(value).map(Value::Number);
        self.set(field, number.unwrap_or_else(|| value.to_string().into()));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.set(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.set(field, value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.set(field, value.into());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.set(field, value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.set(field, format!("{value:?}").into());
    }
}

/// One log entry, with its secrets already taken out.
struct Entry {
    time: DateTime<Utc>,
    level: Level,
    target: String,
    message: String,
    properties: Properties,
}

impl Entry {
    fn time(&self) -> String {
        self.time.to_rfc3339_opts(SecondsFormat::Micros, true)
    }

    /// One line: time, level, module, message, then `name=value` pairs.
    fn text(&self, color: bool) -> String {
        let mut line = self.time();
        // Writing to a `String` cannot fail.
        let _ = match color {
            true => write!(
                line,
                " \x1b[{}m{:>5}\x1b[0m ",
                color_of(self.level),
                self.level
            ),
            false => write!(line, " {:>5} ", self.level),
        };
        push_escaped(&mut line, &self.target);
        line.push_str(": ");
        push_escaped(&mut line, &self.message);
        for (name, value) in &self.properties {
            line.push(' ');
            line.push_str(name);
            line.push('=');
            match value {
                Value::String(text) => push_value(&mut line, text),
                other => line.push_str(&other.to_string()),
            }
        }
        line
    }

    /// One JSON object on one line, with every property at the top level.
    fn json(&self) -> serde_json::Result<String> {
        let mut line = Vec::new();
        let mut serializer = serde_json::Serializer::new(&mut line);
        let mut entry = serializer.serialize_map(None)?;
        entry.serialize_entry("time", &self.time())?;
        entry.serialize_entry("level", &self.level.to_string())?;
        entry.serialize_entry("target", &self.target)?;
        entry.serialize_entry("message", &self.message)?;
        for (name, value) in &self.properties {
            if !ENTRY_NAMES.contains(name) {
                entry.serialize_entry(name, value)?;
            }
        }
        entry.end()?;
        Ok(String::from_utf8_lossy(&line).into_owned())
    }
}

fn color_of(level: Level) -> u8 {
    match level {
        Level::ERROR => 31,
        Level::WARN => 33,
        Level::INFO => 32,
        Level::DEBUG => 34,
        Level::TRACE => 35,
    }
}

/// A character that could start a new line or steer a terminal. Logged
/// content may come from outside, and must not be able to forge an entry.
fn is_unsafe(character: char) -> bool {
    character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
}

fn push_escaped(line: &mut String, text: &str) {
    for character in text.chars() {
        match is_unsafe(character) {
            true => line.extend(character.escape_default()),
            false => line.push(character),
        }
    }
}

/// A text value. It is quoted if it could be read as more than one value.
fn push_value(line: &mut String, text: &str) {
    let plain = !text.is_empty()
        && !text
            .chars()
            .any(|character| character.is_whitespace() || matches!(character, '"' | '='));
    if plain {
        return push_escaped(line, text);
    }
    line.push('"');
    for character in text.chars() {
        match character {
            '"' | '\\' => line.extend(['\\', character]),
            unsafe_one if is_unsafe(unsafe_one) => line.extend(unsafe_one.escape_default()),
            other => line.push(other),
        }
    }
    line.push('"');
}

/// Somewhere entries are written, in one format.
struct Output {
    format: LogFormat,
    color: bool,
    write: Box<dyn Fn(&str) + Send + Sync>,
}

impl Output {
    fn console(format: LogFormat) -> Self {
        Self {
            format,
            // Decided here, so that no environment variable decides it (CFG-002).
            color: io::stdout().is_terminal(),
            // An entry that cannot be written has nowhere else to go.
            write: Box::new(|line| drop(io::stdout().lock().write_all(line.as_bytes()))),
        }
    }

    fn file(format: LogFormat, writer: NonBlocking) -> Self {
        Self {
            format,
            color: false,
            write: Box::new(move |line| drop(writer.clone().write_all(line.as_bytes()))),
        }
    }

    fn write(&self, entry: &Entry) {
        let mut line = match self.format {
            LogFormat::Text => entry.text(self.color),
            LogFormat::Json => match entry.json() {
                Ok(line) => line,
                Err(_) => return,
            },
        };
        line.push('\n');
        (self.write)(&line);
    }
}

/// The layer that builds an [`Entry`] from each event and writes it out.
struct Entries {
    redactor: Redactor,
    outputs: Vec<Output>,
}

impl Entries {
    fn reader(&self, properties: Properties) -> Reader<'_> {
        Reader {
            redactor: &self.redactor,
            properties,
        }
    }
}

impl<S> Layer<S> for Entries
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    fn on_new_span(
        &self,
        attributes: &span::Attributes<'_>,
        id: &span::Id,
        context: Context<'_, S>,
    ) {
        let Some(span) = context.span(id) else { return };
        let mut reader = self.reader(Properties::new());
        attributes.record(&mut reader);
        span.extensions_mut()
            .insert(SpanProperties(reader.properties));
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, context: Context<'_, S>) {
        let Some(span) = context.span(id) else { return };
        let mut extensions = span.extensions_mut();
        let Some(SpanProperties(properties)) = extensions.get_mut() else {
            return;
        };
        let mut reader = self.reader(std::mem::take(properties));
        values.record(&mut reader);
        *properties = reader.properties;
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let time = Utc::now();
        // An entry of a library that uses the `log` crate says in its fields
        // where it comes from.
        let from_log = event.normalized_metadata();
        let metadata = from_log.as_ref().unwrap_or_else(|| event.metadata());
        let level = *metadata.level();

        let mut reader = self.reader(Properties::new());
        event.record(&mut reader);
        let mut properties = reader.properties;
        let mut message = String::new();
        properties.retain_mut(|(name, value)| match *name {
            "message" => {
                message = match std::mem::take(value) {
                    Value::String(text) => text,
                    other => other.to_string(),
                };
                false
            }
            name => from_log.is_none() || !name.starts_with("log."),
        });

        // From the innermost span outwards, so that the nearest value wins.
        for span in context.event_scope(event).into_iter().flatten() {
            if let Some(SpanProperties(of_span)) = span.extensions().get() {
                for (name, value) in of_span {
                    if !properties.iter().any(|(known, _)| known == name) {
                        properties.push((name, value.clone()));
                    }
                }
            }
        }

        if level < Level::DEBUG {
            for (name, value) in &mut properties {
                if DEBUG_ONLY.contains(name) {
                    *value = Value::from(WITHHELD);
                }
            }
        }

        let entry = Entry {
            time,
            level,
            // A library may name its module as it likes.
            target: self.redactor.text(metadata.target()),
            message,
            properties,
        };
        for output in &self.outputs {
            output.write(&entry);
        }
    }
}

/// A subscriber that keeps what it would write, for the tests of other
/// modules as well.
#[cfg(test)]
pub mod testing {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// The lines written so far.
    #[derive(Clone, Default)]
    pub struct Lines(Arc<Mutex<Vec<String>>>);

    impl Lines {
        pub fn all(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }

        /// Every line, as JSON.
        pub fn json(&self) -> Vec<Value> {
            self.all()
                .iter()
                .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("{line}")))
                .collect()
        }
    }

    /// Logging as `settings` describe it, with one output in `format` that
    /// keeps its lines.
    pub fn capture(
        settings: &LoggingSettings,
        format: LogFormat,
        secrets: &[&str],
    ) -> (impl Subscriber + Send + Sync + 'static, Lines) {
        let lines = Lines::default();
        let kept = lines.clone();
        let output = Output {
            format,
            color: false,
            write: Box::new(move |line| kept.0.lock().unwrap().push(line.to_owned())),
        };
        let secrets = secrets.iter().map(|&secret| secret.to_owned()).collect();
        (subscriber(settings, secrets, vec![output]), lines)
    }
}

#[cfg(test)]
mod tests {
    use std::{num::NonZeroU32, path::PathBuf};

    use tracing::subscriber::with_default;

    use super::{testing::capture, *};
    use crate::{config::LogLevel, testutil};

    /// The template's logging settings, at `level`.
    fn settings(level: Level) -> LoggingSettings {
        let mut settings = testutil::settings().logging;
        settings.level = LogLevel(level);
        settings
    }

    /// What `work` logs at info level, in `format`.
    fn logged(format: LogFormat, secrets: &[&str], work: impl FnOnce()) -> Vec<String> {
        let (subscriber, lines) = capture(&settings(Level::INFO), format, secrets);
        with_default(subscriber, work);
        lines.all()
    }

    /// What `work` logs, as JSON entries.
    fn entries(level: Level, work: impl FnOnce()) -> Vec<Value> {
        let (subscriber, lines) = capture(&settings(level), LogFormat::Json, &[]);
        with_default(subscriber, work);
        lines.json()
    }

    /// The line that `work` logs in each format, with these secrets.
    fn both_formats(secrets: &[&str], work: impl Fn()) -> [String; 2] {
        [LogFormat::Text, LogFormat::Json].map(|format| {
            let lines = logged(format, secrets, &work);
            assert_eq!(lines.len(), 1, "{lines:?}");
            lines.into_iter().next().unwrap()
        })
    }

    /// LOG-001, LOG-003: UTC time, level, module, message and named
    /// properties that keep their type.
    #[test]
    fn an_entry_carries_time_level_and_named_properties() {
        let before = Utc::now();
        let entries = entries(Level::INFO, || {
            tracing::info!(
                action = "hold",
                confidence = 0.61,
                agent = 12,
                live = false,
                price = %"64250.10",
                "decision made"
            );
        });
        assert_eq!(entries.len(), 1, "{entries:?}");
        let entry = &entries[0];

        let time = entry["time"].as_str().unwrap();
        assert!(time.ends_with('Z'), "{time}");
        let time = DateTime::parse_from_rfc3339(time).unwrap();
        assert!(time >= before && time <= Utc::now(), "{time}");
        assert_eq!(time.offset().local_minus_utc(), 0);

        assert_eq!(entry["level"], "INFO");
        assert_eq!(entry["target"], "ecnanib::logging::tests");
        assert_eq!(entry["message"], "decision made");
        assert_eq!(entry["action"], "hold");
        assert_eq!(entry["confidence"], 0.61);
        assert_eq!(entry["agent"], 12);
        assert_eq!(entry["live"], false);
        assert_eq!(entry["price"], "64250.10");
    }

    #[test]
    fn the_text_format_is_one_line_of_named_values() {
        let lines = logged(LogFormat::Text, &[], || {
            tracing::warn!(provider = "claude", attempts = 3, error = %"timed out after 30 s", note = "", "provider not reachable");
        });
        assert_eq!(lines.len(), 1, "{lines:?}");
        let (time, rest) = lines[0].split_once(' ').unwrap();
        assert!(DateTime::parse_from_rfc3339(time).is_ok(), "{time}");
        assert_eq!(
            rest,
            " WARN ecnanib::logging::tests: provider not reachable provider=claude attempts=3 \
             error=\"timed out after 30 s\" note=\"\"\n"
        );
    }

    #[test]
    fn every_level_has_its_name_and_color() {
        let entry = |level| Entry {
            time: Utc::now(),
            level,
            target: "ecnanib".to_owned(),
            message: "message".to_owned(),
            properties: Properties::new(),
        };
        for (level, name, color) in [
            (Level::ERROR, "ERROR", "\x1b[31mERROR\x1b[0m"),
            (Level::WARN, " WARN", "\x1b[33m WARN\x1b[0m"),
            (Level::INFO, " INFO", "\x1b[32m INFO\x1b[0m"),
            (Level::DEBUG, "DEBUG", "\x1b[34mDEBUG\x1b[0m"),
            (Level::TRACE, "TRACE", "\x1b[35mTRACE\x1b[0m"),
        ] {
            let plain = entry(level).text(false);
            assert!(
                plain.ends_with(&format!("Z {name} ecnanib: message")),
                "{plain}"
            );
            assert!(!plain.contains('\x1b'), "{plain}");
            let colored = entry(level).text(true);
            assert!(
                colored.ends_with(&format!("Z {color} ecnanib: message")),
                "{colored}"
            );
        }
    }

    /// LOG-001, LOG-003: what a span says applies to every entry within it.
    #[test]
    fn spans_enrich_every_entry_within() {
        let entries = entries(Level::INFO, || {
            tracing::info!("before");
            let cycle = tracing::info_span!(
                "cycle",
                user = 7,
                agent = 12,
                cycle = 345,
                correlation_id = "c-1",
                order = tracing::field::Empty,
                model = "outer"
            );
            let _cycle = cycle.enter();
            tracing::info!("cycle started");
            {
                let call =
                    tracing::info_span!("call", provider = "claude", model = "claude-test-1");
                let _call = call.enter();
                tracing::warn!(attempt = 2, "provider not reachable");
            }
            cycle.record("order", 9001);
            tracing::info!(model = "from the entry", "order placed");
        });
        let messages: Vec<&str> = entries
            .iter()
            .map(|entry| entry["message"].as_str().unwrap())
            .collect();
        assert_eq!(
            messages,
            [
                "before",
                "cycle started",
                "provider not reachable",
                "order placed"
            ]
        );

        let [before, started, call, order] = &entries[..] else {
            unreachable!()
        };
        for name in [
            "user",
            "agent",
            "cycle",
            "order",
            "provider",
            "model",
            "correlation_id",
        ] {
            assert!(before.get(name).is_none(), "{name}: {before}");
        }

        assert_eq!(started["user"], 7);
        assert_eq!(started["agent"], 12);
        assert_eq!(started["cycle"], 345);
        assert_eq!(started["correlation_id"], "c-1");
        assert_eq!(started["model"], "outer");
        // Not known yet, and no call is in progress.
        assert!(started.get("order").is_none(), "{started}");
        assert!(started.get("provider").is_none(), "{started}");

        // The inner span adds to the outer one, and wins where both speak.
        assert_eq!(call["user"], 7);
        assert_eq!(call["agent"], 12);
        assert_eq!(call["cycle"], 345);
        assert_eq!(call["correlation_id"], "c-1");
        assert_eq!(call["provider"], "claude");
        assert_eq!(call["model"], "claude-test-1");
        assert_eq!(call["attempt"], 2);

        // Recorded later; and the entry itself wins over its spans.
        assert_eq!(order["order"], 9001);
        assert_eq!(order["model"], "from the entry");
        assert!(order.get("provider").is_none(), "{order}");
    }

    #[test]
    fn enrichment_reads_the_same_in_text() {
        let lines = logged(LogFormat::Text, &[], || {
            let _cycle = tracing::info_span!("cycle", agent = 12, cycle = 345).entered();
            let _call = tracing::info_span!("call", provider = "gpt").entered();
            tracing::info!(action = "buy", "decision made");
        });
        assert!(
            lines[0].ends_with(": decision made action=buy provider=gpt agent=12 cycle=345\n"),
            "{lines:?}"
        );
    }

    /// LOG-003: an entry keeps its context whatever the level.
    #[test]
    fn context_survives_a_higher_level() {
        for level in [Level::WARN, Level::ERROR] {
            let entries = entries(level, || {
                let _request = tracing::info_span!("request", correlation_id = "c-2").entered();
                tracing::info!("not logged");
                tracing::error!("failed");
            });
            assert_eq!(entries.len(), 1, "{entries:?}");
            assert_eq!(entries[0]["message"], "failed");
            assert_eq!(entries[0]["correlation_id"], "c-2");
        }
    }

    /// LOG-002: the level is the service's own. Libraries start at info.
    #[test]
    fn the_level_is_applied_to_the_service_and_to_libraries() {
        let work = || {
            tracing::trace!("service trace");
            tracing::debug!("service debug");
            tracing::info!("service info");
            tracing::warn!("service warn");
            tracing::error!("service error");
            tracing::debug!(target: "sqlx::query", "library debug");
            tracing::info!(target: "sqlx::query", "library info");
            tracing::warn!(target: "hyper", "library warn");
        };
        let messages = |level| -> Vec<String> {
            entries(level, work)
                .iter()
                .map(|entry| entry["message"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(messages(Level::ERROR), ["service error"]);
        assert_eq!(
            messages(Level::WARN),
            ["service warn", "service error", "library warn"]
        );
        assert_eq!(
            messages(Level::INFO),
            [
                "service info",
                "service warn",
                "service error",
                "library info",
                "library warn"
            ]
        );
        assert_eq!(
            messages(Level::DEBUG),
            [
                "service debug",
                "service info",
                "service warn",
                "service error",
                "library info",
                "library warn"
            ]
        );
        assert_eq!(messages(Level::TRACE).len(), 7);
    }

    /// LOG-002: an override gives one part another level.
    #[test]
    fn an_override_changes_the_level_of_one_part() {
        let mut settings = settings(Level::INFO);
        for (module, level) in [
            ("sqlx", Level::DEBUG),
            ("hyper", Level::ERROR),
            ("ecnanib::logging", Level::WARN),
            ("ecnanib::logging::tests::chatty", Level::TRACE),
        ] {
            settings
                .overrides
                .insert(module.to_owned(), LogLevel(level));
        }
        let (subscriber, lines) = capture(&settings, LogFormat::Json, &[]);
        with_default(subscriber, || {
            tracing::debug!(target: "sqlx::query", "raised");
            tracing::trace!(target: "sqlx::query", "still off");
            tracing::warn!(target: "hyper", "lowered");
            tracing::error!(target: "hyper", "still on");
            tracing::info!("this module is lowered");
            tracing::warn!("this module still warns");
            tracing::trace!(target: "ecnanib::logging::tests::chatty", "the nearest override wins");
            tracing::debug!(target: "ecnanib::scheduler", "others keep the level");
            tracing::info!(target: "ecnanib::scheduler", "others keep it");
        });
        let messages: Vec<String> = lines
            .json()
            .iter()
            .map(|entry| entry["message"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            messages,
            [
                "raised",
                "still on",
                "this module still warns",
                "the nearest override wins",
                "others keep it"
            ]
        );
    }

    /// LOG-004: a property that is a secret by its name is masked, on an
    /// entry and on a span, however it is given.
    #[test]
    fn a_secret_is_masked_by_the_name_of_its_property() {
        for name in [
            "password",
            "new_password",
            "passwd",
            "secret",
            "api_secret",
            "token",
            "session_token",
            "reset_token",
            "key",
            "api_key",
            "catalog_api_key",
            "master_key",
            "apikey",
            "signature",
            "credential",
            "credentials",
            "session",
            "session_id",
            "authorization",
            "cookie",
            "recovery_code",
            "new_recovery_code",
            "sign_up_code",
        ] {
            assert!(Redactor::is_secret(name), "{name}");
            assert!(Redactor::is_secret(&name.to_uppercase()), "{name}");
        }
        for name in [
            "x-api-key",
            "X-MBX-APIKEY",
            "set-cookie",
            "http.authorization",
            "listenKey",
        ] {
            assert!(Redactor::is_secret(name), "{name}");
        }
        for name in [
            "input_tokens",
            "tokens",
            "token_count",
            "provider",
            "model",
            "user",
            "agent",
            "cycle",
            "order",
            "correlation_id",
            "prompt",
            "provider_output",
            "message",
            "error",
            "path",
            "status",
            "status_code",
            "code",
        ] {
            assert!(!Redactor::is_secret(name), "{name}");
        }

        for line in both_formats(&[], || {
            let _span = tracing::info_span!("sign_in", session_token = "hunter2-span").entered();
            tracing::info!(
                password = "hunter2-plain",
                api_key = %"hunter2-display",
                master_key = ?"hunter2-debug",
                signature = 4242424242_u64,
                input_tokens = 1234,
                "signed in"
            );
        }) {
            assert!(!line.contains("hunter2"), "{line}");
            assert!(!line.contains("4242424242"), "{line}");
            assert_eq!(line.matches(MASK).count(), 5, "{line}");
            assert!(line.contains("1234"), "{line}");
        }
    }

    #[test]
    fn a_secret_recorded_on_a_span_later_is_masked() {
        let entries = entries(Level::INFO, || {
            let span = tracing::info_span!("sign_in", token = tracing::field::Empty, user = 1);
            span.record("token", "hunter2");
            span.record("user", 7);
            let _span = span.entered();
            tracing::info!("signed in");
        });
        assert_eq!(entries[0]["token"], MASK);
        assert_eq!(entries[0]["user"], 7);
    }

    /// LOG-004: a secret of the configuration file is masked wherever it
    /// appears: in a message, in a value, in the text of an error.
    #[test]
    fn a_configuration_secret_is_masked_wherever_it_appears() {
        let settings = crate::config::Settings::parse(
            &testutil::config_text()
                .replace("password = \"change-me\"", "password = \"correct horse\"")
                .replacen(
                    "catalog_api_key = \"\"",
                    "catalog_api_key = \"sk-catalog-1234\"",
                    1,
                ),
        )
        .unwrap();
        let secrets = settings.secrets();
        let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
        // As `openssl rand -base64 32` writes the key, and as the file holds it.
        let master_key = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

        for line in both_formats(&secrets, || {
            let error = std::io::Error::other(format!(
                "cannot connect to postgres://ecnanib:correct horse@db/ecnanib ({master_key})"
            ));
            let _span = tracing::info_span!("start", note = "sk-catalog-1234 in a span").entered();
            tracing::error!(
                %error,
                detail = ?("correct horse", "sk-catalog-1234"),
                "the key {master_key} and the password correct horse were used"
            );
        }) {
            assert!(!line.contains("correct horse"), "{line}");
            assert!(!line.contains("sk-catalog-1234"), "{line}");
            assert!(!line.contains("BwcHBwcH"), "{line}");
            assert!(line.contains("were used"), "{line}");
        }
    }

    #[test]
    fn a_short_configuration_secret_is_not_searched_for() {
        let redactor = Redactor::new(vec![
            "test".into(),
            String::new(),
            "  ".into(),
            "1234567".into(),
            "12345678".into(),
            "12345678-and-more".into(),
        ]);
        assert_eq!(redactor.secrets, ["12345678-and-more", "12345678"]);
        assert_eq!(redactor.text("a test of 1234567"), "a test of 1234567");
        assert_eq!(redactor.text("12345678-and-more, 123456789"), "***, ***9");
    }

    /// LOG-004, MNT-001: a configuration secret is taken as the file writes
    /// it: without the space around it, counted in characters, and once.
    #[test]
    fn a_configuration_secret_is_searched_for_as_it_is_written() {
        let redactor = Redactor::new(vec![
            "  padded-secret\n".into(),
            "same-secret-1".into(),
            "diff-secret-2".into(),
            "same-secret-1".into(),
            "padded-secret".into(),
            // Seven characters in fourteen bytes, and eight.
            "ééééééé".into(),
            "éééééééé".into(),
        ]);
        assert_eq!(
            redactor.secrets,
            [
                "éééééééé",
                "diff-secret-2",
                "padded-secret",
                "same-secret-1"
            ]
        );
        assert_eq!(redactor.text("ééééééé, [padded-secret]"), "ééééééé, [***]");
        assert_eq!(redactor.text("ééééééééé"), "***é");
    }

    /// LOG-004, MNT-001: a configuration secret that holds a quote or a
    /// backslash is masked where a value is logged in its `Debug` form or
    /// inside JSON, which write them escaped.
    #[test]
    fn a_configuration_secret_is_masked_as_it_is_escaped() {
        let secret = r#"pa"ss\word-123"#;
        let redactor = Redactor::new(vec![secret.to_owned()]);
        assert_eq!(redactor.text(secret), MASK);
        assert_eq!(redactor.text(&format!("{secret:?}")), r#""***""#);
        assert_eq!(
            redactor.text(&format!("{:?}", Some(secret))),
            r#"Some("***")"#
        );
        let body = serde_json::json!({ "note": secret, "tried": 3 }).to_string();
        assert_eq!(redactor.text(&body), r#"{"note":"***","tried":3}"#);
        // A secret without them is searched for once.
        assert_eq!(Redactor::new(vec!["plain-secret".into()]).secrets.len(), 1);

        for line in both_formats(&[secret], || {
            let error = std::io::Error::other(format!("no sign-in with {secret}"));
            tracing::error!(
                %error,
                failure = ?error,
                tried = ?secret,
                given = ?(Some(secret), [secret]),
                "start failed with {secret:?}"
            );
        }) {
            assert!(!line.contains("word-123"), "{line}");
            assert!(line.contains("start failed"), "{line}");
        }
    }

    /// LOG-004, MNT-001: the module that an entry names is redacted like
    /// its message. A library names its module as it likes.
    #[test]
    fn the_module_of_an_entry_is_redacted() {
        for line in both_formats(&["sk-catalog-1234"], || {
            tracing::info!(target: "library::sk-catalog-1234", "asked");
        }) {
            assert!(!line.contains("sk-catalog-1234"), "{line}");
            assert!(line.contains("library::***"), "{line}");
        }
        for line in both_formats(&[], || {
            tracing::info!(target: "https://two:hunter2@example.com", "asked");
        }) {
            assert!(!line.contains("hunter2"), "{line}");
        }
    }

    /// LOG-004, MNT-001: a value that is recorded on a span after the span
    /// was made is redacted like every other: by its name, as a secret of
    /// the configuration file, and by its shape.
    #[test]
    fn a_value_recorded_on_a_span_later_is_redacted() {
        use tracing::field::Empty;
        for line in both_formats(&["sk-catalog-1234"], || {
            let span = tracing::info_span!("call", note = Empty, url = Empty, token = Empty);
            span.record("note", "asked with sk-catalog-1234");
            span.record("url", "https://two:hunter2@example.com/?api_key=hunter2");
            span.record("token", "hunter2");
            let _span = span.entered();
            tracing::info!("asked");
        }) {
            assert!(!line.contains("sk-catalog-1234"), "{line}");
            assert!(!line.contains("hunter2"), "{line}");
            assert!(line.contains("asked with ***"), "{line}");
            assert!(
                line.contains("https://***@example.com/?api_key=***"),
                "{line}"
            );
        }
    }

    /// LOG-004, MNT-001: an entry is redacted once, before any output has
    /// it. So every output writes the same, whatever its format.
    #[test]
    fn every_output_writes_the_redacted_entry() {
        let lines: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
        let output = |format| {
            let kept = lines.clone();
            Output {
                format,
                color: false,
                write: Box::new(move |line| kept.lock().unwrap().push(line.to_owned())),
            }
        };
        let outputs = vec![output(LogFormat::Text), output(LogFormat::Json)];
        let secrets = vec!["sk-catalog-1234".to_owned()];
        let subscriber = subscriber(&settings(Level::INFO), secrets, outputs);
        with_default(subscriber, || {
            let _span = tracing::info_span!("call", session_token = "hunter2-span").entered();
            tracing::warn!(
                password = "hunter2-plain",
                url = "https://two:hunter2@example.com",
                "asked with sk-catalog-1234"
            );
        });
        let lines = lines.lock().unwrap().clone();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("asked with ***"), "{}", lines[0]);
        let entry: Value = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!(entry["message"], "asked with ***");
        assert_eq!(entry["password"], MASK);
        for line in &lines {
            assert!(!line.contains("hunter2"), "{line}");
            assert!(!line.contains("sk-catalog-1234"), "{line}");
        }
    }

    /// The named values of every log statement and span of the service,
    /// outside its tests: the file of each, and its name. A value that is
    /// put into the message is named by what is written for it.
    fn logged_names() -> Vec<(String, String)> {
        let statement =
            Regex::new(r"tracing::(?:trace|debug|info|warn|error)(?:_span)?!\(").unwrap();
        let recorded = Regex::new(r#"\.record\(\s*"([^"]+)""#).unwrap();
        let mut names = Vec::new();
        let mut statements = 0;
        for (file, code) in testutil::sources() {
            let file = file.rsplit_once("/src/").unwrap().1.to_owned();
            for found in statement.find_iter(&code) {
                statements += 1;
                for part in parts(&code[found.end()..]) {
                    let part = part.trim();
                    // The message, or the name of a span.
                    if part.is_empty() || part.starts_with('"') {
                        continue;
                    }
                    let name = match part.split_once('=') {
                        Some((name, value)) if !value.starts_with('=') => name,
                        _ => part,
                    };
                    let name = name.trim().trim_start_matches(['%', '?']);
                    names.push((file.clone(), name.to_owned()));
                }
            }
            for found in recorded.captures_iter(&code) {
                names.push((file.clone(), found[1].to_owned()));
            }
        }
        assert!(statements > 200, "{statements}");
        names
    }

    /// What a macro is given, up to the bracket that closes it, in the
    /// parts that its commas make. Text in quotes is passed over.
    fn parts(given: &str) -> Vec<String> {
        let (mut parts, mut part) = (Vec::new(), String::new());
        let (mut depth, mut quoted, mut escaped) = (0, false, false);
        for character in given.chars() {
            if quoted {
                quoted = escaped || character != '"';
                escaped = !escaped && character == '\\';
            } else {
                match character {
                    '"' => quoted = true,
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' if depth == 0 => break,
                    ')' | ']' | '}' => depth -= 1,
                    ',' if depth == 0 => {
                        parts.push(std::mem::take(&mut part));
                        continue;
                    }
                    _ => {}
                }
            }
            part.push(character);
        }
        parts.push(part);
        parts
    }

    /// LOG-004, MNT-001: no log statement of the service names a value as a
    /// secret is named. A secret is not given to the log at all, and what
    /// is given is not masked for its name alone.
    ///
    /// What is found is listed here on purpose, with the code that needs it.
    #[test]
    fn no_log_statement_names_a_value_as_a_secret_is_named() {
        assert_eq!(
            parts(r#"user, agent = id, %error, at = ?(1, [2, 3]), "a, b) {}", count) more"#),
            [
                "user",
                " agent = id",
                " %error",
                " at = ?(1, [2, 3])",
                r#" "a, b) {}""#,
                " count"
            ]
        );
        let names = logged_names();
        let named = |name: &str| names.iter().any(|(_, known)| known == name);
        for name in ["error", "user", "agent", "correlation_id", "provider"] {
            assert!(named(name), "{name}");
        }
        let masked: Vec<&(String, String)> = names
            .iter()
            .filter(|(_, name)| Redactor::is_secret(name))
            .collect();
        let none: [&(String, String); 0] = [];
        assert_eq!(masked, none);
    }

    /// LOG-004: the common shapes of a credential in text are masked.
    #[test]
    fn a_credential_is_masked_by_its_shape() {
        let redactor = Redactor::new(Vec::new());
        for (text, masked) in [
            (
                "sent Bearer abc.DEF-123_xyz~+/= to the provider",
                "sent Bearer *** to the provider",
            ),
            ("header: bearer   abcdef", "header: bearer   ***"),
            (
                "https://user:hunter2@example.com/path",
                "https://***@example.com/path",
            ),
            ("ftp://hunter2@example.com", "ftp://***@example.com"),
            (
                "GET /api/v3/order?symbol=BTCUSDT&signature=abcdef0123&timestamp=1",
                "GET /api/v3/order?symbol=BTCUSDT&signature=***&timestamp=1",
            ),
            (
                "GET /v1beta/models?key=AIzaHunter2&pageSize=5",
                "GET /v1beta/models?key=***&pageSize=5",
            ),
            ("x-api-key: sk-ant-hunter2", "x-api-key: ***"),
            ("X-MBX-APIKEY: hunter2", "X-MBX-APIKEY: ***"),
            ("password=hunter2 user=two", "password=*** user=two"),
            (
                "password = \"hunter2 with spaces\", user = two",
                "password = ***, user = two",
            ),
            ("new_password: 'hunter2 too'", "new_password: ***"),
            (
                r#"{"apiKey":"hunter2","listenKey": "hunter2","model":"x"}"#,
                r#"{"apiKey":***,"listenKey": ***,"model":"x"}"#,
            ),
            (
                r#"{"secret":"hun\"ter2","ok":true}"#,
                r#"{"secret":***,"ok":true}"#,
            ),
            (
                r#"{"session_id":"hunter2","session-id":"hunter2"}"#,
                r#"{"session_id":***,"session-id":***}"#,
            ),
            ("Authorization: Bearer hunter2", "Authorization: ***"),
            ("authorization: Basic aHVudGVyMg==", "authorization: ***"),
            ("cookie: session=hunter2; theme=dark", "cookie: ***"),
            (
                "Set-Cookie: id=hunter2; Path=/; HttpOnly\nnext line",
                "Set-Cookie: ***\nnext line",
            ),
            (
                r#"{"authorization": "Bearer hunter2", "accept": "*/*"}"#,
                r#"{"authorization": ***, "accept": "*/*"}"#,
            ),
            // A value in its `Debug` form: quoted inside what holds it.
            (
                r#"Form { email: "two@example.com", password: Some("hunter2") }"#,
                r#"Form { email: "two@example.com", password: ***) }"#,
            ),
            (r#"token=b"hunter2" user=two"#, "token=*** user=two"),
            (
                r#"api_key: Ok(Some("hun\"ter2")), model: "x""#,
                r#"api_key: ***)), model: "x""#,
            ),
            (r#"cookie: Some("hunter2")"#, "cookie: ***)"),
            (r#"secret=abc"hunter2" next"#, "secret=*** next"),
        ] {
            assert_eq!(redactor.text(text), masked);
        }

        // What only looks like one stays as it is.
        for text in [
            "input_tokens=1234 output_tokens=56",
            "token_count: 12",
            "the session was closed",
            "duplicate key value violates unique constraint \"users_email_key\"",
            "see https://example.com/a@b and mail two@example.com",
            "provider rejected the credential",
            "candle close missed; skipped, not replayed",
            "password=",
        ] {
            assert_eq!(redactor.text(text), text);
        }
    }

    #[test]
    fn a_credential_in_a_message_or_a_value_is_masked() {
        for line in both_formats(&[], || {
            tracing::warn!(
                url = "https://two:hunter2@example.com/?api_key=hunter2",
                headers = ?[("authorization", "Bearer hunter2")],
                "request with Bearer hunter2 failed; body {{\"token\":\"hunter2\"}}"
            );
        }) {
            assert!(!line.contains("hunter2"), "{line}");
        }
    }

    /// LOG-004: the settings can be logged whole, and no secret is written.
    #[test]
    fn a_secret_setting_cannot_be_logged() {
        let settings = testutil::settings();
        for line in both_formats(&[], || {
            tracing::info!(?settings, "settings");
        }) {
            assert!(!line.contains("change-me"), "{line}");
            assert!(!line.contains("7, 7"), "{line}");
            assert!(!line.contains("BwcHBwcH"), "{line}");
            // The password, the master key, the key before it (here none,
            // which is not told either), the sign-up code and the catalog
            // key of each provider.
            let providers = crate::provider::ProviderId::ALL.len();
            assert_eq!(line.matches(MASK).count(), 4 + providers, "{line}");
            assert!(line.contains("localhost"), "{line}");
        }
    }

    /// LOG-006: a full prompt or provider output is logged at debug level only.
    #[test]
    fn prompts_and_provider_outputs_are_logged_at_debug_only() {
        let work = || {
            let _call = tracing::info_span!("call", prompt = "the prompt of the span").entered();
            tracing::debug!(provider_output = "the output at debug", "provider answered");
            tracing::info!(provider_output = "the output at info", "provider answered");
            tracing::warn!(prompt = "the prompt at warn", "provider not reachable");
        };

        let at_debug = entries(Level::DEBUG, work);
        assert_eq!(at_debug.len(), 3, "{at_debug:?}");
        assert_eq!(at_debug[0]["level"], "DEBUG");
        assert_eq!(at_debug[0]["provider_output"], "the output at debug");
        assert_eq!(at_debug[0]["prompt"], "the prompt of the span");
        assert_eq!(at_debug[1]["provider_output"], WITHHELD);
        assert_eq!(at_debug[1]["prompt"], WITHHELD);
        assert_eq!(at_debug[2]["prompt"], WITHHELD);

        for line in logged(LogFormat::Text, &[], work) {
            assert!(!line.contains("the prompt"), "{line}");
            assert!(!line.contains("the output"), "{line}");
            assert!(line.contains(WITHHELD), "{line}");
        }
    }

    /// Content from outside cannot start an entry of its own (SEC-007).
    #[test]
    fn logged_content_cannot_forge_an_entry() {
        let forged = "ok\n2026-12-22T00:00:00.000000Z  INFO ecnanib: forged\r\n\x1b[2J\u{2028}end";
        let [text, json] = both_formats(&[], || {
            tracing::info!(headline = forged, quoted = "a \"b\" \\ c", "news: {forged}");
        });

        assert_eq!(text.matches('\n').count(), 1, "{text:?}");
        assert!(text.ends_with('\n'));
        for unsafe_one in ['\r', '\x1b', '\u{2028}'] {
            assert!(!text.contains(unsafe_one), "{text:?}");
        }
        assert!(text.contains(r"news: ok\n2026-12-22T00:00:00.000000Z  INFO ecnanib: forged\r\n\u{1b}[2J\u{2028}end"), "{text}");
        assert!(text.contains(r#"quoted="a \"b\" \\ c""#), "{text}");

        assert_eq!(json.matches('\n').count(), 1, "{json:?}");
        let entry: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(entry["headline"], forged);
        assert_eq!(entry["message"], format!("news: {forged}"));
    }

    #[test]
    fn a_property_cannot_replace_the_entry_itself() {
        let [text, json] = both_formats(&[], || {
            let _span =
                tracing::info_span!("odd", level = "forged", time = 0, target = "x").entered();
            tracing::info!(size = f64::NAN, big = u128::MAX, "real");
        });
        let entry: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(entry["level"], "INFO");
        assert_eq!(entry["target"], "ecnanib::logging::tests");
        assert_eq!(entry["message"], "real");
        assert_ne!(entry["time"], 0);
        assert_eq!(entry["size"], "NaN");
        assert_eq!(entry["big"], u128::MAX.to_string());
        assert_eq!(json.matches("\"level\"").count(), 1, "{json}");
        assert!(
            text.contains(" INFO ecnanib::logging::tests: real size=NaN"),
            "{text}"
        );
    }

    /// Libraries that use the `log` crate are logged like the others, under
    /// their own module.
    #[test]
    fn entries_of_the_log_crate_keep_their_module() {
        // For the whole test run: the bridge hands a record to the subscriber
        // of the thread that logs it.
        let _ = tracing_log::LogTracer::init();
        let entries = entries(Level::DEBUG, || {
            log::warn!(target: "reqwest::connect", "connection reset; password=hunter2");
            log::debug!(target: "reqwest::connect", "library debug");
            log::debug!(target: "ecnanib::provider", "service debug");
        });
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert_eq!(entries[0]["target"], "reqwest::connect");
        assert_eq!(entries[0]["level"], "WARN");
        assert_eq!(entries[0]["message"], "connection reset; password=***");
        assert_eq!(entries[1]["target"], "ecnanib::provider");
        // What the bridge adds to say where a record comes from is not a property.
        let mut names: Vec<&String> = entries[0].as_object().unwrap().keys().collect();
        names.sort();
        assert_eq!(names, ["level", "message", "target", "time"]);
    }

    /// A directory of its own for one test, which is removed with the value.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("ecnanib-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn file_settings(directory: &Path, keep_files: u32) -> FileSettings {
        FileSettings {
            enabled: true,
            format: LogFormat::Json,
            directory: directory.to_owned(),
            rotation: Rotation::Daily,
            keep_files: NonZeroU32::new(keep_files).unwrap(),
        }
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// LOG-002: the file output writes one file for each day, named by its
    /// UTC date, and everything waiting is written before the process ends.
    #[test]
    fn the_file_output_writes_a_file_for_the_day() {
        let directory = TempDir::new("log-file");
        let logs = directory.0.join("nested").join("logs");
        let before = Utc::now().date_naive();
        let (writer, guard) = file_writer(&file_settings(&logs, 30)).unwrap();
        let output = Output::file(LogFormat::Json, writer);
        let secrets = vec!["correct horse".to_owned()];
        with_default(
            subscriber(&settings(Level::INFO), secrets, vec![output]),
            || {
                let _span = tracing::info_span!("start", correlation_id = "c-3").entered();
                tracing::info!("first");
                tracing::error!(error = %"password correct horse refused", "second");
            },
        );
        drop(guard);
        let after = Utc::now().date_naive();

        let names = files(&logs);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(
            names[0] == format!("ecnanib.{before}.log")
                || names[0] == format!("ecnanib.{after}.log"),
            "{names:?}"
        );
        let content = fs::read_to_string(logs.join(&names[0])).unwrap();
        let entries: Vec<Value> = content
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(entries.len(), 2, "{content}");
        assert_eq!(entries[0]["message"], "first");
        assert_eq!(entries[1]["level"], "ERROR");
        assert_eq!(entries[1]["error"], "password *** refused");
        assert_eq!(entries[1]["correlation_id"], "c-3");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&logs).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{mode:o}");
        }
    }

    /// LOG-002: retention. Files beyond `keep_files` are deleted, oldest
    /// first, and no other file is touched.
    #[test]
    fn the_file_output_keeps_a_number_of_files() {
        let directory = TempDir::new("log-retention");
        fs::create_dir_all(&directory.0).unwrap();
        for day in 1..=5 {
            fs::write(
                directory.0.join(format!("ecnanib.2026-11-0{day}.log")),
                "{}\n",
            )
            .unwrap();
            // The files are told apart by when they were made.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        fs::write(directory.0.join("notes.txt"), "not a log file").unwrap();

        let (_writer, guard) = file_writer(&file_settings(&directory.0, 3)).unwrap();
        drop(guard);

        let names = files(&directory.0);
        let today = format!("ecnanib.{}.log", Utc::now().date_naive());
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.contains(&"notes.txt".to_owned()), "{names:?}");
        assert!(
            names.contains(&"ecnanib.2026-11-04.log".to_owned()),
            "{names:?}"
        );
        assert!(
            names.contains(&"ecnanib.2026-11-05.log".to_owned()),
            "{names:?}"
        );
        assert!(names.iter().any(|name| *name >= today), "{names:?}");
    }

    /// CFG-005: a directory that cannot be used stops the start, and the
    /// message names the setting, not its value.
    #[test]
    fn a_directory_that_cannot_be_used_is_refused() {
        let directory = TempDir::new("log-refused");
        fs::create_dir_all(&directory.0).unwrap();
        let file = directory.0.join("hunter2-file");
        fs::write(&file, "in the way").unwrap();

        for path in [file.clone(), file.join("below")] {
            let error = file_writer(&file_settings(&path, 30))
                .expect_err("a file is not a directory")
                .to_string();
            assert!(
                error.starts_with("setting `logging.file.directory`: "),
                "{error}"
            );
            assert!(!error.contains("hunter2"), "{error}");
        }
    }

    #[test]
    fn correlation_identifiers_differ() {
        let first = correlation_id();
        assert_ne!(first, correlation_id());
        assert_eq!(first.to_string().len(), 36);
    }
}
