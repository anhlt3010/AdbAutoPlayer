use std::fmt;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tb_bot::{CancelToken, TaskEvent};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

pub const OPEN_CARDS_EVENT: &str = "formation-viewer:open-cards";
pub const STOP_COMMAND: &str = r#"{"cmd":"stop"}"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

impl LogLevel {
    pub fn from_tracing(level: &Level) -> Self {
        match *level {
            Level::ERROR => Self::Error,
            Level::WARN => Self::Warning,
            Level::INFO => Self::Info,
            _ => Self::Debug,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    pub level: LogLevel,
    pub message: String,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub extra: Map<String, Value>,
}

impl LogLine {
    pub fn now(level: LogLevel, message: impl Into<String>) -> Self {
        Self {
            level,
            message: message.into(),
            timestamp: Some(format_timestamp(SystemTime::now())),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WorkerMessage {
    Log(LogLine),
    Event {
        name: String,
        payload: Value,
    },
    Completed {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    },
}

impl WorkerMessage {
    pub fn open_cards(viewer_mode: &str) -> Self {
        Self::Event {
            name: OPEN_CARDS_EVENT.to_string(),
            payload: serde_json::json!({ "viewer_mode": viewer_mode }),
        }
    }

    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|e| {
            serde_json::json!({"type": "log", "level": "ERROR", "message": e.to_string()})
                .to_string()
        })
    }
}

impl From<TaskEvent> for WorkerMessage {
    fn from(event: TaskEvent) -> Self {
        match event {
            TaskEvent::OpenCardTeaching { viewer_mode } => Self::open_cards(&viewer_mode),
        }
    }
}

pub fn parse_line(line: &str) -> Result<WorkerMessage, serde_json::Error> {
    serde_json::from_str(line.trim_end_matches(['\r', '\n']))
}

pub fn is_stop_command(line: &str) -> bool {
    serde_json::from_str::<Value>(line.trim())
        .ok()
        .and_then(|v| v.get("cmd").and_then(Value::as_str).map(|c| c == "stop"))
        .unwrap_or(false)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

pub fn format_timestamp(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        since.subsec_micros()
    )
}

pub fn home_dir() -> Option<String> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(key).ok().filter(|h| !h.is_empty())
}

pub fn sanitize_path(message: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return message.to_string();
    };
    if home.contains('\\') {
        message
            .replace(home, "%USERPROFILE%")
            .replace(&home.replace('\\', "\\\\"), "%USERPROFILE%")
    } else {
        message.replace(home, "~")
    }
}

struct OutputState {
    writer: Box<dyn Write + Send>,
    broken: bool,
    cancel: Option<CancelToken>,
}

#[derive(Clone)]
pub struct LineOutput {
    state: Arc<Mutex<OutputState>>,
}

impl fmt::Debug for LineOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineOutput")
            .field("broken", &self.is_broken())
            .finish()
    }
}

impl LineOutput {
    pub fn new(writer: impl Write + Send + 'static) -> Self {
        Self {
            state: Arc::new(Mutex::new(OutputState {
                writer: Box::new(writer),
                broken: false,
                cancel: None,
            })),
        }
    }

    pub fn stdout() -> Self {
        Self::new(io::stdout())
    }

    pub fn cancel_on_broken(self, cancel: CancelToken) -> Self {
        self.lock().cancel = Some(cancel);
        self
    }

    fn lock(&self) -> MutexGuard<'_, OutputState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_broken(&self) -> bool {
        self.lock().broken
    }

    pub fn send(&self, message: &WorkerMessage) -> bool {
        self.send_raw(&message.to_line())
    }

    pub fn send_raw(&self, line: &str) -> bool {
        let mut state = self.lock();
        if state.broken {
            return false;
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let written = state
            .writer
            .write_all(&bytes)
            .and_then(|()| state.writer.flush());
        if written.is_err() {
            state.broken = true;
            if let Some(cancel) = &state.cancel {
                cancel.cancel();
            }
            return false;
        }
        true
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    extra: Map<String, Value>,
}

impl FieldVisitor {
    fn put(&mut self, field: &Field, value: Value) {
        self.extra.insert(field.name().to_string(), value);
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.put(field, Value::from(value));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.put(field, Value::from(format!("{value:?}")));
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::from(value));
    }
}

pub struct JsonLayer {
    output: LineOutput,
    home: Option<String>,
}

impl JsonLayer {
    pub fn new(output: LineOutput, home: Option<String>) -> Self {
        Self { output, home }
    }
}

impl<S: Subscriber> Layer<S> for JsonLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let line = LogLine {
            level: LogLevel::from_tracing(event.metadata().level()),
            message: sanitize_path(&visitor.message, self.home.as_deref()),
            timestamp: Some(format_timestamp(SystemTime::now())),
            extra: visitor.extra,
        };
        self.output.send(&WorkerMessage::Log(line));
    }
}
